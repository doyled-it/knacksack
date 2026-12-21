use std::borrow::Cow;

use anstream::adapter::strip_str;
use anstyle::{AnsiColor, Style};
use unicode_width::UnicodeWidthStr;

use crate::output::theme::Theme;

pub(crate) const MIN_WIDTH: usize = 50;
pub(crate) const MIN_HEIGHT: usize = 10;
pub(crate) const MAX_WIDTH: usize = 104;

pub(crate) struct Section {
    pub(crate) title: String,
    pub(crate) lines: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Mode {
    Boxed,
    Plain,
}

impl Mode {
    pub(crate) fn for_width(width: usize) -> Self {
        if width < MIN_WIDTH {
            Self::Plain
        } else {
            Self::Boxed
        }
    }
}

pub(crate) struct KeyHints<'a> {
    pub(crate) wide: &'a str,
    pub(crate) mid: &'a str,
    pub(crate) narrow: &'a str,
}

pub(crate) struct View {
    pub(crate) rows: Vec<String>,
    pub(crate) scroll: usize,
    pub(crate) max_scroll: usize,
}

pub(crate) fn inner_width(width: usize) -> usize {
    match Mode::for_width(width) {
        Mode::Boxed => width.min(MAX_WIDTH) - 4,
        Mode::Plain => width,
    }
}

pub(crate) fn viewport_height(height: usize, decision: &Section) -> usize {
    // The decision uses two framing rows in either mode, followed by the footer.
    height.saturating_sub(decision.lines.len() + 3)
}

pub(crate) fn page_size(viewport: usize) -> usize {
    viewport.saturating_sub(1)
}

pub(crate) fn clamp_scroll(scroll: usize, max: usize) -> usize {
    scroll.min(max)
}

pub(crate) fn scrolled(scroll: usize, delta: isize, max: usize) -> usize {
    clamp_scroll(scroll.saturating_add_signed(delta), max)
}

/// Lay out rows that the caller has already wrapped to the inner width.
pub(crate) fn render(
    theme: &Theme,
    (width, height): (usize, usize),
    scroll: usize,
    sections: &[Section],
    decision: &Section,
    keys: &KeyHints<'_>,
) -> View {
    let frame = Frame {
        theme,
        width: width.min(MAX_WIDTH),
        mode: Mode::for_width(width),
    };
    let viewport = viewport_height(height, decision);

    let plain = frame.mode == Mode::Plain;
    let total = sections
        .iter()
        .map(|section| section.lines.len() + 2)
        .sum::<usize>()
        .saturating_sub(usize::from(plain));
    let max_scroll = total.saturating_sub(viewport);
    let scroll = clamp_scroll(scroll, max_scroll);
    let end = total.min(scroll + viewport);
    let body = sections.iter().enumerate().flat_map(|(index, section)| {
        let separator = (plain && index > 0).then(|| " ".repeat(frame.width));
        separator
            .into_iter()
            .chain(frame.section_rows(section, None))
    });
    let mut rows: Vec<_> = body.skip(scroll).take(viewport).collect();
    rows.resize(viewport, " ".repeat(frame.width));
    let hidden = offscreen(scroll, total - end);
    rows.extend(
        frame
            .section_rows(decision, Some(&hidden))
            .take(height.saturating_sub(viewport + 1)),
    );
    if height > 0 {
        let position = if max_scroll > 0 && scroll < end {
            format!("{}-{end} of {total} ", scroll + 1)
        } else {
            String::new()
        };
        rows.push(frame.footer(keys, &position));
    }

    View {
        rows,
        scroll,
        max_scroll,
    }
}

struct Frame<'a> {
    theme: &'a Theme,
    width: usize,
    mode: Mode,
}

