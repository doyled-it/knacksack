use std::io::{self, BufRead, Read, Write};

use anstyle::Style;
use unicode_width::UnicodeWidthStr;

use super::{sanitize, theme::Theme, width::wrap};

pub struct Question<'a> {
    pub text: &'a str,
    pub yes: &'a str,
    pub no: &'a str,
    pub choose: Option<&'a str>,
}

pub fn write_question(
    out: &mut impl Write,
    theme: &Theme,
    question: &Question<'_>,
) -> io::Result<()> {
    write_question_with_context(out, theme, question, |_| Ok(()))
}

pub(crate) fn write_question_with_context<W: Write>(
    out: &mut W,
    theme: &Theme,
    question: &Question<'_>,
    context: impl FnOnce(&mut W) -> io::Result<()>,
) -> io::Result<()> {
    let text = sanitize::text(question.text);
    let mut lines = wrap(&text, theme.width.saturating_sub(2), "", "").into_iter();
    let marker = theme.paint(Theme::strong(), "?");
    if let Some(first) = lines.next() {
        writeln!(out, "{marker} {}", theme.paint(Theme::bold(), &first))?;
    } else {
        writeln!(out, "{marker}")?;
    }
    for line in lines {
        writeln!(out, "  {}", theme.paint(Theme::bold(), &line))?;
    }
    context(out)?;
    write_option(out, theme, "y", Theme::key_yes(), question.yes, false)?;
    write_option(out, theme, "n", Theme::key_no(), question.no, true)?;
    if let Some(choose) = question.choose {
        write_option(out, theme, "c", Theme::key_choose(), choose, false)?;
    }
    Ok(())
}

