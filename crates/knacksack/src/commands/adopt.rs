//! Move native plugins into one managed scope.

use std::sync::Arc;

use crate::{
    ExitCode, Globals,
    adopt::{self, Adoption, Planner, ResultSet, Skipped},
    agents::{Agent, AgentEnv},
    cli::AdoptArgs,
    fetch::FetchOptions,
    lock::Lock,
    output::{adopt as render, diagnostic::Diagnostic, sync::TerminalPrompter},
    resolve::{lockgen::catalog_for, recheck::RegistryCheck},
    store::{Store, StoreEnv, cache_dir},
    sync::{
        edit::Operation,
        engine::{Engine, Request},
        session::Session,
        trust::Answer,
    },
};

use super::{lock::ProcessRegistry, scope, sync::ADAPTERS};

pub(super) fn run(globals: &Globals, options: &AdoptArgs) -> ExitCode {
    crate::progress::phase("Finding native plugins", None);
    let mut report = ResultSet::default();
    let result = execute(globals, options, &mut report);
    crate::progress::end();
    match result {
        Err(error) => super::report_sanitized(globals, &error),
        Ok(completed) => render::finish(
            globals,
            &report,
            render::Finish::from_completion(
                completed,
                options.dry_run,
                !options.plugins.is_empty(),
            ),
        ),
    }
}

fn execute(
    globals: &Globals,
    options: &AdoptArgs,
    report: &mut ResultSet,
) -> Result<bool, Diagnostic> {
    let env = AgentEnv::from_process_with_real_runner()?;
    let paths = scope::adopt_paths(globals)?;
    let id = scope::scope_id(globals, &paths)?;
    let session = Session::new(paths, id, &env.state_dir);
    let guard = (!options.dry_run).then(|| session.acquire()).transpose()?;
    let cache = cache_dir(&StoreEnv::from_process())?;
    let store = Store::open(&cache)?;
    let adoption = Adoption {
        env: &env,
        session: &session,
        adapters: &ADAPTERS,
        store: &store,
    };
    let mut plan = adoption.collect(&options.plugins, options.agent);
    let text = scope::add_manifest_bytes(&session.paths.manifest)?;
    let lock_bytes = scope::lock_bytes(&session.paths.lock)?;
    let existing = lock_bytes.as_deref().map(Lock::parse).transpose()?;
    let defaults = FetchOptions::default();
    let fetch = FetchOptions {
        git: defaults.git.memoize_remote_refs().memoize_objects(),
        ..defaults
    };
    let marketplaces = Arc::default();
    let preview = tempfile::tempdir().map_err(|error| {
        Diagnostic::new(
            "cannot create a registry preview directory",
            ExitCode::Failure,
        )
        .cause(error.to_string())
        .help(invocation(globals))
    })?;
    let prepared = Planner {
        adoption: &adoption,
        text: &text,
        prior: existing.as_ref(),
        cache: &cache,
        fetch: &fetch,
        catalog: &|manifest, cache, prior| {
            let mut catalog = catalog_for(
                manifest,
                cache,
                fetch.git.clone(),
                session.manifest_dir(),
                Box::new(ProcessRegistry::preview(preview.path())),
                prior,
            );
            catalog
                .git
                .share_git_marketplaces(Arc::clone(&marketplaces));
            catalog
        },
    }
    .prepare(&mut plan);
    if plan.inventory_failed.is_empty() {
        prepared?;
    } else if let Err(error) = prepared {
        plan.warnings.push(error);
    }
    if options.dry_run || (!globals.quiet && !globals.json) {
        adoption.preview_edits(&mut plan);
    }
    crate::progress::end();
    let confirming = plan.inventory_failed.is_empty()
        && !options.dry_run
        && !options.yes
        && render::can_confirm(globals);
    if let Err(error) = render::preview(
        globals,
        &mut plan,
        options.dry_run,
        options.remove_project_scope,
        confirming,
    ) && confirming
    {
        return Err(
            Diagnostic::new("could not show the adoption preview", ExitCode::Failure)
                .cause(error.to_string()),
        );
    }
    report.skipped.append(&mut plan.skipped);
    report.warnings.append(&mut plan.warnings);
    report.notes.append(&mut plan.notes);
    if !plan.inventory_failed.is_empty() {
        report_inventory_failure(globals, options, plan.inventory_failed, report);
        return Ok(true);
    }
    if options.dry_run || plan.packages.is_empty() {
        return Ok(true);
    }
    if !options.yes
        && !adoption_confirmed(
            render::confirm(globals, &render::adoption_prompt(&plan)),
            globals,
        )?
    {
        return Ok(false);
    }
    let lock = if plan.packages.iter().all(|package| package.ready) {
        existing.expect("a ready package has a lock")
    } else {
        let edits: Vec<_> = plan
            .packages
            .iter()
            .filter_map(|package| package.edit.clone())
            .collect();
        let reviewed: Vec<_> = plan
            .packages
            .iter()
            .map(|package| package.locked.clone())
            .collect();
        let registry = ProcessRegistry::installation(None);
        let recheck = RegistryCheck {
            provider: &registry,
            command: invocation(globals),
            skip: false,
        };
        // Keep the preview's ref and object caches through sync so the lock
        // still reflects the revisions shown for confirmation.
        let synced = Engine {
            session: &session,
            env: &env,
            cache_dir: &cache,
            fetch: &fetch,
            adapters: &ADAPTERS,
            stamp: &session.stamp_path(),
        }
        .sync_guarded(
            &Request {
                operation: if edits.is_empty() {
                    Operation::Sync
                } else {
                    Operation::AddMany(edits)
                },
                recheck: Some(&recheck),
                trust: options.trust,
                prompter: Some(&TerminalPrompter::new(globals)),
                locked: globals.locked,
                verbose: globals.verbose > 0,
                ..Request::default()
            },
            guard.as_ref().expect("live adoption holds a command lock"),
            &reviewed,
            plan.lock.as_ref().expect("planned adoption has a lock"),
            || Ok((text, lock_bytes)),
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
        )?;
        report.warnings.extend(synced.warnings);
        if let Some(error) = synced.blocked {
            return Err(error);
        }
        for error in synced.failed {
            report
                .warnings
                .push(Diagnostic::warning(error.headline).cause(error.causes.join(": ")));
        }
        synced.lock
    };
    adopt::remove(
        &adoption,
        &plan.packages,
        &lock,
        options.remove_project_scope,
        |request| confirm_removal(globals, request),
        report,
    );
    for row in plan.packages.iter().flat_map(|package| &package.rows) {
        if let Some(note) = plan
            .preview_notes
            .get(&row.note_key())
            .and_then(adopt::PreviewEdit::removal_notice)
        {
            let shown = row.note(&note);
            report.notes.retain(|note| *note != shown);
        }
    }
    Ok(true)
}

