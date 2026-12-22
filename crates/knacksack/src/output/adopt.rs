//! Render adoption previews, prompts and outcomes.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    io::{self, BufRead, Write},
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use serde_json::json;

use crate::{
    ExitCode, Globals,
    adopt::{Candidate, CodeChange, Confirmation, Package, Plan, ResultSet, revisions_match},
    agents::{Agent, NativeSource},
    manifest::MarketplaceLocation,
    sync::trust::{Answer, Needed, PartKey, write_adoption_review, write_review_lines},
};

use super::{
    diagnostic::Diagnostic,
    prompt::{self, Choice, Question, Symbols},
    sanitize,
    screen::{
        self,
        driver::{self, PickerView, QuestionView, RunError, ScreenModel},
        layout::{KeyHints, Section},
        session::{StderrTerminal, Terminal},
        summary::{SummaryInput, write_summary},
    },
    sync::{self, GroupPicker, LinePicker, PickRow},
    theme::Theme,
    width::wrap,
};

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
        (confirming, show_target_reviews, false),
        (&mut io::stdout().lock(), &mut io::stderr().lock()),
    )
}

fn preview_to(
    globals: &Globals,
    plan: &mut Plan,
    dry_run: bool,
    remove_project_scope: bool,
    (confirming, show_target_reviews, boxed_group): (bool, bool, bool),
    (stdout, stderr): (&mut impl Write, &mut impl Write),
) -> io::Result<()> {
    if globals.quiet && confirming && plan.packages.is_empty() {
        return Ok(());
    }
    if let Some(note) = &plan.inventory_note {
        writeln!(stderr, "note: {}", sanitize::text(note))?;
    }
    if (globals.json || globals.quiet) && !dry_run && !confirming {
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
    let verbose = globals.verbose > 0;
    let (mut out, theme): (&mut dyn Write, _) = if globals.json || confirming {
        (stderr, Theme::for_stderr(globals))
    } else {
        (stdout, Theme::for_stdout(globals))
    };
    let shown = if confirming {
        let shown = if boxed_group {
            compact_shown(plan)
        } else {
            write_compact_preview(&mut out, &theme, plan, globals.global)?;
            compact_shown(plan)
        };
        if verbose {
            writeln!(out)?;
            write_preview(out, plan, remove_project_scope, verbose, dry_run)?
        } else {
            let unchecked = plan
                .preview_notes
                .values()
                .filter(|note| matches!(note, crate::adopt::PreviewEdit::Unchecked(_)))
                .count();
            if unchecked > 0 {
                writeln!(out)?;
            }
            write_unchecked(out, theme.width, unchecked, false)?;
            shown
        }
    } else {
        write_preview(out, plan, remove_project_scope, verbose, dry_run)?
    };
    if show_target_reviews {
        write_target_reviews(&mut out, &theme, plan, globals.verbose > 0)?;
    }
    for index in shown {
        plan.skipped[index].previewed = true;
    }
    Ok(())
}

fn write_compact_preview(
    out: &mut impl Write,
    theme: &Theme,
    plan: &Plan,
    global: bool,
) -> io::Result<()> {
    write_compact_body(out, theme, plan, global, true)
}

fn write_compact_body(
    out: &mut impl Write,
    theme: &Theme,
    plan: &Plan,
    global: bool,
    inline_heading: bool,
) -> io::Result<()> {
    let agents = plan
        .preview_rows
        .iter()
        .map(|row| row.agent.display_name())
        .collect();
    let scope = if global {
        "user scope"
    } else {
        "project scope"
    };
    let context = if plan.preview_rows.is_empty() {
        scope.into()
    } else {
        format!("{}, {scope}", agent_names(&agents))
    };
    if inline_heading {
        write!(out, "{}  ", theme.paint(Theme::bold(), "Adopt into ks"))?;
    }
    writeln!(out, "{}\n", theme.paint(Theme::dim(), &context))?;
    let matching = plan.packages.len() - plan.code_changes.len();
    let leave = plan.skipped.len();
    let count_width = matching
        .max(leave)
        .max(plan.code_changes.len())
        .to_string()
        .len();
    let mut row = |name: &str, style, count, detail: &str| -> io::Result<()> {
        let label = theme.paint(style, name);
        let indent = " ".repeat(5 - name.len());
        let detail_indent = " ".repeat(10 + count_width);
        let mut lines = wrap(detail, theme.width, &detail_indent, &detail_indent).into_iter();
        if let Some(first) = lines.next() {
            writeln!(
                out,
                "  {label}{indent}  {count:>count_width$}  {}",
                first.trim_start()
            )?;
        }
        for line in lines {
            writeln!(out, "{line}")?;
        }
        Ok(())
    };
    row(
        "adopt",
        Theme::verb(),
        matching,
        "match what is installed now",
    )?;
    if !plan.code_changes.is_empty() {
        let names = plan
            .code_changes
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        row(
            "ask",
            Theme::warning(),
            plan.code_changes.len(),
            &format!("may run different code: {names}"),
        )?;
    }
    row(
        "leave",
        Theme::dim(),
        leave,
        "not adoptable, left as they are",
    )?;
    let total = plan.packages.len() + leave;
    let scope_flag = if global { " -g" } else { "" };
    if total > 0 {
        writeln!(
            out,
            "\n  {}",
            theme.paint(
                Theme::dim(),
                &format!("Names of all {total}: ks adopt{scope_flag} --dry-run -v"),
            )
        )?;
    }
    Ok(())
}

fn compact_shown(plan: &Plan) -> BTreeSet<usize> {
    plan.skipped
        .iter()
        .enumerate()
        .filter_map(|(index, skip)| {
            (skip.row.is_some()
                && !crate::adopt::marketplace_unreachable(&skip.reason)
                && !skip.reason.contains(['\r', '\n']))
            .then_some(index)
        })
        .collect()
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
    let key_width = blocks
        .iter()
        .map(|group| sanitize::text(group.block.key).width())
        .max()
        .unwrap_or(0)
        .min(35);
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
        if dry_run && verbose {
            let key = sanitize::text(block.key);
            let padding = " ".repeat(key_width.saturating_sub(key.width()));
            preview_line(
                out,
                "",
                &format!("{key}{padding}{detail}   {}", block.source),
            )?;
        } else {
            preview_line(out, "", &format!("{}{detail}", block.key))?;
            preview_line(out, "    source  ", &block.source)?;
        }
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
    write_unchecked(out, 100, unchecked, verbose)?;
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

fn write_unchecked(
    out: &mut (impl Write + ?Sized),
    width: usize,
    unchecked: usize,
    verbose: bool,
) -> io::Result<()> {
    if unchecked > 0 {
        let copies = if unchecked == 1 {
            "plugin copy"
        } else {
            "plugin copies"
        };
        let summary = format!(
            "Local edits could not be checked for {unchecked} {copies} because the installed files could not be compared with the source. The journal cannot restore edits to the native cache."
        );
        for line in wrap(&summary, width, "", "  ") {
            writeln!(out, "{line}")?;
        }
        if !verbose {
            writeln!(out, "Run with -v to see which copies and why.")?;
        }
    }
    Ok(())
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
    package
        .rows
        .iter()
        .find(|candidate| candidate.note_key() == row.note_key())
        .and_then(Candidate::installed_revision)
}

fn version_change(row: &Candidate, package: &Package) -> Option<String> {
    use crate::agents::version_label;

    let selected_revision = package.locked.commit.as_deref();
    let installed_revision = installed_revision(row, package);
    let same_revision = installed_revision
        .zip(selected_revision)
        .is_some_and(|(from, to)| revisions_match(from, to));
    let installed_version = row.native.reported_version();
    let selected_version = package.locked.version.as_ref().map(ToString::to_string);
    let version_changed = row.agent != Agent::Codex
        && !package.comparison_timed_out
        && selected_version.is_some()
        && installed_version != selected_version.as_deref();
    if !version_changed && (selected_revision.is_none() || same_revision) {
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

pub(crate) fn confirm_selection(
    globals: &Globals,
    plan: &mut Plan,
    reviews: &BTreeMap<String, Vec<Needed>>,
    remove_project_scope: bool,
    show_target_reviews: bool,
) -> io::Result<Option<BTreeSet<String>>> {
    let (theme, colour) = Theme::stderr_with_stream_colour(globals);
    let symbols = Symbols::from_process().with_keypress(prompt::keypress_available(true, true));
    let rows = matching_rows(plan);
    let mut stderr = anstream::AutoStream::new(io::stderr(), colour);
    let boxed = if !rows.is_empty() && screen::available(globals, symbols) {
        confirm_group_screen(
            &mut StderrTerminal,
            &mut stderr,
            &theme,
            plan,
            globals.global,
            symbols,
        )
    } else {
        ScreenSelection::Fallback
    };
    let preview = preview_to(
        globals,
        plan,
        false,
        remove_project_scope,
        (
            true,
            show_target_reviews,
            !matches!(boxed, ScreenSelection::Fallback),
        ),
        (&mut io::stdout().lock(), &mut stderr),
    );
    if let Err(error) = preview
        && boxed != ScreenSelection::Declined
    {
        return Err(error);
    }
    let io = RefCell::new((io::stdin().lock(), stderr));
    let accepted = match boxed {
        ScreenSelection::Declined => return Ok(None),
        ScreenSelection::Selected(names) => Some(names),
        ScreenSelection::Fallback => {
            let picker = LinePicker {
                io: &io,
                theme: &theme,
            };
            select_group(&io, &theme, &rows, &picker, symbols)?
        }
    };
    let Some(accepted) = accepted else {
        return Ok(None);
    };
    select_changed(
        &io,
        &theme,
        plan,
        reviews,
        globals.verbose > 0,
        symbols,
        accepted,
    )
}

#[cfg(test)]
fn select_from(
    io: &RefCell<(impl BufRead, impl Write)>,
    theme: &Theme,
    plan: &Plan,
    reviews: &BTreeMap<String, Vec<Needed>>,
    picker: &dyn GroupPicker,
    verbose: bool,
    symbols: Symbols,
) -> io::Result<Option<BTreeSet<String>>> {
    let rows = matching_rows(plan);
    let Some(accepted) = select_group(io, theme, &rows, picker, symbols)? else {
        return Ok(None);
    };
    select_changed(io, theme, plan, reviews, verbose, symbols, accepted)
}

fn matching_rows(plan: &Plan) -> Vec<PickRow> {
    plan.packages
        .iter()
        .filter(|package| !plan.code_changes.contains_key(&package.locked.name))
        .map(|package| {
            let name = package.locked.name.clone();
            PickRow {
                key: PartKey {
                    package: name.clone(),
                    selector: String::new(),
                },
                name,
                description: package
                    .locked
                    .version
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_default(),
                removes: String::new(),
                is_path: false,
                capability_first: false,
            }
        })
        .collect()
}

fn matching_names<'a>(rows: &'a [PickRow], checked: &[bool]) -> Vec<&'a str> {
    rows.iter()
        .zip(checked)
        .filter_map(|(row, &checked)| checked.then_some(row.name.as_str()))
        .collect()
}

fn matching_text(names: &[&str]) -> (String, String) {
    let subject = if names.len() == 1 {
        "this package".into()
    } else {
        format!("these {} packages", names.len())
    };
    (
        format!(
            "Adopt {subject}: {}, whose code matches what runs now?",
            names.join(", ")
        ),
        format!("Adopt {subject}?"),
    )
}

fn matching_question(text: &str) -> Question<'_> {
    Question {
        text,
        yes: "yes, adopt them",
        no: "no, adopt nothing",
        choose: Some("choose plugins to leave out"),
    }
}

struct AdoptReview<'a> {
    theme: &'a Theme,
    plan: &'a Plan,
    global: bool,
    rows: Vec<PickRow>,
}

