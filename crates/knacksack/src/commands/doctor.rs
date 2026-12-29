//! Check agent installations and optionally repair knacksack-owned state.

use std::{
    path::Path,
    time::{Duration, Instant},
};

use crate::{
    ExitCode, Globals,
    agents::{Agent, AgentEnv},
    doctor::{Doctor, Finding, Scoped, Selected, check_registry},
    fetch::FetchOptions,
    lock::Lock,
    output::{diagnostic::Diagnostic, doctor as render, sync::notices},
    resolve::{lockgen::catalog_for, recheck::RegistryCheck, registry::NoRegistry},
    store::{Store, StoreEnv, cache_dir},
    sync::{
        engine::{Engine, Request},
        session::{Session, Stamp},
    },
};

use super::{lock::ProcessRegistry, scope, sync::ADAPTERS};

pub(super) fn run(globals: &Globals, fix: bool, offline: bool, yes: bool) -> ExitCode {
    crate::progress::phase("Checking scope", None);
    let result = execute(globals, Options { fix, offline, yes });
    crate::progress::end();
    match result {
        Ok(result) => render::print(
            globals,
            &result.scoped,
            &result.machine,
            result.outside_project,
            &result.sandbox_status,
        ),
        Err(error) => render::print(
            globals,
            &[Finding::failure("doctor_failed", None, error)],
            &[],
            false,
            &[],
        ),
    }
}

#[derive(Clone, Copy)]
struct Options {
    fix: bool,
    offline: bool,
    yes: bool,
}

struct ResultSet {
    scoped: Vec<Finding>,
    machine: Vec<Finding>,
    outside_project: bool,
    sandbox_status: Vec<serde_json::Value>,
}

#[derive(Default)]
struct Inputs {
    lock: Option<Lock>,
    stamp: Option<Stamp>,
}

enum InputError {
    Lock(Diagnostic),
    Marketplace(crate::marketplace::folder::DirectoryError),
}

impl InputError {
    fn finding(self, session: &Session) -> Finding {
        let (id, diagnostic) = match self {
            Self::Lock(error) => ("lock_unreadable", error),
            Self::Marketplace(error) if error.missing => {
                let mut diagnostic = Diagnostic::from(error);
                diagnostic.headline = "marketplace folder is missing".into();
                ("marketplace_folder_missing", diagnostic)
            }
            Self::Marketplace(error) => ("marketplace_folder_unreadable", error.into()),
        };
        Finding::failure(id, Some(&session.scope), diagnostic)
    }
}

impl Inputs {
    fn read(session: &Session) -> Result<Self, InputError> {
        let lock_bytes = scope::lock_bytes(&session.paths.lock).map_err(InputError::Lock)?;
        let lock = lock_bytes
            .as_deref()
            .map(Lock::parse)
            .transpose()
            .map_err(|error| InputError::Lock(error.into()))?;
        if let Some(lock) = &lock {
            crate::marketplace::folder::check_locked_directories(session.manifest_dir(), lock)
                .map_err(InputError::Marketplace)?;
        }
        let stamp = lock
            .as_ref()
            .zip(lock_bytes.as_deref())
            .and_then(|(lock, bytes)| {
                let manifest = scope::manifest_bytes(&session.paths.manifest, "doctor").ok()?;
                Stamp::matching(&session.stamp_path(), session, &manifest, bytes, lock)
            });
        Ok(Self { lock, stamp })
    }

    fn selected<'a>(&'a self, session: &'a Session) -> Selected<'a> {
        Selected {
            session,
            lock: self.lock.as_ref(),
            stamp: self.stamp.as_ref(),
        }
    }
}

fn execute(globals: &Globals, options: Options) -> Result<ResultSet, Diagnostic> {
    let mut env = AgentEnv::from_process_with_real_runner()?;
    let cache = cache_dir(&StoreEnv::from_process())?;
    let store = Store::open(&cache)?;
    env.store = Some(store.clone());
    let paths = scope::find_paths(globals, "doctor")?;
    let global = scope::find_paths(
        &Globals {
            global: true,
            ..*globals
        },
        "doctor",
    )
    .ok()
    .flatten();
    let global_lock = if globals.global || paths.is_none() {
        None
    } else {
        global
            .as_ref()
            .and_then(|paths| scope::read_lock(&paths.lock).ok().flatten())
    };
    let doctor = Doctor {
        env: &env,
        adapters: &ADAPTERS,
        store: &store,
        global_lock: global_lock.as_ref(),
        global_root: global.as_ref().and_then(|paths| paths.manifest.parent()),
        verbose: globals.verbose > 0,
        json: globals.json,
        interactive: crate::output::sync::can_confirm(globals),
    };
    let session = paths
        .map(|paths| {
            scope::scope_id(globals, &paths).map(|id| Session::new(paths, id, &env.state_dir))
        })
        .transpose()?;
    check(
        globals,
        options,
        &cache,
        &doctor,
        session,
        registry_findings,
    )
}

