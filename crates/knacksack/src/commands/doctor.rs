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
    match execute(globals, fix, offline, yes) {
        Ok(result) => render::print(
            globals,
            &result.scoped,
            &result.machine,
            result.outside_project,
        ),
        Err(error) => render::print(
            globals,
            &[Finding::failure("doctor_failed", None, error)],
            &[],
            false,
        ),
    }
}

struct ResultSet {
    scoped: Vec<Finding>,
    machine: Vec<Finding>,
    outside_project: bool,
}

#[derive(Default)]
struct Inputs {
    lock: Option<Lock>,
    stamp: Option<Stamp>,
}

impl Inputs {
    fn read(session: &Session) -> Result<Self, Diagnostic> {
        let lock_bytes = scope::lock_bytes(&session.paths.lock)?;
        let lock = lock_bytes.as_deref().map(Lock::parse).transpose()?;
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

fn execute(
    globals: &Globals,
    fix: bool,
    offline: bool,
    yes: bool,
) -> Result<ResultSet, Diagnostic> {
    let env = AgentEnv::from_process_with_real_runner()?;
    let cache = cache_dir(&StoreEnv::from_process())?;
    let store = Store::open(&cache)?;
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
    };
    let session = paths
        .map(|paths| {
            scope::scope_id(globals, &paths).map(|id| Session::new(paths, id, &env.state_dir))
        })
        .transpose()?;
    let mut input_failure = None;
    let mut inputs = session
        .as_ref()
        .map(Inputs::read)
        .transpose()
        .unwrap_or_else(|error| {
            input_failure = Some(Finding::failure(
                "lock_unreadable",
                session.as_ref().map(|session| &session.scope),
                error,
            ));
            None
        })
        .unwrap_or_default();
    let mut selected = session.as_ref().map(|session| inputs.selected(session));
    let mut verify_budget = Duration::from_secs(60);
    let mut scoped = selected.as_ref().map_or_else(Scoped::default, |selected| {
        doctor.scoped(selected, &mut verify_budget)
    });
    scoped.findings.extend(input_failure);
    if fix
        && let Some(session) = &session
        && !scoped.repair.is_empty()
    {
        render::repair(&format!(
            "Repairing managed installations in {}",
            session.scope.root().map_or_else(
                || "global scope".into(),
                |root| format!("`{}`", root.display())
            )
        ));
        let failures = repair(globals, &env, &cache, session, &scoped.repair, offline);
        inputs = Inputs::read(session)?;
        selected = Some(inputs.selected(session));
        scoped = doctor.scoped(
            selected.as_ref().expect("selected session"),
            &mut verify_budget,
        );
        scoped.findings.extend(failures);
    }
    let mut cleanup_failures = Vec::new();
    if fix {
        for stale in doctor.stale_projects() {
            if render::confirm_removal(yes, stale.project())
                && let Err(error) = stale.remove(&env.state_dir)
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
        let deadline = Instant::now() + Duration::from_secs(20);
        let has_registry = selected
            .lock
            .iter()
            .flat_map(|lock| &lock.packages)
            .any(|package| {
                package
                    .via
                    .as_deref()
                    .is_some_and(|via| via.starts_with("registry:"))
            });
        if has_registry {
            if offline {
                scoped.findings.extend(check_registry(
                    selected,
                    &NoRegistry,
                    true,
                    doctor.verbose,
                    deadline,
                ));
            } else {
                // Trust state and transfer caches written by registry verification stay in this directory.
                match tempfile::tempdir() {
                    Ok(scratch) => {
                        let registry = ProcessRegistry::doctor(scratch.path(), deadline);
                        scoped.findings.extend(check_registry(
                            selected,
                            &registry,
                            false,
                            doctor.verbose,
                            deadline,
                        ));
                    }
                    Err(error) => scoped.findings.push(Finding::warning(
                        "registry_unchecked",
                        Some(&selected.session.scope),
                        Diagnostic::warning("cannot prepare a read-only registry check")
                            .cause(error.to_string())
                            .help("`ks doctor --offline`"),
                    )),
                }
            }
        }
    }
    let mut machine = doctor.machine(selected.as_ref()).findings;
    machine.extend(cleanup_failures);
    Ok(ResultSet {
        scoped: scoped.findings,
        machine,
        outside_project: session.is_none(),
    })
}

fn repair(
    globals: &Globals,
    env: &AgentEnv,
    cache: &Path,
    session: &Session,
    agents: &[Agent],
    offline: bool,
) -> Vec<Finding> {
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
    let errors = match result {
        Ok(report) => {
            if !globals.json {
                notices(globals, &report.warnings, &[]);
            }
            report.blocked.into_iter().chain(report.failed).collect()
        }
        Err(error) => vec![error],
    };
    errors
        .into_iter()
        .map(|mut error| {
            if error.help.is_empty() {
                error.help.push(format!("`{invocation}`"));
            }
            Finding::failure("repair_failed", Some(&session.scope), error)
        })
        .collect()
}
