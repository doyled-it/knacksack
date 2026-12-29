//! Reconcile installed packages with the selected scope.

use serde_json::{Map, json};

use crate::{
    ExitCode, Globals,
    agents::{Adapter, Agent, AgentEnv, claude::ClaudeAdapter, codex::CodexAdapter},
    fetch::FetchOptions,
    output::{self, diagnostic::Diagnostic, status::Status, sync::summary},
    progress::Stopwatch,
    resolve::{lockgen::catalog_for, recheck::RegistryCheck},
    store::{StoreEnv, cache_dir},
    sync::{
        diff::LEGACY_JSON_POWER_NOTE,
        edit::Operation,
        engine::{Engine, Request},
        session::Session,
    },
};

use super::{lock::ProcessRegistry, scope};

pub(super) const ADAPTERS: [&dyn Adapter; 2] = [&ClaudeAdapter, &CodexAdapter];

pub(super) fn run(
    globals: &Globals,
    agents: &[Agent],
    dry_run: bool,
    trust: bool,
    skip_registry_check: bool,
) -> ExitCode {
    run_operation(
        globals,
        "sync",
        Operation::Sync,
        agents,
        dry_run,
        trust,
        skip_registry_check,
    )
}

pub(super) fn run_operation(
    globals: &Globals,
    command: &str,
    operation: Operation<'_>,
    agents: &[Agent],
    dry_run: bool,
    trust: bool,
    skip_registry_check: bool,
) -> ExitCode {
    crate::progress::summary_layout(globals.verbose > 0);
    crate::progress::phase("Checking scope", None);
    let timer = Stopwatch::start();
    let removed_roots = match &operation {
        Operation::Remove(names) => names
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        _ => 0,
    };
    let result = execute(
        globals,
        command,
        operation,
        agents,
        dry_run,
        trust,
        skip_registry_check,
    );
    crate::progress::end();
    let mut report = match result {
        Ok(report) => report,
        Err(error) => return output::sync::failure(globals, &error, Map::new()),
    };
    let no_agent_edit = !dry_run
        && matches!(command, "add" | "remove")
        && report.absent_agents.len() == ADAPTERS.len();
    if !globals.quiet && !report.absent_agents.is_empty() && (!no_agent_edit || globals.json) {
        if report.absent_agents.len() == ADAPTERS.len() {
            report.notes.push("no supported agent found".into());
        } else {
            report.notes.push(format!(
                "agents not found: {}",
                report.absent_agents.join(", ")
            ));
        }
    }
    let installed = report.installed.len();
    if let Some(error) = &report.blocked {
        if dry_run && !globals.json {
            output::sync::review(globals, &report.needed);
        }
        return output::sync::failure(
            globals,
            error,
            Map::from_iter([
                ("needed".into(), json!(report.needed)),
                ("executables".into(), json!(report.sandbox)),
                ("diff".into(), json!(report.diff)),
            ]),
        );
    }
    let fields = report_fields(&report);
    report.notes.retain(|note| note != LEGACY_JSON_POWER_NOTE);
    if !report.failed.is_empty() {
        summary::notices(globals, &report.warnings, &report.notes);
        let mut fields = fields.as_object().cloned().unwrap_or_default();
        fields.insert(
            "failed".into(),
            json!(
                report
                    .failed
                    .iter()
                    .map(output::sync::diagnostic)
                    .collect::<Vec<_>>()
            ),
        );
        let mut error = Diagnostic::new(format!("{command} could not complete"), ExitCode::Failure)
            .help(if globals.global {
                "run `ks sync -g` to retry"
            } else {
                "run `ks sync` to retry"
            });
        for failure in &report.failed {
            error.causes.push(failure.headline.clone());
            error.causes.extend(failure.causes.iter().cloned());
            for help in &failure.help {
                if !error.help.contains(help) {
                    error.help.push(help.clone());
                }
            }
        }
        return output::sync::failure(globals, &error, fields);
    }
    if dry_run {
        summary::notices(globals, &report.warnings, &report.notes);
        if !globals.json {
            let scope = if globals.global { "global" } else { "project" };
            let lines = report.agents.iter().flat_map(|result| {
                std::iter::once(format!("{} ({scope})", result.agent.as_str()))
                    .chain(result.steps.iter().map(|step| format!("  {step}")))
            });
            if command == "sync" {
                output::sync::lines(lines);
            }
            if !report.needed.is_empty() {
                let heading = if crate::sync::trust::hooks_or_mcp_only(&report.needed) {
                    "Hooks and MCP servers that need your confirmation"
                } else {
                    "Parts that run code and need your confirmation"
                };
                output::sync::lines([heading]);
                output::sync::review(globals, &report.needed);
            }
        }
        return output::sync::data(globals, fields);
    }
    if no_agent_edit {
        let message = if command == "remove" {
            "No agent was available to apply the change."
        } else {
            "No agent was available to sync the dependency."
        };
        let status = match (report.manifest_written, report.lock_written) {
            (true, true) => Status::new("Wrote").summary(format!("ks.toml and ks.lock. {message}")),
            (true, false) => Status::new("Wrote").summary(format!("ks.toml. {message}")),
            (false, true) => Status::new("Wrote").summary(format!("ks.lock. {message}")),
            (false, false) => {
                report
                    .notes
                    .retain(|note| !note.starts_with("updated dependency "));
                Status::new("Kept").summary(format!("ks.toml and ks.lock unchanged. {message}"))
            }
        }
        .next(if globals.global {
            "run `ks sync -g` once an agent is available"
        } else {
            "run `ks sync` once an agent is available"
        });
        let result = super::success(globals, &status, fields);
        summary::notices(globals, &report.warnings, &report.notes);
        return result;
    }
    let status = match (installed, report.removed) {
        _ if command == "update"
            && report.updated == 0
            && report.diff == ["No package changes"] =>
        {
            Status::new("Up to date")
        }
        _ if command == "update" => Status::new("Updated").count(report.updated, "package"),
        _ if command == "remove" => Status::new("Removed").count(removed_roots, "dependency"),
        _ if command == "add" => Status::new("Installed").count(installed, "package"),
        (0, 0) if report.hook_trust_updated => Status::new("Updated").summary("Codex hook trust"),
        (0, 0) if report.hook_trust_pending => {
            Status::new("Kept").summary("installed plugins with hook trust pending")
        }
        (0, 0) if report.audited => {
            Status::new("Audited").count(report.lock.packages.len(), "package")
        }
        (0, 0) => Status::resolution(report.lock.packages.len(), report.resolution_elapsed),
        (0, removed) => Status::new("Removed").count(removed, "package"),
        (installed, 0) => Status::new("Installed").count(installed, "package"),
        (installed, removed) => {
            Status::new("Installed").summary(format!("{installed}, removed {removed}"))
        }
    };
    let resolution = Status::resolution(report.lock.packages.len(), report.resolution_elapsed);
    let resolved_only = command == "sync"
        && installed == 0
        && report.removed == 0
        && !report.audited
        && !report.hook_trust_updated;
    let status = if resolved_only {
        status
    } else {
        status.elapsed(timer.elapsed())
    };
    let show_resolution = !report.audited
        && !resolved_only
        && (report.manifest_written || report.lock_written || !report.package_changes.is_empty());
    summary::status(
        globals,
        show_resolution.then_some(&resolution),
        &status,
        &report.package_changes,
    );
    let result = output::sync::data(globals, fields);
    summary::notices(globals, &report.warnings, &report.notes);
    result
}

