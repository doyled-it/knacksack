use std::{
    env, fs,
    io::{self, Write},
    path::Path,
    time::Instant,
};

use anstream::AutoStream;
use serde_json::{Value, json};

use crate::{
    ExitCode, Globals,
    author::check::{self, Finding, Findings},
    git::Git,
    lock::Lock,
    output::{
        code::{self, CodeView},
        diagnostic::Diagnostic,
        json::{diagnostic_fields, error_document, success_document},
        status::Status,
        theme::Theme,
    },
    sync::diff,
};

pub(super) fn run(globals: &Globals, remote: bool, against: Option<&str>) -> ExitCode {
    crate::progress::phase("Checking package files", None);
    let start = Instant::now();
    let mut findings = Findings {
        code: (globals.json || !globals.quiet).then(Vec::new),
        ..Findings::default()
    };
    let result = env::current_dir()
        .map_err(|err| {
            Diagnostic::new("cannot open the current directory", ExitCode::Failure)
                .cause(err.to_string())
        })
        .map(|root| {
            let kind = match check::inspect(&root, remote, against.is_some(), &mut findings) {
                Ok(kind) => kind,
                Err(error) => {
                    findings.problem(error);
                    None
                }
            };
            if let Some(git_ref) = against
                && let Err(error) = check_lock(&root, git_ref, globals.verbose > 0, &mut findings)
            {
                findings.problem(error);
            }
            kind
        });
    crate::progress::end();
    let kind = match result {
        Ok(kind) => kind,
        Err(error) => {
            findings.problem(error);
            None
        }
    };
    let (theme, colour) = Theme::stderr_with_stream_colour(globals);
    let code = findings.code.take().unwrap_or_default();
    let mut stderr = AutoStream::new(io::stderr().lock(), colour);
    for finding in findings.problems.iter().chain(&findings.warnings) {
        let _ = finding.diagnostic.render(&mut stderr, &theme);
    }
    if !globals.json && !globals.quiet {
        for package in &code {
            let label = package.folder.as_deref().unwrap_or(&package.name);
            let _ = code::write_markdown_shell(
                &mut stderr,
                &theme,
                &package.markdown_shell,
                globals.verbose > 0,
                "",
                Some(label),
            );
            if package.parts.is_empty() {
                continue;
            }
            let mut note = code::check_note(
                &theme,
                label,
                package
                    .parts
                    .iter()
                    .map(|part| (part.kind, part.label.as_str(), &part.findings)),
                globals.verbose > 0,
            );
            let mut sandbox_lines =
                b"  Sandbox limits shown assume a sandboxed installation.\n".to_vec();
            for part in &package.parts {
                let _ = writeln!(
                    &mut sandbox_lines,
                    "  {}",
                    crate::output::sanitize::entry(&part.label)
                );
                let _ = crate::output::sandbox::write_states(
                    &mut sandbox_lines,
                    &theme,
                    "    ",
                    &part.sandbox,
                    part.address.as_deref(),
                );
            }
            note.body.splice(
                0..0,
                String::from_utf8_lossy(&sandbox_lines)
                    .lines()
                    .map(str::to_owned),
            );
            let _ = note.render(&mut stderr, &theme);
        }
    }
    if globals.json {
        let mut document = findings.problems.first().map_or_else(
            || success_document(None),
            |finding| error_document(&finding.diagnostic),
        );
        document["problems"] = Value::Array(findings.problems.iter().map(finding_fields).collect());
        document["warnings"] = Value::Array(findings.warnings.iter().map(finding_fields).collect());
        document["code"] = json!(
            code.iter()
                .flat_map(|package| {
                    package.parts.iter().map(|part| {
                        let mut fields = json!({
                            "plugin": package.name, "plugin_path": package.folder,
                            "kind": part.kind.as_str(), "id": part.id,
                            "path": part.path, "code": CodeView::from(&part.findings),
                        });
                        part.sandbox.add_json_fields(&mut fields);
                        fields
                    })
                })
                .collect::<Vec<_>>()
        );
        let markdown_shell: Vec<_> = code.iter().filter(|package| !package.markdown_shell.is_empty())
            .map(|package| json!({
                "plugin": package.name, "plugin_path": package.folder, "files": package.markdown_shell,
            })).collect();
        if !markdown_shell.is_empty() {
            document["markdown_shell"] = json!(markdown_shell);
        }
        if kind == Some(crate::author::Kind::Marketplace) {
            document["remote_plugins"] = json!(findings.remote_plugins);
        }
        let _ = writeln!(io::stdout().lock(), "{document}");
    } else if !globals.quiet
        && findings.problems.is_empty()
        && let Some(label) = kind
            .map(|kind| kind.as_str())
            .or(against.map(|_| "project"))
    {
        let mut status = Status::new("Checked")
            .count(1, label)
            .elapsed(start.elapsed());
        let count = |n, noun| {
            if n == 1 {
                format!("{n} {noun}")
            } else {
                format!("{n} {noun}s")
            }
        };
        status = match (findings.plugins, findings.remote_plugins) {
            (0, 0) => status,
            (local, 0) => status.suffix(format!(" and {}", count(local, "plugin"))),
            (0, remote) => status.suffix(format!(" and {}", count(remote, "remote plugin"))),
            (local, remote) => status.suffix(format!(
                ", {} and {}",
                count(local, "plugin"),
                count(remote, "remote plugin")
            )),
        };
        let count = findings
            .warnings
            .iter()
            .filter(|finding| !finding.diagnostic.is_note)
            .count();
        if count > 0 {
            let noun = if count == 1 { "warning" } else { "warnings" };
            status = status.detail(format!("{count} {noun}"));
        }
        let _ = status.render(&mut stderr, &theme);
    }
    if findings.problems.is_empty() {
        ExitCode::Success
    } else {
        ExitCode::Failure
    }
}

fn check_lock(
    root: &Path,
    git_ref: &str,
    verbose: bool,
    findings: &mut Findings,
) -> Result<(), Diagnostic> {
    let previous = Git::default().worktree_file_at_ref(root, git_ref, "ks.lock")?;
    let before = if let Some(bytes) = previous {
        let text = std::str::from_utf8(&bytes).map_err(|error| {
            Diagnostic::new("cannot read ks.lock at the Git ref", ExitCode::Failure)
                .cause(error.to_string())
                .help("pass a ref containing a UTF-8 ks.lock")
        })?;
        Lock::parse(text)?
    } else {
        Lock::new(Vec::new())
    };
    let current = fs::read_to_string(root.join("ks.lock")).map_err(|error| {
        Diagnostic::new("cannot read the working ks.lock", ExitCode::Failure)
            .cause(error.to_string())
            .help("run `ks lock` from this directory")
    })?;
    let current = Lock::parse(&current)?;
    for line in diff::approvals(&before, &current, verbose, None, &[]) {
        findings.warning(Diagnostic::warning(crate::output::sanitize::text(&line)));
    }
    Ok(())
}

fn finding_fields(finding: &Finding) -> Value {
    let mut fields = diagnostic_fields(&finding.diagnostic);
    if finding.diagnostic.is_note {
        fields["level"] = json!("note");
    }
    if let Some(path) = &finding.plugin {
        fields["plugin"] = json!(path);
    }
    fields
}
