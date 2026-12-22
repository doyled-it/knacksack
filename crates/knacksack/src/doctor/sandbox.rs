//! Check sandbox state and generated commands.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::ErrorKind,
    path::Path,
};

use serde_json::Value;

use crate::{
    agents::{
        AdapterError, Agent, Owned, PartId, build::uses_launcher, claude, codex,
        marker::OwnedPackage, state,
    },
    executable::PartKind,
    lock::LockedPackage,
    output::{diagnostic::Diagnostic, sanitize},
    sandbox::generation::{
        Generation, LaunchProbe, Launcher, NotProbed, SandboxMode, SandboxProbe,
    },
    sync::{desired, session::Session},
};

use super::{Doctor, Finding, Scoped, Selected, Severity, ks};

const LAUNCHER: &str = "sandbox_launcher";

fn launcher_issue(link: &Path, executable: &Path) -> Option<&'static str> {
    match fs::symlink_metadata(link) {
        Ok(metadata) if !metadata.is_symlink() => return Some("is not a symbolic link"),
        Ok(_) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => return Some("is missing"),
        Err(_) => return Some("could not be checked"),
    }
    match link.canonicalize() {
        Ok(target)
            if executable
                .canonicalize()
                .as_ref()
                .is_ok_and(|exe| *exe == target) =>
        {
            None
        }
        Ok(_) => Some("points to a different binary"),
        Err(error) if error.kind() == ErrorKind::NotFound => Some("has a missing target"),
        Err(_) => Some("could not be resolved"),
    }
}

pub(super) fn check_launcher(
    selected: &Selected<'_>,
    agent: Agent,
    owned: &Owned,
    result: &mut Scoped,
) {
    let links: BTreeSet<_> = owned
        .iter()
        .flat_map(|owner| &owner.packages)
        .filter_map(|package| package.launcher.as_deref())
        .collect();
    let Ok(executable) = std::env::current_exe() else {
        return;
    };
    for link in links {
        if let Some(issue) = launcher_issue(link, &executable) {
            let scope = &selected.session.scope;
            let path = sanitize::entry(&link.to_string_lossy());
            result.findings.push(Finding::new(
                LAUNCHER,
                Severity::Problem,
                Some(agent),
                Some(scope),
                Diagnostic::problem(format!("the sandbox launcher `{path}` {issue}"))
                    .help(format!("run {}", ks(scope, "sync", ""))),
            ));
            result.repair_launcher |= selected.lock.is_some();
        }
    }
}

pub(crate) fn repair_launcher(doctor: &Doctor<'_>, session: &Session) -> Result<(), Finding> {
    let finding = |diagnostic| Finding::failure(LAUNCHER, Some(&session.scope), diagnostic);
    let _guard = session.acquire().map_err(finding)?;
    for adapter in doctor.adapters {
        let owned = adapter
            .owned(doctor.env, &session.scope)
            .map_err(|error| finding(error.into()))?;
        if owned
            .iter()
            .flat_map(|owner| &owner.packages)
            .any(|package| package.launcher.is_some())
        {
            let executable = std::env::current_exe().map_err(|error| {
                finding(
                    Diagnostic::problem("could not locate the running binary")
                        .cause(error.to_string()),
                )
            })?;
            return Launcher::inspect(&doctor.env.state_dir, &executable)
                .and_then(|launcher| launcher.refresh())
                .map_err(|error| finding(error.into()));
        }
    }
    Ok(())
}

type Commands = BTreeMap<PartId, Vec<[Value; 4]>>;

fn commands(tree: &Path) -> Result<Commands, AdapterError> {
    let parts = crate::agents::build::executable_after_without(tree, &[])
        .map_err(|error| AdapterError::io(tree, error))?;
    Ok(parts
        .parts
        .iter()
        .filter(|part| crate::sandbox::held(part.kind))
        .map(|part| {
            let definitions = part
                .definitions
                .iter()
                .map(|(_, definition)| {
                    let command = if part.kind == PartKind::Hook {
                        &definition["hook"]
                    } else {
                        definition
                    };
                    ["command", "args", "headersHelper", "http_headers_helper"]
                        .map(|key| command[key].clone())
                })
                .collect();
            (PartId::from(part), definitions)
        })
        .collect())
}

