//! Shared rendering for sync and offline package queries.

use std::io::{self, BufRead, IsTerminal, Read, Write};

use anstream::AutoStream;
use serde_json::{Map, Value, json};

use super::{diagnostic::Diagnostic, sanitize, theme::Theme};
use crate::{
    ExitCode, Globals,
    lock::{Lock, LockedPackage},
    sync::trust::{Answer, Needed, Prompter},
};

/// Prompt on stderr only when the input and output are terminals.
pub struct TerminalPrompter<'a> {
    globals: &'a Globals,
}

impl<'a> TerminalPrompter<'a> {
    /// Bind terminal checks and output to the current command.
    pub fn new(globals: &'a Globals) -> Self {
        Self { globals }
    }
}

impl Prompter for TerminalPrompter<'_> {
    fn confirm(&self, needed: &[Needed]) -> Answer {
        if self.globals.json || !io::stdin().is_terminal() || !io::stderr().is_terminal() {
            return Answer::Unavailable;
        }
        confirm_from(&mut io::stdin().lock(), &mut io::stderr().lock(), needed)
    }
}

fn confirm_from(input: &mut impl BufRead, output: &mut impl Write, needed: &[Needed]) -> Answer {
    for (index, part) in needed.iter().enumerate() {
        if writeln!(output, "{}. {}", index + 1, part.description()).is_err() {
            return Answer::Declined;
        }
    }
    if write!(output, "Install these? [y/N] ")
        .and_then(|()| output.flush())
        .is_err()
    {
        return Answer::Declined;
    }
    let mut answer = String::new();
    let limit = 64;
    if input
        .take(limit + 1)
        .read_line(&mut answer)
        .is_ok_and(|size| size <= limit as usize)
        && answer.trim() == "y"
    {
        Answer::Accepted
    } else {
        Answer::Declined
    }
}

pub(crate) fn review_field(raw: &str) -> String {
    let clean = sanitize::entry(raw);
    let Some((end, _)) = clean.char_indices().nth(256) else {
        return clean;
    };
    format!(
        "{} ({} more characters)",
        &clean[..end],
        clean[end..].chars().count()
    )
}

/// Render a success document for a data command.
pub fn data(globals: &Globals, fields: Value) -> ExitCode {
    if globals.json {
        let document = super::json::success_document(fields.as_object().cloned());
        let _ = writeln!(io::stdout().lock(), "{document}");
    }
    ExitCode::Success
}

/// Emit human-readable data on stdout.
pub fn lines<T: AsRef<str>>(lines: impl IntoIterator<Item = T>) {
    let mut out = io::stdout().lock();
    for line in lines {
        let _ = writeln!(out, "{}", sanitize::text(line.as_ref()));
    }
}

/// Render warnings and notes on stderr.
pub fn notices(globals: &Globals, warnings: &[Diagnostic], notes: &[String]) {
    let (theme, colour) = Theme::stderr_with_stream_colour(globals);
    let mut stderr = AutoStream::new(io::stderr().lock(), colour);
    for warning in warnings {
        let _ = sanitize::diagnostic(warning).render(&mut stderr, &theme);
    }
    for note in notes {
        let _ = writeln!(stderr, "note: {}", sanitize::text(note));
    }
}

/// Print an error and its optional JSON result details.
pub fn failure(globals: &Globals, error: &Diagnostic, fields: Map<String, Value>) -> ExitCode {
    let (theme, colour) = Theme::stderr_with_stream_colour(globals);
    let _ = sanitize::diagnostic(error)
        .render(&mut AutoStream::new(io::stderr().lock(), colour), &theme);
    if globals.json {
        let mut document = super::json::error_document(error);
        if let Some(object) = document.as_object_mut() {
            object.extend(fields);
            object
                .entry("failed")
                .or_insert_with(|| json!([diagnostic(error)]));
        }
        let _ = writeln!(io::stdout().lock(), "{document}");
    }
    error.code
}

/// Convert a diagnostic to a nested result field.
pub fn diagnostic(diagnostic: &Diagnostic) -> Value {
    json!({"headline": diagnostic.headline, "cause": diagnostic.causes, "help": diagnostic.help})
}

/// Convert one locked package to an output row.
pub fn package(package: &LockedPackage) -> Value {
    json!({
        "name": package.name, "version": package.version.as_ref().map(ToString::to_string),
        "source": package.source.as_str(), "commit": package.commit,
        "checksum": package.checksum.to_string(),
    })
}

/// Return stable package rows for a lock.
pub fn packages(lock: &Lock) -> Vec<Value> {
    let mut packages: Vec<_> = lock.packages.iter().collect();
    packages.sort_by_key(|package| (&package.name, &package.source));
    packages.into_iter().map(package).collect()
}

#[cfg(test)]
mod prompt_tests {
    use super::*;

    #[test]
    fn prompt_accepts_only_a_bounded_yes_from_its_reader() {
        for (raw, accepted) in [("y\n", true), ("N\n", false), ("\n", false), ("", false)] {
            let mut out = Vec::new();
            let answer = confirm_from(&mut raw.as_bytes(), &mut out, &[]);
            assert_eq!(matches!(answer, Answer::Accepted), accepted);
            assert_eq!(out, b"Install these? [y/N] ");
        }
        let long = format!("{}y\n", " ".repeat(1_000_000));
        assert!(matches!(
            confirm_from(&mut long.as_bytes(), &mut Vec::new(), &[]),
            Answer::Declined
        ));
    }

    #[test]
    fn review_fields_strip_invisible_separators_and_bound_large_commands() {
        assert_eq!(review_field("raw\u{a0}name\u{2800}"), "rawname");
        let display = review_field(&"x".repeat(1_000_000));
        assert!(display.ends_with("(999744 more characters)"));
        assert!(display.len() < 300);
    }
}
