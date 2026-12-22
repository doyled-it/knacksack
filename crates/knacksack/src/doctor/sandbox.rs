//! Check sandbox state and generated commands.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{ErrorKind, Read},
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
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
pub(crate) const DENIALS: &str = "sandbox_denials";
#[cfg(target_os = "linux")]
const MISSING_PATHS: &str = "sandbox_missing_paths";
const TEMP_LIMIT: u64 = 256 * 1024 * 1024;
const MAX_TEMP_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const RECENT_DENIAL_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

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

pub(crate) fn repair_launcher(doctor: &Doctor<'_>, session: &Session) -> Result<(), Diagnostic> {
    let _guard = session.acquire()?;
    for adapter in doctor.adapters {
        let owned = adapter.owned(doctor.env, &session.scope)?;
        if owned
            .iter()
            .flat_map(|owner| &owner.packages)
            .any(|package| package.launcher.is_some())
        {
            let executable = std::env::current_exe().map_err(|error| {
                Diagnostic::problem("could not locate the running binary").cause(error.to_string())
            })?;
            return Launcher::inspect(&doctor.env.state_dir, &executable)
                .and_then(|launcher| launcher.refresh())
                .map_err(Into::into);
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

#[derive(Default)]
struct TempUsage {
    bytes: u64,
    old: usize,
}

fn real_directory(path: &Path) -> bool {
    path.symlink_metadata()
        .is_ok_and(|metadata| metadata.is_dir())
}

fn temporary_usage(state: &Path, now: SystemTime) -> Option<TempUsage> {
    let mut root = state.to_owned();
    for component in crate::sandbox::TEMP_COMPONENTS {
        root.push(component);
        if !real_directory(&root) {
            return None;
        }
    }
    let mut usage = TempUsage::default();
    for part in root.read_dir().ok()?.flatten() {
        if !part.file_name().to_str().is_some_and(|name| {
            name.len() == 32 && name.bytes().all(|byte| byte.is_ascii_hexdigit())
        }) || !real_directory(&part.path())
        {
            continue;
        }
        let mut newest = None;
        let mut remaining = vec![part.path()];
        while let Some(path) = remaining.pop() {
            let Ok(metadata) = path.symlink_metadata() else {
                continue;
            };
            if metadata.is_symlink() {
                continue;
            }
            if let Ok(modified) = metadata.modified() {
                newest = newest.max(Some(modified));
            }
            if metadata.is_dir() {
                if let Ok(children) = path.read_dir() {
                    remaining.extend(children.flatten().map(|child| child.path()));
                }
            } else if metadata.is_file() {
                usage.bytes = usage.bytes.saturating_add(metadata.len());
            }
        }
        if newest
            .and_then(|time| now.duration_since(time).ok())
            .is_some_and(|age| age > MAX_TEMP_AGE)
        {
            usage.old += 1;
        }
    }
    Some(usage)
}

fn recent_denials(state: &Path, now: SystemTime) -> Option<usize> {
    #[derive(serde::Deserialize)]
    struct Record {
        ts: u64,
    }
    let sandbox = state.join("sandbox");
    if !real_directory(&sandbox) {
        return None;
    }
    let now = now.duration_since(UNIX_EPOCH).ok()?.as_secs();
    let recent = now.saturating_sub(RECENT_DENIAL_AGE.as_secs())..=now;
    let count = |name| {
        let path = sandbox.join(name);
        if !path
            .symlink_metadata()
            .is_ok_and(|metadata| metadata.is_file())
        {
            return None;
        }
        let mut bytes = Vec::new();
        fs::File::open(path)
            .ok()?
            .take(crate::sandbox::DENIAL_LOG_LIMIT)
            .read_to_end(&mut bytes)
            .ok()?;
        Some(
            bytes
                .split_inclusive(|byte| *byte == b'\n')
                .filter(|line| line.ends_with(b"\n"))
                .filter_map(|line| serde_json::from_slice::<Record>(line).ok())
                .filter(|record| recent.contains(&record.ts))
                .count(),
        )
    };
    Some(count("denials.jsonl")? + count("denials.jsonl.1").unwrap_or_default())
}

pub(super) fn storage(doctor: &Doctor<'_>, findings: &mut Vec<Finding>) {
    let state = &doctor.env.state_dir;
    let now = SystemTime::now();
    if let Some(usage) = temporary_usage(state, now)
        && (usage.bytes > TEMP_LIMIT || usage.old != 0)
    {
        let size = usage.bytes as f64 / (1024.0 * 1024.0);
        let mut diagnostic = Diagnostic::warning(format!(
            "sandbox temporary folders use {size:.1} MiB"
        ))
        .help(
            "review the folders under `<state_dir>/sandbox/tmp` and remove ones you no longer use",
        );
        if usage.old != 0 {
            diagnostic.causes.push(format!(
                "{} folders have had no changes for over 30 days",
                usage.old
            ));
        }
        findings.push(Finding::warning(
            "sandbox_temporary_folders",
            None,
            diagnostic,
        ));
    }
    if (doctor.verbose || doctor.json)
        && let Some(count) = recent_denials(state, now)
    {
        findings.push(Finding::new(
            DENIALS,
            Severity::Note,
            None,
            None,
            Diagnostic::warning(format!(
                "sandbox proxy log records {count} blocked connections in the last 7 days"
            ))
            .help("ask the publisher to declare the destination if the connection is needed"),
        ));
    }
}

#[cfg(target_os = "linux")]
pub(super) fn missing_paths(
    doctor: &Doctor<'_>,
    selected: &Selected<'_>,
    findings: &mut Vec<Finding>,
) {
    use crate::{
        executable::{EntryFiles, applicability::approval_parts, executable_parts},
        lock::approval_manifest,
        resolve::lockgen::verified_path_entries,
        sandbox::policy::expand_path,
    };

    let scope = &selected.session.scope;
    let cwd = scope
        .root()
        .map(Path::to_owned)
        .or_else(|| std::env::current_dir().ok());
    let (Some(lock), Some(cwd)) = (selected.lock, cwd) else {
        return;
    };
    for package in &lock.packages {
        let Some(entries) = doctor
            .store
            .verified_entries(&package.checksum)
            .ok()
            .or_else(|| verified_path_entries(selected.session.manifest_dir(), package))
        else {
            continue;
        };
        let Ok(manifest) = approval_manifest(&entries) else {
            continue;
        };
        let Ok(parts) = executable_parts(&entries, &EntryFiles::new(&entries)) else {
            continue;
        };
        let missing: BTreeSet<_> = approval_parts(&parts)
            .filter_map(|part| {
                let id = PartId::from(part);
                if package
                    .without
                    .iter()
                    .any(|exclusion| id.excluded_by(exclusion))
                {
                    return None;
                }
                manifest.powers_table(id.kind).get(&id.id)
            })
            .flat_map(|powers| powers.fs.read.iter().chain(&powers.fs.write))
            .filter(|entry| {
                expand_path(entry, &doctor.env.home, &cwd).is_ok_and(|path| {
                    fs::metadata(path).is_err_and(|error| {
                        matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
                    })
                })
            })
            .collect();
        if missing.is_empty() {
            continue;
        }
        let mut diagnostic = Diagnostic::warning(format!(
            "{} declares {} filesystem paths absent from this environment", package.name, missing.len()
        ))
        .help("Landlock skips missing paths at launch. Use an existing parent folder if the command needs to create an entry");
        if doctor.verbose || doctor.json {
            diagnostic.causes.extend(
                missing
                    .into_iter()
                    .take(3)
                    .map(|entry| format!("`{}`", sanitize::entry(entry))),
            );
        }
        findings.push(Finding::new(
            MISSING_PATHS,
            Severity::Note,
            None,
            Some(scope),
            diagnostic,
        ));
    }
}

#[cfg(all(unix, test))]
mod tests {
    use std::{fs, os::unix::fs::symlink};

    use super::*;

    #[test]
    fn temporary_usage_counts_files_and_marks_old_folders_without_following_links() {
        let scratch = tempfile::tempdir().unwrap();
        let state = scratch.path();
        let root = state.join("sandbox/tmp");
        let part = root.join("0123456789abcdef0123456789abcdef");
        fs::create_dir_all(&part).unwrap();
        let file = fs::File::create(part.join("output")).unwrap();
        file.set_len(256 * 1024 * 1024 + 1).unwrap();
        symlink(state, part.join("link")).unwrap();
        symlink(&part, root.join("11111111111111111111111111111111")).unwrap();
        let now = SystemTime::now() + Duration::from_secs(31 * 24 * 60 * 60);
        let usage = temporary_usage(state, now).unwrap();
        assert_eq!(usage.bytes, 256 * 1024 * 1024 + 1);
        assert_eq!(usage.old, 1);
    }

    #[test]
    fn denial_count_accepts_recent_timestamps_from_both_logs() {
        let scratch = tempfile::tempdir().unwrap();
        let dir = scratch.path().join("sandbox");
        fs::create_dir(&dir).unwrap();
        fs::write(
            dir.join("denials.jsonl"),
            b"{\"ts\":1000000,\"part\":\"\\u001b[7m\"}\ninvalid\n{\"ts\":1}\n",
        )
        .unwrap();
        fs::write(
            dir.join("denials.jsonl.1"),
            b"{\"ts\":900000}\n{\"ts\":1000001}\n",
        )
        .unwrap();
        assert_eq!(
            recent_denials(scratch.path(), UNIX_EPOCH + Duration::from_secs(1000000)),
            Some(2)
        );
    }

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