fn report_fields(report: &crate::sync::engine::Report) -> serde_json::Value {
    json!({
        "packages": output::sync::packages(&report.lock),
        "outcomes": report.agents.iter().map(|result| json!({
            "agent": result.agent.as_str(), "steps": result.steps,
            "packages": result.outcomes.iter().map(|outcome| json!({
                "name": outcome.package, "status": if outcome.result.is_ok() { "ok" } else { "failed" },
                "error": outcome.result.as_ref().err(),
            })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "installed": report.installed.len(),
        "removed": report.removed,
        "warnings": report.warnings.iter().map(output::sync::diagnostic).collect::<Vec<_>>(),
        "notes": report.notes,
        "needed": report.needed,
        "executables": report.sandbox,
        "hook_trust_pending": report.hook_trust_pending,
        "diff": report.diff,
    })
}

fn execute(
    globals: &Globals,
    command: &str,
    operation: Operation<'_>,
    agents: &[Agent],
    dry_run: bool,
    trust: bool,
    skip_registry_check: bool,
) -> Result<crate::sync::engine::Report, Diagnostic> {
    let adding = matches!(operation, Operation::Add(_));
    let paths = if adding {
        scope::add_paths(globals)?
    } else {
        scope::require_paths(globals, command)?
    };
    let id = scope::scope_id(globals, &paths)?;
    let mut env = AgentEnv::from_process_with_real_runner()?;
    let session = Session::new(paths, id, &env.state_dir);
    let fetch = FetchOptions::default();
    let cache = cache_dir(&StoreEnv::from_process())?;
    env.store = Some(crate::store::Store::open(&cache)?);
    let show_diff = |lines: &[String]| render_diff(globals, lines);
    let preview = dry_run
        .then(tempfile::tempdir)
        .transpose()
        .map_err(|error| {
            Diagnostic::new(
                "cannot create a registry preview directory",
                ExitCode::Failure,
            )
            .cause(error.to_string())
            .help("check temporary directory permissions and retry")
        })?;
    let registry = ProcessRegistry::installation(preview.as_ref().map(|dir| dir.path()));
    let invocation = operation.invocation(globals.global);
    let cache_retry = |diagnostic: &mut Diagnostic| {
        let Some(help) = diagnostic
            .help
            .iter_mut()
            .find(|help| *help == crate::git::process::CACHE_READ_RETRY)
        else {
            return;
        };
        let mut retry = invocation.clone();
        for (enabled, flag) in [
            (dry_run, "--dry-run"),
            (trust, "--trust"),
            (globals.locked, "--locked"),
            (skip_registry_check, "--skip-registry-check"),
        ] {
            if enabled {
                retry.push(' ');
                retry.push_str(flag);
            }
        }
        if !agents.is_empty() {
            let names: Vec<_> = agents.iter().map(|agent| agent.as_str()).collect();
            retry.push_str(" --agent ");
            retry.push_str(&names.join(","));
        }
        *help = format!("run `{retry}` again");
    };
    let recheck = RegistryCheck {
        provider: &registry,
        command: &invocation,
        skip: skip_registry_check,
    };
    let mut report = Engine {
        session: &session,
        env: &env,
        adapters: &ADAPTERS,
        cache_dir: &cache,
        stamp: &session.stamp_path(),
        fetch: &fetch,
    }
    .sync(
        &Request {
            agents,
            operation,
            on_diff: Some(&show_diff),
            dry_run,
            repair: false,
            repair_offline: false,
            trust,
            prompter: Some(&output::sync::TerminalPrompter::new(globals)),
            locked: globals.locked,
            verbose: globals.verbose > 0,
            raw_hook_ids: globals.json,
            legacy_json_power_note: globals.json,
            recheck: Some(&recheck),
            no_sandbox: globals.no_sandbox,
            ..Request::default()
        },
        || {
            Ok((
                if adding {
                    scope::add_manifest_bytes(&session.paths.manifest)?
                } else {
                    scope::manifest_bytes(&session.paths.manifest, command)?
                },
                scope::lock_bytes(&session.paths.lock)?,
            ))
        },
        |manifest, cache, existing| {
            catalog_for(
                manifest,
                cache,
                fetch.git.clone(),
                session.manifest_dir(),
                Box::new(if dry_run {
                    ProcessRegistry::preview(cache)
                } else {
                    ProcessRegistry::default()
                }),
                existing,
            )
            .with_global_scope(globals.global)
        },
    )
    .map_err(|mut error| {
        cache_retry(&mut error);
        error
    })?;
    for error in report.failed.iter_mut().chain(report.blocked.iter_mut()) {
        cache_retry(error);
    }
    let other_scope = Globals {
        global: !globals.global,
        ..*globals
    };
    if !report.audited
        && let Ok(Some(path)) = scope::find_paths(&other_scope, "sync")
        && let Ok(Some(other)) = scope::read_lock(&path.lock)
    {
        let mut names: Vec<_> = report
            .lock
            .packages
            .iter()
            .filter(|package| {
                other.packages.iter().any(|candidate| {
                    if package.source != candidate.source {
                        return false;
                    }
                    let Some(relative) = package.source.as_str().strip_prefix("path+") else {
                        return true;
                    };
                    let original = session.manifest_dir().join(relative).canonicalize().ok();
                    original.is_some()
                        && original
                            == path
                                .manifest
                                .parent()
                                .and_then(|dir| dir.join(relative).canonicalize().ok())
                })
            })
            .map(|package| package.name.as_str())
            .collect();
        names.sort_unstable();
        names.dedup();
        if !names.is_empty() {
            report.warnings.push(
                Diagnostic::warning(
                    "packages are locked in both scopes and may load from two marketplaces",
                )
                .cause(names.join(", ")),
            );
        }
    }
    Ok(report)
}

fn render_diff(globals: &Globals, lines: &[String]) {
    if !globals.json {
        crate::progress::suspended(|| output::sync::diff(globals, lines));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, fs, sync::Arc};

    #[test]
    fn diff_rendering_pauses_progress() {
        let globals = Globals {
            quiet: false,
            verbose: 0,
            json: false,
            locked: false,
            global: false,
            no_sandbox: false,
            color: crate::output::colour::ColorChoice::Auto,
        };
        crate::progress::assert_paused(|| render_diff(&globals, &[]));
    }

    use crate::{
        agents::{ScopeId, env::FakeRunner},
        lock::Lock,
        manifest::DependencySpec,
        resolve::{
            recheck::{Phase, Recheck, Target},
            registry::NoRegistry,
        },
        scope::ScopePaths,
        sync::edit::Add,
    };

    #[test]
    fn pre_apply_recheck_can_block_writes_and_surface_warnings_in_json() {
        #[derive(Default)]
        struct Check {
            phases: RefCell<Vec<Phase>>,
            deny: bool,
        }
        impl Recheck for Check {
            fn check(
                &self,
                phase: Phase,
                targets: &[Target],
            ) -> Result<Vec<Diagnostic>, Diagnostic> {
                self.phases.borrow_mut().push(phase);
                if phase == Phase::BeforeApply {
                    assert_eq!(targets[0].name, "demo");
                    if self.deny {
                        return Err(Diagnostic::new("blocked by fixture", ExitCode::Failure));
                    }
                }
                Ok(vec![Diagnostic::warning(format!(
                    "review check at {phase:?}"
                ))])
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("pkg")).unwrap();
        fs::write(root.join("pkg/SKILL.md"), "fixture").unwrap();
        let env = AgentEnv::new(
            root.join("home"),
            root.join("state"),
            Arc::new(FakeRunner::with_handler(|_| panic!("no agents selected"))),
        );
        let session = Session::new(
            ScopePaths {
                manifest: root.join("ks.toml"),
                lock: root.join("ks.lock"),
            },
            ScopeId::project(root).unwrap(),
            &env.state_dir,
        );
        let original = "# original\n[dependencies]\n";
        let old_lock = Lock::new(vec![]).write().unwrap();
        fs::write(&session.paths.manifest, original).unwrap();
        fs::write(&session.paths.lock, &old_lock).unwrap();
        let fetch = FetchOptions::default();
        let engine = Engine {
            session: &session,
            env: &env,
            adapters: &[],
            cache_dir: &root.join("cache"),
            stamp: &session.stamp_path(),
            fetch: &fetch,
        };
        let run = |check: &Check, dry_run| {
            engine.sync(
                &Request {
                    operation: Operation::Add(Add {
                        specs: &[("demo".into(), None)],
                        overrides: &DependencySpec {
                            path: Some("pkg".into()),
                            ..Default::default()
                        },
                    }),
                    dry_run,
                    recheck: Some(check),
                    ..Default::default()
                },
                || Ok((original.into(), Some(old_lock.clone()))),
                |manifest, cache, old| {
                    catalog_for(
                        manifest,
                        cache,
                        fetch.git.clone(),
                        root,
                        Box::new(NoRegistry),
                        old,
                    )
                },
            )
        };
        let blocked = Check {
            deny: true,
            ..Default::default()
        };
        assert!(
            matches!(run(&blocked, false), Err(error) if error.headline == "blocked by fixture")
        );
        assert_eq!(
            fs::read_to_string(&session.paths.manifest).unwrap(),
            original
        );
        assert_eq!(fs::read_to_string(&session.paths.lock).unwrap(), old_lock);
        assert!(!session.stamp_path().exists());

        let preview = Check {
            deny: true,
            ..Default::default()
        };
        assert!(run(&preview, true).is_ok());
        assert!(!preview.phases.borrow().contains(&Phase::BeforeApply));
        assert_eq!(
            fs::read_to_string(&session.paths.manifest).unwrap(),
            original
        );
        assert_eq!(fs::read_to_string(&session.paths.lock).unwrap(), old_lock);

        let report = run(&Check::default(), false).unwrap();
        assert!(
            report
                .warnings
                .iter()
                .any(|warning| warning.headline == "review check at BeforeApply")
        );
        let fields = report_fields(&report);
        assert!(
            fields["warnings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|warning| warning["headline"] == "review check at BeforeApply")
        );
    }
}

#[cfg(test)]
mod marketplaces {
    use super::*;
    use crate::{
        agents::{ScopeId, env::FakeRunner},
        git::Git,
        https_marketplace::{HttpsError, MarketplaceUrl, Reader, Response, Transport},
        lock::Lock,
        manifest::Manifest,
        resolve::{
            composite::CompositeCatalog,
            directory::StaticDirectory,
            git_catalog::GitCatalog,
            lockgen::{LockInput, Mode, UpgradeSpec, resolve_and_lock},
            path_catalog::PathCatalog,
            registry::NoRegistry,
            registry_catalog::RegistryCatalog,
        },
        scope::ScopePaths,
        store::Store,
    };
    use std::{
        cell::RefCell,
        collections::{BTreeMap, VecDeque},
        fs,
        rc::Rc,
        sync::Arc,
    };

    #[derive(Clone, Default)]
    struct Http(Rc<HttpState>);
    #[derive(Default)]
    struct HttpState {
        calls: RefCell<Vec<Option<String>>>,
        responses: RefCell<VecDeque<Response>>,
    }

    impl Transport for Http {
        fn get(&self, _: &MarketplaceUrl, etag: Option<&str>) -> Result<Response, HttpsError> {
            self.0.calls.borrow_mut().push(etag.map(str::to_owned));
            Ok(self
                .0
                .responses
                .borrow_mut()
                .pop_front()
                .expect("unexpected HTTP request"))
        }
    }

    #[test]
    fn update_revalidates_marketplace_etags_and_reports_only_actual_changes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let cache = root.join("cache");
        let http = Http::default();
        http.0.responses.borrow_mut().extend([
            Response::Body { bytes: br#"{"name":"tools","plugins":[]}"#.to_vec(), etag: Some("\"v1\"".into()) },
            Response::NotModified,
            Response::Body {
                bytes: br#"{"name":"tools","plugins":[{"name":"demo","source":{"source":"url","url":"https://example.test/team/demo"}}]}"#.to_vec(),
                etag: Some("\"v2\"".into()),
            },
        ]);
        let make_catalog = |manifest: &Manifest, cache: &std::path::Path, lock: Option<&Lock>| {
            let checksums: BTreeMap<_, _> = lock
                .into_iter()
                .flat_map(|lock| &lock.marketplaces)
                .map(|market| (market.url.clone(), market.checksum.to_string()))
                .collect();
            CompositeCatalog {
                git: GitCatalog::new(
                    cache.to_owned(),
                    Git::default(),
                    Box::new(StaticDirectory::from(&manifest.marketplaces)),
                    Box::new(Reader::new(cache.to_owned(), http.clone())),
                )
                .with_marketplace_checksums(checksums),
                registry: RegistryCatalog::new(Box::new(NoRegistry), BTreeMap::new()),
                path: PathCatalog::new(root.to_owned()),
            }
        };
        let text =
            "[marketplaces]\nweb = { url = 'https://example.test/market.json' }\n[dependencies]\n";
        let manifest = crate::manifest::parse(text).unwrap();
        let fetch = FetchOptions::default();
        let store = Store::open(&cache).unwrap();
        let lock = |existing| {
            resolve_and_lock(
                &LockInput {
                    manifest: &manifest,
                    manifest_dir: root,
                    existing,
                    mode: Mode::PreferLocked,
                },
                &make_catalog(&manifest, &cache, existing),
                &cache,
                &store,
                &fetch,
            )
            .unwrap()
        };
        let initial = lock(None).lock;
        assert!(lock(Some(&initial)).unchanged);
        assert_eq!(*http.0.calls.borrow(), [None]);

        let env = AgentEnv::new(
            root.join("home"),
            root.join("state"),
            Arc::new(FakeRunner::with_handler(|_| panic!("no agents selected"))),
        );
        let session = Session::new(
            ScopePaths {
                manifest: root.join("ks.toml"),
                lock: root.join("ks.lock"),
            },
            ScopeId::project(root).unwrap(),
            &env.state_dir,
        );
        fs::write(&session.paths.manifest, text).unwrap();
        let original = initial.write().unwrap();
        fs::write(&session.paths.lock, &original).unwrap();
        let engine = Engine {
            session: &session,
            env: &env,
            adapters: &[],
            cache_dir: &cache,
            stamp: &session.stamp_path(),
            fetch: &fetch,
        };
        let shown = RefCell::new(Vec::new());
        let observe = |lines: &[String]| {
            shown.replace(lines.to_vec());
        };
        let run = |operation| {
            engine
                .sync(
                    &Request {
                        operation,
                        on_diff: Some(&observe),
                        ..Default::default()
                    },
                    || {
                        Ok((
                            text.to_owned(),
                            Some(fs::read_to_string(&session.paths.lock).unwrap()),
                        ))
                    },
                    make_catalog,
                )
                .unwrap()
        };
        run(Operation::Sync);
        assert_eq!(*http.0.calls.borrow(), [None]);
        let verified = run(Operation::Update(UpgradeSpec::All));
        assert_eq!(verified.lock.marketplaces, initial.marketplaces);
        assert_eq!(fs::read_to_string(&session.paths.lock).unwrap(), original);
        assert_eq!(*http.0.calls.borrow(), [None, Some("\"v1\"".into())]);

        let changed = run(Operation::Update(UpgradeSpec::All));
        assert_ne!(changed.lock.marketplaces, initial.marketplaces);
        assert_eq!(
            fs::read_to_string(&session.paths.lock).unwrap(),
            changed.lock.write().unwrap()
        );
        assert!(
            shown
                .borrow()
                .iter()
                .any(|line| line.contains("added marketplace plugin \"demo\""))
        );
        assert_eq!(
            *http.0.calls.borrow(),
            [None, Some("\"v1\"".into()), Some("\"v1\"".into())]
        );
    }
}
