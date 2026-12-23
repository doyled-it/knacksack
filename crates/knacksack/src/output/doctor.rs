//! Render doctor findings and repairs.

use std::io::{self, BufRead, IsTerminal, Write};

use anstream::AutoStream;
use serde_json::json;

use crate::{
    ExitCode, Globals,
    doctor::{DENIALS, Finding, SKIPPED_BYTECODE, Severity},
    output::diagnostic::Diagnostic,
};

use super::{
    prompt::{self, Choice, Question, Symbols},
    sanitize,
    theme::Theme,
};

pub(crate) fn print(
    globals: &Globals,
    scoped: &[Finding],
    machine: &[Finding],
    outside_project: bool,
    sandbox_status: &[serde_json::Value],
) -> ExitCode {
    let problems = has_problems(scoped, machine);
    if globals.json {
        let mut document = json_document(scoped, machine);
        if !sandbox_status.is_empty() {
            document["executables"] = json!(sandbox_status);
        }
        let _ = writeln!(io::stdout().lock(), "{document}");
    } else {
        let (theme, colour) = Theme::stderr_with_stream_colour(globals);
        let mut stderr = AutoStream::new(io::stderr().lock(), colour);
        if outside_project && !globals.quiet {
            let _ = writeln!(
                stderr,
                "No project manifest found. Checked machine-wide state only."
            );
        }
        let _ = write_findings(
            &mut stderr,
            &theme,
            globals.quiet,
            globals.global,
            globals.verbose > 0,
            scoped,
            machine,
        );
        if !globals.quiet
            && scoped
                .iter()
                .chain(machine)
                .all(|finding| finding.severity == Severity::Note)
        {
            let _ = writeln!(io::stdout().lock(), "No problems found");
        }
    }
    if problems {
        ExitCode::Failure
    } else {
        ExitCode::Success
    }
}

fn write_findings(
    out: &mut impl Write,
    theme: &Theme,
    quiet: bool,
    global: bool,
    verbose: bool,
    scoped: &[Finding],
    machine: &[Finding],
) -> io::Result<()> {
    let visible = |finding: &&Finding| {
        (verbose || !matches!(finding.id, SKIPPED_BYTECODE | DENIALS))
            && (!quiet || finding.severity != Severity::Note)
    };
    let title = if global {
        "Global scope"
    } else {
        "This project"
    };
    let visible_scope = scoped
        .iter()
        .filter(visible)
        .filter(|finding| !machine.contains(finding))
        .collect::<Vec<_>>();
    if !visible_scope.is_empty() {
        writeln!(out, "{title}")?;
        render_group(out, theme, verbose, &visible_scope)?;
    }
    let visible_machine = unique(machine)
        .into_iter()
        .filter(visible)
        .collect::<Vec<_>>();
    if !visible_machine.is_empty() {
        writeln!(out, "Machine-wide checks")?;
        render_group(out, theme, verbose, &visible_machine)?;
    }
    Ok(())
}

fn render_group(
    out: &mut impl Write,
    theme: &Theme,
    verbose: bool,
    findings: &[&Finding],
) -> io::Result<()> {
    let mut shown = std::collections::BTreeSet::new();
    for finding in findings {
        let Some(duplicate) = &finding.native_duplicate else {
            render(out, theme, finding)?;
            continue;
        };
        let agent = duplicate.agent;
        if !shown.insert(agent.as_str()) {
            continue;
        }
        let group = findings
            .iter()
            .filter_map(|finding| {
                let duplicate = finding.native_duplicate.as_ref()?;
                (duplicate.agent == agent).then_some((finding, duplicate))
            })
            .collect::<Vec<_>>();
        let count = group.len();
        let plugins = if count == 1 {
            "plugin is"
        } else {
            "plugins are"
        };
        let mut diagnostic = Diagnostic::warning(format!(
            "in {}, {count} {plugins} installed both outside ks and by ks",
            agent.display_name()
        ));
        for (finding, duplicate) in &group {
            if verbose {
                diagnostic.causes.extend(finding.causes.iter().cloned());
            }
            if !diagnostic.help.contains(&duplicate.adopt) {
                diagnostic.help.push(duplicate.adopt.clone());
            }
        }
        if verbose {
            for (_, duplicate) in group {
                if !diagnostic.help.contains(&duplicate.remove) {
                    diagnostic.help.push(duplicate.remove.clone());
                }
            }
        } else {
            diagnostic.help.push(
                "or `ks remove <name>` for the copy ks installed. Run with -v for names.".into(),
            );
        }
        sanitize::diagnostic(&diagnostic).render(out, theme)?;
    }
    Ok(())
}

fn has_problems(scoped: &[Finding], machine: &[Finding]) -> bool {
    scoped
        .iter()
        .chain(machine)
        .any(|finding| finding.severity == Severity::Problem)
}

pub(crate) fn json_document(scoped: &[Finding], machine: &[Finding]) -> serde_json::Value {
    let findings: Vec<_> = scoped
        .iter()
        .filter(|finding| !machine.contains(finding))
        .chain(unique(machine))
        .collect();
    json!({"status": if has_problems(scoped, machine) { "problems" } else { "ok" }, "findings": findings})
}