impl ScreenModel for AdoptReview<'_> {
    fn sections(&self, inner: usize, _: bool) -> Vec<Section> {
        let theme = Theme {
            width: inner,
            ..*self.theme
        };
        let mut bytes = Vec::new();
        write_compact_body(&mut bytes, &theme, self.plan, self.global, false)
            .expect("writing the preview to a Vec cannot fail");
        vec![Section {
            title: "Adopt into ks".into(),
            lines: screen::lines(bytes),
        }]
    }

    fn question(&self, inner: usize, checked: &[bool]) -> QuestionView<'_> {
        let theme = Theme {
            width: inner,
            ..*self.theme
        };
        let (text, _) = matching_text(&matching_names(&self.rows, checked));
        screen::question_view(
            &theme,
            &matching_question(&text),
            &self.left_out_labels(checked),
            KeyHints {
                wide: "↑↓ j k scroll   y yes   n no   c choose plugins   Ctrl-C cancel",
                mid: "↑↓ scroll   PgUp/PgDn page   y n c   Ctrl-C cancel",
                narrow: "↑↓ scroll   y yes   n no   c choose",
            },
        )
    }

    fn picker_title(&self) -> String {
        "Choose what to install from these plugins".into()
    }

    fn picker_lines(&self, inner: usize, checked: &[bool], focus: usize) -> PickerView {
        super::selector::picker_lines(
            Theme {
                width: inner,
                ..*self.theme
            },
            &self.rows,
            checked,
            focus,
        )
        .expect("writing picker rows to a Vec cannot fail")
    }

    fn picker_rows(&self) -> usize {
        self.rows.len()
    }

    fn left_out_labels(&self, checked: &[bool]) -> Vec<String> {
        self.rows
            .iter()
            .zip(checked)
            .filter(|(_, checked)| !**checked)
            .map(|(row, _)| row.name.clone())
            .collect()
    }
}

