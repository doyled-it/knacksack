//! Render adoption previews, prompts and outcomes.

use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, BufRead, IsTerminal, Write},
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use serde_json::json;

use crate::{
    ExitCode, Globals,
    adopt::{Candidate, Confirmation, Package, Plan, ResultSet},
    agents::{Agent, NativeSource},
    manifest::MarketplaceLocation,
    sync::trust::{Answer, write_review_lines},
};

use super::{diagnostic::Diagnostic, sanitize, sync, theme::Theme};

pub(crate) fn preview(
    globals: &Globals,
    plan: &mut Plan,
    dry_run: bool,
    remove_project_scope: bool,
    confirming: bool,
    show_target_reviews: bool,
) -> io::Result<()> {
    preview_to(
        globals,
        plan,
        dry_run,
        remove_project_scope,
        (confirming, show_target_reviews),
        io::stdout().is_terminal(),
        (&mut io::stdout().lock(), &mut io::stderr().lock()),
    )
}

fn preview_to(
    globals: &Globals,
    plan: &mut Plan,
    dry_run: bool,
    remove_project_scope: bool,
    (confirming, show_target_reviews): (bool, bool),
    stdout_terminal: bool,
    (stdout, stderr): (&mut impl Write, &mut impl Write),
) -> io::Result<()> {
    if let Some(note) = &plan.inventory_note {
        writeln!(stderr, "note: {}", sanitize::text(note))?;
    }
    if (globals.json || globals.quiet) && !dry_run && !(confirming && has_changes(plan)) {
        if show_target_reviews {
            write_target_reviews(
                stderr,
                &Theme::for_stderr(globals),
                plan,
                globals.verbose > 0,
            )?;
        }
        return Ok(());
    }
    let (mut out, theme): (&mut dyn Write, _) =
        if globals.json || (confirming && (globals.quiet || !stdout_terminal)) {
            (stderr, Theme::for_stderr(globals))
        } else {
            (stdout, Theme::for_stdout(globals))
        };
    let shown = write_preview(
        out,
        plan,
        remove_project_scope,
        globals.verbose > 0,
        dry_run,
    )?;
    if show_target_reviews {
        write_target_reviews(&mut out, &theme, plan, globals.verbose > 0)?;
    }
    for index in shown {
        plan.skipped[index].previewed = true;
    }
    Ok(())
}

fn write_target_reviews(
    out: &mut impl Write,
    theme: &Theme,
    plan: &Plan,
    verbose: bool,
) -> io::Result<()> {
    if !plan.target_reviews.is_empty() {
        writeln!(out, "\nExecutable parts to approve before installation")?;
        write_review_lines(out, theme, &plan.target_reviews, verbose)?;
        out.flush()?;
    }
    Ok(())
}

