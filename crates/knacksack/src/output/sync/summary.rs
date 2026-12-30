use std::{
    collections::BTreeMap,
    io::{self, Write},
};

use anstream::AutoStream;
use anstyle::{AnsiColor, Style};

use crate::{
    Globals,
    agents::Agent,
    output::{
        code::{self, MarkdownShell},
        diagnostic::render_indented_entry,
    },
    sync::notices::{ChangeKind, LOAD_CHANGES, PackageChanges, STOP_REMOVED},
};

use super::{Diagnostic, Theme, diff_line, sanitize};
use crate::output::status::Status;

pub(crate) fn status(
    globals: &Globals,
    resolution: Option<&Status>,
    status: &Status,
    changes: &PackageChanges,
) {
    if globals.json || globals.quiet {
        return;
    }
    let (theme, colour) = Theme::stderr_with_stream_colour(globals);
    let mut stderr = AutoStream::new(io::stderr().lock(), colour);
    if let Some(resolution) = resolution {
        let _ = resolution.render(&mut stderr, &theme);
    }
    let _ = status.render(&mut stderr, &theme);
    let _ = write_changes(&mut stderr, &theme, changes);
}

fn write_changes(out: &mut impl Write, theme: &Theme, changes: &PackageChanges) -> io::Result<()> {
    for (change, agents) in changes {
        let (sign, colour) = match change.kind {
            ChangeKind::Added => ("+", AnsiColor::Green),
            ChangeKind::Updated => ("~", AnsiColor::Yellow),
            ChangeKind::Removed => ("-", AnsiColor::Red),
        };
        write!(
            out,
            " {} {}",
            theme.paint(colour.on_default(), sign),
            theme.paint(Style::new().bold(), &sanitize::text(&change.name)),
        )?;
        let mut detail = change
            .version
            .as_ref()
            .map(ToString::to_string)
            .unwrap_or_default();
        if !agents.is_empty() {
            let names: Vec<_> = agents.iter().map(|agent| agent.display_name()).collect();
            if !detail.is_empty() {
                detail.push(' ');
            }
            detail.push_str(&format!("({})", names.join(", ")));
        }
        if !detail.is_empty() {
            write!(out, " {}", theme.paint(Theme::dim(), &detail))?;
        }
        writeln!(out)?;
    }
    Ok(())
}

pub(crate) fn notices(globals: &Globals, warnings: &[Diagnostic], notes: &[String]) {
    if globals.json {
        super::notices(globals, warnings, notes);
        return;
    }
    let (theme, colour) = Theme::stderr_with_stream_colour(globals);
    let mut stderr = AutoStream::new(io::stderr().lock(), colour);
    let _ = write_notices(&mut stderr, &theme, warnings, notes, globals.verbose > 0);
}

pub(crate) fn markdown_shell(globals: &Globals, packages: &BTreeMap<String, Vec<MarkdownShell>>) {
    if globals.quiet || globals.json || packages.is_empty() {
        return;
    }
    let (theme, colour) = Theme::stderr_with_stream_colour(globals);
    let mut stderr = AutoStream::new(io::stderr().lock(), colour);
    for (name, files) in packages {
        let _ = code::write_markdown_shell(
            &mut stderr,
            &theme,
            files,
            globals.verbose > 0,
            "",
            Some(name),
        );
    }
}

pub(super) fn write_notices(
    out: &mut impl Write,
    theme: &Theme,
    warnings: &[Diagnostic],
    notes: &[String],
    verbose: bool,
) -> io::Result<()> {
    let mut remaining: Vec<_> = warnings.iter().collect();
    let mut has_restart = false;
    for action in [LOAD_CHANGES, STOP_REMOVED] {
        let mut agents = Vec::new();
        let mut details = Vec::new();
        for agent in [Agent::Claude, Agent::Codex] {
            let name = agent.display_name();
            let headline = format!("restart {name} {action}");
            remaining.retain(|warning| {
                if warning.headline != headline {
                    return true;
                }
                if !agents.contains(&name) {
                    agents.push(name);
                }
                for detail in warning.causes.iter().chain(&warning.help) {
                    if !details.contains(&detail) {
                        details.push(detail);
                    }
                }
                false
            });
        }
        if !agents.is_empty() {
            if !has_restart {
                writeln!(out)?;
                has_restart = true;
            }
            writeln!(
                out,
                "{}  restart {} {action}",
                theme.paint(Theme::warning(), "Next"),
                agents.join(" and "),
            )?;
            for detail in details {
                entry(out, theme, "help", detail)?;
            }
        }
    }

    let mut informational = Vec::new();
    let mut collapsed = 0;
    for warning in remaining {
        if warning.is_note && !warning.headline.starts_with("ks did not approve ") {
            if !verbose && codex_note(&warning.headline) {
                collapsed += 1;
            } else {
                informational.push(warning);
            }
        } else {
            write_problem(out, theme, warning)?;
        }
    }
    let mut other_notes = Vec::new();
    for note in notes {
        if note.starts_with("skipping claude: ") || note.starts_with("skipping codex: ") {
            write_problem(out, theme, &Diagnostic::warning(note))?;
        } else if !verbose && codex_note(note) {
            collapsed += 1;
        } else {
            other_notes.push(note);
        }
    }
    if collapsed > 0 {
        let noun = if collapsed == 1 { "note" } else { "notes" };
        writeln!(out, "\n{}", theme.paint(Theme::dim(), &format!(
            "{collapsed} {noun} (agent definitions and hooks Codex cannot use). -v shows them."
        )))?;
    }
    for note in informational {
        sanitize::diagnostic(note).render(out, theme)?;
    }
    for note in other_notes {
        writeln!(out, "note: {}", diff_line(theme, note))?;
    }
    Ok(())
}

