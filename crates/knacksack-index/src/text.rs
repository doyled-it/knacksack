//! Characters that must never reach a terminal or a rendered list unchanged.

/// True for control, bidirectional, zero-width-space and tag characters that can hide
/// or reorder text. This is the list for prose such as descriptions and yank reasons,
/// which may legitimately hold emoji sequences, joiners and non-ASCII spaces.
pub fn is_unsafe(ch: char) -> bool {
    ch.is_control()
        || matches!(
            ch,
            '\u{061c}'
                | '\u{200b}'
                | '\u{200e}'
                | '\u{200f}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{2064}'
                | '\u{2066}'..='\u{2069}'
                | '\u{feff}'
                | '\u{fff9}'..='\u{fffb}'
                | '\u{e0000}'..='\u{e007f}'
        )
}

/// True for everything `is_unsafe` flags plus joiners, variation selectors, fillers
/// and non-ASCII spaces that can make one string look like another. This is the list
/// for identifiers and declared power entries, which have no use for them.
pub fn is_unsafe_entry(ch: char) -> bool {
    is_unsafe(ch)
        || matches!(
            ch,
            '\u{00a0}'
                | '\u{00ad}'
                | '\u{034f}'
                | '\u{115f}'..='\u{1160}'
                | '\u{1680}'
                | '\u{17b4}'..='\u{17b5}'
                | '\u{180b}'..='\u{180f}'
                | '\u{2000}'..='\u{200f}'
                | '\u{2028}'..='\u{202f}'
                | '\u{205f}'..='\u{206f}'
                | '\u{2800}'
                | '\u{3000}'
                | '\u{3164}'
                | '\u{fe00}'..='\u{fe0f}'
                | '\u{ffa0}'
                | '\u{fffc}'
                | '\u{1bca0}'..='\u{1bca3}'
                | '\u{1d173}'..='\u{1d17a}'
                | '\u{e0000}'..='\u{e0fff}'
        )
}

#[cfg(test)]
mod tests {
    use super::{is_unsafe, is_unsafe_entry};

    #[test]
    fn prose_keeps_joiners_selectors_and_spaces() {
        for ch in [
            '\u{200c}',
            '\u{200d}',
            '\u{fe0f}',
            '\u{a0}',
            '\u{202f}',
            '\u{3000}',
            '\u{2010}',
            '\u{2027}',
            '\u{0915}',
            '界',
            '\u{1f600}',
        ] {
            assert!(!is_unsafe(ch), "{:?}", ch);
        }
        for ch in [
            '\u{1b}',
            '\u{7f}',
            '\u{9b}',
            '\u{200b}',
            '\u{200e}',
            '\u{2028}',
            '\u{2029}',
            '\u{202e}',
            '\u{2066}',
            '\u{feff}',
            '\u{e0041}',
        ] {
            assert!(is_unsafe(ch), "{:?}", ch);
        }
    }

    #[test]
    fn entries_also_refuse_hiding_and_lookalike_space_characters() {
        for ch in [
            '\u{1b}',
            '\u{7f}',
            '\u{9b}',
            '\u{a0}',
            '\u{ad}',
            '\u{34f}',
            '\u{61c}',
            '\u{115f}',
            '\u{200b}',
            '\u{200c}',
            '\u{200d}',
            '\u{200e}',
            '\u{2028}',
            '\u{2029}',
            '\u{202e}',
            '\u{202f}',
            '\u{2060}',
            '\u{2066}',
            '\u{2800}',
            '\u{3000}',
            '\u{3164}',
            '\u{fe0f}',
            '\u{feff}',
            '\u{ffa0}',
            '\u{fffc}',
            '\u{e0041}',
            '\u{e0100}',
        ] {
            assert!(is_unsafe_entry(ch), "{:?}", ch);
        }
        for ch in [
            'a',
            ' ',
            '~',
            '/',
            '.',
            '-',
            '_',
            '*',
            'é',
            '界',
            '\u{2010}',
            '\u{2027}',
            '\u{0915}',
            '\u{1f600}',
        ] {
            assert!(!is_unsafe_entry(ch), "{:?}", ch);
        }
    }
}