fn unique(findings: &[Finding]) -> Vec<&Finding> {
    let mut result = Vec::new();
    for finding in findings {
        if !result.contains(&finding) {
            result.push(finding);
        }
    }
    result
}
fn render(out: &mut impl Write, theme: &Theme, finding: &Finding) -> io::Result<()> {
    let diagnostic = sanitize::diagnostic(&finding.diagnostic());
    if finding.severity == Severity::Note {
        diagnostic.render_labelled(out, theme, "note")
    } else {
        diagnostic.render(out, theme)
    }
}

pub(crate) fn repair(message: &str) {
    let _ = writeln!(io::stderr().lock(), "{}", sanitize::text(message));
}

pub(crate) fn confirm_removal(yes: bool, quiet: bool, project: &std::path::Path) -> bool {
    if !quiet || !yes && io::stdin().is_terminal() && io::stderr().is_terminal() {
        repair(&format!(
            "Remove stale ks state for `{}`",
            project.display()
        ));
    }
    if yes {
        return true;
    }
    if !io::stdin().is_terminal() || !io::stderr().is_terminal() {
        repair("Run `ks doctor --fix --yes` to confirm removal without a terminal.");
        return false;
    }
    confirm_removal_from(
        &mut io::stdin().lock(),
        &mut io::stderr().lock(),
        &Theme::plain(80),
        Symbols::from_process().with_keypress(prompt::keypress_available(true, true)),
    )
}