fn write_preview(
    out: &mut dyn Write,
    plan: &Plan,
    remove_project_scope: bool,
    verbose: bool,
    dry_run: bool,
) -> io::Result<BTreeSet<usize>> {
    let complete_inventory = plan.inventory_failed.is_empty();
    let show_plan = complete_inventory || dry_run;
    let mut shown = BTreeSet::new();
    let mut blocks = Vec::<PreviewGroup>::new();
    let mut unchecked = 0;
    if dry_run && !complete_inventory && plan.packages.iter().any(|package| package.edit.is_some())
    {
        writeln!(
            out,
            "Proposed entries will not be written because a native inventory failed."
        )?;
        writeln!(out)?;
    }
    for row in &plan.preview_rows {
        let package = plan.packages.iter().filter(|_| show_plan).find(|package| {
            package
                .rows
                .iter()
                .any(|candidate| candidate.agent == row.agent && candidate.native == row.native)
        });
        let skip = plan.skipped.iter().enumerate().find(|(_, skip)| {
            skip.plugin == row.native.key
                && skip
                    .row
                    .is_none_or(|key| key == (row.agent, row.native.scope))
        });
        let block = PreviewBlock {
            key: &row.native.key,
            scope: row.native.scope.as_str(),
            source: source_label(row, package),
            selected_source: selected_source(row, package),
            edit: package
                .and_then(|package| package.edit.as_ref())
                .map(|edit| manifest_entry(edit, complete_inventory)),
            version: package
                .and_then(|package| version_change(row, package))
                .unwrap_or_else(|| {
                    let version = row.native.reported_version();
                    let revision = match package {
                        Some(package) => installed_revision(row, package)
                            .or_else(|| row.native.reported_revision()),
                        None if version.is_none() => row.native.reported_revision(),
                        // Keep identical version labels together for unresolved copies.
                        None => None,
                    };
                    crate::agents::version_label("installed", version, revision)
                }),
            blocker: skip.map(|(index, skip)| {
                if crate::adopt::marketplace_unreachable(&skip.reason) {
                    "cannot reach the marketplace"
                } else if skip.reason.contains(['\r', '\n']) {
                    "cannot resolve the plugin"
                } else {
                    shown.insert(index);
                    &skip.reason
                }
            }),
        };
        let index = blocks
            .iter()
            .position(|group| group.block == block)
            .unwrap_or_else(|| {
                blocks.push(PreviewGroup {
                    block,
                    agents: BTreeSet::new(),
                    notes: BTreeMap::new(),
                });
                blocks.len() - 1
            });
        let PreviewGroup { agents, notes, .. } = &mut blocks[index];
        agents.insert(row.agent.display_name());
        if show_plan && skip.is_none() {
            if package.is_some_and(|package| package.edit.is_none()) {
                notes
                    .entry("already in ks.toml".into())
                    .or_default()
                    .insert(row.agent.display_name());
            }
            if row.native.scope == crate::agents::NativeScope::Project && !remove_project_scope {
                notes
                    .entry("removal needs confirmation for shared .claude/settings.json".into())
                    .or_default()
                    .insert(row.agent.display_name());
            }
            if package.is_some_and(|package| package.unconfirmed_tags.contains(row.agent.as_str()))
            {
                notes
                    .entry("the native version tag could not be confirmed".into())
                    .or_default()
                    .insert(row.agent.display_name());
            }
            let note = match plan.preview_notes.get(&row.note_key()) {
                Some(crate::adopt::PreviewEdit::Modified) => {
                    Some("local edits require separate removal confirmation.".into())
                }
                Some(crate::adopt::PreviewEdit::Unchecked(reason)) => {
                    unchecked += 1;
                    verbose.then(|| format!("local edits could not be checked because {reason}."))
                }
                None => None,
            };
            if let Some(note) = note {
                notes
                    .entry(note)
                    .or_default()
                    .insert(row.agent.display_name());
            }
            if package.is_some_and(|package| {
                package.rows.iter().any(|candidate| {
                    candidate.history_timed_out && candidate.note_key() == row.note_key()
                })
            }) {
                notes
                    .entry("the source history check timed out".into())
                    .or_default()
                    .insert(row.agent.display_name());
            }
            if package.is_some_and(|package| package.comparison_timed_out) {
                notes
                    .entry(
                        "the native revision comparison timed out, so the lock uses the source tip"
                            .into(),
                    )
                    .or_default()
                    .insert(row.agent.display_name());
            }
        }
    }
    for PreviewGroup {
        block,
        agents,
        notes,
    } in blocks
    {
        let detail = format!(
            "   {}, {} scope, {}",
            agent_names(&agents),
            block.scope,
            block.version
        );
        preview_line(out, "", &format!("{}{detail}", block.key))?;
        preview_line(out, "    source  ", &block.source)?;
        if let Some(source) = block.selected_source {
            preview_line(out, "            ", &source)?;
        }
        if let Some(edit) = block.edit {
            preview_line(out, "    adds    ", &edit)?;
        }
        if let Some(reason) = block.blocker {
            preview_line(out, "    note    ", &format!("not adopted: {reason}"))?;
        }
        for (note, noted_agents) in notes {
            let note = if noted_agents == agents {
                note
            } else {
                format!("{}: {note}", agent_names(&noted_agents))
            };
            preview_line(out, "    note    ", &note)?;
        }
        writeln!(out)?;
    }
    let marketplaces: BTreeMap<_, _> = plan
        .packages
        .iter()
        .filter(|_| show_plan)
        .filter_map(|package| package.edit.as_ref())
        .filter_map(|edit| {
            edit.marketplace
                .as_ref()
                .map(|(alias, location)| (alias, location))
        })
        .collect();
    if !marketplaces.is_empty() {
        writeln!(out, "[marketplaces]")?;
        for (alias, location) in marketplaces {
            let alias = toml_edit::Key::new(alias);
            let entry = match location {
                MarketplaceLocation::Git(url) => {
                    format!("{alias} = {}", toml_edit::Value::from(url.as_str()))
                }
                MarketplaceLocation::Url(url) => format!(
                    "{alias} = {{ url = {} }}",
                    toml_edit::Value::from(url.as_str())
                ),
                MarketplaceLocation::Path(path) => format!(
                    "{alias} = {{ path = {} }}",
                    toml_edit::Value::from(path.as_str())
                ),
            };
            preview_line(out, "", &entry)?;
        }
        writeln!(out)?;
    }
    if unchecked > 0 {
        let copies = if unchecked == 1 {
            "plugin copy"
        } else {
            "plugin copies"
        };
        let summary = format!(
            "Local edits could not be checked for {unchecked} {copies} because the installed files could not be compared with the source. The journal cannot restore edits to the native cache."
        );
        for line in super::width::wrap(&summary, 100, "", "  ") {
            writeln!(out, "{line}")?;
        }
        if !verbose {
            writeln!(out, "Run with -v to see which copies and why.")?;
        }
    }
    if show_plan
        && plan
            .preview_rows
            .iter()
            .any(|row| row.agent == Agent::Claude)
    {
        let note = "ks checks the files and settings and validates the manifest. It cannot confirm what Claude Code actually loads.";
        for line in super::width::wrap(note, 100, "", "  ") {
            writeln!(out, "{line}")?;
        }
    }
    Ok(shown)
}

