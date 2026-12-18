use std::io::{self, BufRead, Read, Write};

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
    writeln!(
        out,
        "  {}  {}",
        theme.paint(Theme::key_yes(), "y"),
        sanitize::text(question.yes),
    )?;
    writeln!(
        out,
        "  {}  {} {}",
        theme.paint(Theme::key_no(), "n"),
        sanitize::text(question.no),
        theme.paint(Theme::bold(), "(default, same as Enter)"),
    )?;
    if let Some(choose) = question.choose {
        writeln!(
            out,
            "  {}  {}",
            theme.paint(Theme::key_choose(), "c"),
            sanitize::text(choose),
        )?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Choice {
    Yes,
    No,
    Choose,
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
    utf8: bool,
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
        Self { utf8 }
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
            assert_eq!(question(Theme::plain(80), &input), plain);
            let painted = question(Theme::coloured(80), &input);
            assert_eq!(painted, coloured);
            assert_eq!(strip_str(&painted).to_string(), plain);
            assert!(painted.is_ascii());
        }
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
                "  y  yes, install everything\n",
                "  n  no, install nothing (default, same as Enter)\n",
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
                Symbols { utf8 },
            )
            .unwrap();
            assert_eq!(out, expected.as_bytes());
            assert_eq!(out.is_ascii(), !utf8);
        }
    }
}