impl Frame<'_> {
    fn section_rows<'a>(
        &'a self,
        section: &'a Section,
        decision: Option<&str>,
    ) -> impl Iterator<Item = String> + 'a {
        let border = border_style(decision.is_some());
        let (first, second, last) = match self.mode {
            Mode::Boxed => {
                let top = self.top_border(&section.title, decision.unwrap_or_default(), border);
                let bottom = self
                    .theme
                    .paint(border, &format!("╰{}╯", "─".repeat(self.width - 2)));
                (top, None, Some(bottom))
            }
            Mode::Plain => {
                let heading = self
                    .theme
                    .paint(Theme::bold(), plain_prefix(&section.title, self.width));
                let heading = pad(&heading, self.width);
                if decision.is_some() {
                    let rule = self.theme.paint(Theme::dim(), &"─".repeat(self.width));
                    (rule, Some(heading), None)
                } else {
                    (heading, None, None)
                }
            }
        };

        let lines = section.lines.iter().map(move |line| match self.mode {
            Mode::Boxed => {
                let rail = self.theme.paint(border, "│");
                let line = pad(line, self.width - 4);
                format!("{rail} {line} {rail}")
            }
            Mode::Plain => pad(line, self.width),
        });
        std::iter::once(first)
            .chain(second)
            .chain(lines)
            .chain(last)
    }

    fn top_border(&self, title: &str, notice: &str, border: Style) -> String {
        let (notice, corner) = if notice.is_empty() {
            (String::new(), "╮")
        } else {
            let notice = plain_prefix(notice, self.width - 10);
            (format!(" {notice} "), "─╮")
        };
        // Leave room for the left corner and dash, spaces around the title,
        // at least one dash after the title, and the right corner.
        let available = self.width - 5 - corner.width() - notice.width();
        let title = plain_prefix(title, available);
        let rule = "─".repeat(available + 1 - title.width());
        let first = self.theme.paint(border, "╭─");
        let title = self.theme.paint(Theme::bold(), title);
        let rule = self.theme.paint(border, &rule);
        let notice = self.theme.paint(Theme::dim(), &notice);
        let corner = self.theme.paint(border, corner);
        format!("{first} {title} {rule}{notice}{corner}")
    }

    fn footer(&self, keys: &KeyHints<'_>, position: &str) -> String {
        let position = if position.width() <= self.width {
            position
        } else {
            ""
        };
        let left_width = self.width - position.width();
        let gap = usize::from(!position.is_empty());
        let available = left_width.saturating_sub(1 + gap);
        let hints = footer_hints(keys, self.width, available);
        self.theme.paint(
            Theme::dim(),
            &format!("{}{position}", pad(&format!(" {hints}"), left_width)),
        )
    }
}

fn border_style(decision: bool) -> Style {
    if decision {
        AnsiColor::Yellow.on_default()
    } else {
        Theme::dim()
    }
}

fn offscreen(above: usize, below: usize) -> String {
    match (above, below) {
        (0, 0) => String::new(),
        (0, below) => format!("↓ {below} more lines"),
        (above, 0) => format!("↑ {above} above"),
        (above, below) => format!("↑ {above} above   ↓ {below} below"),
    }
}

fn footer_hints<'a>(keys: &KeyHints<'a>, width: usize, available: usize) -> &'a str {
    if width >= 90 && keys.wide.width() <= available {
        return keys.wide;
    }
    if width >= 56 && keys.mid.width() <= available {
        return keys.mid;
    }
    let mut hints = keys.narrow;
    while hints.width() > available {
        let Some((rest, _)) = hints.rsplit_once("   ") else {
            return plain_prefix(hints, available).trim_end();
        };
        hints = rest;
    }
    hints
}

fn pad(text: &str, width: usize) -> String {
    let plain = strip_str(text).to_string();
    let prefix = plain_prefix(&plain, width);
    let text = if prefix.len() == plain.len() {
        Cow::Borrowed(text)
    } else {
        painted_prefix(text, prefix.len())
    };
    format!("{text}{}", " ".repeat(width - prefix.width()))
}

fn plain_prefix(text: &str, width: usize) -> &str {
    if text.width() <= width {
        return text;
    }
    let end = text
        .char_indices()
        .skip(1)
        .map(|(end, _)| end)
        .take_while(|&end| text[..end].width() <= width)
        .last()
        .unwrap_or(0);
    &text[..end]
}

/// Preserve the original styles up to the last printable byte and reset before padding.
fn painted_prefix(text: &str, mut bytes: usize) -> Cow<'_, str> {
    if bytes == 0 {
        return Cow::Borrowed("");
    }
    for chunk in strip_str(text) {
        if bytes <= chunk.len() {
            let start = chunk.as_ptr() as usize - text.as_ptr() as usize;
            let prefix = &text[..start + bytes];
            return if prefix.len() == bytes {
                Cow::Borrowed(prefix)
            } else {
                Cow::Owned(format!("{prefix}\x1b[0m"))
            };
        }
        bytes -= chunk.len();
    }
    Cow::Borrowed(text)
}