struct PreviewGroup<'a> {
    block: PreviewBlock<'a>,
    agents: BTreeSet<&'static str>,
    notes: BTreeMap<String, BTreeSet<&'static str>>,
}

#[derive(PartialEq)]
struct PreviewBlock<'a> {
    key: &'a str,
    scope: &'static str,
    source: String,
    selected_source: Option<String>,
    edit: Option<String>,
    version: String,
    blocker: Option<&'a str>,
}

fn agent_names(agents: &BTreeSet<&'static str>) -> String {
    agents.iter().copied().collect::<Vec<_>>().join(" and ")
}

fn selected_source(row: &Candidate, package: Option<&Package>) -> Option<String> {
    let package = package.filter(|package| reexport_marketplace(row, Some(package)).is_some())?;
    let source = &package.locked.source;
    let repo = source.repo();
    let url = repo.as_str().trim_start_matches("git+");
    Some(source.subdir().map_or_else(
        || format!("selected Git source {url}"),
        |path| format!("selected Git source {url} ({path})"),
    ))
}

fn source_label(row: &Candidate, package: Option<&Package>) -> String {
    if let Some(marketplace) = reexport_marketplace(row, package) {
        return format!("installed from marketplace {marketplace}");
    }
    match &row.source {
        NativeSource::Git { url, subdir, .. } => {
            let subdir = subdir.as_deref().or_else(|| {
                package
                    .filter(|package| {
                        package.locked.source.repo().as_str().strip_prefix("git+")
                            == Some(url.as_str())
                    })
                    .and_then(|package| package.locked.source.subdir())
            });
            subdir.map_or_else(
                || format!("installed from Git {url}"),
                |subdir| format!("installed from Git {url} ({subdir})"),
            )
        }
        NativeSource::Https { url } => format!(
            "installed from marketplace {} ({url})",
            row.native.marketplace
        ),
        NativeSource::Local { path } => {
            format!("installed from the local folder {}", path.display())
        }
        NativeSource::Unknown { .. } => "installed source unknown".into(),
    }
}

fn reexport_marketplace<'a>(row: &'a Candidate, package: Option<&Package>) -> Option<&'a str> {
    let source = &package?.locked.source;
    if !source.as_str().starts_with("git+") {
        return None;
    }
    let reexported = match &row.source {
        NativeSource::Git {
            url, subdir: None, ..
        } => crate::source::SourceId::parse_git(url, None)
            .is_ok_and(|native| native != source.repo()),
        NativeSource::Https { .. } => true,
        _ => false,
    };
    reexported.then_some(row.native.marketplace.as_str())
}

fn manifest_entry(edit: &crate::sync::edit::AddSpec, show_agents: bool) -> String {
    let spec = &edit.dependency;
    let git = spec.git.as_deref().map(crate::git::remote::retry_argument);
    let mut fields: Vec<_> = [
        ("marketplace", spec.marketplace.as_deref()),
        ("git", git.as_deref()),
        ("subdir", spec.subdir.as_deref()),
        ("registry", spec.registry.as_deref()),
        ("path", spec.path.as_deref()),
    ]
    .into_iter()
    .filter_map(|(key, value)| {
        value.map(|value| format!("{key} = {}", toml_edit::Value::from(value)))
    })
    .collect();
    if let Some(pin) = spec
        .rev
        .as_ref()
        .map(|rev| format!("rev = \"{}\"", crate::agents::short_revision(rev)))
        .or_else(|| {
            spec.version
                .as_ref()
                .map(|req| format!("version = \"{req}\""))
        })
    {
        fields.push(pin);
    }
    if show_agents && !spec.agents.is_empty() {
        let agents = spec
            .agents
            .iter()
            .map(|agent| format!("\"{}\"", agent.as_str()))
            .collect::<Vec<_>>()
            .join(", ");
        fields.push(format!("agents = [{agents}]"));
    }
    format!(
        "{} = {{ {} }}",
        toml_edit::Key::new(&edit.name),
        fields.join(", ")
    )
}

