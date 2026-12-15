//! Render adoption previews, prompts and outcomes.

use std::io::{self, BufRead, IsTerminal, Write};

use serde_json::json;

use crate::{
    ExitCode, Globals,
    adopt::{Confirmation, Plan, ResultSet},
    agents::{Agent, NativeSource},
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
        "Plugin | Agent | Scope | Native source | ks.toml | Version | Blocker"
    )?;
    for row in &plan.preview_rows {
        let package = plan.packages.iter().find(|package| {
            package
                .rows
                .iter()
                .any(|candidate| candidate.agent == row.agent && candidate.native == row.native)
        });
        let source = match &row.source {
            NativeSource::Git { url, subdir, .. } => subdir
                .as_ref()
                .map_or_else(|| url.clone(), |dir| format!("{url} ({dir})")),
            NativeSource::Https { url } => url.clone(),
            NativeSource::Local { path } => path.display().to_string(),
            NativeSource::Unknown { .. } => "unknown".into(),
        };
        let manifest = package.map_or_else(
            || "-".into(),
            |package| {
                package.edit.as_ref().map_or_else(
                    || "already declared".into(),
                    |edit| {
                        let spec = &edit.dependency;
                        let alias = spec.marketplace.as_deref().unwrap_or("-");
                        let pin = spec
                            .rev
                            .as_ref()
                            .map(|rev| format!(" rev={rev}"))
                            .or_else(|| spec.version.as_ref().map(|version| format!(" {version}")))
                            .unwrap_or_default();
                        let targets = spec
                            .agents
                            .iter()
                            .map(|agent| agent.as_str())
                            .collect::<Vec<_>>()
                            .join(", ");
                        let restriction = if targets.is_empty() {
                            String::new()
                        } else {
                            format!(" agents=[{targets}]")
                        };
                        let declaration = edit
                            .marketplace
                            .as_ref()
                            .map_or_else(String::new, |(alias, _)| {
                                format!("[marketplaces] {alias}, ")
                            });
                        format!(
                            "{declaration}{} marketplace={alias}{pin}{restriction}",
                            edit.name
                        )
                    },
                )
            },
        );
        let from = row.native.version.as_deref().unwrap_or("unknown");
        let version = package.map_or_else(
            || from.to_owned(),
            |package| {
                let to = package
                    .locked
                    .version
                    .as_ref()
                    .map(ToString::to_string)
                    .or_else(|| {
                        package
                            .locked
                            .commit
                            .as_deref()
                            .and_then(|commit| commit.get(..7))
                            .map(str::to_owned)
                    })
                    .unwrap_or_else(|| "unknown".into());
                let change = if from == to {
                    to
                } else {
                    format!("{from} -> {to}")
                };
                if package.unconfirmed_tags.contains(row.agent.as_str()) {
                    format!("{change} (native tag could not be confirmed)")
                } else {
                    change
                }
            },
        );
        let project_consent =
            if row.native.scope == crate::agents::NativeScope::Project && !remove_project_scope {
                "confirm edits to .claude/settings.json"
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
            .map_or(project_consent, |skip| skip.reason.as_str());
        let fields = [
            &row.native.key,
            row.agent.as_str(),
            row.native.scope.as_str(),
            &source,
            &manifest,
            &version,
            blocker,
        ]
        .map(|value| sanitize::text(value).replace('|', "/"));
        writeln!(out, "{}", fields.join(" | "))?;
    }
    if plan
        .preview_rows
        .iter()
        .any(|row| row.agent == Agent::Claude)
    {
        writeln!(
            out,
            "Claude Code checks settings and generated files and validates the plugin manifest. It has no loaded-plugin query."
        )?;
    }
    Ok(())
}

pub(crate) fn confirm(globals: &Globals, message: &str) -> bool {
    if globals.json || !io::stdin().is_terminal() || !io::stderr().is_terminal() {
        return false;
    }
    confirm_from(&mut io::stdin().lock(), &mut io::stderr().lock(), message)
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
    confirm(globals, &message)
}

pub(crate) fn finish(globals: &Globals, report: &ResultSet, dry_run: bool) -> ExitCode {
    let problems = !report.skipped.is_empty();
    sync::notices(globals, &report.warnings, &report.notes);
    let (theme, colour) = Theme::stderr_with_stream_colour(globals);
    let mut stderr = anstream::AutoStream::new(io::stderr().lock(), colour);
    for skip in &report.skipped {
        let error = Diagnostic::warning(format!("{}: {}", skip.plugin, skip.reason)).help(
            skip.help.as_deref().unwrap_or(if globals.global {
                "`ks adopt -g --dry-run`"
            } else {
                "`ks adopt --dry-run`"
            }),
        );
        let _ = sanitize::diagnostic(&error).render(&mut stderr, &theme);
    }
    if globals.json {
        let document = json!({
            "status": if problems { "problems" } else { "ok" },
            "adopted": report.adopted,
            "removed": report.removed,
            "skipped": report.skipped,
        });
        let _ = writeln!(io::stdout().lock(), "{document}");
    } else if !globals.quiet && !dry_run {
        let adopted = report.adopted.len();
        let removed = report.removed.len();
        let _ = writeln!(
            stderr,
            "Adopted {adopted} {}",
            if adopted == 1 { "package" } else { "packages" }
        );
        let _ = writeln!(
            stderr,
            "Removed {removed} {}",
            if removed == 1 {
                "native copy"
            } else {
                "native copies"
            }
        );
    }
    if problems {
        ExitCode::Failure
    } else {
        ExitCode::Success
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        adopt::Candidate,
        agents::{NativePlugin, NativeScope},
    };

    use super::*;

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
                "Plugin | Agent | Scope | Native source | ks.toml | Version | Blocker\n",
                "demo@native | claude | project | unknown | - | 1.0.0 | the marketplace is no longer registered\n",
                "Claude Code checks settings and generated files and validates the plugin manifest. It has no loaded-plugin query.\n",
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
}
