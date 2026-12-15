use unicode_width::UnicodeWidthStr;

pub fn decide_width(columns_env: Option<&str>, terminal: Option<usize>) -> usize {
    columns_env
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|&width| width > 0)
        .or(terminal.filter(|&width| width > 0))
        .unwrap_or(80)
}

pub fn wrap_width(width: usize) -> usize {
    width.clamp(20, 100)
}

/// Wrap plain text by display columns before painting. Whitespace collapses to single
/// spaces between words, and empty or whitespace-only text produces no lines.
pub fn wrap(text: &str, width: usize, first_indent: &str, rest_indent: &str) -> Vec<String> {
    let words = words(text);
    let mut words = words.iter().map(String::as_str);
    let Some(first_word) = words.next() else {
        return Vec::new();
    };

    let mut lines = Vec::new();
    let mut line = format!("{first_indent}{first_word}");
    let mut line_width = first_indent.width() + first_word.width();
    let rest_indent_width = rest_indent.width();

    for word in words {
        let word_width = word.width();
        if line_width + 1 + word_width <= width {
            line.push(' ');
            line.push_str(word);
            line_width += 1 + word_width;
        } else {
            lines.push(line);
            line = format!("{rest_indent}{word}");
            line_width = rest_indent_width + word_width;
        }
    }

    lines.push(line);
    lines
}

/// Split into words, keeping a backticked span (a command or a path with spaces) as one
/// word so it can be copied from a single line. A backtick that never closes is plain text.
fn words(text: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    let mut open: Option<usize> = None;
    for word in text.split_whitespace() {
        let ticks = word.matches('`').count() % 2 == 1;
        match open {
            Some(start) => {
                let span = &mut words[start];
                span.push(' ');
                span.push_str(word);
                if ticks {
                    open = None;
                }
            }
            None => {
                if ticks {
                    open = Some(words.len());
                }
                words.push(word.to_owned());
            }
        }
    }
    if let Some(start) = open {
        // Unclosed: put the words back apart.
        let joined = words.split_off(start).remove(0);
        words.extend(joined.split(' ').map(str::to_owned));
    }
    words
}

#[cfg(test)]
mod tests {
    use super::{decide_width, wrap, wrap_width};

    #[test]
    fn width_prefers_positive_columns_then_terminal_then_default() {
        assert_eq!(decide_width(Some("120"), Some(40)), 120);
        assert_eq!(decide_width(Some("1"), None), 1);
        assert_eq!(decide_width(None, Some(40)), 40);
        assert_eq!(decide_width(None, Some(0)), 80);
        assert_eq!(decide_width(None, None), 80);

        for columns in [
            "",
            "0",
            "-10",
            "10.5",
            " 80",
            "auto",
            "999999999999999999999999999999999",
        ] {
            assert_eq!(decide_width(Some(columns), Some(20)), 20, "{columns:?}");
            assert_eq!(decide_width(Some(columns), None), 80, "{columns:?}");
        }
    }

    #[test]
    fn wrapping_width_stays_between_twenty_and_one_hundred() {
        for (width, expected) in [
            (0, 20),
            (20, 20),
            (40, 40),
            (80, 80),
            (100, 100),
            (120, 100),
        ] {
            assert_eq!(wrap_width(width), expected);
        }
    }

    #[test]
    fn wrap_respects_the_supplied_width_and_indents() {
        let text = ["123456789"].repeat(12).join(" ");

        for (width, words_per_line) in [
            (20, &[1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1][..]),
            (40, &[3, 3, 3, 3]),
            (80, &[7, 5]),
            (120, &[11, 1]),
        ] {
            let expected: Vec<_> = words_per_line
                .iter()
                .enumerate()
                .map(|(index, &count)| {
                    let indent = if index == 0 { "> " } else { "  " };
                    format!("{indent}{}", ["123456789"].repeat(count).join(" "))
                })
                .collect();
            assert_eq!(wrap(&text, width, "> ", "  "), expected, "width {width}");
        }
    }

    #[test]
    fn wrap_measures_display_columns_and_keeps_long_words_whole() {
        assert_eq!(
            wrap("界界界界界界界界 a b", 20, "> ", "  "),
            ["> 界界界界界界界界 a", "  b"]
        );
        assert_eq!(
            wrap("abcdefghijklmnopqrstuvwxyz next", 20, "> ", "  "),
            ["> abcdefghijklmnopqrstuvwxyz", "  next"]
        );
    }

    #[test]
    fn wrap_never_splits_a_backticked_command() {
        assert_eq!(
            wrap(
                "run `ks info team/example` to list its versions",
                30,
                "> ",
                "  "
            ),
            ["> run `ks info team/example`", "  to list its versions"]
        );
        // A span longer than the width sits alone on its line, unbroken.
        assert_eq!(
            wrap(
                "run `ks info team/example` to list its versions",
                20,
                "> ",
                "  "
            ),
            [
                "> run",
                "  `ks info team/example`",
                "  to list its",
                "  versions"
            ]
        );
        // Whitespace inside a span collapses like everywhere else.
        assert_eq!(wrap("a `b   c` d", 40, "", ""), ["a `b c` d"]);
        // An unclosed backtick does not glue the rest of the text together.
        assert_eq!(wrap("a `b c d", 6, "", ""), ["a `b c", "d"]);
    }

    #[test]
    fn wrap_collapses_whitespace_and_ignores_blank_text() {
        assert!(wrap("", 20, "> ", "  ").is_empty());
        assert!(wrap(" \t\n", 20, "> ", "  ").is_empty());
        assert_eq!(
            wrap(" one\t two\nthree  ", 20, "> ", "  "),
            ["> one two three"]
        );
    }
}
