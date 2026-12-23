//! Raw terminal picker for the trust review.

use std::{
    io::{self, Write},
    time::Duration,
};

use anstyle::Style;
use crossterm::{
    event::{Event, KeyCode, KeyEventKind, KeyModifiers},
    terminal::{disable_raw_mode, enable_raw_mode},
};
use terminal_size::{Height, Width, terminal_size_of};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::{
    prompt::Choice,
    screen::{
        driver::PickerView,
        session::{StderrTerminal, Terminal},
    },
    sync::{GroupPicker, PickRow, review_field},
    terminal_signal,
    theme::Theme,
    width::{decide_width, wrap},
};

const HELP: &str = "Up and down arrows, or j and k, move. Space selects or clears. Enter continues. Esc goes back and changes nothing.";

pub(super) fn use_checkbox(
    stdin_terminal: bool,
    stderr_terminal: bool,
    env: &dyn Fn(&str) -> Option<String>,
) -> bool {
    stdin_terminal
        && stderr_terminal
        && env("TERM").is_some_and(|term| !term.is_empty() && term != "dumb")
}

#[derive(Clone, Copy)]
enum Key {
    Up,
    Down,
    Space,
    Enter,
    Escape,
    CtrlC,
    Char(char),
    Other,
}

trait KeySource {
    fn next(&mut self) -> Option<Key>;
    fn discard_pending(&mut self) -> io::Result<()>;
}

struct TerminalKeys;

impl KeySource for TerminalKeys {
    fn discard_pending(&mut self) -> io::Result<()> {
        loop {
            let event = StderrTerminal.poll_event(Duration::ZERO);
            if terminal_signal::interrupted() || event?.is_none() {
                return Ok(());
            }
        }
    }

    fn next(&mut self) -> Option<Key> {
        let event = loop {
            let event = StderrTerminal.poll_event(terminal_signal::POLL_INTERVAL);
            if terminal_signal::interrupted() {
                return Some(Key::CtrlC);
            }
            if let Some(event) = event.ok()? {
                break event;
            }
        };
        let Event::Key(key) = event else {
            return Some(Key::Other);
        };
        if key.kind == KeyEventKind::Release {
            return Some(Key::Other);
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return Some(match key.code {
                KeyCode::Char('c' | 'C') => Key::CtrlC,
                _ => Key::Other,
            });
        }
        if key.modifiers.contains(KeyModifiers::ALT) {
            return Some(Key::Other);
        }
        Some(match key.code {
            KeyCode::Up => Key::Up,
            KeyCode::Down => Key::Down,
            KeyCode::Char(' ') if key.kind == KeyEventKind::Press => Key::Space,
            KeyCode::Enter => Key::Enter,
            KeyCode::Esc => Key::Escape,
            KeyCode::Char(ch) => Key::Char(ch),
            _ => Key::Other,
        })
    }
}

struct RawChoice {
    _signals: terminal_signal::Guard,
}

impl Drop for RawChoice {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
    }
}

/// Enter raw mode and discard old input before the caller writes the question.
/// Dropping the reader restores cooked mode, including on a failed write.
pub(super) fn read_key_choice() -> io::Result<impl FnOnce(bool) -> io::Result<Choice>> {
    #[cfg(windows)]
    crossterm::ansi_support::supports_ansi();
    let raw = terminal_signal::Guard::defer()?
        .filter(|_| !terminal_signal::interrupted())
        .map(|signals| -> io::Result<_> {
            enable_raw_mode()?;
            Ok(RawChoice { _signals: signals })
        })
        .transpose()?;
    let read = raw
        .as_ref()
        .map(|_| prepare_key_choice(TerminalKeys))
        .transpose()?;
    Ok(move |can_choose| {
        let choice = read.map_or(Ok(Choice::No), |read| read(can_choose));
        drop(raw);
        if terminal_signal::interrupted() {
            Ok(Choice::No)
        } else {
            choice
        }
    })
}

fn prepare_key_choice(
    mut keys: impl KeySource,
) -> io::Result<impl FnOnce(bool) -> io::Result<Choice>> {
    keys.discard_pending()?;
    Ok(move |can_choose| {
        choice_from_keys(&mut keys, can_choose)
            .ok_or_else(|| io::Error::other("the terminal gave no key"))
    })
}

fn choice_from_keys(keys: &mut impl KeySource, can_choose: bool) -> Option<Choice> {
    loop {
        match keys.next()? {
            Key::Char('y' | 'Y') => return Some(Choice::Yes),
            Key::Char('c' | 'C') if can_choose => return Some(Choice::Choose),
            Key::Char('n' | 'N') | Key::Enter | Key::Escape | Key::CtrlC => {
                return Some(Choice::No);
            }
            _ => {}
        }
    }
}