fn write_problem(out: &mut impl Write, theme: &Theme, warning: &Diagnostic) -> io::Result<()> {
    let label = theme.paint(Theme::error_label(), "Problem");
    let warning = sanitize::diagnostic(warning);
    if warning.headline == "cannot check Codex"
        && let [cause] = warning.causes.as_slice()
        && let Some((scope, seconds)) = codex_list_timeout(cause)
    {
        writeln!(
            out,
            "\n{label}  Codex was not checked: `codex plugin list` timed out ({seconds}s)"
        )?;
        if let Some(scope) = scope {
            entry(out, theme, "cause", &format!("marketplace {scope}"))?;
        }
        entry(out, theme, "help", "`ks doctor -v`")?;
    } else {
        writeln!(out, "\n{label}  {}", warning.headline)?;
        for cause in &warning.causes {
            entry(out, theme, "cause", cause)?;
        }
    }
    for help in &warning.help {
        entry(out, theme, "help", help)?;
    }
    Ok(())
}

fn codex_list_timeout(cause: &str) -> Option<(Option<&str>, u64)> {
    let (command, duration) = cause.rsplit_once(": command timed out after ")?;
    let seconds = duration.strip_suffix(" seconds")?.parse().ok()?;
    let scope = if command == "codex plugin list --json" {
        None
    } else {
        Some(command.strip_prefix("could not read the Codex plugin list for marketplace ")?)
    };
    Some((scope, seconds))
}

fn entry(out: &mut impl Write, theme: &Theme, label: &str, text: &str) -> io::Result<()> {
    let style = if label == "help" {
        Theme::help_label()
    } else {
        Style::new()
    };
    render_indented_entry(out, theme, "         ", label, style, &sanitize::text(text))
}

fn codex_note(headline: &str) -> bool {
    let Some((count, text)) = headline.split_once(' ') else {
        return false;
    };
    count.parse::<usize>().is_ok()
        && [
            ("agent definition in ", " is Claude Code only"),
            ("agent definitions in ", " are Claude Code only"),
            ("hook in ", " does not run on Codex"),
            ("hooks in ", " do not run on Codex"),
        ]
        .iter()
        .any(|(start, end)| {
            text.strip_prefix(start)
                .and_then(|rest| rest.split_once(end))
                .is_some_and(|(name, suffix)| {
                    crate::names::validate_package_name(name)
                        && (suffix.is_empty()
                            || suffix == " (-v lists it)"
                            || suffix == " (-v lists them)"
                            || suffix == format!(". {name} is not installed for Codex"))
                })
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::notices::PackageChange;

    #[test]
    fn changes_render_the_actual_agents_and_style_each_field() {
        let changes = [
            (
                "alpha",
                ChangeKind::Added,
                Some("0.13.1"),
                vec![Agent::Claude],
            ),
            (
                "beta",
                ChangeKind::Updated,
                Some("2.0.0"),
                vec![Agent::Claude, Agent::Codex],
            ),
            ("gamma", ChangeKind::Removed, None, vec![Agent::Codex]),
        ]
        .into_iter()
        .map(|(name, kind, version, agents)| {
            (
                PackageChange {
                    name: name.into(),
                    kind,
                    version: version.map(|version| version.parse().unwrap()),
                },
                agents,
            )
        })
        .collect();
        for (theme, expected) in [
            (
                Theme::plain(80),
                concat!(
                    " + alpha 0.13.1 (Claude Code)\n",
                    " ~ beta 2.0.0 (Claude Code, Codex)\n",
                    " - gamma (Codex)\n",
                ),
            ),
            (
                Theme::coloured(80),
                concat!(
                    " \x1b[32m+\x1b[0m \x1b[1malpha\x1b[0m \x1b[2m0.13.1 (Claude Code)\x1b[0m\n",
                    " \x1b[33m~\x1b[0m \x1b[1mbeta\x1b[0m \x1b[2m2.0.0 (Claude Code, Codex)\x1b[0m\n",
                    " \x1b[31m-\x1b[0m \x1b[1mgamma\x1b[0m \x1b[2m(Codex)\x1b[0m\n",
                ),
            ),
        ] {
            let mut out = Vec::new();
            write_changes(&mut out, &theme, &changes).unwrap();
            assert_eq!(String::from_utf8(out).unwrap(), expected);
        }
    }

    #[test]
    fn verbose_notices_preserve_unsupported_hooks_and_their_details() {
        let warnings = [
            Diagnostic::note("1 hook in demo does not run on Codex")
                .cause("hooks/hooks.json:post_tool_use_failure:0:0"),
            Diagnostic::note("ks did not approve 1 hook in demo for Codex, so it does not run")
                .help("use a supported root variable"),
        ];
        let mut out = Vec::new();
        write_notices(
            &mut out,
            &Theme::plain(80),
            &warnings,
            &["1 agent definition in demo is Claude Code only".into()],
            true,
        )
        .unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            concat!(
                "\nProblem  ks did not approve 1 hook in demo for Codex, so it does not run\n",
                "         help: use a supported root variable\n",
                "note: 1 hook in demo does not run on Codex\n",
                "  cause: hooks/hooks.json:post_tool_use_failure:0:0\n",
                "note: 1 agent definition in demo is Claude Code only\n",
            )
        );
    }
}