#[derive(Debug, PartialEq, Eq)]
enum ScreenSelection {
    Fallback,
    Declined,
    Selected(BTreeSet<String>),
}

fn confirm_group_screen(
    terminal: &mut impl Terminal,
    out: &mut impl Write,
    theme: &Theme,
    plan: &Plan,
    global: bool,
    symbols: Symbols,
) -> ScreenSelection {
    let model = AdoptReview {
        theme,
        plan,
        global,
        rows: matching_rows(plan),
    };
    let outcome = match driver::run(terminal, theme, &model, true) {
        Ok(outcome) => outcome,
        Err(RunError::BeforeFrame) => return ScreenSelection::Fallback,
        Err(RunError::DuringReview(_error)) => return ScreenSelection::Declined,
    };
    let names = matching_names(&model.rows, &outcome.checked);
    let (text, summary) = matching_text(&names);
    let question = matching_question(&text);
    let answer_word = match outcome.answer {
        driver::Answer::Yes => question.yes,
        driver::Answer::No => question.no,
        driver::Answer::NothingSelected => "no",
    };
    let names: Vec<_> = names.into_iter().map(str::to_owned).collect();
    let scope = if global { " -g" } else { "" };
    let written = (|| {
        if outcome.answer == driver::Answer::NothingSelected {
            writeln!(out, "Nothing selected.")?;
        }
        write_summary(
            out,
            theme,
            &SummaryInput {
                answered_text: answered_text(theme, &text, answer_word, &summary),
                answer_word,
                answer: outcome.answer,
                approved: names.clone(),
                left_out: model.left_out_labels(&outcome.checked),
                pointer: Some(format!("ks adopt{scope} --dry-run -v")),
            },
            symbols,
        )?;
        out.flush()
    })();
    if written.is_err() {
        return ScreenSelection::Declined;
    }
    match outcome.answer {
        driver::Answer::Yes => ScreenSelection::Selected(names.into_iter().collect()),
        driver::Answer::No => ScreenSelection::Declined,
        driver::Answer::NothingSelected => ScreenSelection::Selected(BTreeSet::new()),
    }
}