fn confirm_removal(globals: &Globals, request: adopt::Confirmation<'_>) -> bool {
    crate::progress::suspended(|| render::confirm_removal(globals, request))
}

fn adoption_confirmed(answer: Answer, globals: &Globals) -> Result<bool, Diagnostic> {
    match answer {
        Answer::Accepted => Ok(true),
        Answer::Declined | Answer::Skip(_) => Ok(false),
        Answer::Unavailable => Err(Diagnostic::new(
            "adoption requires confirmation",
            ExitCode::Failure,
        )
        .help(format!("`{} --yes`", invocation(globals)))),
    }
}

fn invocation(globals: &Globals) -> &'static str {
    if globals.global {
        "ks adopt -g"
    } else {
        "ks adopt"
    }
}

fn report_inventory_failure(
    globals: &Globals,
    options: &AdoptArgs,
    failures: Vec<(Agent, Skipped)>,
    report: &mut ResultSet,
) {
    let agents = failures
        .iter()
        .map(|(agent, _)| agent.display_name())
        .collect::<Vec<_>>()
        .join(" and ");
    let headline = format!("The native plugin list could not be read for {agents}.");
    let consequence = if options.dry_run {
        "A real run would stop before writing."
    } else {
        "Adoption wrote nothing."
    };
    let headline = format!("{headline} {consequence}");
    let mut diagnostic = if options.dry_run {
        Diagnostic::note(headline)
    } else {
        Diagnostic::problem(headline)
    }
    .cause(format!(
        "Adoption could not tell whether there are native copies on {agents}."
    ));
    let retry = invocation(globals);
    diagnostic = diagnostic.help(format!("Re-run `{retry}` after the agent's list works."));
    if let [(agent, _)] = failures.as_slice()
        && globals.global
        && options.agent.is_none()
    {
        let other = match agent {
            Agent::Claude => Agent::Codex,
            Agent::Codex => Agent::Claude,
        };
        diagnostic = diagnostic.help(format!(
            "Adopt only {} with `{retry} --agent {}`.",
            other.display_name(),
            other.as_str()
        ));
    }
    for (agent, mut skip) in failures {
        if !options.dry_run {
            diagnostic = diagnostic.cause(format!("{}: {}", agent.display_name(), skip.reason));
            skip.previewed = true;
            skip.help = None;
        }
        report.skipped.push(skip);
    }
    if options.dry_run {
        report.warnings.push(diagnostic);
    } else {
        report.inventory_error = Some(diagnostic);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::colour::ColorChoice;

    #[test]
    fn native_removal_confirmation_pauses_progress() {
        let globals = Globals {
            quiet: false,
            verbose: 0,
            json: true,
            locked: false,
            global: false,
            color: ColorChoice::Auto,
        };
        crate::progress::assert_paused(|| {
            assert!(!confirm_removal(
                &globals,
                adopt::Confirmation::Modified("example")
            ));
        });
    }

    #[test]
    fn refusal_is_a_no_op_but_an_unavailable_prompt_requires_yes() {
        let globals = Globals {
            global: false,
            quiet: false,
            json: false,
            verbose: 0,
            locked: false,
            color: ColorChoice::Never,
        };
        assert!(!adoption_confirmed(Answer::Declined, &globals).unwrap());
        let error = adoption_confirmed(Answer::Unavailable, &globals).unwrap_err();
        assert_eq!(error.code, ExitCode::Failure);
        assert_eq!(error.help, ["`ks adopt --yes`"]);
    }
}