fn confirm_removal_from(
    input: &mut impl BufRead,
    output: &mut impl Write,
    theme: &Theme,
    symbols: Symbols,
) -> bool {
    let question = Question {
        text: "Remove this state?",
        yes: "yes, remove it",
        no: "no, keep it",
        choose: None,
    };
    let Ok(choice) = prompt::ask_choice(input, output, symbols.keypress, false, |block| {
        prompt::write_question(block, theme, &question)
    }) else {
        return false;
    };
    let accepted = choice == Some(Choice::Yes);
    let answer = if accepted { "yes" } else { "no" };
    let _ = prompt::write_answered(output, theme, question.text, answer, symbols);
    accepted
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::Agent;

    #[test]
    fn stale_removal_uses_the_shared_bounded_prompt() {
        let overlong = format!("y{}\n", " ".repeat(63));
        for (line, accepted, answer) in [
            ("Y\r\n", true, "yes"),
            ("n\n", false, "no"),
            ("\n", false, "no"),
            ("", false, "no"),
            ("yes\n", false, "no"),
            (overlong.as_str(), false, "no"),
        ] {
            let mut out = Vec::new();
            assert_eq!(
                confirm_removal_from(
                    &mut line.as_bytes(),
                    &mut out,
                    &Theme::plain(80),
                    Symbols::detect(&|_| None),
                ),
                accepted,
                "{line:?}",
            );
            assert_eq!(
                String::from_utf8(out).unwrap(),
                format!(
                    "? Remove this state?\n  y  yes, remove it\n  n  no, keep it (default, same as Enter)\nRemove this state? {answer}\n"
                ),
            );
        }
    }

    #[test]
    fn rehearsal_groups_duplicate_native_plugins_by_agent() {
        let machine = [
            ("demo", "codex", "Codex"),
            ("extra", "codex", "Codex"),
            ("demo", "claude", "Claude Code"),
        ]
        .map(|(name, agent, label)| Finding {
            id: "duplicate_plugin",
            severity: Severity::Warning,
            scope: Some("global".into()),
            agent: Some(agent),
            headline: format!("in {label}, the same name is installed outside ks and in ks"),
            causes: vec![format!("{name}@native and {name}@ks-global")],
            fix: vec![format!("`ks adopt -g --dry-run` or `ks remove -g {name}`")],
            bytecode: None,
            native_duplicate: Some(crate::doctor::NativeDuplicate {
                agent: if agent == "codex" {
                    Agent::Codex
                } else {
                    Agent::Claude
                },
                adopt: "`ks adopt -g --dry-run`".into(),
                remove: format!("`ks remove -g {name}`"),
            }),
        });
        for (theme, warning, help, reset) in [
            (Theme::plain(100), "warning", "help", ""),
            (
                Theme::coloured(100),
                "\x1b[1m\x1b[33mwarning",
                "\x1b[1m\x1b[36mhelp",
                "\x1b[0m",
            ),
        ] {
            let mut out = Vec::new();
            write_findings(&mut out, &theme, false, true, false, &[], &machine).unwrap();
            assert_eq!(
                String::from_utf8(out).unwrap(),
                format!(
                    "Machine-wide checks\n{warning}{reset}: in Codex, 2 plugins are installed both outside ks and by ks\n  {help}{reset}: `ks adopt -g --dry-run`\n  {help}{reset}: or `ks remove <name>` for the copy ks installed. Run with -v for names.\n{warning}{reset}: in Claude Code, 1 plugin is installed both outside ks and by ks\n  {help}{reset}: `ks adopt -g --dry-run`\n  {help}{reset}: or `ks remove <name>` for the copy ks installed. Run with -v for names.\n"
                )
            );
        }
        let mut verbose = Vec::new();
        write_findings(
            &mut verbose,
            &Theme::plain(100),
            false,
            true,
            true,
            &[],
            &machine,
        )
        .unwrap();
        assert_eq!(
            String::from_utf8(verbose).unwrap(),
            concat!(
                "Machine-wide checks\n",
                "warning: in Codex, 2 plugins are installed both outside ks and by ks\n",
                "  cause: demo@native and demo@ks-global\n",
                "  cause: extra@native and extra@ks-global\n",
                "  help: `ks adopt -g --dry-run`\n",
                "  help: `ks remove -g demo`\n",
                "  help: `ks remove -g extra`\n",
                "warning: in Claude Code, 1 plugin is installed both outside ks and by ks\n",
                "  cause: demo@native and demo@ks-global\n",
                "  help: `ks adopt -g --dry-run`\n",
                "  help: `ks remove -g demo`\n",
            )
        );
        assert_eq!(json_document(&[], &machine)["findings"], json!(machine));
    }

    #[test]
    fn duplicate_machine_findings_appear_once_in_text_and_json() {
        let finding = || {
            Finding::warning(
                "fixture",
                None,
                Diagnostic::warning("fixture machine finding"),
            )
        };
        let scoped = [finding()];
        let machine = [finding(), finding()];
        let mut bytes = Vec::new();
        write_findings(
            &mut bytes,
            &Theme::plain(80),
            false,
            false,
            false,
            &scoped,
            &machine,
        )
        .unwrap();
        assert_eq!(
            String::from_utf8(bytes).unwrap(),
            "Machine-wide checks\nwarning: fixture machine finding\n"
        );
        let json = json_document(&scoped, &machine);
        let findings = json["findings"].as_array().unwrap();
        assert_eq!(findings.len(), 1, "{json}");
        assert_eq!(findings[0]["headline"], "fixture machine finding");
    }

    #[test]
    fn renders_problem_cause_and_exact_fix() {
        let finding = Finding::failure(
            "missing",
            None,
            Diagnostic::problem("Claude Code does not match what ks installed")
                .cause("the demo plugin is missing")
                .help("`ks doctor --fix`"),
        );
        let mut bytes = Vec::new();
        render(&mut bytes, &Theme::plain(80), &finding).unwrap();
        assert_eq!(
            String::from_utf8(bytes).unwrap(),
            "error: Claude Code does not match what ks installed\n  cause: the demo plugin is missing\n  help: `ks doctor --fix`\n"
        );
    }

    #[test]
    fn unsupported_hook_note_groups_ids_and_renders_help_separately() {
        let warning = crate::agents::AdapterWarning::HookCommandUnsupported {
            package: "demo".into(),
            hooks: [
                "hooks/hooks.json:session_start:0:0",
                "hooks/hooks.json:session_start:0:1",
            ]
            .map(|id| (id.into(), "${CLAUDE_PLUGIN_DATA}".into()))
            .into(),
        };
        let help = "use ${PLUGIN_ROOT} or ${CLAUDE_PLUGIN_ROOT} for the plugin folder in the hook command, then run ks lock";
        let mut plain = Vec::new();
        warning
            .diagnostic()
            .render(&mut plain, &Theme::plain(100))
            .unwrap();
        let help_lines = "  help: use ${PLUGIN_ROOT} or ${CLAUDE_PLUGIN_ROOT} for the plugin folder in the hook command, then\n        run ks lock\n";
        assert_eq!(
            String::from_utf8(plain).unwrap(),
            format!(
                "note: ks did not approve 2 hooks in demo for Codex, so they do not run; -v lists them\n{help_lines}"
            )
        );

        let diagnostic = warning.diagnostic_with_details(true);
        let finding = Finding {
            id: "hook_command_unsupported",
            severity: Severity::Note,
            scope: Some("global".into()),
            agent: Some("codex"),
            headline: diagnostic.headline,
            causes: diagnostic.causes,
            fix: diagnostic.help,
            native_duplicate: None,
            bytecode: None,
        };
        let mut verbose = Vec::new();
        render(&mut verbose, &Theme::plain(100), &finding).unwrap();
        assert_eq!(
            String::from_utf8(verbose).unwrap(),
            format!(
                "note: ks did not approve 2 hooks in demo for Codex, so they do not run\n  cause: hooks/hooks.json:session_start:0:0 uses `${{CLAUDE_PLUGIN_DATA}}`\n  cause: hooks/hooks.json:session_start:0:1 uses `${{CLAUDE_PLUGIN_DATA}}`\n{help_lines}"
            )
        );
        let json = json_document(&[finding], &[]);
        assert_eq!(json["status"], "ok");
        assert_eq!(json["findings"][0]["severity"], "note");
        assert_eq!(json["findings"][0]["fix"], json!([help]));
        assert_eq!(
            json["findings"][0]["causes"],
            json!([
                "hooks/hooks.json:session_start:0:0 uses `${CLAUDE_PLUGIN_DATA}`",
                "hooks/hooks.json:session_start:0:1 uses `${CLAUDE_PLUGIN_DATA}`",
            ])
        );
    }
}