fn preview_line(out: &mut dyn Write, prefix: &str, text: &str) -> io::Result<()> {
    let text = sanitize::text(text);
    let indent = " ".repeat(prefix.len().max(4));
    let mut prefix = prefix;
    let mut rest = text.as_ref();
    while rest.width() + prefix.len() > 100 {
        let mut width = prefix.len();
        let mut word_end = None;
        let mut path_end = None;
        let mut limit = 0;
        for (index, ch) in rest.char_indices() {
            width += ch.width().unwrap_or(0);
            if width > 100 {
                if ch == ' ' {
                    word_end = Some(index);
                }
                break;
            }
            limit = index + ch.len_utf8();
            match ch {
                ' ' => word_end = Some(index),
                '/' | '\\' | '@' | '-' => path_end = Some(limit),
                _ => (),
            }
        }
        let end = word_end
            .filter(|end| *end > 0)
            .or(path_end)
            .unwrap_or(limit);
        writeln!(out, "{prefix}{}", rest[..end].trim_end_matches(' '))?;
        rest = rest[end..].trim_start_matches(' ');
        prefix = &indent;
    }
    if !rest.is_empty() {
        writeln!(out, "{prefix}{rest}")?;
    }
    Ok(())
}

fn installed_revision<'a>(row: &'a Candidate, package: &'a Package) -> Option<&'a str> {
    if row.agent == Agent::Codex {
        package
            .rows
            .iter()
            .find(|candidate| candidate.note_key() == row.note_key())
            .and_then(|candidate| candidate.native_match.as_ref())
            .map(|matched| matched.revision.as_str())
    } else {
        row.native.reported_revision()
    }
}

fn version_change(row: &Candidate, package: &Package) -> Option<String> {
    use crate::agents::version_label;

    let selected_revision = package.locked.commit.as_deref();
    let installed_revision = installed_revision(row, package);
    let revisions_match = installed_revision
        .zip(selected_revision)
        .is_some_and(|(from, to)| {
            to.get(..from.len())
                .is_some_and(|prefix| from.eq_ignore_ascii_case(prefix))
        });
    let installed_version = row.native.reported_version();
    let selected_version = package.locked.version.as_ref().map(ToString::to_string);
    let version_changed = row.agent != Agent::Codex
        && !package.comparison_timed_out
        && selected_version.is_some()
        && installed_version != selected_version.as_deref();
    if !version_changed && (selected_revision.is_none() || revisions_match) {
        return None;
    }
    let installed = version_label(
        "installed",
        installed_version,
        installed_revision.or_else(|| row.native.reported_revision()),
    );
    let selected = version_label("selected", selected_version.as_deref(), selected_revision);
    Some(format!("{installed}, {selected}"))
}

pub(crate) fn adoption_prompt(plan: &Plan) -> String {
    let count = plan.packages.len();
    let copies: usize = plan.packages.iter().map(|package| package.rows.len()).sum();
    let noun = if count == 1 { "package" } else { "packages" };
    let copy_noun = if copies == 1 {
        "plugin copy"
    } else {
        "plugin copies"
    };
    let detail = if has_changes(plan) {
        " with the version or revision changes shown above"
    } else {
        ""
    };
    format!("Adopt {count} {noun} ({copies} {copy_noun}){detail}?")
}

fn has_changes(plan: &Plan) -> bool {
    plan.packages.iter().any(|package| {
        package
            .rows
            .iter()
            .any(|row| version_change(row, package).is_some())
    })
}

pub(crate) fn can_confirm(globals: &Globals) -> bool {
    sync::can_confirm(globals)
}

pub(crate) fn confirm(globals: &Globals, message: &str) -> Answer {
    if !can_confirm(globals) {
        return Answer::Unavailable;
    }
    if confirm_from(&mut io::stdin().lock(), &mut io::stderr().lock(), message) {
        Answer::Accepted
    } else {
        Answer::Declined
    }
}

