use super::driver::Answer;
use crate::output::{
    prompt::{self, Symbols},
    sanitize,
    theme::Theme,
    width::wrap,
};
use std::io::{self, Write};

pub(crate) struct SummaryInput<'a> {
    pub(crate) answered_text: &'a str,
    pub(crate) answer_word: &'a str,
    pub(crate) answer: Answer,
    pub(crate) approved: Vec<String>,
    pub(crate) left_out: Vec<String>,
    pub(crate) pointer: Option<String>,
}

pub(crate) fn write_summary(
    out: &mut impl Write,
    theme: &Theme,
    input: &SummaryInput<'_>,
    symbols: Symbols,
) -> io::Result<()> {
    prompt::write_answered(out, theme, input.answered_text, input.answer_word, symbols)?;
    if input.answer == Answer::Yes {
        for (label, items) in [
            ("  approved  ", &input.approved),
            ("  left out  ", &input.left_out),
        ] {
            let joined = items.join(", ");
            for line in wrap(&sanitize::text(&joined), theme.width, label, "            ") {
                writeln!(out, "{line}")?;
            }
        }
        if let Some(pointer) = &input.pointer {
            let line = format!("  Full review again: {}", sanitize::text(pointer));
            writeln!(out, "{}", theme.paint(Theme::dim(), &line))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