pub(super) struct CheckboxPicker<'a> {
    pub(super) theme: Theme,
    pub(super) line: &'a dyn GroupPicker,
}

impl GroupPicker for CheckboxPicker<'_> {
    fn pick(&self, rows: &[PickRow], checked: &[bool]) -> Option<Vec<bool>> {
        #[cfg(windows)]
        crossterm::ansi_support::supports_ansi();
        let attempt = (|| {
            let Some(_signals) = terminal_signal::Guard::defer()? else {
                return Ok(None);
            };
            let mut stderr = io::stderr().lock();
            if terminal_signal::interrupted() {
                return Ok(None);
            }
            TerminalSession::start(&mut stderr, enable_raw_mode, || {
                let _ = disable_raw_mode();
            })
            .map(|mut terminal| {
                select(
                    &mut terminal,
                    &mut TerminalKeys,
                    &|| {
                        let columns = std::env::var("COLUMNS").ok();
                        let (width, height) = terminal_size_of(io::stderr()).map_or(
                            (None, 0),
                            |(Width(width), Height(height))| {
                                (Some(usize::from(width)), usize::from(height))
                            },
                        );
                        (
                            selector_width(columns.as_deref(), width, self.theme.width),
                            height,
                        )
                    },
                    self.theme,
                    rows,
                    checked,
                )
            })
        })();
        if terminal_signal::interrupted() {
            None
        } else {
            finish_pick(attempt, self.line, rows, checked)
        }
    }

    fn returns_to_question_on_cancel(&self) -> bool {
        !terminal_signal::interrupted()
    }
}

#[derive(Debug, PartialEq)]
enum Selection {
    Checked(Vec<bool>),
    UseLinePicker(Vec<bool>),
}

fn finish_pick(
    attempt: io::Result<Option<Selection>>,
    line: &dyn GroupPicker,
    rows: &[PickRow],
    checked: &[bool],
) -> Option<Vec<bool>> {
    match attempt {
        Ok(Some(Selection::Checked(checked))) => Some(checked),
        Ok(Some(Selection::UseLinePicker(checked))) => line.pick(rows, &checked),
        Err(_) => line.pick(rows, checked),
        Ok(None) => None,
    }
}

fn selector_width(columns: Option<&str>, terminal: Option<usize>, fallback: usize) -> usize {
    let terminal = terminal.filter(|&width| width > 0);
    let preferred = decide_width(columns, terminal.or(Some(fallback)));
    preferred.min(terminal.unwrap_or(100)).min(100)
}

struct TerminalSession<'a, W: Write, F: Fn()> {
    out: &'a mut W,
    restore_raw_mode: F,
    lines: usize,
    cursor_hidden: bool,
}

impl<'a, W: Write, F: Fn()> TerminalSession<'a, W, F> {
    fn new(out: &'a mut W, restore_raw_mode: F) -> Self {
        Self {
            out,
            restore_raw_mode,
            lines: 0,
            cursor_hidden: false,
        }
    }

    fn start(
        out: &'a mut W,
        enable: impl FnOnce() -> io::Result<()>,
        restore_raw_mode: F,
    ) -> io::Result<Self> {
        enable()?;
        Ok(Self::new(out, restore_raw_mode))
    }

    fn redraw(&mut self, frame: &str) -> io::Result<()> {
        self.cursor_hidden = true;
        self.out.write_all(b"\x1b[?25l")?;
        self.clear()?;
        for line in frame.lines() {
            write!(self.out, "{line}\r\n")?;
            self.lines += 1;
        }
        self.out.flush()
    }

    fn clear(&mut self) -> io::Result<()> {
        if self.lines > 0 {
            write!(self.out, "\x1b[{}A\x1b[J", self.lines)?;
            self.lines = 0;
        }
        Ok(())
    }
}

impl<W: Write, F: Fn()> Drop for TerminalSession<'_, W, F> {
    fn drop(&mut self) {
        (self.restore_raw_mode)();
        let _ = self.clear();
        if self.cursor_hidden {
            let _ = self.out.write_all(b"\x1b[?25h");
            let _ = self.out.flush();
        }
    }
}