fn select_group(
    io: &RefCell<(impl BufRead, impl Write)>,
    theme: &Theme,
    rows: &[PickRow],
    picker: &dyn GroupPicker,
    symbols: Symbols,
) -> io::Result<Option<BTreeSet<String>>> {
    let mut checked = vec![true; rows.len()];

    loop {
        let names = matching_names(rows, &checked);
        if names.is_empty() {
            return Ok(Some(BTreeSet::new()));
        }
        let (text, summary) = matching_text(&names);
        let question = matching_question(&text);
        match ask(io, theme, &question, &summary, symbols)? {
            Some(Choice::Yes) => return Ok(Some(names.into_iter().map(str::to_owned).collect())),
            Some(Choice::Choose) => {
                let Some(selection) =
                    crate::progress::wait_for_answer(|| picker.pick(rows, &checked))
                else {
                    return Ok(None);
                };
                checked = selection;
            }
            Some(Choice::No) | None => return Ok(None),
        }
    }
}

fn select_changed(
    io: &RefCell<(impl BufRead, impl Write)>,
    theme: &Theme,
    plan: &Plan,
    reviews: &BTreeMap<String, Vec<Needed>>,
    verbose: bool,
    symbols: Symbols,
    mut accepted: BTreeSet<String>,
) -> io::Result<Option<BTreeSet<String>>> {
    for package in &plan.packages {
        let name = &package.locked.name;
        let Some(change) = plan.code_changes.get(name) else {
            continue;
        };
        let parts = reviews.get(name).map_or(&[][..], Vec::as_slice);
        write_changed_review(
            &mut io.borrow_mut().1,
            theme,
            package,
            *change,
            parts,
            verbose,
        )?;
        let text = format!("Let {name} run this code?");
        let question = Question {
            text: &text,
            yes: "yes, adopt it",
            no: "no, leave it as it is",
            choose: None,
        };
        match ask(io, theme, &question, &text, symbols)? {
            Some(Choice::Yes) => {
                accepted.insert(name.clone());
            }
            Some(Choice::No) => {}
            _ => return Ok(None),
        }
    }
    Ok(Some(accepted))
}

fn ask(
    io: &RefCell<(impl BufRead, impl Write)>,
    theme: &Theme,
    question: &Question<'_>,
    summary: &str,
    symbols: Symbols,
) -> io::Result<Option<Choice>> {
    let (input, out) = &mut *io.borrow_mut();
    writeln!(out)?;
    let choice = prompt::ask_choice(
        input,
        out,
        symbols.keypress,
        question.choose.is_some(),
        |block| prompt::write_question(block, theme, question),
    )?;
    if let Some(choice) = choice {
        let answer = match choice {
            Choice::Yes => question.yes,
            Choice::No => question.no,
            Choice::Choose => question.choose.expect("choose is enabled"),
        };
        let text = answered_text(theme, question.text, answer, summary);
        prompt::write_answered(out, theme, text, answer, symbols)?;
    }
    Ok(choice)
}

fn answered_text<'a>(theme: &Theme, text: &'a str, answer: &str, summary: &'a str) -> &'a str {
    if text.width() + answer.width() < theme.width {
        text
    } else {
        summary
    }
}

fn write_changed_review(
    out: &mut impl Write,
    theme: &Theme,
    package: &Package,
    change: CodeChange,
    parts: &[Needed],
    verbose: bool,
) -> io::Result<()> {
    let name = theme.paint(Theme::bold(), &sanitize::text(&package.locked.name));
    let version = package
        .locked
        .version
        .as_ref()
        .map_or(String::new(), |version| format!(" {version}"));
    let label = theme.paint(Theme::warning(), "may run different code");
    writeln!(out, "\n{name}{version}   {label}")?;
    let source = sync::review_field(package.locked.source.as_str());
    let marketplace = package.locked.via.as_deref().map(sync::review_field);
    let styled_source = theme.paint(Theme::path(), &source);
    if let Some(via) = &marketplace {
        let separator = if "  from , through ".len() + source.width() + via.width() <= theme.width {
            ", through "
        } else {
            ",\n    through "
        };
        let styled_via = theme.paint(Theme::path(), via);
        writeln!(out, "  from {styled_source}{separator}{styled_via}")?;
    } else {
        writeln!(out, "  from {styled_source}")?;
    }
    let agents = review_agents(package, parts);
    writeln!(out, "  for {}", agent_names(&agents))?;
    let reason = match change {
        CodeChange::DisabledNative => "A native copy is disabled.",
        CodeChange::UnknownNativeHookTrust => {
            "The Codex native inventory does not report hook trust."
        }
        CodeChange::UnknownRevision => "Installed revision unknown.",
        CodeChange::DifferentRevision => {
            "The installed revision differs from the selected revision."
        }
        CodeChange::DifferentParts => {
            "The executable parts in the native copy differ from the selected files."
        }
        CodeChange::UncheckedParts => {
            "The executable parts in the native copy could not be checked."
        }
        CodeChange::TimedOut => "The source history check timed out. ks uses the source tip.",
    };
    let selected = package
        .locked
        .commit
        .as_deref()
        .map(crate::agents::short_revision);
    let detail = match (selected, marketplace.as_deref()) {
        (Some(rev), Some(via)) => format!("{reason} ks takes {rev} from {via}."),
        (Some(rev), None) => format!("{reason} ks selects {rev}."),
        (None, _) => reason.into(),
    };
    for line in wrap(&sanitize::text(&detail), theme.width, "  ", "  ") {
        writeln!(out, "{line}")?;
    }
    if parts.is_empty() {
        writeln!(
            out,
            "\nThe selected plugin adds no executable parts for these agents."
        )
    } else {
        writeln!(out)?;
        write_adoption_review(out, theme, parts, verbose)
    }
}

