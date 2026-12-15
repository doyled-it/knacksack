//! Move native plugins into one managed scope.

use crate::{
    ExitCode, Globals,
    adopt::{self, Adoption, Planner, ResultSet, Skipped},
    agents::AgentEnv,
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
    },
};

use super::{lock::ProcessRegistry, scope, sync::ADAPTERS};

pub(super) fn run(globals: &Globals, options: &AdoptArgs) -> ExitCode {
    let mut report = ResultSet::default();
    if let Err(error) = execute(globals, options, &mut report) {
        let reason = std::iter::once(error.headline)
            .chain(error.causes)
            .collect::<Vec<_>>()
            .join(": ");
        let help = if error.help.is_empty() {
            invocation(globals).into()
        } else {
            error.help.join(" ")
        };
        report
            .skipped
            .push(Skipped::new("adopt", reason).help(help));
    }
    render::finish(globals, &report, options.dry_run)
}

fn execute(
    globals: &Globals,
    options: &AdoptArgs,
    report: &mut ResultSet,
) -> Result<(), Diagnostic> {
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
    let fetch = FetchOptions::default();
    let preview = tempfile::tempdir().map_err(|error| {
        Diagnostic::new(
            "cannot create a registry preview directory",
            ExitCode::Failure,
        )
        .cause(error.to_string())
        .help(invocation(globals))
    })?;
    Planner {
        adoption: &adoption,
        text: &text,
        prior: existing.as_ref(),
        cache: &cache,
        fetch: &fetch,
        catalog: &|manifest, cache, prior| {
            catalog_for(
                manifest,
                cache,
                fetch.git.clone(),
                session.manifest_dir(),
                Box::new(ProcessRegistry::preview(preview.path())),
                prior,
            )
        },
    }
    .prepare(&mut plan)?;
    render::preview(
        globals,
        &plan,
        options.dry_run,
        options.remove_project_scope,
    );
    report.skipped.append(&mut plan.skipped);
    report.warnings.append(&mut plan.warnings);
    report.notes.append(&mut plan.notes);
    if options.dry_run || plan.packages.is_empty() {
        return Ok(());
    }
    if !options.yes
        && !render::confirm(
            globals,
            &format!(
                "Adopt {} {}?",
                plan.packages.len(),
                if plan.packages.len() == 1 {
                    "plugin"
                } else {
                    "plugins"
                }
            ),
        )
    {
        return Err(
            Diagnostic::new("adoption requires confirmation", ExitCode::Failure)
                .help(format!("`{} --yes`", invocation(globals))),
        );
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
        |request| render::confirm_removal(globals, request),
        report,
    );
    Ok(())
}

fn invocation(globals: &Globals) -> &'static str {
    if globals.global {
        "ks adopt -g"
    } else {
        "ks adopt"
    }
}
