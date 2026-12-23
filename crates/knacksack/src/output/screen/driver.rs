use crossterm::event::{Event, KeyCode, KeyEventKind};
use std::{borrow::Cow, io, ops::Range, time::Duration};

use super::{
    keys::{self, ScreenKey},
    layout::{self, KeyHints, Mode, Section},
    session::{ScreenSession, Terminal},
};
use crate::output::{sanitize, terminal_signal, theme::Theme, width::wrap};

const PICKER_HINTS: KeyHints<'static> = KeyHints {
    wide: "↑↓ j k move   Space select or clear   Enter continue   Esc back   Ctrl-C cancel",
    mid: "↑↓ move   Space select or clear   Enter continue   Esc back   Ctrl-C cancel",
    narrow: "↑↓ move   Space select   Enter continue   Esc back",
};
const CLEAR: &str = "\x1b[2J\x1b[H";
const TOO_SMALL: &str = "Window too small. Enlarge it, or press n to decline.";

pub(crate) trait ScreenModel {
    fn sections(&self, inner: usize, plain: bool) -> Vec<Section>;
    fn question(&self, inner: usize, checked: &[bool]) -> QuestionView<'_>;
    fn picker_title(&self) -> String;
    fn picker_lines(&self, inner: usize, checked: &[bool], focus: usize) -> PickerView;
    fn picker_rows(&self) -> usize;
    fn left_out_labels(&self, checked: &[bool]) -> Vec<String>;
    fn selection_is_empty(&self, checked: &[bool]) -> bool {
        checked.iter().all(|checked| !checked)
    }
}

pub(crate) struct QuestionView<'a> {
    pub(crate) lines: Vec<String>,
    pub(crate) choose_offered: bool,
    pub(crate) hints: KeyHints<'a>,
}

pub(crate) struct PickerView {
    /// Painted rows without the picker heading or instructions.
    pub(crate) lines: Vec<String>,
    /// Physical lines occupied by the focused row, including its detail.
    pub(crate) focused: Range<usize>,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) enum Answer {
    Yes,
    No,
    NothingSelected,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Outcome {
    pub(crate) answer: Answer,
    pub(crate) checked: Vec<bool>,
}

#[derive(Debug)]
pub(crate) enum RunError {
    BeforeFrame,
    DuringReview(io::Error),
}

impl From<io::Error> for RunError {
    fn from(error: io::Error) -> Self {
        Self::DuringReview(error)
    }
}

pub(crate) fn run(
    terminal: &mut impl Terminal,
    theme: &Theme,
    model: &dyn ScreenModel,
    can_choose: bool,
) -> Result<Outcome, RunError> {
    let mut checked = vec![true; model.picker_rows()];
    if terminal_signal::interrupted() {
        return Ok(Outcome {
            answer: Answer::No,
            checked,
        });
    }
    let size = dimensions(terminal.size().map_err(|_| RunError::BeforeFrame)?);
    if !window_fits(size)
        || fits_decision(
            size,
            &decision(
                model.question(layout::inner_width(size.0), &checked).lines,
                size.0,
            ),
        )
        .is_none()
    {
        return Err(RunError::BeforeFrame);
    }
    let signals = terminal_signal::Guard::defer().map_err(|_| RunError::BeforeFrame)?;
    if signals.is_none() || terminal_signal::interrupted() {
        return Ok(Outcome {
            answer: Answer::No,
            checked,
        });
    }
    let mut session = ScreenSession::start(terminal).map_err(|_| RunError::BeforeFrame)?;
    let mut size = dimensions(terminal.size()?);
    while !terminal_signal::interrupted() {
        match terminal.poll_event(Duration::ZERO)? {
            Some(Event::Resize(width, height)) => {
                size = dimensions((width, height));
            }
            Some(_) => {}
            None => break,
        }
    }
    let mut scroll = 0;
    let mut picker: Option<Picker> = None;
    let answer = 'review: loop {
        if terminal_signal::interrupted() {
            break Answer::No;
        }
        let mut choose_offered = false;
        let mut viewport = 0;
        let mut max_scroll = 0;
        let body = if !window_fits(size) {
            None
        } else if let Some(picker) = &mut picker {
            picker.render(theme, size, model)
        } else {
            let inner = layout::inner_width(size.0);
            let view = model.question(inner, &checked);
            choose_offered = can_choose && view.choose_offered && !checked.is_empty();
            let decision = decision(view.lines, size.0);
            fits_decision(size, &decision).map(|height| {
                viewport = height;
                let plain = Mode::for_width(size.0) == Mode::Plain;
                let sections = model.sections(inner, plain);
                let view = layout::render(theme, size, scroll, &sections, &decision, &view.hints);
                max_scroll = view.max_scroll;
                scroll = view.scroll;
                view.rows.join("\r\n")
            })
        };
        let too_small = body.is_none();
        let body = body.unwrap_or_else(|| theme.paint(Theme::dim(), TOO_SMALL));
        terminal.write(format!("{CLEAR}{body}").as_bytes())?;

        loop {
            let event = terminal.poll_event(terminal_signal::POLL_INTERVAL);
            if terminal_signal::interrupted() {
                break 'review Answer::No;
            }
            let Some(event) = event? else {
                let current = dimensions(terminal.size()?);
                if current != size {
                    size = current;
                    break;
                }
                continue;
            };
            // A held spacebar changes the selection once.
            if matches!(&event, Event::Key(key) if key.code == KeyCode::Char(' ') && key.kind == KeyEventKind::Repeat)
            {
                continue;
            }
            let key = keys::map(event);
            match key {
                ScreenKey::Resize(width, height) => {
                    size = dimensions((width, height));
                    break;
                }
                ScreenKey::CtrlC => break 'review Answer::No,
                ScreenKey::Char('n' | 'N') if too_small => {
                    break 'review Answer::No;
                }
                _ if too_small => continue,
                _ => {}
            }
            if let Some(active) = &mut picker {
                match key {
                    ScreenKey::Up | ScreenKey::Char('k') => {
                        active.focus = active.focus.saturating_sub(1);
                    }
                    ScreenKey::Down | ScreenKey::Char('j') => {
                        active.focus = (active.focus + 1).min(active.checked.len() - 1);
                    }
                    ScreenKey::Space => {
                        active.checked[active.focus] = !active.checked[active.focus];
                    }
                    ScreenKey::Enter if model.selection_is_empty(&active.checked) => {
                        break 'review Answer::NothingSelected;
                    }
                    ScreenKey::Enter => checked = picker.take().expect("picker is active").checked,
                    ScreenKey::Esc => picker = None,
                    _ => continue,
                }
            } else {
                match key {
                    ScreenKey::Char('y' | 'Y') => break 'review Answer::Yes,
                    ScreenKey::Char('n' | 'N') | ScreenKey::Enter | ScreenKey::Esc => {
                        break 'review Answer::No;
                    }
                    ScreenKey::Char('c' | 'C') if choose_offered => {
                        picker = Some(Picker {
                            checked: checked.clone(),
                            focus: 0,
                            scroll: 0,
                        });
                    }
                    _ => match question_scroll(key, scroll, max_scroll, viewport) {
                        Some(next) => scroll = next,
                        None => continue,
                    },
                }
            }
            break;
        }
    };
    session.finish()?;
    drop(signals);
    let answer = if terminal_signal::interrupted() {
        Answer::No
    } else {
        answer
    };
    Ok(Outcome { answer, checked })
}