fn select(
    terminal: &mut TerminalSession<'_, impl Write, impl Fn()>,
    keys: &mut impl KeySource,
    dimensions: &impl Fn() -> (usize, usize),
    mut theme: Theme,
    rows: &[PickRow],
    checked: &[bool],
) -> Option<Selection> {
    if rows.len() != checked.len() || rows.is_empty() {
        return None;
    }
    keys.discard_pending().ok()?;
    let mut checked = checked.to_vec();
    let mut focus = 0;
    let mut frame = Vec::new();
    loop {
        let (width, height) = dimensions();
        theme.width = width.max(1);
        frame.clear();
        write_frame(&mut frame, theme, rows, &checked, focus).ok()?;
        let frame_text = std::str::from_utf8(&frame).ok()?;
        // Leave a row for the cursor after the final newline.
        if frame_text.lines().count() >= height || terminal.lines >= height {
            if terminal.lines >= height {
                // The old frame may already have scrolled out of view.
                terminal.lines = 0;
            }
            return Some(Selection::UseLinePicker(checked));
        }
        terminal.redraw(frame_text).ok()?;
        match keys.next()? {
            Key::Up | Key::Char('k') => focus = focus.saturating_sub(1),
            Key::Down | Key::Char('j') => focus = (focus + 1).min(rows.len() - 1),
            Key::Space => checked[focus] = !checked[focus],
            Key::Enter => return Some(Selection::Checked(checked)),
            Key::Escape | Key::CtrlC => return None,
            Key::Char(_) | Key::Other => {}
        }
    }
}

fn write_frame(
    out: &mut impl Write,
    theme: Theme,
    rows: &[PickRow],
    checked: &[bool],
    focus: usize,
) -> io::Result<()> {
    let package = rows.first().map(|row| row.key.package.as_str());
    let multiple = rows
        .iter()
        .any(|row| Some(row.key.package.as_str()) != package);
    let subject = if multiple {
        "these packages".into()
    } else {
        package.map_or_else(|| "this package".into(), review_field)
    };
    let title = format!("Choose what to install from {subject}");
    let title_lines = bounded_lines(&title, theme.width.saturating_sub(2).max(1));
    let marker = theme.paint(Theme::strong(), "?");
    if theme.width < 3 {
        writeln!(out, "{marker}")?;
    }
    for (index, line) in title_lines.iter().enumerate() {
        let label = if theme.width < 3 {
            ""
        } else if index == 0 {
            &marker
        } else {
            " "
        };
        let space = if label.is_empty() { "" } else { " " };
        writeln!(out, "{label}{space}{}", theme.paint(Theme::bold(), line))?;
    }
    write_text(
        out,
        theme,
        "Everything is selected. Clear the parts to leave out.",
        2,
        Style::new(),
    )?;
    writeln!(out)?;

    for line in picker_lines(theme, rows, checked, focus)?.lines {
        writeln!(out, "{line}")?;
    }
    let excluded: Vec<_> = rows
        .iter()
        .zip(checked)
        .filter(|(_, checked)| !**checked)
        .map(|(row, _)| row.label_in(multiple))
        .collect();
    writeln!(out)?;
    write_text(out, theme, HELP, 2, Style::new())?;
    if excluded.is_empty() {
        write_text(out, theme, "Installing everything.", 2, Theme::bold())
    } else if excluded.len() == rows.len() {
        write_status(
            out,
            theme,
            "Nothing selected.",
            "Enter declines the install.",
        )
    } else {
        write_status(out, theme, "Leaving out:", &excluded.join("; "))
    }
}

