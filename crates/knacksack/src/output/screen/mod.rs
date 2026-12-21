pub(crate) mod driver;
pub(crate) mod keys;
pub(crate) mod layout;
pub(crate) mod session;
pub(crate) mod summary;

use std::io::{self, IsTerminal};

use crate::Globals;

use super::{
    prompt::{self, Question, Symbols},
    theme::Theme,
};
use driver::QuestionView;
use layout::KeyHints;
use session::{StderrTerminal, Terminal};

pub(super) const NO_CHOOSE_HINTS: KeyHints<'static> = KeyHints {
    wide: "↑↓ j k scroll   PgUp PgDn page   y yes   n no   Ctrl-C cancel",
    mid: "↑↓ scroll   PgUp/PgDn page   y n   Ctrl-C cancel",
    narrow: "↑↓ scroll   y yes   n no",
};

pub(super) fn enabled<'env>(
    stdin_terminal: bool,
    stderr_terminal: bool,
    rows: usize,
    env: &dyn Fn(&str) -> Option<&'env str>,
    json: bool,
    quiet: bool,
    utf8: bool,
) -> bool {
    stdin_terminal
        && stderr_terminal
        && rows >= layout::MIN_HEIGHT
        && !json
        && !quiet
        && utf8
        && env("TERM").is_some_and(|term| !term.is_empty() && term != "dumb")
        && matches!(env("CI"), None | Some(""))
        && matches!(env("KNACKSACK_NO_FULLSCREEN"), None | Some("" | "0"))
}

pub(super) fn available(globals: &Globals, symbols: Symbols) -> bool {
    let term = std::env::var_os("TERM");
    let ci = std::env::var_os("CI");
    let opt_out = std::env::var_os("KNACKSACK_NO_FULLSCREEN");
    let lookup = |name: &str| {
        let value = match name {
            "TERM" => term.as_deref(),
            "CI" => ci.as_deref(),
            "KNACKSACK_NO_FULLSCREEN" => opt_out.as_deref(),
            _ => None,
        };
        value.map(|value| value.to_str().unwrap_or("\u{fffd}"))
    };
    enabled(
        io::stdin().is_terminal(),
        io::stderr().is_terminal(),
        StderrTerminal
            .size()
            .map_or(0, |(_, rows)| usize::from(rows)),
        &lookup,
        globals.json,
        globals.quiet,
        symbols.utf8,
    )
}

pub(super) fn question_view<'a>(
    theme: &Theme,
    question: &Question<'_>,
    left_out: &[String],
    hints: KeyHints<'a>,
) -> QuestionView<'a> {
    let mut bytes = Vec::new();
    prompt::write_question_with_context(&mut bytes, theme, question, |out| {
        if left_out.is_empty() {
            return Ok(());
        }
        super::sync::write_wrapped_plain(
            out,
            theme,
            &format!("Left out: {}", left_out.join(", ")),
            "  ",
            "    ",
        )
    })
    .expect("writing a question to a Vec cannot fail");
    QuestionView {
        lines: lines(bytes),
        choose_offered: question.choose.is_some(),
        hints,
    }
}

pub(super) fn lines(bytes: Vec<u8>) -> Vec<String> {
    String::from_utf8(bytes)
        .expect("renderers write UTF-8")
        .lines()
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
pub(super) use session::tests as test_terminal;

#[cfg(test)]
mod tests;

#[cfg(test)]
#[test]
fn enablement_requires_each_terminal_condition() {
    let check = |input, output, rows, json, quiet, utf8, term, ci, opt_out| {
        enabled(
            input,
            output,
            rows,
            &|name| match name {
                "TERM" => term,
                "CI" => ci,
                "KNACKSACK_NO_FULLSCREEN" => opt_out,
                _ => None,
            },
            json,
            quiet,
            utf8,
        )
    };
    let term = Some("xterm");
    assert!(check(true, true, 10, false, false, true, term, None, None));
    assert!(check(
        true,
        true,
        10,
        false,
        false,
        true,
        term,
        Some(""),
        Some("")
    ));
    assert!(check(
        true,
        true,
        10,
        false,
        false,
        true,
        term,
        None,
        Some("0")
    ));
    assert!(!check(
        false, true, 10, false, false, true, term, None, None
    ));
    assert!(!check(
        true, false, 10, false, false, true, term, None, None
    ));
    assert!(!check(true, true, 9, false, false, true, term, None, None));
    assert!(!check(true, true, 10, true, false, true, term, None, None));
    assert!(!check(true, true, 10, false, true, true, term, None, None));
    assert!(!check(
        true, true, 10, false, false, false, term, None, None
    ));
    for term in [None, Some(""), Some("dumb")] {
        assert!(!check(true, true, 10, false, false, true, term, None, None));
    }
    assert!(!check(
        true,
        true,
        10,
        false,
        false,
        true,
        term,
        Some("1"),
        None
    ));
    assert!(!check(
        true,
        true,
        10,
        false,
        false,
        true,
        term,
        None,
        Some("1")
    ));
}