#[derive(Default)]
struct Mismatches {
    stale: Vec<String>,
    missing: Vec<String>,
}

fn wrapper_mismatches(expected: &Commands, actual: &Commands, launcher: &Path) -> Mismatches {
    let wrapped = |definitions: &Vec<[Value; 4]>| {
        definitions.iter().any(|fields| {
            [0, 2, 3].into_iter().any(|index| {
                fields[index]
                    .as_str()
                    .is_some_and(|text| uses_launcher(text, launcher))
            })
        })
    };
    Mismatches {
        stale: actual
            .iter()
            .filter(|(part, definitions)| {
                wrapped(definitions) && !expected.get(part).is_some_and(wrapped)
            })
            .map(|(part, _)| part.id.clone())
            .collect(),
        missing: expected
            .iter()
            .filter(|(part, definitions)| {
                wrapped(definitions) && actual.get(part) != Some(definitions)
            })
            .map(|(part, _)| part.id.clone())
            .collect(),
    }
}

fn expected_commands(
    doctor: &Doctor<'_>,
    agent: Agent,
    project: bool,
    locked: &LockedPackage,
    owned: &OwnedPackage,
    launcher: &Launcher,
    sandbox_on: bool,
) -> Result<Commands, AdapterError> {
    let mut package = desired::package(locked, doctor.store, &desired::Mode::Full)?;
    let tables = desired::sandbox_tables(&package, agent, project)?;
    if tables.is_empty() || !sandbox_on {
        // Without a wrapper, there is no expected launcher invocation to compare.
        return Ok(Commands::new());
    }
    package.sandbox = Generation {
        mode: SandboxMode::Enforced,
        launcher: Some(launcher.clone()),
        tables,
        ..Generation::default()
    };
    let scratch = tempfile::tempdir().map_err(|error| AdapterError::io(&package.tree, error))?;
    let target = scratch.path().join("plugin");
    match agent {
        Agent::Claude => claude::build_expected(&package, &target)?,
        Agent::Codex => codex::build_expected(doctor.env, &package, owned, &target)?,
    }
    commands(&target)
}

fn probe_available(doctor: &Doctor<'_>, executable: &Path) -> bool {
    let Ok(scratch) = tempfile::tempdir() else {
        return false;
    };
    let mut env = doctor.env.clone();
    env.state_dir = scratch.path().join("state");
    Launcher::inspect(&env.state_dir, executable).is_ok_and(|launcher| {
        launcher.refresh().is_ok() && LaunchProbe::run(&launcher.link, &env).usable()
    })
}