fn confirm_from(input: &mut impl BufRead, output: &mut impl Write, message: &str) -> bool {
    if write!(output, "{} [y/N] ", sanitize::text(message))
        .and_then(|()| output.flush())
        .is_err()
    {
        return false;
    }
    let mut answer = String::new();
    crate::progress::wait_for_answer(|| input.read_line(&mut answer)).is_ok()
        && matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

pub(crate) fn confirm_removal(globals: &Globals, request: Confirmation<'_>) -> bool {
    let message = match request {
        Confirmation::SharedSettings(key) => format!(
            "{key} is in the shared .claude/settings.json. Teammates will get the plugin from the committed ks.toml when they run ks sync. Remove this native copy?"
        ),
        Confirmation::Modified(key) => {
            format!("The native copy of {key} has local edits. Remove it?")
        }
    };
    matches!(confirm(globals, &message), Answer::Accepted)
}

#[derive(Clone, Copy)]
pub(crate) enum Finish {
    Completed { dry_run: bool },
    Declined { named: bool },
}

impl Finish {
    pub(crate) fn from_completion(completed: bool, dry_run: bool, named: bool) -> Self {
        if completed {
            Self::Completed { dry_run }
        } else {
            Self::Declined { named }
        }
    }

    fn code(self, report: &ResultSet) -> ExitCode {
        if report.inventory_failed || report.inventory_error.is_some() {
            return ExitCode::Failure;
        }
        let problems = match self {
            Self::Completed { .. } => report.skipped.iter().any(|skip| skip.problem),
            Self::Declined { named } => named && report.skipped.iter().any(|skip| skip.problem),
        };
        if problems {
            ExitCode::Failure
        } else {
            ExitCode::Success
        }
    }
}

pub(crate) fn finish(globals: &Globals, report: &ResultSet, outcome: Finish) -> ExitCode {
    let (theme, colour) = Theme::stderr_with_stream_colour(globals);
    let mut stderr = anstream::AutoStream::new(io::stderr().lock(), colour);
    let code = write_outcome(
        &mut stderr,
        &theme,
        report,
        globals.quiet || globals.json,
        outcome,
    )
    .unwrap_or_else(|_| outcome.code(report));
    if globals.json {
        let mut document = if let Some(error) = &report.inventory_error {
            let mut document = super::json::error_document(error);
            document["skipped"] = json!(report.skipped);
            document
        } else {
            json!({
                "status": if code == ExitCode::Failure { "problems" } else { "ok" },
                "adopted": report.adopted,
                "removed": report.removed,
                "skipped": report.skipped,
            })
        };
        if !report.target_reviews.is_empty() {
            document["target_reviews"] = json!(report.target_reviews);
        }
        let _ = writeln!(io::stdout().lock(), "{document}");
    }
    code
}

fn write_outcome(
    out: &mut impl Write,
    theme: &Theme,
    report: &ResultSet,
    quiet: bool,
    outcome: Finish,
) -> io::Result<ExitCode> {
    let code = outcome.code(report);
    sync::write_notices(out, theme, &report.warnings, &report.notes)?;
    if let Some(error) = &report.inventory_error {
        sanitize::diagnostic(error).render(out, theme)?;
    }
    let hook_blockers: BTreeSet<_> = report
        .skipped
        .iter()
        .filter_map(|skip| skip.hook_blocker.as_ref())
        .collect();
    for blocker in &hook_blockers {
        sanitize::diagnostic(&Diagnostic::warning(*blocker)).render(out, theme)?;
    }
    let mut by_plugin = BTreeMap::<_, (bool, BTreeSet<_>, BTreeSet<_>)>::new();
    for skip in report
        .skipped
        .iter()
        .filter(|skip| skip.hook_blocker.is_none())
    {
        let (problem, causes, helps) = by_plugin.entry(&skip.plugin).or_default();
        *problem |= skip.problem;
        if !skip.previewed {
            causes.insert(&skip.reason);
        }
        helps.extend(skip.help.as_ref());
    }
    for (plugin, (problem, causes, helps)) in by_plugin {
        if causes.is_empty() && helps.is_empty() {
            continue;
        }
        let mut error = Diagnostic::warning(if causes.is_empty() {
            format!("adoption of {plugin}")
        } else {
            plugin.clone()
        });
        for cause in causes {
            error = error.cause(cause);
        }
        for help in helps {
            error = error.help(help);
        }
        let error = sanitize::diagnostic(&error);
        if problem && (code == ExitCode::Failure || !error.causes.is_empty()) {
            error.render(out, theme)?;
        } else {
            error.render_labelled(out, theme, "note")?;
        }
    }
    let copies = report
        .skipped
        .iter()
        .filter(|skip| skip.row.is_some())
        .count();
    let zero = matches!(outcome, Finish::Completed { dry_run: false })
        && report.adopted.is_empty()
        && report.removed.is_empty();
    let show_skipped_count = copies > 0 && (!zero || hook_blockers.is_empty());
    if show_skipped_count {
        let noun = if copies == 1 {
            "plugin copy"
        } else {
            "plugin copies"
        };
        let summary = format!("{copies} {noun} not adopted (reasons above)");
        for line in super::width::wrap(
            &summary,
            super::width::wrap_width(theme.width),
            "note: ",
            "      ",
        ) {
            writeln!(out, "{line}")?;
        }
    }

    if !quiet && report.inventory_error.is_none() {
        match outcome {
            Finish::Declined { .. } => writeln!(out, "Nothing changed.")?,
            Finish::Completed { dry_run: false } if zero => {
                if hook_blockers.is_empty() && !show_skipped_count {
                    let summary = if report.skipped.is_empty() {
                        "No packages adopted. No eligible native copies were found."
                    } else {
                        "No packages adopted. See the reasons above."
                    };
                    writeln!(out, "{summary}")?;
                }
            }
            Finish::Completed { dry_run: false } => {
                let adopted = report.adopted.len();
                let removed = report.removed.len();
                let packages = if adopted == 1 { "package" } else { "packages" };
                writeln!(out, "Adopted {adopted} {packages}")?;
                writeln!(
                    out,
                    "Removed {removed} {}",
                    if removed == 1 {
                        "native copy"
                    } else {
                        "native copies"
                    }
                )?;
            }
            Finish::Completed { dry_run: true } => {}
        }
    }
    Ok(code)
}

#[cfg(test)]
mod tests {
    use crate::{
        adopt::Candidate,
        agents::{NativePlugin, NativeScope},
    };

    use super::*;

    #[test]
    fn inventory_failure_exits_one_even_without_a_problem_skip() {
        let mut skip = crate::adopt::Skipped::new("agent", "inventory unavailable");
        skip.problem = false;
        let mut report = ResultSet {
            skipped: vec![skip],
            inventory_error: Some(Diagnostic::problem("inventory unavailable")),
            ..ResultSet::default()
        };
        assert_eq!(
            Finish::Completed { dry_run: false }.code(&report),
            ExitCode::Failure
        );
        report.inventory_error = None;
        report.inventory_failed = true;
        assert_eq!(
            Finish::Completed { dry_run: true }.code(&report),
            ExitCode::Failure
        );
    }

    #[test]
    fn skipped_preview_rows_are_counted_without_repeating_their_keys() {
        for (named, expected) in [(false, ExitCode::Success), (true, ExitCode::Failure)] {
            let row = crate::adopt::Skipped {
                previewed: true,
                row: Some((Agent::Claude, NativeScope::User)),
                problem: named,
                ..crate::adopt::Skipped::new("demo@native", "cannot confirm the copy")
            };
            let report = ResultSet {
                skipped: vec![row],
                ..ResultSet::default()
            };
            let mut out = Vec::new();
            let code = write_outcome(
                &mut out,
                &Theme::plain(80),
                &report,
                false,
                Finish::from_completion(true, true, named),
            )
            .unwrap();
            assert_eq!(out, b"note: 1 plugin copy not adopted (reasons above)\n");
            assert_eq!(code, expected);
            out.clear();
            write_outcome(
                &mut out,
                &Theme::plain(30),
                &report,
                false,
                Finish::from_completion(true, true, named),
            )
            .unwrap();
            assert_eq!(
                out,
                b"note: 1 plugin copy not\n      adopted (reasons above)\n"
            );
        }
    }

    #[test]
    fn declined_adoption_preserves_diagnostics_and_only_named_blockers_fail() {
        use crate::adopt::Skipped;

        let mut report = ResultSet {
            warnings: vec![Diagnostic::warning("fixture warning")],
            notes: vec!["fixture note".into()],
            ..ResultSet::default()
        };
        let theme = Theme::plain(80);
        let mut out = Vec::new();
        let code = write_outcome(
            &mut out,
            &theme,
            &report,
            false,
            Finish::from_completion(false, false, false),
        )
        .unwrap();
        assert_eq!(code, ExitCode::Success);
        assert_eq!(
            out,
            b"warning: fixture warning\nnote: fixture note\nNothing changed.\n"
        );

        out.clear();
        let code = write_outcome(
            &mut out,
            &theme,
            &report,
            true,
            Finish::from_completion(false, false, false),
        )
        .unwrap();
        assert_eq!(code, ExitCode::Success);
        assert_eq!(out, b"warning: fixture warning\nnote: fixture note\n");

        report
            .skipped
            .push(Skipped::new("demo", "marketplace unavailable"));
        out.clear();
        let code = write_outcome(
            &mut out,
            &theme,
            &report,
            true,
            Finish::from_completion(false, false, true),
        )
        .unwrap();
        assert_eq!(code, ExitCode::Failure);
        assert_eq!(out, b"warning: fixture warning\nnote: fixture note\nwarning: demo\n  cause: marketplace unavailable\n");

        out.clear();
        let code = write_outcome(
            &mut out,
            &theme,
            &report,
            false,
            Finish::from_completion(false, false, false),
        )
        .unwrap();
        assert_eq!(code, ExitCode::Success);
        assert!(
            String::from_utf8(out)
                .unwrap()
                .ends_with("Nothing changed.\n")
        );
    }

    fn preview_fixture(name: &str, source: NativeSource, version: Option<&str>) -> Candidate {
        Candidate {
            agent: Agent::Codex,
            source,
            native_match: None,
            history_timed_out: false,
            native: NativePlugin {
                version: version.map(str::to_owned),
                ..crate::agents::fixture_plugin(name)
            },
        }
    }

    #[test]
    fn rehearsal_preview_lists_unchecked_reasons_only_with_verbose() {
        use crate::adopt::PreviewEdit;
        let mut plan = Plan {
            preview_rows: vec![
                preview_fixture(
                    "demo",
                    NativeSource::Https {
                        url: "https://example.org/market.json".into(),
                    },
                    Some("1.0.0"),
                ),
                preview_fixture(
                    "extra",
                    NativeSource::Local {
                        path: "plugins".into(),
                    },
                    None,
                ),
            ],
            ..Plan::default()
        };
        let rows = [
            "demo@native   Codex, user scope, installed version 1.0.0\n    source  installed from marketplace native (https://example.org/market.json)\n",
            "extra@native   Codex, user scope, installed version unknown\n    source  installed from the local folder plugins\n",
        ];
        let render = |plan: &Plan, verbose| {
            let mut out = Vec::new();
            write_preview(&mut out, plan, false, verbose, false).unwrap();
            String::from_utf8(out).unwrap()
        };
        assert_eq!(render(&plan, false), format!("{}\n{}\n", rows[0], rows[1]));
        for (row, reason) in plan.preview_rows.iter().zip([
            "the native and selected versions could not be matched",
            "the native install folder is unavailable",
        ]) {
            plan.preview_notes
                .insert(row.note_key(), PreviewEdit::Unchecked(reason));
        }
        let summary = "Local edits could not be checked for 2 plugin copies because the installed files could not be\n  compared with the source. The journal cannot restore edits to the native cache.\n";
        assert_eq!(
            render(&plan, false),
            format!(
                "{}\n{}\n{summary}Run with -v to see which copies and why.\n",
                rows[0], rows[1]
            )
        );
        assert_eq!(
            render(&plan, true),
            format!(
                "{}    note    local edits could not be checked because the native and selected versions could not be\n            matched.\n\n{}    note    local edits could not be checked because the native install folder is unavailable.\n\n{summary}",
                rows[0], rows[1],
            )
        );
    }

    #[test]
    fn rehearsal_changed_revisions_keep_both_reported_versions() {
        let locked = crate::lock::Lock::parse(&format!(
            "version = 1\n[[package]]\nname = 'demo'\nsource = 'git+https://example.org/team/demo'\nversion = '1.5.0'\ncommit = '{}'\nchecksum = 'sha256:{}'\n",
            "a".repeat(40), "0".repeat(64)
        )).unwrap().packages.remove(0);
        let mut row = preview_fixture(
            "demo",
            NativeSource::Unknown {
                why: "fixture".into(),
            },
            Some("1.4.0"),
        );
        row.native_match = Some(crate::adopt::NativeMatch {
            revision: "b".repeat(40),
            checksum: locked.checksum.clone(),
            source_caches: Default::default(),
        });
        let package = Package {
            already_declared: true,
            edit: None,
            locked,
            rows: vec![row.clone()],
            unconfirmed_tags: BTreeSet::new(),
            comparison_timed_out: false,
            ready: false,
        };
        assert_eq!(
            version_change(&row, &package).as_deref(),
            Some(
                "installed version 1.4.0 (revision bbbbbbb), selected version 1.5.0 (revision aaaaaaa)"
            )
        );
    }

    #[test]
    fn rehearsal_renders_a_blocked_preview_and_the_gate_limit() {
        let plan = Plan {
            preview_rows: vec![Candidate {
                agent: Agent::Claude,
                native_match: None,
                history_timed_out: false,
                source: NativeSource::Unknown {
                    why: "the marketplace is no longer registered".into(),
                },
                native: NativePlugin {
                    key: "demo@native".into(),
                    name: "demo".into(),
                    marketplace: "native".into(),
                    scope: NativeScope::Project,
                    project: None,
                    version: Some("1.0.0".into()),
                    enabled: true,
                    install_path: None,
                    read_from_folder: None,
                    commit: None,
                    subdir: None,
                    marketplace_source: None,
                },
            }],
            skipped: vec![crate::adopt::Skipped::new(
                "demo@native",
                "the marketplace is no longer registered",
            )],
            ..Plan::default()
        };
        let mut out = Vec::new();
        write_preview(&mut out, &plan, false, false, false).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            concat!(
                "demo@native   Claude Code, project scope, installed version 1.0.0\n",
                "    source  installed source unknown\n",
                "    note    not adopted: the marketplace is no longer registered\n",
                "\n",
                "ks checks the files and settings and validates the manifest. It cannot confirm what Claude Code\n  actually loads.\n",
            )
        );
    }

    #[test]
    fn quiet_adoption_reports_a_failed_executable_review_write() {
        let globals = Globals {
            global: true,
            json: false,
            quiet: true,
            locked: false,
            verbose: 0,
            color: crate::output::colour::ColorChoice::Never,
        };
        let mut plan = Plan {
            target_reviews: vec![crate::sync::trust::Needed::fixture(
                "demo",
                None,
                &["codex"],
                crate::lock::ApprovalKind::Mcp,
                "fixture",
                "fixture",
                crate::sync::trust::Case::NewTarget,
            )],
            ..Plan::default()
        };
        let mut stdout = Vec::new();
        let mut closed = &mut [][..];
        let error = preview_to(
            &globals,
            &mut plan,
            false,
            false,
            (false, true),
            false,
            (&mut stdout, &mut closed),
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WriteZero);
        assert!(stdout.is_empty());
    }

    #[test]
    fn rehearsal_sends_changed_interactive_rows_to_stderr_and_reports_a_write_failure() {
        let locked = crate::lock::Lock::parse(&format!(
            "version = 1\n[[package]]\nname = 'demo'\nsource = 'git+https://example.org/team/demo'\ncommit = '{}'\nchecksum = 'sha256:{}'\n",
            "a".repeat(40), "0".repeat(64)
        )).unwrap().packages.remove(0);
        let row = Candidate {
            agent: Agent::Codex,
            native_match: None,
            history_timed_out: false,
            source: NativeSource::Git {
                url: "https://example.org/team/demo".into(),
                ref_: None,
                subdir: None,
            },
            native: NativePlugin {
                key: "demo@native".into(),
                name: "demo".into(),
                marketplace: "native".into(),
                scope: NativeScope::User,
                project: None,
                version: Some("1.0.0".into()),
                enabled: true,
                install_path: None,
                read_from_folder: None,
                commit: None,
                subdir: None,
                marketplace_source: None,
            },
        };
        let mut plan = Plan {
            packages: vec![Package {
                already_declared: false,
                edit: None,
                locked: crate::lock::LockedPackage {
                    source: crate::source::SourceId::parse_git(
                        "https://github.com/example-org/upstream",
                        Some("plugins/demo"),
                    )
                    .unwrap(),
                    ..locked
                },
                rows: vec![row.clone()],
                unconfirmed_tags: BTreeSet::new(),
                comparison_timed_out: false,
                ready: false,
            }],
            preview_rows: vec![row],
            ..Plan::default()
        };
        plan.preview_notes.insert(
            plan.preview_rows[0].note_key(),
            crate::adopt::PreviewEdit::Unchecked(
                "the native cache could not be matched to source files",
            ),
        );
        for (quiet, stdout_terminal) in [(true, true), (false, false)] {
            let globals = Globals {
                global: true,
                json: false,
                quiet,
                locked: false,
                verbose: 0,
                color: crate::output::colour::ColorChoice::Never,
            };
            let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
            preview_to(
                &globals,
                &mut plan,
                false,
                false,
                (true, false),
                stdout_terminal,
                (&mut stdout, &mut stderr),
            )
            .unwrap();
            assert!(stdout.is_empty());
            assert_eq!(
                String::from_utf8(stderr).unwrap(),
                "demo@native   Codex, user scope, installed version 1.0.0, selected revision aaaaaaa\n    source  installed from marketplace native\n            selected Git source https://github.com/example-org/upstream (plugins/demo)\n    note    already in ks.toml\n\nLocal edits could not be checked for 1 plugin copy because the installed files could not be compared\n  with the source. The journal cannot restore edits to the native cache.\nRun with -v to see which copies and why.\n"
            );
            let mut closed = &mut [][..];
            let error = preview_to(
                &globals,
                &mut plan,
                false,
                false,
                (true, false),
                stdout_terminal,
                (&mut stdout, &mut closed),
            )
            .unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::WriteZero);
        }
    }

    #[test]
    fn confirmation_defaults_to_no() {
        let mut out = Vec::new();
        assert!(!confirm_from(
            &mut b"\n".as_slice(),
            &mut out,
            "Adopt 3 plugins?"
        ));
        assert_eq!(out, b"Adopt 3 plugins? [y/N] ");
        out.clear();
        assert!(confirm_from(
            &mut b"y\n".as_slice(),
            &mut out,
            "Adopt 3 plugins?"
        ));
    }

    #[test]
    fn long_preview_values_wrap_without_losing_path_components() {
        let first = "a".repeat(56);
        let last = "b".repeat(55);
        let mut out = Vec::new();
        preview_line(
            &mut out,
            "",
            &format!("{first}@{last}   Claude Code, user scope, 1.0.0"),
        )
        .unwrap();
        preview_line(
            &mut out,
            "    source  ",
            &format!("https://example.test/{first}/{last}/marketplace.json"),
        )
        .unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            format!(
                "{first}@\n    {last}   Claude Code, user scope, 1.0.0\n    source  https://example.test/{first}/\n            {last}/marketplace.json\n"
            )
        );
    }
}