fn review_agents(package: &Package, parts: &[Needed]) -> BTreeSet<&'static str> {
    if parts.is_empty() {
        return package
            .rows
            .iter()
            .map(|row| row.agent.display_name())
            .collect();
    }
    let mut agents = BTreeSet::new();
    for mut part in parts.iter().cloned() {
        part.retain_agents(|agent| {
            if let Some(agent) = [Agent::Claude, Agent::Codex]
                .into_iter()
                .find(|target| target.as_str() == agent)
            {
                agents.insert(agent.display_name());
            }
            true
        });
    }
    agents
}

pub(crate) fn can_confirm(globals: &Globals) -> bool {
    sync::can_confirm(globals)
}

pub(crate) fn confirm(globals: &Globals, message: &str) -> Answer {
    if !can_confirm(globals) {
        return Answer::Unavailable;
    }
    let (theme, colour) = Theme::stderr_with_stream_colour(globals);
    let mut stderr = anstream::AutoStream::new(io::stderr().lock(), colour);
    if confirm_from(
        &mut io::stdin().lock(),
        &mut stderr,
        &theme,
        Symbols::from_process().with_keypress(prompt::keypress_available(true, true)),
        message,
    ) {
        Answer::Accepted
    } else {
        Answer::Declined
    }
}

fn confirm_from(
    input: &mut impl BufRead,
    output: &mut impl Write,
    theme: &Theme,
    symbols: Symbols,
    message: &str,
) -> bool {
    let question = Question {
        text: message,
        yes: "yes, continue",
        no: "no, change nothing",
        choose: None,
    };
    let Ok(choice) = prompt::ask_choice(input, output, symbols.keypress, false, |block| {
        prompt::write_question(block, theme, &question)
    }) else {
        return false;
    };
    let accepted = choice == Some(Choice::Yes);
    let answer = if accepted { "yes" } else { "no" };
    let _ = prompt::write_answered(output, theme, message, answer, symbols);
    accepted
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
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};

    use crate::{
        adopt::Candidate,
        agents::{NativePlugin, NativeScope},
    };

    use super::*;

    #[test]
    fn clearing_every_adoption_choice_prints_the_declined_question() {
        let (selection, summary) = scripted_group_review(
            &[
                KeyCode::Char('c'),
                KeyCode::Char(' '),
                KeyCode::Down,
                KeyCode::Char(' '),
                KeyCode::Enter,
            ],
            false,
        );
        assert_eq!(selection, ScreenSelection::Selected(BTreeSet::new()));
        assert_eq!(
            summary,
            "Nothing selected.\n✔ Adopt these 2 packages: demo, notes, whose code matches what runs now? · no\n"
        );
    }

    #[test]
    fn boxed_adoption_declines_after_a_terminal_read_or_write_error() {
        for fail_draw in [false, true] {
            let (selection, summary) = scripted_group_review(&[], fail_draw);
            assert_eq!(selection, ScreenSelection::Declined);
            assert!(summary.is_empty());
        }
    }

    fn scripted_group_review(keys: &[KeyCode], fail_draw: bool) -> (ScreenSelection, String) {
        use crate::output::screen::test_terminal::FakeTerminal;
        let plan = Plan {
            packages: vec![package_fixture("demo"), package_fixture("notes")],
            ..Plan::default()
        };
        let mut terminal = FakeTerminal::new(
            (100, 24),
            keys.iter()
                .map(|&key| Event::Key(KeyEvent::new(key, KeyModifiers::NONE))),
        );
        terminal.fail_draw = fail_draw;
        let mut out = Vec::new();
        let selection = confirm_group_screen(
            &mut terminal,
            &mut out,
            &Theme::plain(100),
            &plan,
            false,
            Symbols::detect(&|name| match name {
                "TERM" => Some("xterm".into()),
                "LANG" => Some("C.UTF-8".into()),
                _ => None,
            }),
        );
        (selection, String::from_utf8(out).unwrap())
    }

    #[test]
    fn boxed_adoption_shows_the_preview_and_confirms_the_remaining_names() {
        use crate::output::screen::test_terminal::FakeTerminal;

        let demo = package_fixture("demo");
        let notes = package_fixture("notes");
        let plan = Plan {
            preview_rows: [demo.rows.clone(), notes.rows.clone()].concat(),
            packages: vec![demo, notes],
            ..Plan::default()
        };
        let mut terminal = FakeTerminal::new(
            (100, 24),
            [
                KeyCode::Char('c'),
                KeyCode::Down,
                KeyCode::Char(' '),
                KeyCode::Enter,
                KeyCode::Char('y'),
            ]
            .map(|key| Event::Key(KeyEvent::new(key, KeyModifiers::NONE))),
        );
        let mut out = Vec::new();
        let selection = confirm_group_screen(
            &mut terminal,
            &mut out,
            &Theme::plain(100),
            &plan,
            false,
            Symbols::detect(&|_| None),
        );
        assert_eq!(
            selection,
            ScreenSelection::Selected(BTreeSet::from(["demo".into()]))
        );
        let frames = String::from_utf8(terminal.writes.lock().unwrap().concat()).unwrap();
        assert!(frames.contains("╭─ Adopt into ks "));
        assert!(frames.contains("Codex, project scope"));
        assert!(frames.contains("  adopt  2  match what is installed now"));
        assert!(frames.contains("  leave  0  not adoptable, left as they are"));
        assert!(frames.contains("Names of all 2: ks adopt --dry-run -v"));
        assert!(frames.contains("c choose plugins"));
        assert!(frames.contains("Adopt this package: demo, whose code matches what runs now?"));
        let summary = String::from_utf8(out).unwrap();
        assert!(summary.contains("  approved  demo\n"));
        assert!(summary.contains("  left out  notes\n"));
        assert!(summary.ends_with("  Full review again: ks adopt --dry-run -v\n"));
        assert!(!summary.contains("Adopt into ks"));
    }

    fn package_fixture(name: &str) -> Package {
        let locked = crate::lock::Lock::parse(&format!(
            "version = 1\n[[package]]\nname = '{name}'\nsource = 'git+https://example.org/team/{name}'\nversion = '7.1.0'\ncommit = '{}'\nchecksum = 'sha256:{}'\n",
            "a".repeat(40), "0".repeat(64)
        )).unwrap().packages.remove(0);
        let row = preview_fixture(
            name,
            NativeSource::Unknown {
                why: "fixture".into(),
            },
            Some("7.1.0"),
        );
        Package {
            locked,
            rows: vec![row],
            already_declared: false,
            edit: None,
            unconfirmed_tags: BTreeSet::new(),
            comparison_timed_out: false,
            ready: false,
        }
    }

    #[test]
    fn compact_preview_has_exact_rows_in_colour_and_plain() {
        let package = package_fixture("demo");
        let mut plan = Plan {
            preview_rows: package.rows.clone(),
            packages: vec![package],
            skipped: (0..8)
                .map(|_| crate::adopt::Skipped::new("unused", "fixture"))
                .collect(),
            ..Plan::default()
        };
        for width in [80, 100] {
            let plain = concat!(
                "Adopt into ks  Codex, user scope\n\n",
                "  adopt  1  match what is installed now\n",
                "  leave  8  not adoptable, left as they are\n\n",
                "  Names of all 9: ks adopt -g --dry-run -v\n",
            );
            let coloured = concat!(
                "\x1b[1mAdopt into ks\x1b[0m  \x1b[2mCodex, user scope\x1b[0m\n\n",
                "  \x1b[1m\x1b[32madopt\x1b[0m  1  match what is installed now\n",
                "  \x1b[2mleave\x1b[0m  8  not adoptable, left as they are\n\n",
                "  \x1b[2mNames of all 9: ks adopt -g --dry-run -v\x1b[0m\n",
            );
            for (theme, expected) in [
                (Theme::plain(width), plain),
                (Theme::coloured(width), coloured),
            ] {
                let mut out = Vec::new();
                write_compact_preview(&mut out, &theme, &plan, true).unwrap();
                assert_eq!(String::from_utf8(out).unwrap(), expected);
            }
        }
        plan.code_changes
            .insert("demo".into(), CodeChange::UnknownRevision);
        let mut out = Vec::new();
        write_compact_preview(&mut out, &Theme::plain(80), &plan, true).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            concat!(
                "Adopt into ks  Codex, user scope\n\n",
                "  adopt  0  match what is installed now\n",
                "  ask    1  may run different code: demo\n",
                "  leave  8  not adoptable, left as they are\n\n",
                "  Names of all 9: ks adopt -g --dry-run -v\n",
            )
        );
        plan.code_changes.clear();
        plan.packages.clear();
        let mut out = Vec::new();
        write_compact_preview(&mut out, &Theme::plain(80), &plan, true).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            concat!(
                "Adopt into ks  Codex, user scope\n\n",
                "  adopt  0  match what is installed now\n",
                "  leave  8  not adoptable, left as they are\n\n",
                "  Names of all 8: ks adopt -g --dry-run -v\n",
            )
        );
    }

    #[test]
    fn an_unavailable_inventory_only_shows_installed_details() {
        let package = package_fixture("available");
        let plan = Plan {
            preview_rows: package.rows.clone(),
            packages: vec![package],
            inventory_failed: vec![(
                Agent::Claude,
                crate::adopt::Skipped::new("claude", "inventory unavailable"),
            )],
            ..Plan::default()
        };
        let mut out = Vec::new();
        write_preview(&mut out, &plan, false, false, false).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            concat!(
                "available@native   Codex, user scope, installed version 7.1.0\n",
                "    source  installed source unknown\n\n",
            )
        );
    }

    #[test]
    fn choosing_packages_lists_only_the_matching_rows_with_versions() {
        let mut plan = Plan {
            packages: ["keep", "omit", "changed"].map(package_fixture).into(),
            ..Plan::default()
        };
        plan.code_changes
            .insert("changed".into(), CodeChange::DifferentParts);
        let theme = Theme::plain(80);
        let io = RefCell::new((b"c\nn\ny\ny\nn\n".as_slice(), Vec::new()));
        let picker = LinePicker {
            io: &io,
            theme: &theme,
        };
        let accepted = select_from(
            &io,
            &theme,
            &plan,
            &BTreeMap::new(),
            &picker,
            false,
            Symbols::detect(&|_| None),
        )
        .unwrap()
        .unwrap();
        assert_eq!(accepted, BTreeSet::from(["keep".into()]));
        let (_, output) = io.into_inner();
        let transcript = String::from_utf8(output).unwrap();
        assert!(transcript.contains("keep, 7.1.0\n  Leave out? [y/N] "));
        assert!(transcript.contains("omit, 7.1.0\n  Leave out? [y/N] "));
        assert!(!transcript.contains("changed, 7.1.0\n  Leave out? [y/N] "));
        assert!(
            transcript.contains("? Adopt this package: keep, whose code matches what runs now?")
        );
        assert!(transcript.contains("? Let changed run this code?"));
    }

    #[test]
    fn the_matching_question_and_each_changed_code_question_take_separate_answers() {
        let matching = package_fixture("matching");
        let mut plan = Plan {
            preview_rows: matching.rows.clone(),
            packages: vec![matching],
            ..Plan::default()
        };
        for (name, change) in [
            ("first", CodeChange::UnknownRevision),
            ("second", CodeChange::DifferentParts),
        ] {
            let package = package_fixture(name);
            plan.preview_rows.extend(package.rows.clone());
            plan.packages.push(package);
            plan.code_changes.insert(name.into(), change);
        }
        let count_summary = concat!(
            "Adopt into ks  Codex, user scope\n\n",
            "  adopt  1  match what is installed now\n",
            "  ask    2  may run different code: first, second\n",
            "  leave  0  not adoptable, left as they are\n\n",
            "  Names of all 3: ks adopt -g --dry-run -v\n",
        );
        for width in [80, 100] {
            let theme = Theme::plain(width);
            let mut summary = Vec::new();
            write_compact_preview(&mut summary, &theme, &plan, true).unwrap();
            assert_eq!(String::from_utf8(summary).unwrap(), count_summary);

            let io = RefCell::new((b"y\ny\n\n".as_slice(), Vec::new()));
            let picker = LinePicker {
                io: &io,
                theme: &theme,
            };
            let accepted = select_from(
                &io,
                &theme,
                &plan,
                &BTreeMap::new(),
                &picker,
                false,
                Symbols::detect(&|_| None),
            )
            .unwrap()
            .unwrap();
            assert_eq!(
                accepted,
                BTreeSet::from(["first".into(), "matching".into()])
            );
            let (_, output) = io.into_inner();
            let transcript = String::from_utf8(output).unwrap();
            let second_reason = if width == 80 {
                "  The executable parts in the native copy differ from the selected files. ks\n  selects aaaaaaa.\n"
            } else {
                "  The executable parts in the native copy differ from the selected files. ks selects aaaaaaa.\n"
            };
            assert_eq!(
                transcript,
                format!(
                    concat!(
                        "\n? Adopt this package: matching, whose code matches what runs now?\n",
                        "  y  yes, adopt them\n",
                        "  n  no, adopt nothing (default, same as Enter)\n",
                        "  c  choose plugins to leave out\n",
                        "Adopt this package: matching, whose code matches what runs now? yes, adopt them\n",
                        "\nfirst 7.1.0   may run different code\n",
                        "  from git+https://example.org/team/first\n",
                        "  for Codex\n",
                        "  Installed revision unknown. ks selects aaaaaaa.\n",
                        "\nThe selected plugin adds no executable parts for these agents.\n",
                        "\n? Let first run this code?\n",
                        "  y  yes, adopt it\n",
                        "  n  no, leave it as it is (default, same as Enter)\n",
                        "Let first run this code? yes, adopt it\n",
                        "\nsecond 7.1.0   may run different code\n",
                        "  from git+https://example.org/team/second\n",
                        "  for Codex\n",
                        "{}",
                        "\nThe selected plugin adds no executable parts for these agents.\n",
                        "\n? Let second run this code?\n",
                        "  y  yes, adopt it\n",
                        "  n  no, leave it as it is (default, same as Enter)\n",
                        "Let second run this code? no, leave it as it is\n",
                    ),
                    second_reason
                )
            );
        }
    }

    #[test]
    fn matching_question_names_each_package_and_wraps_whole_names() {
        let plan = Plan {
            packages: ["alpha-package", "bravo-package", "charlie-package"]
                .map(package_fixture)
                .into(),
            ..Plan::default()
        };
        let theme = Theme::plain(40);
        let io = RefCell::new((b"y\n".as_slice(), Vec::new()));
        let picker = LinePicker {
            io: &io,
            theme: &theme,
        };
        let selected = select_from(
            &io,
            &theme,
            &plan,
            &BTreeMap::new(),
            &picker,
            false,
            Symbols::detect(&|_| None),
        )
        .unwrap()
        .unwrap();
        assert_eq!(selected.len(), 3);
        let (_, output) = io.into_inner();
        let transcript = String::from_utf8(output).unwrap();
        assert!(transcript.starts_with(concat!(
            "\n? Adopt these 3 packages: alpha-package,\n",
            "  bravo-package, charlie-package, whose\n",
            "  code matches what runs now?\n",
        )));
        assert!(transcript.ends_with("Adopt these 3 packages? yes, adopt them\n"));
    }

    #[test]
    fn changed_review_shows_source_marketplace_and_targets() {
        let mut package = package_fixture("demo");
        package.locked.via = Some("marketplace-name".into());
        let mut out = Vec::new();
        write_changed_review(
            &mut out,
            &Theme::plain(100),
            &package,
            CodeChange::UnknownRevision,
            &[],
            false,
        )
        .unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            concat!(
                "\ndemo 7.1.0   may run different code\n",
                "  from git+https://example.org/team/demo, through marketplace-name\n",
                "  for Codex\n",
                "  Installed revision unknown. ks takes aaaaaaa from marketplace-name.\n",
                "\nThe selected plugin adds no executable parts for these agents.\n",
            )
        );
    }

    #[test]
    fn version_change_shows_a_one_digit_native_revision() {
        let mut package = package_fixture("demo");
        package.rows[0].agent = Agent::Claude;
        package.rows[0].native.commit = Some("a".into());
        let row = &package.rows[0];
        assert_eq!(
            version_change(row, &package).as_deref(),
            Some("installed version 7.1.0 (revision a), selected version 7.1.0 (revision aaaaaaa)")
        );
    }

    #[test]
    fn quiet_interactive_adoption_shows_no_preview_without_packages() {
        let globals = Globals {
            global: true,
            json: false,
            quiet: true,
            locked: false,
            verbose: 1,
            no_sandbox: false,
            color: crate::output::colour::ColorChoice::Never,
        };
        let mut out = Vec::new();
        let mut err = Vec::new();
        preview_to(
            &globals,
            &mut Plan {
                inventory_note: Some("Skipped a remote catalog.".into()),
                ..Plan::default()
            },
            false,
            false,
            (true, true, false),
            (&mut out, &mut err),
        )
        .unwrap();
        assert!(out.is_empty());
        assert!(err.is_empty(), "{}", String::from_utf8_lossy(&err));
    }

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
            no_sandbox: false,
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
            (false, true, false),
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
        for quiet in [true, false] {
            let globals = Globals {
                global: true,
                json: false,
                quiet,
                locked: false,
                verbose: 0,
                no_sandbox: false,
                color: crate::output::colour::ColorChoice::Never,
            };
            let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
            preview_to(
                &globals,
                &mut plan,
                false,
                false,
                (true, false, false),
                (&mut stdout, &mut stderr),
            )
            .unwrap();
            assert!(stdout.is_empty());
            assert_eq!(
                String::from_utf8(stderr).unwrap(),
                concat!(
                    "Adopt into ks  Codex, user scope\n\n",
                    "  adopt  1  match what is installed now\n",
                    "  leave  0  not adoptable, left as they are\n\n",
                    "  Names of all 1: ks adopt -g --dry-run -v\n\n",
                    "Local edits could not be checked for 1 plugin copy because the installed files\n",
                    "  could not be compared with the source. The journal cannot restore edits to the\n",
                    "  native cache.\n",
                    "Run with -v to see which copies and why.\n",
                )
            );
            let mut closed = &mut [][..];
            let error = preview_to(
                &globals,
                &mut plan,
                false,
                false,
                (true, false, false),
                (&mut stdout, &mut closed),
            )
            .unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::WriteZero);
        }
    }

    #[test]
    fn confirmation_uses_the_shared_bounded_prompt() {
        let overlong = format!("y{}\n", " ".repeat(63));
        let theme = Theme::plain(80);
        let symbols = Symbols::detect(&|_| None);
        for (line, accepted) in [
            ("y\n", true),
            ("Y\r\n", true),
            ("\n", false),
            ("", false),
            ("yes\n", false),
            (overlong.as_str(), false),
        ] {
            let mut out = Vec::new();
            assert_eq!(
                confirm_from(
                    &mut line.as_bytes(),
                    &mut out,
                    &theme,
                    symbols,
                    "Remove this native copy?"
                ),
                accepted,
                "{line:?}"
            );
            let text = String::from_utf8(out).unwrap();
            assert!(text.contains("? Remove this native copy?\n"), "{text}");
            assert!(
                text.contains("n  no, change nothing (default, same as Enter)"),
                "{text}"
            );
            assert!(!text.contains("[y/N]"), "{text}");
            assert!(
                text.ends_with(if accepted {
                    "Remove this native copy? yes\n"
                } else {
                    "Remove this native copy? no\n"
                }),
                "{text}"
            );
        }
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