pub(super) fn check_wrappers(
    doctor: &Doctor<'_>,
    selected: &Selected<'_>,
    agent: Agent,
    owned: &Owned,
    result: &mut Scoped,
) {
    let (Some(owner), Some(lock)) = (owned, selected.lock) else {
        return;
    };
    let Ok(executable) = std::env::current_exe() else {
        return;
    };
    let Ok(launcher) = Launcher::inspect(&doctor.env.state_dir, &executable) else {
        return;
    };
    let scope = &selected.session.scope;
    let root = state::marketplace_dir(&doctor.env.state_dir, agent, scope, owner.generation);
    let supported = SandboxMode::select(false, &NotProbed) == SandboxMode::Enforced;
    for package in owner
        .packages
        .iter()
        .filter(|package| package.has_executable_parts || package.launcher.is_some())
    {
        let sandbox_on = supported
            && selected
                .stamp
                .map_or(package.sandbox != SandboxMode::Off, |stamp| {
                    stamp.sandbox_mode != SandboxMode::Off
                });
        let locked = lock
            .packages
            .iter()
            .find(|locked| locked.name == package.name && desired::targets(locked, agent));
        let Ok(expected) = locked.map_or_else(
            || Ok(Commands::new()),
            |locked| {
                expected_commands(
                    doctor,
                    agent,
                    scope.root().is_some(),
                    locked,
                    package,
                    &launcher,
                    sandbox_on,
                )
            },
        ) else {
            // Existing store and installation checks report missing or invalid trees.
            continue;
        };
        let Ok(actual) = commands(&root.join("plugins").join(&package.name)) else {
            continue;
        };
        let Mismatches { stale, mut missing } =
            wrapper_mismatches(&expected, &actual, &launcher.link);
        if !missing.is_empty()
            && !*result
                .sandbox_probe
                .get_or_insert_with(|| probe_available(doctor, &executable))
        {
            missing.clear();
        }
        if stale.is_empty() && missing.is_empty() {
            continue;
        }
        let mut diagnostic = Diagnostic::problem(format!(
            "sandbox commands differ from the lock for {}",
            package.name
        ))
        .help(format!("run {}", ks(scope, "sync", "")));
        for id in stale {
            diagnostic.causes.push(format!(
                "`{}` still uses the sandbox launcher",
                sanitize::entry(&id)
            ));
        }
        for id in missing {
            diagnostic.causes.push(format!(
                "`{}` is missing its expected sandbox command",
                sanitize::entry(&id)
            ));
        }
        result.findings.push(Finding::new(
            "sandbox_wrapper_mismatch",
            Severity::Problem,
            Some(agent),
            Some(scope),
            diagnostic,
        ));
        if locked.is_some() && doctor.env.has_executable(agent.as_str()) {
            result.offer_repair(agent);
        }
    }
}

#[cfg(all(unix, test))]
mod tests {
    use std::{fs, os::unix::fs::symlink};

    use super::*;

    #[test]
    fn wrapper_check_reports_missing_and_stale_parts() {
        use crate::{
            agents::{
                PartId,
                build::{CommandRewrite, SandboxRewrite},
            },
            powers::PowerTable,
        };
        use std::collections::BTreeMap;
        let scratch = tempfile::tempdir().unwrap();
        let tree = scratch.path();
        fs::create_dir(tree.join("hooks")).unwrap();
        fs::write(tree.join("hooks/hooks.json"), r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"/usr/bin/true"}]}]}}"#).unwrap();
        let id = "hooks/hooks.json:session_start:0:0";
        let plain = commands(tree).unwrap();
        let launcher = tree.join("bin/ks");
        let part = plain.keys().find(|part| part.id == id).unwrap();
        let tables = BTreeMap::from([(PartId::clone(part), PowerTable::default())]);
        SandboxRewrite {
            launcher: &launcher,
            tables: &tables,
            agent: Agent::Claude,
            codex_root: None,
        }
        .rewrite(tree, &Default::default())
        .unwrap();
        let wrapped = commands(tree).unwrap();
        assert_eq!(
            wrapper_mismatches(&wrapped, &plain, &launcher).missing,
            [id]
        );
        assert_eq!(wrapper_mismatches(&plain, &wrapped, &launcher).stale, [id]);
        assert!(
            wrapper_mismatches(&wrapped, &wrapped, &launcher)
                .missing
                .is_empty()
        );
        assert!(
            wrapper_mismatches(&plain, &plain, &launcher)
                .stale
                .is_empty()
        );
    }

    #[test]
    fn launcher_check_distinguishes_missing_dangling_wrong_and_current_links() {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().canonicalize().unwrap();
        let executable = root.join("launcher");
        fs::write(&executable, "").unwrap();
        let launcher = Launcher::inspect(&root.join("state"), &executable).unwrap();
        let link = &launcher.link;
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        assert_eq!(launcher_issue(link, &executable), Some("is missing"));
        symlink(root.join("gone"), link).unwrap();
        assert_eq!(
            launcher_issue(link, &executable),
            Some("has a missing target")
        );
        fs::remove_file(link).unwrap();
        let other = root.join("other");
        fs::write(&other, "").unwrap();
        symlink(&other, link).unwrap();
        assert_eq!(
            launcher_issue(link, &executable),
            Some("points to a different binary")
        );
        fs::remove_file(link).unwrap();
        symlink(&executable, link).unwrap();
        assert_eq!(launcher_issue(link, &executable), None);
    }
}