fn write_option(
    out: &mut impl Write,
    theme: &Theme,
    key: &str,
    style: Style,
    label: &str,
    default: bool,
) -> io::Result<()> {
    const HANG: &str = "     ";
    const DEFAULT_HINT: &str = "(default, same as Enter)";
    let width = theme.width.saturating_sub(HANG.len());
    let label = sanitize::text(label);
    let lines = if label.width() <= width {
        vec![label.into_owned()]
    } else {
        wrap(&label, width, "", "")
    };
    let mut lines = lines.iter().peekable();
    write!(out, "  {}  ", theme.paint(style, key))?;
    let mut last_width = 0;
    while let Some(line) = lines.next() {
        write!(out, "{line}")?;
        last_width = line.width();
        if lines.peek().is_some() {
            write!(out, "\n{HANG}")?;
        }
    }
    if !default {
        return writeln!(out);
    }
    if last_width + 1 + DEFAULT_HINT.width() <= width {
        return writeln!(out, " {}", theme.paint(Theme::bold(), DEFAULT_HINT));
    }
    writeln!(out)?;
    for line in wrap(DEFAULT_HINT, width, "", "") {
        writeln!(out, "{HANG}{}", theme.paint(Theme::bold(), &line))?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Choice {
    Yes,
    No,
    Choose,
}

/// Whether a question can take one keypress without echo. Needs terminals on
/// both streams, a `TERM` other than `dumb` and a UTF-8 locale; anything else
/// reads a line.
pub(crate) fn keypress_available(stdin_terminal: bool, stderr_terminal: bool) -> bool {
    stdin_terminal && stderr_terminal && Symbols::from_process().utf8
}

/// Write a question and read the answer.
///
/// With `keypress`, read one key in raw mode so nothing is echoed, then erase
/// the question lines for a yes or no so the caller's answered line replaces
/// them. A choose answer leaves the question in place. When raw mode is
/// unavailable, or `keypress` is off, read a line as `read_choice` does.
pub(crate) fn ask_choice<I: BufRead, W: Write>(
    input: &mut I,
    out: &mut W,
    keypress: bool,
    can_choose: bool,
    render: impl FnOnce(&mut Vec<u8>) -> io::Result<()>,
) -> io::Result<Option<Choice>> {
    let keys = keypress.then_some(super::selector::read_key_choice);
    ask_with(input, out, keys, can_choose, render)
}

fn ask_with<I: BufRead, W: Write, ReadKey: FnOnce(bool) -> io::Result<Choice>>(
    input: &mut I,
    out: &mut W,
    keys: Option<impl FnOnce() -> io::Result<ReadKey>>,
    can_choose: bool,
    render: impl FnOnce(&mut Vec<u8>) -> io::Result<()>,
) -> io::Result<Option<Choice>> {
    if super::terminal_signal::interrupted() {
        return Ok(Some(Choice::No));
    }
    let mut block = Vec::new();
    render(&mut block)?;
    let lines = block.iter().filter(|&&byte| byte == b'\n').count();
    let keys = keys.and_then(|prepare| prepare().ok());
    if keys.is_some() {
        // Raw mode disables the terminal's newline translation.
        for line in block.split_inclusive(|&byte| byte == b'\n') {
            if let Some(line) = line.strip_suffix(b"\n") {
                out.write_all(line)?;
                out.write_all(b"\r\n")?;
            } else {
                out.write_all(line)?;
            }
        }
    } else {
        out.write_all(&block)?;
    }
    out.flush()?;
    if let Some(keys) = keys
        && let Ok(choice) = crate::progress::wait_for_answer(|| keys(can_choose))
    {
        if choice != Choice::Choose && lines > 0 {
            write!(out, "\x1b[{lines}A\x1b[J")?;
            out.flush()?;
        }
        return Ok(Some(choice));
    }
    if super::terminal_signal::interrupted() {
        return Ok(Some(Choice::No));
    }
    Ok(crate::progress::wait_for_answer(|| {
        read_choice(input, can_choose)
    }))
}

pub fn read_choice(input: &mut impl BufRead, can_choose: bool) -> Option<Choice> {
    const LIMIT: usize = 64;
    let mut line = Vec::new();
    let size = input
        .take((LIMIT + 1) as u64)
        .read_until(b'\n', &mut line)
        .ok()?;
    if size == 0 || size > LIMIT {
        return None;
    }
    let key = line
        .strip_suffix(b"\r\n")
        .or_else(|| line.strip_suffix(b"\n"))
        .unwrap_or(&line);
    Some(match key {
        b"y" | b"Y" => Choice::Yes,
        b"c" | b"C" if can_choose => Choice::Choose,
        _ => Choice::No,
    })
}

#[derive(Clone, Copy, Debug)]
pub struct Symbols {
    pub(crate) utf8: bool,
    pub(crate) keypress: bool,
}

impl Symbols {
    pub fn detect(env: &dyn Fn(&str) -> Option<String>) -> Self {
        let utf8 = env("TERM").is_some_and(|term| term != "dumb")
            && ["LC_ALL", "LC_CTYPE", "LANG"]
                .into_iter()
                .filter_map(env)
                .find(|locale| !locale.is_empty())
                .is_some_and(|locale| {
                    let locale = locale.to_ascii_lowercase();
                    locale.contains("utf-8") || locale.contains("utf8")
                });
        Self {
            utf8,
            keypress: false,
        }
    }

    /// Answer questions with one keypress when `available`, as decided by
    /// `keypress_available` for the real terminals.
    #[must_use]
    pub(crate) fn with_keypress(self, available: bool) -> Self {
        Self {
            keypress: available && self.utf8,
            ..self
        }
    }

    pub fn from_process() -> Self {
        Self::detect(&|name| std::env::var(name).ok())
    }
}

pub fn write_answered(
    out: &mut impl Write,
    theme: &Theme,
    text: &str,
    answer: &str,
    symbols: Symbols,
) -> io::Result<()> {
    let text = theme.paint(Theme::bold(), &sanitize::text(text));
    let answer = theme.paint(Theme::path(), &sanitize::text(answer));
    if symbols.utf8 {
        let check = theme.paint(Theme::check(), "\u{2714}");
        let separator = theme.paint(Theme::dim(), "\u{00b7}");
        writeln!(out, "{check} {text} {separator} {answer}")
    } else {
        writeln!(out, "{text} {answer}")
    }
}

#[cfg(test)]
mod tests {
    use anstream::adapter::strip_str;

    use super::*;
    use crate::output::theme::Theme;

    const QUESTION: Question<'_> = Question {
        text: "Let claude-security run this code?",
        yes: "yes, install everything",
        no: "no, install nothing",
        choose: Some("choose parts to leave out"),
    };

    const PLAIN: &str = concat!(
        "? Let claude-security run this code?\n",
        "  y  yes, install everything\n",
        "  n  no, install nothing (default, same as Enter)\n",
    );

    const COLOURED: &str = concat!(
        "\x1b[1m\x1b[33m?\x1b[0m \x1b[1mLet claude-security run this code?\x1b[0m\n",
        "  \x1b[1m\x1b[32my\x1b[0m  yes, install everything\n",
        "  \x1b[1m\x1b[31mn\x1b[0m  no, install nothing \x1b[1m(default, same as Enter)\x1b[0m\n",
    );

    fn question(theme: Theme, question: &Question<'_>) -> String {
        let mut out = Vec::new();
        write_question(&mut out, &theme, question).unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn question_has_exact_key_rows_and_styles() {
        for (input, plain, coloured) in [
            (
                QUESTION,
                format!("{PLAIN}  c  choose parts to leave out\n"),
                format!("{COLOURED}  \x1b[1m\x1b[36mc\x1b[0m  choose parts to leave out\n"),
            ),
            (
                Question {
                    choose: None,
                    ..QUESTION
                },
                PLAIN.into(),
                COLOURED.into(),
            ),
        ] {
            for width in [80, 100] {
                assert_eq!(question(Theme::plain(width), &input), plain);
                let painted = question(Theme::coloured(width), &input);
                assert_eq!(painted, coloured);
                assert_eq!(strip_str(&painted).to_string(), plain);
                assert!(painted.is_ascii());
            }
        }
    }

    #[test]
    fn wraps_the_default_hint_at_44_columns_with_its_style() {
        let painted = question(Theme::coloured(44), &QUESTION);
        assert_eq!(
            strip_str(&painted).to_string(),
            concat!(
                "? Let claude-security run this code?\n",
                "  y  yes, install everything\n",
                "  n  no, install nothing\n",
                "     (default, same as Enter)\n",
                "  c  choose parts to leave out\n",
            )
        );
        assert!(painted.contains("\n     \x1b[1m(default, same as Enter)\x1b[0m\n"));
    }

    #[test]
    fn wraps_long_options_after_the_context_at_60_columns() {
        let input = Question {
            yes: "yes, install everything selected for both Claude Code and Codex",
            choose: Some("choose hooks and servers to leave out of this installation"),
            ..QUESTION
        };
        let mut out = Vec::new();
        write_question_with_context(&mut out, &Theme::plain(60), &input, |out| {
            writeln!(out, "  Left out: one hook")
        })
        .unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            concat!(
                "? Let claude-security run this code?\n",
                "  Left out: one hook\n",
                "  y  yes, install everything selected for both Claude Code\n",
                "     and Codex\n",
                "  n  no, install nothing (default, same as Enter)\n",
                "  c  choose hooks and servers to leave out of this\n",
                "     installation\n",
            )
        );
    }

    #[test]
    fn wraps_question_text_without_splitting_backticked_spans() {
        let input = Question {
            text: "Let very-long-plugin run `ks info team/example` on this machine?",
            choose: None,
            ..QUESTION
        };
        assert_eq!(
            question(Theme::plain(22), &input),
            concat!(
                "? Let very-long-plugin\n",
                "  run\n",
                "  `ks info team/example`\n",
                "  on this machine?\n",
                "  y  yes, install\n",
                "     everything\n",
                "  n  no, install\n",
                "     nothing\n",
                "     (default, same as\n",
                "     Enter)\n",
            )
        );
    }

    #[test]
    fn sanitizes_the_question_and_each_choice_label() {
        let input = Question {
            text: "Let \u{202e}this run?",
            yes: "yes,\ninstall",
            no: "no,\tleave it",
            choose: Some("choose\x00 parts"),
        };
        assert_eq!(
            question(Theme::plain(80), &input),
            concat!(
                "? Let this run?\n",
                "  y  yes, install\n",
                "  n  no, leave it (default, same as Enter)\n",
                "  c  choose parts\n",
            )
        );
    }

    #[test]
    fn recognizes_only_the_available_single_letter_keys() {
        for (line, can_choose, expected) in [
            ("y\n", false, Choice::Yes),
            ("Y\n", false, Choice::Yes),
            ("Y\r\n", true, Choice::Yes),
            ("y", false, Choice::Yes),
            ("n\n", true, Choice::No),
            ("N\n", false, Choice::No),
            ("\n", false, Choice::No),
            ("yes\n", false, Choice::No),
            (" y \n", false, Choice::No),
            ("c\n", true, Choice::Choose),
            ("C\n", true, Choice::Choose),
            ("c\n", false, Choice::No),
            ("C\n", false, Choice::No),
        ] {
            assert_eq!(
                read_choice(&mut line.as_bytes(), can_choose),
                Some(expected)
            );
        }
        assert_eq!(read_choice(&mut &b"\xff\n"[..], false), Some(Choice::No));
    }

    #[test]
    fn reads_one_line_and_rejects_eof_or_more_than_64_bytes() {
        let mut lines = &b"c\ny\n"[..];
        assert_eq!(read_choice(&mut lines, true), Some(Choice::Choose));
        assert_eq!(read_choice(&mut lines, true), Some(Choice::Yes));
        assert_eq!(read_choice(&mut lines, true), None);

        let at_limit = format!("{}\n", "a".repeat(63));
        assert_eq!(
            read_choice(&mut at_limit.as_bytes(), false),
            Some(Choice::No)
        );
        let over_limit = format!("{}\n", "a".repeat(64));
        assert_eq!(read_choice(&mut over_limit.as_bytes(), false), None);
    }

    #[test]
    fn detects_utf8_using_locale_precedence_and_term() {
        for (lc_all, lc_ctype, lang, term, utf8) in [
            (None, None, Some("en_US.UTF-8"), Some("xterm"), true),
            (None, None, Some("C"), Some("xterm"), false),
            (None, None, Some("POSIX"), Some("xterm"), false),
            (Some("C"), None, Some("en_US.UTF-8"), Some("xterm"), false),
            (Some(""), Some("C.UtF8"), Some("C"), Some("xterm"), true),
            (None, Some("C"), Some("en_US.UTF-8"), Some("xterm"), false),
            (None, None, Some("en_US.UTF-8"), Some("dumb"), false),
            (None, None, Some("en_US.UTF-8"), None, false),
            (None, None, None, Some("xterm"), false),
        ] {
            let symbols = Symbols::detect(&|name| {
                match name {
                    "LC_ALL" => lc_all,
                    "LC_CTYPE" => lc_ctype,
                    "LANG" => lang,
                    "TERM" => term,
                    _ => None,
                }
                .map(str::to_owned)
            });
            assert_eq!(
                symbols.utf8, utf8,
                "{lc_all:?} {lc_ctype:?} {lang:?} {term:?}"
            );
        }
    }

    #[test]
    fn answered_line_has_exact_utf8_and_fallback_forms() {
        for (theme, utf8, expected) in [
            (
                Theme::plain(80),
                true,
                "\u{2714} Let this run? \u{00b7} skipped 2\n",
            ),
            (Theme::plain(80), false, "Let this run? skipped 2\n"),
            (
                Theme::coloured(80),
                true,
                "\x1b[32m\u{2714}\x1b[0m \x1b[1mLet this run?\x1b[0m \x1b[2m\u{00b7}\x1b[0m \x1b[36mskipped 2\x1b[0m\n",
            ),
            (
                Theme::coloured(80),
                false,
                "\x1b[1mLet this run?\x1b[0m \x1b[36mskipped 2\x1b[0m\n",
            ),
        ] {
            let mut out = Vec::new();
            write_answered(
                &mut out,
                &theme,
                "Let this\nrun?",
                "skipped \u{202e}2",
                Symbols {
                    utf8,
                    keypress: false,
                },
            )
            .unwrap();
            assert_eq!(out, expected.as_bytes());
            assert_eq!(out.is_ascii(), !utf8);
        }
    }

    fn render(block: &mut Vec<u8>) -> io::Result<()> {
        block.extend_from_slice(b"? Question?\n  y  yes\n  n  no\n");
        Ok(())
    }

    fn asked(
        keys: Option<io::Result<Choice>>,
        line: &str,
        can_choose: bool,
    ) -> (Option<Choice>, String) {
        let mut out = Vec::new();
        let choice = ask_with(
            &mut line.as_bytes(),
            &mut out,
            keys.map(|key| move || key.map(|choice| move |_| Ok(choice))),
            can_choose,
            render,
        )
        .unwrap();
        (choice, String::from_utf8(out).unwrap())
    }

    #[test]
    fn a_keypress_answer_erases_the_question_for_the_answered_line() {
        let (choice, out) = asked(Some(Ok(Choice::Yes)), "", false);
        assert_eq!(choice, Some(Choice::Yes));
        assert_eq!(out, "? Question?\r\n  y  yes\r\n  n  no\r\n\x1b[3A\x1b[J");
        let (choice, out) = asked(Some(Ok(Choice::No)), "", false);
        assert_eq!(choice, Some(Choice::No));
        assert!(out.ends_with("\x1b[3A\x1b[J"), "{out:?}");
    }

    #[test]
    fn choosing_leaves_the_question_in_place_for_the_picker() {
        let (choice, out) = asked(Some(Ok(Choice::Choose)), "", true);
        assert_eq!(choice, Some(Choice::Choose));
        assert_eq!(out, "? Question?\r\n  y  yes\r\n  n  no\r\n");
    }

    #[test]
    fn without_a_keypress_the_answer_is_read_as_a_line() {
        let (choice, out) = asked(None::<io::Result<Choice>>, "y\n", false);
        assert_eq!(choice, Some(Choice::Yes));
        assert!(!out.contains('\x1b'), "{out:?}");
        let (choice, out) = asked(Some(Err(io::Error::other("no raw mode"))), "c\n", true);
        assert_eq!(choice, Some(Choice::Choose));
        assert!(!out.contains('\x1b'), "{out:?}");
    }

    #[test]
    fn keypresses_need_utf8_terminals_on_both_streams() {
        assert!(!keypress_available(false, true));
        assert!(!keypress_available(true, false));
        let utf8 = Symbols::detect(&|name| match name {
            "TERM" => Some("xterm".into()),
            "LANG" => Some("en_US.UTF-8".into()),
            _ => None,
        });
        assert!(utf8.with_keypress(true).keypress);
        assert!(!utf8.with_keypress(false).keypress);
        let dumb = Symbols::detect(&|name| (name == "TERM").then(|| "dumb".into()));
        assert!(!dumb.with_keypress(true).keypress);
    }
}
