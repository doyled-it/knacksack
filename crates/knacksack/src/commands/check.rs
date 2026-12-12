use std::{
    env,
    io::{self, Write},
    time::Instant,
};

use anstream::AutoStream;
use serde_json::{Value, json};

use crate::{
    ExitCode, Globals,
    author::check::{self, Finding, Findings},
    output::{
        diagnostic::Diagnostic,
        json::{diagnostic_fields, error_document, success_document},
        status::Status,
        theme::Theme,
    },
};

pub(super) fn run(globals: &Globals) -> ExitCode {
    let start = Instant::now();
    let mut findings = Findings::default();
    let result = env::current_dir()
        .map_err(|err| {
            Diagnostic::new("cannot open the current directory", ExitCode::Failure)
                .cause(err.to_string())
        })
        .and_then(|root| check::inspect(&root, &mut findings));
    let kind = match result {
        Ok(kind) => Some(kind),
        Err(error) => {
            findings.problem(error);
            None
        }
    };
    let (theme, colour) = Theme::stderr_with_stream_colour(globals);
    let mut stderr = AutoStream::new(io::stderr().lock(), colour);
    for finding in findings.problems.iter().chain(&findings.warnings) {
        let _ = finding.diagnostic.render(&mut stderr, &theme);
    }
    if globals.json {
        let mut document = findings.problems.first().map_or_else(
            || success_document(None),
            |finding| error_document(&finding.diagnostic),
        );
        document["problems"] = Value::Array(findings.problems.iter().map(finding_fields).collect());
        document["warnings"] = Value::Array(findings.warnings.iter().map(finding_fields).collect());
        let _ = writeln!(io::stdout().lock(), "{document}");
    } else if !globals.quiet
        && findings.problems.is_empty()
        && let Some(kind) = kind
    {
        let mut status = Status::new("Checked")
            .count(1, kind.as_str())
            .elapsed(start.elapsed());
        if findings.plugins > 0 {
            let noun = if findings.plugins == 1 {
                "plugin"
            } else {
                "plugins"
            };
            status = status.suffix(format!(" and {} {noun}", findings.plugins));
        }
        let count = findings.warnings.len();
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

fn finding_fields(finding: &Finding) -> Value {
    let mut fields = diagnostic_fields(&finding.diagnostic);
    if let Some(path) = &finding.plugin {
        fields["plugin"] = json!(path);
    }
    fields
}