fn check(
    globals: &Globals,
    options: Options,
    cache: &Path,
    doctor: &Doctor<'_>,
    session: Option<Session>,
    registry: impl FnOnce(&Selected<'_>, bool, bool) -> Vec<Finding>,
) -> Result<ResultSet, Diagnostic> {
    let Options { fix, offline, yes } = options;
    let env = doctor.env;
    let read_inputs = |session: &Session| match Inputs::read(session) {
        Ok(inputs) => (inputs, None),
        Err(error) => (Inputs::default(), Some(error.finding(session))),
    };
    let (mut inputs, input_failure) = session.as_ref().map(read_inputs).unwrap_or_default();
    let mut selected = session.as_ref().map(|session| inputs.selected(session));
    let mut verify_budget = Duration::from_secs(60);
    let mut scoped = selected.as_ref().map_or_else(Scoped::default, |selected| {
        doctor.scoped(selected, &mut verify_budget)
    });
    scoped.findings.extend(input_failure);
    if fix
        && let Some(session) = &session
        && (scoped.repair_launcher || !scoped.repair.is_empty())
    {
        let mut failures = Vec::new();
        if scoped.repair_launcher
            && let Err(error) = crate::doctor::repair_launcher(doctor, session)
        {
            failures.push(Finding::failure(
                "sandbox_launcher_repair_failed",
                Some(&session.scope),
                error,
            ));
        }
        if !scoped.repair.is_empty() && !globals.quiet && !globals.json {
            crate::progress::end();
            render::repair(&format!(
                "Repairing managed installations in {}",
                session.scope.root().map_or_else(
                    || "global scope".into(),
                    |root| format!("`{}`", root.display())
                )
            ));
        }
        if !scoped.repair.is_empty() {
            let no_sandbox = globals.no_sandbox
                || inputs.stamp.as_ref().is_some_and(|stamp| {
                    stamp.sandbox_mode == crate::sandbox::generation::SandboxMode::Off
                });
            failures.extend(repair(
                &Globals {
                    no_sandbox,
                    ..*globals
                },
                env,
                cache,
                session,
                &scoped.repair,
                options,
            ));
        }
        let (refreshed, input_failure) = read_inputs(session);
        inputs = refreshed;
        selected = Some(inputs.selected(session));
        scoped = doctor.scoped(
            selected.as_ref().expect("selected session"),
            &mut verify_budget,
        );
        scoped.findings.extend(failures);
        scoped.findings.extend(input_failure);
    }
    let mut cleanup_failures = Vec::new();
    if fix {
        crate::progress::phase("Checking for stale projects", None);
        for stale in doctor.stale_projects() {
            if confirm_removal(yes, globals.quiet, stale.project())
                && let Err(error) = stale.remove(
                    env,
                    doctor
                        .adapters
                        .iter()
                        .copied()
                        .find(|adapter| adapter.agent() == stale.agent)
                        .expect("stale scopes come from these adapters"),
                )
            {
                cleanup_failures.push(Finding::failure(
                    "stale_cleanup_failed",
                    Some(&stale.scope),
                    error,
                ));
            }
        }
    }
    if let Some(selected) = &selected {
        scoped
            .findings
            .extend(registry(selected, offline, doctor.verbose));
    }
    let mut machine = doctor.machine(selected.as_ref()).findings;
    machine.extend(cleanup_failures);
    Ok(ResultSet {
        scoped: scoped.findings,
        machine,
        outside_project: session.is_none(),
        sandbox_status: scoped.sandbox_status,
    })
}

fn confirm_removal(yes: bool, quiet: bool, project: &std::path::Path) -> bool {
    crate::progress::suspended(|| render::confirm_removal(yes, quiet, project))
}

fn registry_findings(selected: &Selected<'_>, offline: bool, verbose: bool) -> Vec<Finding> {
    let deadline = Instant::now() + Duration::from_secs(20);
    if offline {
        return check_registry(selected, &NoRegistry, true, verbose, deadline);
    }
    if !selected
        .lock
        .iter()
        .flat_map(|lock| &lock.packages)
        .any(|package| {
            package
                .via
                .as_deref()
                .is_some_and(|via| via.starts_with("registry:"))
        })
    {
        return Vec::new();
    }
    // Trust state and transfer caches written by registry verification stay in this directory.
    match tempfile::tempdir() {
        Ok(scratch) => check_registry(
            selected,
            &ProcessRegistry::doctor(scratch.path(), deadline),
            false,
            verbose,
            deadline,
        ),
        Err(error) => vec![Finding::warning(
            "registry_unchecked",
            Some(&selected.session.scope),
            Diagnostic::warning("cannot prepare a read-only registry check")
                .cause(error.to_string())
                .help("`ks doctor --offline`"),
        )],
    }
}
fn repair(
    globals: &Globals,
    env: &AgentEnv,
    cache: &Path,
    session: &Session,
    agents: &[Agent],
    options: Options,
) -> Vec<Finding> {
    let Options { offline, yes, .. } = options;
    let fetch = FetchOptions::default();
    let registry = ProcessRegistry::installation(None);
    let invocation = if globals.global {
        "ks sync -g"
    } else {
        "ks sync"
    };
    let recheck = RegistryCheck {
        provider: &registry,
        command: invocation,
        skip: false,
    };
    let result = Engine {
        session,
        env,
        cache_dir: cache,
        fetch: &fetch,
        adapters: &ADAPTERS,
        stamp: &session.stamp_path(),
    }
    .sync(
        &Request {
            agents,
            repair: true,
            no_sandbox: globals.no_sandbox,
            repair_offline: offline,
            verbose: globals.verbose > 0,
            recheck: if offline { None } else { Some(&recheck) },
            ..Request::default()
        },
        || {
            Ok((
                scope::manifest_bytes(&session.paths.manifest, "doctor")?,
                scope::lock_bytes(&session.paths.lock)?,
            ))
        },
        |manifest, cache, prior| {
            catalog_for(
                manifest,
                cache,
                fetch.git.clone(),
                session.manifest_dir(),
                Box::<ProcessRegistry>::default(),
                prior,
            )
        },
    );
    crate::progress::end();
    if !globals.json && !globals.quiet {
        if let Ok(report) = &result {
            notices(globals, &report.warnings, &[]);
        }
        for agent in agents {
            let rebuilt = result.as_ref().is_ok_and(|report| {
                report.agents.iter().any(|entry| {
                    entry.agent == *agent
                        && !entry.outcomes.is_empty()
                        && entry.outcomes.iter().all(|outcome| outcome.result.is_ok())
                })
            });
            let action = if rebuilt {
                "Rebuilt"
            } else {
                "Could not rebuild"
            };
            render::repair(&format!(
                "{action} the managed installation for {} from the lock",
                agent.display_name()
            ));
        }
    }
    let errors = match result {
        Ok(report) => {
            let blocked = report.blocked.map(|mut error| {
                error
                    .causes
                    .extend(report.needed.iter().map(|part| part.description()));
                error
            });
            blocked.into_iter().chain(report.failed).collect()
        }
        Err(error) => vec![error],
    };
    // With --offline no Git cache read can be interrupted. A retry keeps the
    // scope and the flags that apply to managed repair.
    let mut retry = if globals.global {
        "ks doctor -g --fix"
    } else {
        "ks doctor --fix"
    }
    .to_owned();
    if yes {
        retry.push_str(" --yes");
    }
    if globals.no_sandbox {
        retry.push_str(" --no-sandbox");
    }
    errors
        .into_iter()
        .map(|mut error| {
            crate::git::process::cache_read_retry(&mut error, &retry);
            if error.help.is_empty() {
                error.help.push(format!("`{invocation}`"));
            }
            Finding::failure("repair_failed", Some(&session.scope), error)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn stale_project_removal_confirmation_pauses_progress() {
        crate::progress::assert_paused(|| {
            assert!(super::confirm_removal(
                true,
                true,
                std::path::Path::new("example")
            ));
        });
    }

    use std::{cell::Cell, collections::BTreeMap, fs, sync::Arc};

    use crate::{
        agents::{ScopeId, env::FakeRunner},
        lock::LockedPackage,
        output::colour::ColorChoice,
        registry::{PackageFile, PackageKey, YankKind},
        resolve::registry::{RegistryProvider, RegistryProviderError},
        scope::ScopePaths,
    };

    use super::*;

    struct FixtureRegistry {
        files: BTreeMap<PackageKey, PackageFile>,
        reads: Cell<usize>,
    }

    impl RegistryProvider for FixtureRegistry {
        fn package(&self, key: &PackageKey) -> Result<Option<PackageFile>, RegistryProviderError> {
            self.reads.set(self.reads.get() + 1);
            Ok(self.files.get(key).cloned())
        }
    }

    #[test]
    fn doctor_reports_registry_findings_for_the_selected_lock() {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path();
        let env = AgentEnv::new(
            root.join("home"),
            root.join("state"),
            Arc::new(FakeRunner::with_handler(|_| panic!("no agent should run"))),
        );
        let cache = root.join("cache");
        let store = Store::open(&cache).unwrap();
        let doctor = Doctor {
            env: &env,
            adapters: &[],
            store: &store,
            global_lock: None,
            global_root: Some(root),
            verbose: false,
            json: true,
            interactive: false,
        };
        let manifest = root.join("ks.toml");
        let lock = root.join("ks.lock");
        fs::write(&manifest, "[dependencies]\n").unwrap();
        let fixture = include_str!("../../tests/fixtures/registry/good.jsonl");
        let mut files = BTreeMap::new();
        let packages = [("yanked", "1.0.0"), ("flagged", "1.1.0")].map(|(name, version)| {
            let version = version.parse().unwrap();
            let key: PackageKey = format!("team/{name}").parse().unwrap();
            let text = fixture.replace("\"name\":\"alpha\"", &format!("\"name\":\"{name}\""));
            let mut file = PackageFile::parse(&key, &text).unwrap();
            file.versions
                .get_mut(&"1.0.0".parse().unwrap())
                .unwrap()
                .yank = Some(YankKind::Yank);
            let record = &file.version(&version).unwrap().record;
            let package = LockedPackage {
                name: name.into(),
                version: Some(version),
                source: record.source.clone(),
                via: Some(format!("registry:{key}")),
                commit: Some(record.commit.clone()),
                checksum: record.checksum.clone(),
                agents: Vec::new(),
                dependencies: Vec::new(),
                without: Vec::new(),
                approvals: Vec::new(),
                agent_trust: Default::default(),
            };
            files.insert(key, file);
            package
        });
        fs::write(&lock, Lock::new(packages.into()).write().unwrap()).unwrap();
        let registry = FixtureRegistry {
            files,
            reads: Cell::new(0),
        };
        let globals = Globals {
            global: true,
            quiet: false,
            json: true,
            verbose: 0,
            locked: false,
            no_sandbox: false,
            color: ColorChoice::Never,
        };
        let run = |offline| {
            let session = Session::new(
                ScopePaths {
                    manifest: manifest.clone(),
                    lock: lock.clone(),
                },
                ScopeId::global(),
                &env.state_dir,
            );
            let findings = check(
                &globals,
                Options {
                    fix: false,
                    offline,
                    yes: false,
                },
                &cache,
                &doctor,
                Some(session),
                |selected, offline, verbose| {
                    check_registry(
                        selected,
                        &registry,
                        offline,
                        verbose,
                        Instant::now() + Duration::from_secs(20),
                    )
                },
            )
            .unwrap();
            render::json_document(&findings.scoped, &findings.machine)
        };
        let offline = run(true);
        assert_eq!(offline["status"], "ok");
        assert_eq!(
            offline["findings"][0]["headline"],
            "not checked for yanks: flagged, yanked"
        );
        assert_eq!(registry.reads.get(), 0);
        let online = run(false);
        assert_eq!(online["status"], "problems");
        let findings = online["findings"].as_array().unwrap();
        assert!(
            findings
                .iter()
                .any(|finding| finding["id"] == "yanked" && finding["severity"] == "warning")
        );
        assert!(
            findings
                .iter()
                .any(|finding| finding["id"] == "malware" && finding["severity"] == "problem")
        );
        assert_eq!(registry.reads.get(), 2);
    }
}
