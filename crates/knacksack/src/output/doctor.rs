//! Render doctor findings and repairs.

use std::io::{self, IsTerminal, Write};

use anstream::AutoStream;
use serde_json::json;

use crate::{
    ExitCode, Globals,
    doctor::{Finding, Severity},
};

use super::{sanitize, theme::Theme};

pub(crate) fn print(
    globals: &Globals,
    scoped: &[Finding],
    machine: &[Finding],
    outside_project: bool,
) -> ExitCode {
    let problems = has_problems(scoped, machine);
    if globals.json {
        let document = json_document(scoped, machine);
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
    scoped: &[Finding],
    machine: &[Finding],
) -> io::Result<()> {
    let visible = |finding: &&Finding| !quiet || finding.severity != Severity::Note;
    let title = if global {
        "Global scope"
    } else {
        "This project"
    };
    let mut visible_scope = scoped
        .iter()
        .filter(visible)
        .filter(|finding| !machine.contains(finding))
        .peekable();
    if visible_scope.peek().is_some() {
        writeln!(out, "{title}")?;
        for finding in visible_scope {
            render(out, theme, finding)?;
        }
    }
    let mut visible_machine = unique(machine).into_iter().filter(visible).peekable();
    if visible_machine.peek().is_some() {
        writeln!(out, "Machine-wide checks")?;
        for finding in visible_machine {
            render(out, theme, finding)?;
        }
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
    let mut stderr = io::stderr().lock();
    let _ = write!(stderr, "Remove this state? [y/N] ");
    let _ = stderr.flush();
    let mut answer = String::new();
    io::stdin().read_line(&mut answer).is_ok()
        && matches!(answer.trim(), "y" | "Y" | "yes" | "Yes" | "YES")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::diagnostic::Diagnostic;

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
                "note: 2 hooks in demo cannot run on Codex (they use ${{CLAUDE_PLUGIN_DATA}}); -v lists them\n{help_lines}"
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
        };
        let mut verbose = Vec::new();
        render(&mut verbose, &Theme::plain(100), &finding).unwrap();
        assert_eq!(
            String::from_utf8(verbose).unwrap(),
            format!(
                "note: 2 hooks in demo cannot run on Codex (they use ${{CLAUDE_PLUGIN_DATA}})\n  cause: hooks/hooks.json:session_start:0:0 uses `${{CLAUDE_PLUGIN_DATA}}`\n  cause: hooks/hooks.json:session_start:0:1 uses `${{CLAUDE_PLUGIN_DATA}}`\n{help_lines}"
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
