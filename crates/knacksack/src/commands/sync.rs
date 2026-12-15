//! Reconcile installed packages with the selected scope.

use std::time::Instant;

use serde_json::{Map, json};

use crate::{
    ExitCode, Globals,
    agents::{Adapter, Agent, AgentEnv, claude::ClaudeAdapter, codex::CodexAdapter},
    fetch::FetchOptions,
    output::{self, diagnostic::Diagnostic, status::Status},
    resolve::lockgen::catalog_for,
    store::{StoreEnv, cache_dir},
    sync::{
        edit::Operation,
        engine::{Engine, Request},
        session::Session,
    },
};

use super::{lock::ProcessRegistry, scope};

pub(super) const ADAPTERS: [&dyn Adapter; 2] = [&ClaudeAdapter, &CodexAdapter];

pub(super) fn run(globals: &Globals, agents: &[Agent], dry_run: bool, trust: bool) -> ExitCode {
    run_operation(globals, "sync", Operation::Sync, agents, dry_run, trust)
}

pub(super) fn run_operation(
    globals: &Globals,
    command: &str,
    operation: Operation<'_>,
    agents: &[Agent],
    dry_run: bool,
    trust: bool,
) -> ExitCode {
    let start = Instant::now();
    let removed_roots = match &operation {
        Operation::Remove(names) => names
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        _ => 0,
    };
    let result = execute(globals, command, operation, agents, dry_run, trust);
    let mut report = match result {
        Ok(report) => report,
        Err(error) => return output::sync::failure(globals, &error, Map::new()),
    };
    if !globals.quiet && !report.absent_agents.is_empty() {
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
            output::sync::lines(report.needed.iter().map(|part| part.description()));
        }
        return output::sync::failure(
            globals,
            error,
            Map::from_iter([
                ("needed".into(), json!(report.needed)),
                ("diff".into(), json!(report.diff)),
            ]),
        );
    }
    let fields = json!({
        "packages": output::sync::packages(&report.lock),
        "outcomes": report.agents.iter().map(|result| json!({
            "agent": result.agent.as_str(), "steps": result.steps,
            "packages": result.outcomes.iter().map(|outcome| json!({
                "name": outcome.package, "status": if outcome.result.is_ok() { "ok" } else { "failed" },
                "error": outcome.result.as_ref().err(),
            })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "installed": installed,
        "removed": report.removed,
        "warnings": report.warnings.iter().map(output::sync::diagnostic).collect::<Vec<_>>(),
        "notes": report.notes,
        "needed": report.needed,
        "diff": report.diff,
    });
    if !report.failed.is_empty() {
        output::sync::notices(globals, &report.warnings, &report.notes);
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
        output::sync::notices(globals, &report.warnings, &report.notes);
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
                output::sync::lines(["Executable parts that need confirmation"]);
                output::sync::lines(report.needed.iter().map(|part| part.description()));
            }
        }
        return output::sync::data(globals, fields);
    }
    let status = match (installed, report.removed) {
        _ if command == "update" => Status::new("Updated").count(report.updated, "package"),
        _ if command == "remove" => Status::new("Removed").count(removed_roots, "dependency"),
        _ if command == "add" => Status::new("Installed").count(installed, "package"),
        (0, 0) if report.hook_trust_updated => Status::new("Updated").summary("Codex hook trust"),
        (0, 0) if report.audited => {
            Status::new("Audited").count(report.lock.packages.len(), "package")
        }
        (0, 0) => Status::new("Resolved").count(report.lock.packages.len(), "package"),
        (0, removed) => Status::new("Removed").count(removed, "package"),
        (installed, 0) => Status::new("Installed").count(installed, "package"),
        (installed, removed) => {
            Status::new("Installed").summary(format!("{installed}, removed {removed}"))
        }
    };
    let result = super::success(globals, &status.elapsed(start.elapsed()), fields);
    output::sync::notices(globals, &report.warnings, &report.notes);
    result
}

fn execute(
    globals: &Globals,
    command: &str,
    operation: Operation<'_>,
    agents: &[Agent],
    dry_run: bool,
    trust: bool,
) -> Result<crate::sync::engine::Report, Diagnostic> {
    let adding = matches!(operation, Operation::Add(_));
    let paths = if adding {
        scope::add_paths(globals)?
    } else {
        scope::require_paths(globals, command)?
    };
    let id = scope::scope_id(globals, &paths)?;
    let env = AgentEnv::from_process_with_real_runner()?;
    let session = Session::new(paths, id, &env.state_dir);
    let fetch = FetchOptions::default();
    let cache = cache_dir(&StoreEnv::from_process())?;
    let show_diff = |lines: &[String]| {
        if !globals.json {
            output::sync::lines(lines);
        }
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
            trust,
            prompter: Some(&output::sync::TerminalPrompter::new(globals)),
            locked: globals.locked,
            verbose: globals.verbose > 0,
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
        },
    )?;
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