fn question_scroll(key: ScreenKey, scroll: usize, max: usize, viewport: usize) -> Option<usize> {
    let page = layout::page_size(viewport) as isize;
    let delta = match key {
        ScreenKey::Up | ScreenKey::Char('k') => -1,
        ScreenKey::Down | ScreenKey::Char('j') => 1,
        ScreenKey::PageUp => -page,
        ScreenKey::PageDown => page,
        ScreenKey::Home | ScreenKey::Char('g') => return Some(0),
        ScreenKey::End | ScreenKey::Char('G') => return Some(max),
        _ => return None,
    };
    Some(layout::scrolled(scroll, delta, max))
}

fn dimensions((width, height): (u16, u16)) -> (usize, usize) {
    (usize::from(width), usize::from(height))
}

fn window_fits((width, height): (usize, usize)) -> bool {
    width >= 2 && height >= layout::MIN_HEIGHT
}

fn fits_decision((_, height): (usize, usize), decision: &Section) -> Option<usize> {
    let viewport = layout::viewport_height(height, decision);
    (viewport >= layout::MIN_VIEWPORT).then_some(viewport)
}

fn decision(lines: Vec<String>, width: usize) -> Section {
    Section {
        title: "Decision".into(),
        lines: layout::wrapped_rows(&lines, layout::inner_width(width))
            .map(Cow::into_owned)
            .collect(),
    }
}

struct Picker {
    checked: Vec<bool>,
    focus: usize,
    scroll: usize,
}

impl Picker {
    fn render(
        &mut self,
        theme: &Theme,
        size: (usize, usize),
        model: &dyn ScreenModel,
    ) -> Option<String> {
        let inner = layout::inner_width(size.0);
        let view = model.picker_lines(inner, &self.checked, self.focus);
        let mut lines = wrap(
            "Everything is selected. Clear the parts to leave out.",
            inner,
            "  ",
            "  ",
        );
        lines.push(String::new());
        // Account for the section heading and the instructions before the focused row.
        let row_start = layout::wrapped_rows(&lines, inner).count() + 1;
        let start =
            row_start + layout::wrapped_rows(&view.lines[..view.focused.start], inner).count();
        let end = start + layout::wrapped_rows(&view.lines[view.focused], inner).count();
        let focused = start..end;
        lines.extend(view.lines);
        let section = Section {
            title: model.picker_title(),
            lines,
        };

        let labels = model.left_out_labels(&self.checked);
        let status = if labels.is_empty() {
            "Installing everything.".into()
        } else {
            format!("Leaving out: {}", sanitize::text(&labels.join(", ")))
        };
        let mut lines = wrap(&status, inner, "", "  ");
        let help =
            "Enter returns to the question with this choice. Esc goes back and changes nothing.";
        lines.extend(
            wrap(help, inner, "", "")
                .into_iter()
                .map(|line| theme.paint(Theme::dim(), &line)),
        );
        let decision = decision(lines, size.0);

        let viewport = fits_decision(size, &decision)?;
        let min_scroll = focused.end.saturating_sub(viewport).min(focused.start);
        self.scroll = self.scroll.clamp(min_scroll, focused.start);
        let view = layout::render(
            theme,
            size,
            self.scroll,
            &[section],
            &decision,
            &PICKER_HINTS,
        );
        self.scroll = view.scroll;
        Some(view.rows.join("\r\n"))
    }
}

#[cfg(test)]
mod tests;