pub(crate) fn picker_lines(
    theme: Theme,
    rows: &[PickRow],
    checked: &[bool],
    focus: usize,
) -> io::Result<PickerView> {
    let package = rows.first().map(|row| row.key.package.as_str());
    let multiple = rows
        .iter()
        .any(|row| Some(row.key.package.as_str()) != package);
    // Lead each row with what the part can do, as the review above it does, and
    // put the event and script after it, dimmed.
    let qualified = |row: &PickRow| {
        if multiple {
            format!("{}: {}", review_field(&row.key.package), row.name)
        } else {
            row.name.clone()
        }
    };
    let leads: Vec<String> = rows
        .iter()
        .map(|row| {
            if row.description.is_empty() {
                qualified(row)
            } else if row.capability_first {
                row.description.clone()
            } else {
                qualified(row)
            }
        })
        .collect();
    let tails: Vec<String> = rows
        .iter()
        .map(|row| {
            if row.description.is_empty() {
                String::new()
            } else if row.capability_first {
                qualified(row)
            } else {
                row.description.clone()
            }
        })
        .collect();
    let lead_width = leads.iter().map(|lead| lead.width()).max().unwrap_or(0);
    // One layout for every row, so the list never mixes one-line and two-line
    // rows and clearing a box does not reflow it: measure each row as if it
    // were left out.
    let one_line = tails.iter().all(|tail| {
        let tail = if tail.is_empty() { 0 } else { 2 + tail.width() };
        8 + lead_width + tail + 2 + "left out".width() <= theme.width
    });
    let mut bytes = Vec::new();
    let out = &mut bytes;
    let mut focused = 0..0;
    for (i, (((row, lead), tail), &checked)) in
        rows.iter().zip(&leads).zip(&tails).zip(checked).enumerate()
    {
        let plain = Style::new();
        let names_lead = row.description.is_empty() || !row.capability_first;
        let lead_style = if names_lead && row.is_path {
            Theme::path()
        } else {
            plain
        };
        let tail_style = if row.capability_first && row.is_path {
            Theme::path()
        } else if row.capability_first {
            Theme::dim()
        } else {
            plain
        };
        let pointer = if i == focus { ">" } else { " " };
        let checkbox = if checked { "[x]" } else { "[ ]" };
        if i == focus {
            focused.start = out.len();
        }
        let prefix = format!(
            "  {} {}",
            theme.paint(if i == focus { Theme::bold() } else { plain }, pointer),
            theme.paint(if checked { Theme::bold() } else { plain }, checkbox),
        );
        let suffix = if checked { "" } else { "left out" };
        if one_line {
            write!(out, "{prefix} {}", theme.paint(lead_style, lead))?;
            if !tail.is_empty() {
                write!(
                    out,
                    "{:padding$}{}",
                    "",
                    theme.paint(tail_style, tail),
                    padding = lead_width - lead.width() + 2
                )?;
            }
            if !checked {
                write!(out, "  {}", theme.paint(Theme::strong(), suffix))?;
            }
            writeln!(out)?;
        } else {
            if 8 + lead.width() <= theme.width {
                writeln!(out, "{prefix} {}", theme.paint(lead_style, lead))?;
            } else {
                write_text(
                    out,
                    theme,
                    &format!("{pointer} {checkbox}"),
                    2,
                    Theme::bold(),
                )?;
                write_text(out, theme, lead, 8, lead_style)?;
            }
            let indent = 8.min(theme.width / 2);
            if !tail.is_empty()
                && !checked
                && indent + tail.width() + 2 + suffix.width() <= theme.width
            {
                writeln!(
                    out,
                    "{:indent$}{}  {}",
                    "",
                    theme.paint(tail_style, tail),
                    theme.paint(Theme::strong(), suffix)
                )?;
            } else {
                write_text(out, theme, tail, 8, tail_style)?;
                write_text(out, theme, suffix, 8, Theme::strong())?;
            }
        }
        if i == focus {
            write_text(out, theme, &row.removes, 8, Style::new())?;
            focused.end = out.len();
        }
    }
    let text = String::from_utf8(bytes).expect("formatting only writes UTF-8");
    let start = text[..focused.start].split_terminator('\n').count();
    let len = text[focused].split_terminator('\n').count();
    Ok(PickerView {
        lines: text.split_terminator('\n').map(str::to_owned).collect(),
        focused: start..start + len,
    })
}

fn write_status(out: &mut impl Write, theme: Theme, label: &str, detail: &str) -> io::Result<()> {
    if label.width() + 2 > theme.width {
        write_text(out, theme, label, 2, Theme::strong())?;
        return write_text(out, theme, detail, 4, Style::new());
    }
    let text = format!("{label} {detail}");
    for (index, line) in wrap(&text, theme.width, "  ", "    ").iter().enumerate() {
        if index == 0
            && let Some(rest) = line.strip_prefix(&format!("  {label}"))
        {
            if line.width() <= theme.width {
                writeln!(out, "  {}{rest}", theme.paint(Theme::strong(), label))?;
            } else {
                writeln!(out, "  {}", theme.paint(Theme::strong(), label))?;
                write_text(out, theme, rest, 4, Style::new())?;
            }
        } else if line.width() <= theme.width {
            writeln!(out, "{line}")?;
        } else {
            write_text(out, theme, line, 4, Style::new())?;
        }
    }
    Ok(())
}

fn write_text(
    out: &mut impl Write,
    theme: Theme,
    text: &str,
    indent: usize,
    style: Style,
) -> io::Result<()> {
    let indent = indent.min(theme.width / 2);
    for line in bounded_lines(text, theme.width - indent) {
        writeln!(out, "{:indent$}{}", "", theme.paint(style, &line))?;
    }
    Ok(())
}

// Paths and long words must fit too, since the redraw counts physical lines.
fn bounded_lines(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for line in wrap(text, width, "", "") {
        if line.width() <= width {
            lines.push(line);
            continue;
        }
        let mut chunk = String::new();
        let mut columns = 0;
        for ch in line.chars() {
            let char_width = ch.width().unwrap_or(0).min(width);
            if columns + char_width > width {
                lines.push(std::mem::take(&mut chunk));
                columns = 0;
            }
            chunk.push(if ch.width().unwrap_or(0) > width {
                '?'
            } else {
                ch
            });
            columns += char_width;
        }
        lines.push(chunk);
    }
    lines
}

#[cfg(test)]
mod tests;
