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
    let problems = scoped
        .iter()
        .chain(machine)
        .any(|finding| finding.severity == Severity::Problem);
    if globals.json {
        let findings: Vec<_> = scoped.iter().chain(machine).collect();
        let document =
            json!({"status": if problems { "problems" } else { "ok" }, "findings": findings});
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
        let visible = |finding: &&Finding| !globals.quiet || finding.severity != Severity::Note;
        for finding in scoped.iter().filter(visible) {
            let _ = render(&mut stderr, &theme, finding);
        }
        let mut machine = machine.iter().filter(visible).peekable();
        if machine.peek().is_some() {
            let _ = writeln!(stderr, "Machine-wide checks");
            for finding in machine {
                let _ = render(&mut stderr, &theme, finding);
            }
        } else if scoped.is_empty() && !globals.quiet {
            let _ = writeln!(io::stdout().lock(), "No problems found");
        }
    }
    if problems {
        ExitCode::Failure
    } else {
        ExitCode::Success
    }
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

pub(crate) fn confirm_removal(yes: bool, project: &std::path::Path) -> bool {
    repair(&format!(
        "Remove stale ks state for `{}`",
        project.display()
    ));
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
    fn renders_problem_cause_and_exact_fix() {
        let finding = Finding::failure(
            "missing",
            None,
            Diagnostic::warning("Claude Code does not match what ks installed")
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
}
