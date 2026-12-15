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
    sync::trust::Answer,
};

use super::{diagnostic::Diagnostic, sanitize, sync, theme::Theme};

pub(crate) fn preview(globals: &Globals, plan: &Plan, dry_run: bool, remove_project_scope: bool) {
    if (globals.json || globals.quiet) && !dry_run {
        return;
    }
    if globals.json {
        let _ = write_preview(&mut io::stderr().lock(), plan, remove_project_scope);
    } else {
        let _ = write_preview(&mut io::stdout().lock(), plan, remove_project_scope);
    }
}

fn write_preview(out: &mut impl Write, plan: &Plan, remove_project_scope: bool) -> io::Result<()> {
    if plan.preview_rows.is_empty() {
        return Ok(());
    }
    writeln!(
        out,
        "Plugin | Agents | Scope | Native source | ks.toml | Version | Note"
    )?;
    let mut rows: Vec<([String; 7], BTreeSet<&str>)> = Vec::new();
    for row in &plan.preview_rows {
        let package = plan.packages.iter().find(|package| {
            package
                .rows
                .iter()
                .any(|candidate| candidate.agent == row.agent && candidate.native == row.native)
        });
        let source = match &row.source {
            NativeSource::Git { url, .. } | NativeSource::Https { url } => url.as_str().into(),
            NativeSource::Local { path } => path.display().to_string(),
            NativeSource::Unknown { .. } => "unknown".into(),
        };
        let manifest = package.map_or_else(
            || "-".into(),
            |package| {
                package.edit.as_ref().map_or_else(
                    || "-".into(),
                    |edit| {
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
                            .map(|rev| format!("rev = \"{}\"", short_commit(rev)))
                            .or_else(|| {
                                spec.version
                                    .as_ref()
                                    .map(|req| format!("version = \"{req}\""))
                            })
                        {
                            fields.push(pin);
                        }
                        if !spec.agents.is_empty() {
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
                    },
                )
            },
        );
        let version = package
            .and_then(|package| version_change(row, package))
            .unwrap_or_else(|| {
                row.native
                    .version
                    .as_deref()
                    .unwrap_or("unknown")
                    .to_owned()
            });
        let note =
            if row.native.scope == crate::agents::NativeScope::Project && !remove_project_scope {
                "confirm shared settings"
            } else if package.is_some_and(|package| package.edit.is_none()) {
                "already declared"
            } else {
                "-"
            };
        let blocker = plan
            .skipped
            .iter()
            .find(|skip| {
                skip.plugin == row.native.key
                    && skip
                        .row
                        .is_none_or(|key| key == (row.agent, row.native.scope))
            })
            .map_or_else(
                || note.into(),
                |skip| format!("not adopted: {}", blocker_label(&skip.reason)),
            );
        let fields = [
            row.native.key.clone(),
            String::new(),
            row.native.scope.as_str().into(),
            source,
            manifest,
            version,
            blocker,
        ];
        if let Some((_, agents)) = rows.iter_mut().find(|(existing, _)| *existing == fields) {
            agents.insert(row.agent.as_str());
        } else {
            rows.push((fields, BTreeSet::from([row.agent.as_str()])));
        }
    }
    for (mut fields, agents) in rows {
        fields[1] = agents.into_iter().collect::<Vec<_>>().join(", ");
        if fields[3].width() > 24
            && let Some((_, address)) = fields[3].split_once("://")
        {
            fields[3] = address.to_owned();
        }
        let cells = fields.map(|value| sanitize::text(&value).replace('|', "/"));
        writeln!(out, "{}", compact_row(cells))?;
    }
    let marketplaces: BTreeMap<_, _> = plan
        .packages
        .iter()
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
            };
            writeln!(out, "{}", sanitize::text(&entry))?;
        }
    }
    let mut notes: BTreeSet<_> = plan.preview_notes.iter().cloned().collect();
    for package in &plan.packages {
        for agent in &package.unconfirmed_tags {
            notes.insert(format!(
                "{} ({agent}): the native version tag could not be confirmed.",
                package.locked.name
            ));
        }
    }
    if plan
        .preview_rows
        .iter()
        .any(|row| row.agent == Agent::Claude)
    {
        notes.insert("Claude Code checks settings and generated files and validates the plugin manifest. It has no loaded-plugin query.".into());
    }
    for note in notes {
        for line in super::width::wrap(&sanitize::text(&note), 100, "", "  ") {
            writeln!(out, "{line}")?;
        }
    }
    Ok(())
}

