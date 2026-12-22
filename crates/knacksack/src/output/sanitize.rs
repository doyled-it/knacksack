// Strip untrusted formatting before displaying registry text.
use std::borrow::Cow;

use super::diagnostic::Diagnostic;

pub use knacksack_index::text::{is_unsafe, is_unsafe_entry};

/// Strip a declared power entry for display: the wider entry list, and backticks
/// become apostrophes so an entry cannot close the span it is shown in.
pub fn entry(input: &str) -> String {
    input
        .chars()
        .filter(|&ch| !is_unsafe_entry(ch))
        .map(|ch| if ch == '`' { '\'' } else { ch })
        .collect()
}

pub fn text(input: &str) -> Cow<'_, str> {
    if !input.chars().any(is_unsafe) {
        return Cow::Borrowed(input);
    }
    Cow::Owned(
        input
            .chars()
            .filter_map(|ch| match ch {
                '\t' | '\n' => Some(' '),
                ch if is_unsafe(ch) => None,
                ch => Some(ch),
            })
            .collect(),
    )
}

pub(crate) fn diagnostic(value: &Diagnostic) -> Diagnostic {
    Diagnostic {
        headline: text(&value.headline).into_owned(),
        causes: value
            .causes
            .iter()
            .map(|cause| text(cause).into_owned())
            .collect(),
        body: value.body.clone(),
        help: value
            .help
            .iter()
            .map(|help| text(help).into_owned())
            .collect(),
        code: value.code,
        is_note: value.is_note,
        nested: value
            .nested
            .iter()
            .map(|(index, lines)| {
                (
                    *index,
                    lines
                        .iter()
                        .map(|(depth, line)| (*depth, text(line).into_owned()))
                        .collect(),
                )
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    #[test]
    fn removes_control_and_directional_characters_and_spaces_tabs_and_newlines() {
        let input = "a\x00\x08\x1b\x1f\x7f\u{80}\u{85}\u{9f}\u{061c}\u{200e}\u{200f}\u{202a}\u{202e}\u{2066}\u{2069}\t\n\rb";
        assert_eq!(super::text(input), "a  b");
        assert!(matches!(super::text("clean text 漢字"), Cow::Borrowed(_)));
    }

    #[test]
    fn removes_invisible_layout_and_tag_characters() {
        let input =
            "a\u{200b}\u{2028}\u{2029}\u{2060}\u{2064}\u{feff}\u{fff9}\u{fffb}\u{e0049}\u{e007f}b";
        assert_eq!(super::text(input), "ab");
        assert!(matches!(
            super::text("e\u{301} \u{1f600}"),
            Cow::Borrowed(_)
        ));
    }
}
