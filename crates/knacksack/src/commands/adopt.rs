//! Move native plugins into one managed scope.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use crate::{
    ExitCode, Globals,
    adopt::{self, Adoption, Planner, ResultSet, Skipped},
    agents::{Agent, AgentEnv},
    cli::AdoptArgs,
    fetch::FetchOptions,
    lock::Lock,
    output::{adopt as render, diagnostic::Diagnostic, sync::TerminalPrompter},
    resolve::{
        lockgen::{catalog_for, prune},
        recheck::RegistryCheck,
    },
    store::{Store, StoreEnv, cache_dir},
    sync::{
        edit::{Operation, batch_document, quote_argument},
        engine::{AdoptionLock, Engine, Request},
        session::Session,
        trust::{self, Answer, Needed, PartKey, Prompter},
    },
};

use super::{lock::ProcessRegistry, scope, sync::ADAPTERS};

pub(super) fn run(globals: &Globals, options: &AdoptArgs) -> ExitCode {
    crate::progress::phase("Finding native plugins", None);
    let mut report = ResultSet::default();
    let retry = retry_invocation(globals, options, options.agent, true);
    let result = execute(globals, options, &mut report, &retry).map_err(|mut error| {
        crate::git::process::cache_read_retry(&mut error, &retry);
        error
    });
    crate::progress::end();
    match result {
        Err(error) if globals.json && !report.target_reviews.is_empty() => {
            super::report_diagnostics(
                globals,
                &error,
                &crate::output::sanitize::diagnostic(&error),
                None,
                [(
                    "target_reviews".into(),
                    serde_json::json!(report.target_reviews),
                )]
                .into_iter()
                .collect(),
            )
        }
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
    retry: &str,
) -> Result<bool, Diagnostic> {
    let mut env = AgentEnv::from_process_with_real_runner()?;
    let paths = scope::adopt_paths(globals)?;
    let id = scope::scope_id(globals, &paths)?;
    let session = Session::new(paths, id, &env.state_dir);
    let guard = (!options.dry_run).then(|| session.acquire()).transpose()?;
    let cache = cache_dir(&StoreEnv::from_process())?;
    let store = Store::open(&cache)?;
    env.store = Some(store.clone());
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
        cache_retry: retry,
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
    let complete_inventory = plan.inventory_failed.is_empty();
    let preparation_error = if complete_inventory {
        prepared?;
        None
    } else {
        prepared.err()
    };
    let can_confirm = render::can_confirm(globals);
    let confirming = complete_inventory && !options.dry_run && !options.yes && can_confirm;
    if confirming || options.dry_run || (complete_inventory && !globals.quiet && !globals.json) {
        adoption.preview_edits(&mut plan);
    }
    if complete_inventory && !plan.packages.is_empty() {
        match trust::preview_new_targets(
            &session,
            &env,
            &store,
            &ADAPTERS,
            existing.as_ref(),
            plan.lock.as_ref(),
            options.trust,
        ) {
            Ok(mut review) => {
                if globals.no_sandbox {
                    review.iter_mut().for_each(Needed::mark_sandbox_off);
                }
                plan.target_reviews = review;
            }
            Err(error) => {
                let scope = if globals.global { " -g" } else { "" };
                let help = format!("run `ks doctor{scope}` before retrying adoption");
                if !options.dry_run {
                    return Err(error.help(help));
                }
                plan.warnings.push(
                    Diagnostic::warning("could not preview the executable parts")
                        .cause(error.headline)
                        .help(help),
                );
            }
        }
    }
    crate::progress::end();
    let mut reviewed_code = BTreeMap::<String, Vec<Needed>>::new();
    if confirming {
        adoption.compare_code(&mut plan)?;
        let reviewed_lock = Lock::new(
            plan.packages
                .iter()
                .map(|package| package.locked.clone())
                .collect(),
        );
        for mut part in trust::preview_adoption(&session, &env, &store, &ADAPTERS, &reviewed_lock)?
        {
            if globals.no_sandbox {
                part.mark_sandbox_off();
            }
            reviewed_code
                .entry(part.package.clone())
                .or_default()
                .push(part);
        }
    }
    let show_target_reviews =
        options.trust || (!globals.quiet && !globals.json && (options.dry_run || !can_confirm));
    let selection = if confirming && !plan.packages.is_empty() {
        Some(render::confirm_selection(
            globals,
            &mut plan,
            &reviewed_code,
            options.remove_project_scope,
            show_target_reviews,
        ))
    } else {
        None
    };
    // With explicit trust, the preview is the only review before installation.
    let preview_required = confirming || (options.trust && !plan.target_reviews.is_empty());
    if selection.is_none()
        && let Err(error) = render::preview(
            globals,
            &mut plan,
            options.dry_run,
            options.remove_project_scope,
            confirming,
            show_target_reviews,
        )
        && preview_required
    {
        return Err(
            Diagnostic::new("could not show the adoption preview", ExitCode::Failure)
                .cause(error.to_string()),
        );
    }
    report.target_reviews = std::mem::take(&mut plan.target_reviews);
    report.skipped.append(&mut plan.skipped);
    report.warnings.append(&mut plan.warnings);
    report.notes.append(&mut plan.notes);
    if !complete_inventory {
        report_inventory_failure(
            globals,
            options,
            &env,
            plan.inventory_failed,
            preparation_error,
            report,
        );
        return Ok(true);
    }
    if options.dry_run || plan.packages.is_empty() {
        return Ok(true);
    }
    let mut accepted_code = Vec::new();
    let mut declined = BTreeSet::new();
    let mut declined_ready = Vec::new();
    if !options.yes {
        if !can_confirm {
            adoption_confirmed(Answer::Unavailable, globals)?;
        }
        let Some(selected) = selection
            .expect("interactive adoption has a selection")
            .map_err(|error| {
                Diagnostic::new("could not show the adoption questions", ExitCode::Failure)
                    .cause(error.to_string())
            })?
        else {
            return Ok(false);
        };
        if selected.is_empty() {
            return Ok(false);
        }
        plan.packages.retain(|package| {
            let name = &package.locked.name;
            if !selected.contains(name) {
                if package.ready {
                    declined_ready.push(package.locked.clone());
                } else {
                    declined.insert(name.clone());
                }
                return false;
            }
            let mut parts = reviewed_code.remove(name).unwrap_or_default();
            if !plan.code_changes.contains_key(name) {
                for part in &mut parts {
                    part.retain_agents(|agent| {
                        package.rows.iter().any(|row| row.agent.as_str() == agent)
                    });
                }
            }
            accepted_code.extend(parts);
            true
        });
    }
    let ready = plan.packages.iter().all(|package| package.ready);
    let needs_trust_review =
        !report.target_reviews.is_empty() || session.grant_evidence_path().exists();
    let lock = if ready && !needs_trust_review && !globals.no_sandbox {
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
            .chain(declined_ready)
            .collect();
        let preview = plan
            .lock
            .as_ref()
            .or(existing.as_ref())
            .expect("planned adoption has a lock");
        let reduced;
        let preview = if declined.is_empty() {
            preview
        } else {
            let manifest = batch_document(&text, &edits)?.to_string();
            reduced = prune(&crate::manifest::parse(&manifest)?, preview);
            &reduced
        };
        let terminal = TerminalPrompter::new(globals);
        let prompter = AdoptionPrompter {
            terminal,
            accepted: &accepted_code,
            declined: &declined,
        };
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
                no_sandbox: globals.no_sandbox,
                prompter: Some(&prompter),
                locked: globals.locked,
                verbose: globals.verbose > 0,
                raw_hook_ids: globals.json,
                ..Request::default()
            },
            guard.as_ref().expect("live adoption holds a command lock"),
            AdoptionLock {
                reviewed: &reviewed,
                excluded: &declined,
                preview,
            },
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
        for mut error in synced.failed {
            let help = crate::git::process::cache_read_retry(&mut error, retry);
            let mut warning = Diagnostic::warning(error.headline).cause(error.causes.join(": "));
            warning.help.extend(help);
            report.warnings.push(warning);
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

struct AdoptionPrompter<'a> {
    terminal: TerminalPrompter<'a>,
    accepted: &'a [Needed],
    declined: &'a BTreeSet<String>,
}

impl Prompter for AdoptionPrompter<'_> {
    fn confirm(&self, needed: &[Needed], skippable: &[PartKey]) -> Answer {
        if self.accepted.is_empty() && self.declined.is_empty() {
            return self.terminal.confirm(needed, skippable);
        }
        if needed
            .iter()
            .any(|part| self.declined.contains(&part.package))
        {
            return Answer::Declined;
        }
        let remaining: Vec<_> = needed
            .iter()
            .filter_map(|part| part.after_adoption_review(self.accepted))
            .collect();
        if remaining.is_empty() {
            Answer::Accepted
        } else {
            self.terminal.confirm(&remaining, skippable)
        }
    }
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

fn inventory_retry(globals: &Globals, options: &AdoptArgs, agent: Option<Agent>) -> String {
    retry_invocation(globals, options, agent.or(options.agent), false)
}

fn retry_invocation(
    globals: &Globals,
    options: &AdoptArgs,
    agent: Option<Agent>,
    include_options: bool,
) -> String {
    let mut command = invocation(globals).to_owned();
    if include_options {
        for (enabled, flag) in [
            (options.dry_run, "--dry-run"),
            (options.yes, "--yes"),
            (options.trust, "--trust"),
            (options.remove_project_scope, "--remove-project-scope"),
            (globals.locked, "--locked"),
            (globals.no_sandbox, "--no-sandbox"),
        ] {
            if enabled {
                command.push(' ');
                command.push_str(flag);
            }
        }
    }
    if let Some(agent) = agent {
        command.push_str(" --agent ");
        command.push_str(agent.as_str());
    }
    if options.plugins.iter().any(|name| name.starts_with('-')) {
        command.push_str(" --");
    }
    for plugin in &options.plugins {
        command.push(' ');
        command.push_str(&quote_argument(plugin));
    }
    command
}

fn report_inventory_failure(
    globals: &Globals,
    options: &AdoptArgs,
    env: &AgentEnv,
    failures: Vec<(Agent, Skipped)>,
    preparation_error: Option<Diagnostic>,
    report: &mut ResultSet,
) {
    report.inventory_failed = true;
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
    let retry = inventory_retry(globals, options, None);
    diagnostic = diagnostic.help(format!("Re-run `{retry}` after the agent's list works."));
    if let [(agent, _)] = failures.as_slice()
        && globals.global
        && options.agent.is_none()
    {
        let other = match agent {
            Agent::Claude => Agent::Codex,
            Agent::Codex => Agent::Claude,
        };
        if env.has_executable(other.as_str()) {
            let alternative = inventory_retry(globals, options, Some(other));
            diagnostic = diagnostic.help(format!(
                "Adopt only {} with `{alternative}`.",
                other.display_name()
            ));
        }
    }
    for (agent, mut skip) in failures {
        if !options.dry_run {
            diagnostic = diagnostic.cause(format!("{}: {}", agent.display_name(), skip.reason));
            skip.previewed = true;
            skip.help = None;
        }
        report.skipped.push(skip);
    }
    if let Some(error) = preparation_error {
        diagnostic.causes.push(error.headline);
        diagnostic.causes.extend(error.causes);
        diagnostic.help.extend(error.help);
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
            no_sandbox: false,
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
            no_sandbox: false,
            color: ColorChoice::Never,
        };
        assert!(!adoption_confirmed(Answer::Declined, &globals).unwrap());
        let error = adoption_confirmed(Answer::Unavailable, &globals).unwrap_err();
        assert_eq!(error.code, ExitCode::Failure);
        assert_eq!(error.help, ["`ks adopt --yes`"]);
    }
}
