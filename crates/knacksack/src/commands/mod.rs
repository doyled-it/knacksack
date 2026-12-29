use std::io::{self, Write};
use std::time::Duration;

use anstream::AutoStream;
use serde_json::{Map, Value};

use crate::author::Kind;
use crate::cli::{CacheCommand, Command, MarketplaceCommand, SelfCommand};
use crate::output::{diagnostic::Diagnostic, json::error_document, status::Status, theme::Theme};
use crate::{ExitCode, Globals};

mod add;
mod adopt;
mod cache;
mod check;
mod completions;
mod doctor;
mod exec;
mod init;
mod list;
mod lock;
mod marketplace;
mod new;
mod outdated;
mod registry_read;
mod registry_write;
pub(crate) mod release;
mod remove;
mod scope;
mod self_update;
mod sync;
mod tree;
mod update;
mod version;
mod why;

pub(crate) fn dispatch(command: Command, globals: &Globals) -> ExitCode {
    match command {
        Command::Init => init::run(globals),
        Command::Add(args) => add::run(globals, args),
        Command::Remove {
            pkg,
            agent,
            trust,
            skip_registry_check,
        } => remove::run(globals, &pkg, &agent, trust, skip_registry_check),
        Command::Sync {
            agent,
            dry_run,
            trust,
            skip_registry_check,
        } => sync::run(globals, &agent, dry_run, trust, skip_registry_check),
        Command::Lock {
            restore_cache,
            skip_registry_check,
        } => lock::run(globals, skip_registry_check, restore_cache),
        Command::Update {
            pkg,
            dry_run,
            trust,
            agent,
            skip_registry_check,
        } => update::run(globals, pkg, &agent, dry_run, trust, skip_registry_check),
        Command::Outdated => outdated::run(globals),
        Command::Tree => tree::run(globals),
        Command::Why { pkg } => why::run(globals, &pkg),
        Command::List => list::run(globals),
        Command::Search { query } => registry_read::run_search(globals, &query),
        Command::Info { pkg, local } => registry_read::run_info(globals, &pkg, local),
        Command::Doctor { fix, offline, yes } => doctor::run(globals, fix, offline, yes),
        Command::Adopt(args) => adopt::run(globals, &args),
        Command::New {
            skill,
            marketplace,
            standalone,
            name,
            ..
        } => {
            let kind = if skill {
                Kind::Skill
            } else if marketplace {
                Kind::Marketplace
            } else {
                Kind::Plugin
            };
            new::run(globals, kind, name.as_deref(), standalone)
        }
        Command::Check { remote, against } => check::run(globals, remote, against.as_deref()),
        Command::Version {
            change,
            plugin,
            dry_run,
        } => version::run(globals, change, plugin.as_deref(), dry_run),
        Command::Release(options) => release::run(globals, options),
        Command::Publish { tag, dry_run } => {
            registry_write::publish(globals, tag.as_deref(), dry_run)
        }
        Command::Yank {
            pkg,
            version,
            reason,
        } => registry_write::owner_action(
            globals,
            &pkg,
            &version,
            reason.as_deref(),
            crate::registry_client::publish::Action::Yank,
        ),
        Command::Unyank { pkg, version } => registry_write::owner_action(
            globals,
            &pkg,
            &version,
            None,
            crate::registry_client::publish::Action::Unyank,
        ),
        Command::Marketplace(MarketplaceCommand::Build { check }) => {
            marketplace::run(globals, check)
        }
        Command::SelfManagement(SelfCommand::Update { check }) => self_update::run(check, globals),
        Command::Cache(CacheCommand::Clean { dry_run }) => cache::run(globals, dry_run),
        Command::Completions { shell } => completions::run(globals, shell),
        Command::Exec(args) => exec::run(args),
        Command::StyleDemo => style_demo(globals),
    }
}

fn style_demo(globals: &Globals) -> ExitCode {
    let mut status = Status::new("Resolved")
        .count(14, "package")
        .elapsed(Duration::from_millis(38));
    if globals.verbose > 0 {
        status = status.detail("looked at 2 sources");
    }
    let diagnostic = Diagnostic::new(
        "no package named `superpowers` in any source",
        ExitCode::Failure,
    )
    .cause(
        "looked in 2 sources: the doyled-it marketplace and the registry and found no package \
         published with that name in either source",
    )
    .help("run `ks search superpowers` to see close matches");
    report(globals, &diagnostic, Some(&status))
}

fn report(globals: &Globals, diagnostic: &Diagnostic, status: Option<&Status>) -> ExitCode {
    report_with_fields(globals, diagnostic, status, Map::new())
}

fn report_with_fields(
    globals: &Globals,
    diagnostic: &Diagnostic,
    status: Option<&Status>,
    fields: Map<String, Value>,
) -> ExitCode {
    report_diagnostics(globals, diagnostic, diagnostic, status, fields)
}

fn report_sanitized(globals: &Globals, diagnostic: &Diagnostic) -> ExitCode {
    let human = crate::output::sanitize::diagnostic(diagnostic);
    report_diagnostics(globals, diagnostic, &human, None, Map::new())
}

fn report_diagnostics(
    globals: &Globals,
    diagnostic: &Diagnostic,
    human: &Diagnostic,
    status: Option<&Status>,
    fields: Map<String, Value>,
) -> ExitCode {
    crate::progress::end();
    let (theme, colour) = Theme::stderr_with_stream_colour(globals);
    {
        let mut stderr = AutoStream::new(io::stderr().lock(), colour);
        if let Some(status) = status.filter(|_| !globals.quiet && !globals.json) {
            let _ = status.render(&mut stderr, &theme);
        }
        let _ = human.render(&mut stderr, &theme);
    }
    if globals.json {
        let mut document = error_document(diagnostic);
        if let Some(object) = document.as_object_mut() {
            object.extend(fields);
        }
        let _ = writeln!(io::stdout().lock(), "{document}");
    }
    diagnostic.code
}

fn success(globals: &Globals, status: &Status, fields: Value) -> ExitCode {
    crate::progress::end();
    if globals.json {
        let document = crate::output::json::success_document(fields.as_object().cloned());
        let _ = writeln!(io::stdout().lock(), "{document}");
    } else if !globals.quiet {
        let (theme, colour) = Theme::stderr_with_stream_colour(globals);
        let _ = status.render(&mut AutoStream::new(io::stderr().lock(), colour), &theme);
    }
    ExitCode::Success
}