fn compact_row(mut cells: [String; 7]) -> String {
    let manifest_width = cells[4].width();
    let minimum_manifest = manifest_width.min(26);
    let mut width = cells.iter().map(|cell| cell.width()).sum::<usize>() - manifest_width
        + minimum_manifest
        + 18;
    for (index, minimum) in [(3, 10), (0, 13), (6, 16), (5, 16)] {
        if width <= 100 {
            break;
        }
        let original = cells[index].width();
        let target = original.saturating_sub(width - 100).max(minimum);
        if target < original {
            cells[index] = clip_cell(&cells[index], target);
            width -= original - cells[index].width();
        }
    }
    let cap = (100 + minimum_manifest).saturating_sub(width).max(1);
    let mut wrapped = Vec::new();
    let mut line = String::new();
    for clause in cells[4].split_inclusive(", ") {
        if !line.is_empty() && line.width() + 1 + clause.trim().width() > cap {
            wrapped.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(clause.trim());
        if line.width() > cap {
            let mut pieces = super::width::wrap(&line, cap, "", "");
            line = pieces.pop().unwrap_or_default();
            wrapped.extend(pieces);
        }
    }
    wrapped.push(line);
    for part in &mut wrapped {
        if part.width() > cap {
            *part = clip_cell(part, cap);
        }
    }
    cells[4].clone_from(&wrapped[0]);
    let indent = cells[..4]
        .iter()
        .map(|cell| cell.width() + 3)
        .sum::<usize>();
    let mut out = cells.join(" | ");
    for part in &wrapped[1..] {
        out.push_str(&format!("\n{}{}", " ".repeat(indent), part));
    }
    out
}

fn clip_cell(value: &str, limit: usize) -> String {
    let mut length = 0;
    let mut clipped: String = value
        .chars()
        .take_while(|ch| {
            length += ch.width().unwrap_or(0);
            length <= limit.saturating_sub(3)
        })
        .collect();
    clipped.push_str(&"..."[..limit.min(3)]);
    clipped
}

fn blocker_label(reason: &str) -> &'static str {
    if reason.contains("credentials") {
        "credentials"
    } else if reason.contains("alias") {
        "alias conflict"
    } else if reason.contains("no longer registered") {
        "unregistered"
    } else if reason.contains("local directory") {
        "local source"
    } else if crate::adopt::marketplace_unreachable(reason) {
        "unreachable source"
    } else {
        "cannot resolve"
    }
}

fn short_commit(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

fn version_change(row: &Candidate, package: &Package) -> Option<String> {
    let from = row.native.version.as_deref().unwrap_or("unknown");
    let to_version = package.locked.version.as_ref().map(ToString::to_string);
    let to = to_version
        .as_deref()
        .or_else(|| package.locked.commit.as_deref().map(short_commit))
        .unwrap_or("unknown");
    if from != to {
        return Some(format!("{from} -> {to}"));
    }
    if let (Some(from_commit), Some(to_commit)) = (&row.native.commit, &package.locked.commit)
        && !from_commit.eq_ignore_ascii_case(to_commit)
    {
        return Some(format!(
            "{from} {} -> {}",
            short_commit(from_commit),
            short_commit(to_commit)
        ));
    }
    None
}

pub(crate) fn adoption_prompt(plan: &Plan) -> String {
    let count = plan.packages.len();
    let noun = if count == 1 { "plugin" } else { "plugins" };
    let changes = plan.packages.iter().any(|package| {
        package
            .rows
            .iter()
            .any(|row| version_change(row, package).is_some())
    });
    let detail = if changes {
        " with the version or revision changes shown above"
    } else {
        ""
    };
    format!("Adopt {count} {noun}{detail}?")
}
pub(crate) fn confirm(globals: &Globals, message: &str) -> Answer {
    if globals.json || !io::stdin().is_terminal() || !io::stderr().is_terminal() {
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
    input.read_line(&mut answer).is_ok()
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
        let document = json!({
            "status": if code == ExitCode::Failure { "problems" } else { "ok" },
            "adopted": report.adopted,
            "removed": report.removed,
            "skipped": report.skipped,
        });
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
    sync::write_notices(out, theme, &report.warnings, &report.notes)?;
    let mut by_plugin = BTreeMap::<_, (bool, BTreeSet<_>, BTreeSet<_>)>::new();
    for skip in &report.skipped {
        let (problem, causes, helps) = by_plugin.entry(&skip.plugin).or_default();
        *problem |= skip.problem;
        causes.insert(&skip.reason);
        helps.extend(skip.help.as_ref());
    }
    for (plugin, (problem, causes, helps)) in by_plugin {
        let mut error = Diagnostic::warning(plugin);
        for cause in causes {
            error = error.cause(cause);
        }
        for help in helps {
            error = error.help(help);
        }
        let error = sanitize::diagnostic(&error);
        if problem {
            error.render(out, theme)?;
        } else {
            error.render_labelled(out, theme, "note")?;
        }
    }

    if !quiet {
        match outcome {
            Finish::Declined { .. } => writeln!(out, "Nothing changed.")?,
            Finish::Completed { dry_run: false } => {
                let adopted = report.adopted.len();
                let removed = report.removed.len();
                writeln!(
                    out,
                    "Adopted {adopted} {}",
                    if adopted == 1 { "package" } else { "packages" }
                )?;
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
    Ok(outcome.code(report))
}

#[cfg(test)]
mod tests {
    use crate::{
        adopt::Candidate,
        agents::{NativePlugin, NativeScope},
    };

    use super::*;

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

    #[test]
    fn renders_a_blocked_preview_and_the_claude_gate_limit() {
        let plan = Plan {
            preview_rows: vec![Candidate {
                agent: Agent::Claude,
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
        write_preview(&mut out, &plan, false).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            concat!(
                "Plugin | Agents | Scope | Native source | ks.toml | Version | Note\n",
                "demo@native | claude | project | unknown | - | 1.0.0 | not adopted: unregistered\n",
                "Claude Code checks settings and generated files and validates the plugin manifest. It has no\n  loaded-plugin query.\n",
            )
        );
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
    fn long_package_and_marketplace_names_keep_table_lines_within_100_columns() {
        let name = "a".repeat(60);
        let row = compact_row([
            format!("{name}@{name}"),
            "claude, codex".into(),
            "project".into(),
            format!("https://example.test/{name}"),
            format!("{name} = {{ marketplace = \"{name}\", rev = \"1234567\" }}"),
            "1.4.0 1234567 -> 7654321".into(),
            "confirm shared settings".into(),
        ]);
        assert!(row.lines().all(|line| line.width() <= 100), "{row}");
    }
}
