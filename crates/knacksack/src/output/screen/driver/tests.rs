use std::{
    cell::{Cell, RefCell},
    sync::Mutex,
};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};

use super::*;
use crate::output::screen::session::tests::FakeTerminal;

type TerminalWrites = Mutex<Vec<Vec<u8>>>;

const HINTS: KeyHints<'static> = KeyHints {
    wide: "↑↓ j k scroll   y yes   n no   c choose",
    mid: "↑↓ scroll   y n c",
    narrow: "↑↓ scroll   y n c",
};

#[derive(Default)]
struct Model<'a> {
    widths: RefCell<Vec<(usize, bool)>>,
    rows: usize,
    offer: bool,
    panic: Option<(&'a TerminalWrites, &'a Cell<bool>)>,
}

impl ScreenModel for Model<'_> {
    fn sections(&self, inner: usize, plain: bool) -> Vec<Section> {
        if let Some((writes, restored)) = self.panic {
            let _probe = UnwindProbe { writes, restored };
            panic!("panicking while rendering");
        }
        self.widths.borrow_mut().push((inner, plain));
        vec![Section {
            title: "Source".into(),
            lines: (0..25).map(|i| format!("content {i} at {inner}")).collect(),
        }]
    }

    fn question(&self, inner: usize, checked: &[bool]) -> QuestionView<'_> {
        QuestionView {
            lines: vec![format!("? Continue at {inner} with {checked:?}")],
            choose_offered: self.offer,
            hints: HINTS,
        }
    }

    fn picker_title(&self) -> String {
        "Choose what to install from example".into()
    }

    fn picker_lines(&self, _: usize, checked: &[bool], focus: usize) -> PickerView {
        let lines = checked
            .iter()
            .enumerate()
            .flat_map(|(i, &on)| {
                let pointer = if i == focus { ">" } else { " " };
                let mark = if on { "x" } else { " " };
                [
                    format!("  {pointer} [{mark}] item {i}"),
                    format!("        detail {i}"),
                ]
            })
            .collect();
        PickerView {
            lines,
            focused: focus * 2..focus * 2 + 2,
        }
    }

    fn picker_rows(&self) -> usize {
        self.rows
    }

    fn left_out_labels(&self, checked: &[bool]) -> Vec<String> {
        checked
            .iter()
            .enumerate()
            .filter(|(_, checked)| !**checked)
            .map(|(i, _)| format!("item {i}"))
            .collect()
    }
}

struct UnwindProbe<'a> {
    writes: &'a TerminalWrites,
    restored: &'a Cell<bool>,
}

impl Drop for UnwindProbe<'_> {
    fn drop(&mut self) {
        self.restored.set(
            self.writes
                .lock()
                .unwrap()
                .last()
                .is_some_and(|bytes| bytes == b"raw off"),
        );
    }
}

fn key(code: KeyCode) -> Event {
    Event::Key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn chr(ch: char) -> Event {
    key(KeyCode::Char(ch))
}

fn interrupt() -> Event {
    Event::Key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL))
}

fn binary_writes(terminal: &FakeTerminal) -> Vec<Vec<u8>> {
    terminal.writes.lock().unwrap().clone()
}

fn frames(terminal: &FakeTerminal) -> Vec<String> {
    binary_writes(terminal)
        .into_iter()
        .filter_map(|write| {
            String::from_utf8(write)
                .unwrap()
                .strip_prefix("\x1b[2J\x1b[H")
                .map(str::to_owned)
        })
        .collect()
}

fn drive(
    terminal: &mut FakeTerminal,
    model: &Model<'_>,
    can_choose: bool,
) -> Result<Outcome, RunError> {
    run(terminal, &Theme::plain(80), model, can_choose)
}

#[test]
fn first_frame_is_painted_between_terminal_entry_and_restoration() {
    let mut terminal = FakeTerminal::new((24, 10), [chr('y')]);
    assert_eq!(
        drive(&mut terminal, &Model::default(), false)
            .unwrap()
            .answer,
        Answer::Yes
    );
    let frame = concat!(
        "Source                  \r\n",
        "content 0 at 24         \r\n",
        "content 1 at 24         \r\n",
        "content 2 at 24         \r\n",
        "content 3 at 24         \r\n",
        "content 4 at 24         \r\n",
        "────────────────────────\r\n",
        "Decision                \r\n",
        "? Continue at 24 with []\r\n",
        " ↑↓ scroll    1-6 of 26 ",
    );
    let writes = binary_writes(&terminal);
    assert_eq!(
        &writes[..3],
        [b"raw on".as_slice(), b"\x1b[?1049h", b"\x1b[?25l"]
    );
    assert_eq!(
        &writes[4..],
        [b"\x1b[?25h".as_slice(), b"\x1b[?1049l", b"raw off"]
    );
    assert_eq!(frames(&terminal), [frame]);
}

#[test]
fn scroll_keys_and_resize_rebuild_at_the_current_inner_width() {
    let model = Model::default();
    let mut terminal = FakeTerminal::new(
        (60, 12),
        [
            key(KeyCode::Down),
            chr('j'),
            key(KeyCode::Up),
            chr('k'),
            key(KeyCode::PageDown),
            key(KeyCode::PageUp),
            chr('G'),
            Event::Resize(44, 30),
            key(KeyCode::Home),
            key(KeyCode::End),
            chr('g'),
            chr('y'),
        ],
    );
    drive(&mut terminal, &model, false).unwrap();
    let frames = frames(&terminal);
    assert_eq!(frames.len(), 12);
    for (frame, first_row) in frames.iter().zip([
        "Source",
        "content 0",
        "content 1",
        "content 0",
        "Source",
        "content 6",
        "Source",
        "content 18",
        "Source",
        "Source",
        "Source",
        "Source",
    ]) {
        assert!(frame.lines().next().unwrap().contains(first_row), "{frame}");
    }
    assert!(frames[8].contains("content 0 at 44"));
    assert!(frames[8].contains("? Continue at 44"));
    assert!(model.widths.borrow().contains(&(56, false)));
    assert!(model.widths.borrow().contains(&(44, true)));
}

#[test]
fn question_answers_and_ignores_unavailable_choose() {
    for (event, answer) in [
        (chr('y'), Answer::Yes),
        (chr('Y'), Answer::Yes),
        (chr('n'), Answer::No),
        (chr('N'), Answer::No),
        (key(KeyCode::Enter), Answer::No),
        (key(KeyCode::Esc), Answer::No),
        (interrupt(), Answer::No),
    ] {
        let mut terminal = FakeTerminal::new((52, 10), [chr('c'), event]);
        let model = Model {
            rows: 2,
            offer: true,
            ..Model::default()
        };
        assert_eq!(
            drive(&mut terminal, &model, false).unwrap(),
            Outcome {
                answer,
                checked: vec![true; 2]
            }
        );
        assert!(
            !frames(&terminal)
                .iter()
                .any(|frame| frame.contains("Choose what"))
        );
    }
}

#[test]
fn picker_keeps_focus_visible_and_only_commits_with_enter() {
    let model = Model {
        rows: 8,
        offer: true,
        ..Model::default()
    };
    for (exit, on) in [(key(KeyCode::Enter), false), (key(KeyCode::Esc), true)] {
        let mut script = vec![chr('C')];
        script.extend([chr('j'), key(KeyCode::Down)].into_iter().cycle().take(8));
        script.extend([chr('k'), key(KeyCode::Up), chr(' '), exit, chr('y')]);
        let mut terminal = FakeTerminal::new((100, 10), script);
        let outcome = drive(&mut terminal, &model, true).unwrap();
        let mut checked = vec![true; 8];
        checked[5] = on;
        assert_eq!(
            outcome,
            Outcome {
                answer: Answer::Yes,
                checked
            }
        );
        let frames = frames(&terminal);
        assert!(frames.iter().any(|frame| frame.contains("  > [ ] item 5")
            && frame.contains("detail 5")
            && frame.contains("Leaving out: item 5")));
        assert!(frames.last().unwrap().contains("? Continue at 96"));
    }
}

#[test]
fn picker_interrupt_declines_without_committing() {
    let model = Model {
        rows: 2,
        offer: true,
        ..Model::default()
    };
    let mut terminal = FakeTerminal::new((60, 16), [chr('c'), chr(' '), interrupt()]);
    assert_eq!(
        drive(&mut terminal, &model, true).unwrap(),
        Outcome {
            answer: Answer::No,
            checked: vec![true; 2],
        }
    );
}

#[test]
fn a_short_window_shows_one_message_and_allows_declining() {
    let mut terminal = FakeTerminal::new((60, 12), [Event::Resize(60, 5), chr('y'), chr('n')]);
    assert_eq!(
        drive(&mut terminal, &Model::default(), false)
            .unwrap()
            .answer,
        Answer::No
    );
    assert_eq!(
        frames(&terminal).last().unwrap(),
        "Window too small. Enlarge it, or press n to decline."
    );
}

#[test]
fn read_error_and_partial_entry_restore_in_order() {
    for fail_hide in [false, true] {
        let mut terminal = FakeTerminal::new((60, 12), []);
        terminal.fail_hide = fail_hide;
        let error = drive(&mut terminal, &Model::default(), false).unwrap_err();
        if fail_hide {
            assert!(matches!(error, RunError::BeforeFrame));
        } else {
            assert!(
                matches!(error, RunError::DuringReview(error) if error.to_string() == "end of script")
            );
        }
        let writes = binary_writes(&terminal);
        assert_eq!(
            &writes[writes.len() - 3..],
            [b"\x1b[?25h".as_slice(), b"\x1b[?1049l", b"raw off"]
        );
    }
}

#[test]
fn render_panic_restores_before_unwinding() {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    let mut terminal = FakeTerminal::new((60, 12), []);
    let writes = terminal.writes.clone();
    let restored = Cell::new(false);
    let model = Model {
        panic: Some((&writes, &restored)),
        ..Model::default()
    };
    let unwind = catch_unwind(AssertUnwindSafe(|| drive(&mut terminal, &model, false)));
    assert!(unwind.is_err());
    assert!(restored.get());
    assert_eq!(
        binary_writes(&terminal),
        [
            b"raw on".as_slice(),
            b"\x1b[?1049h",
            b"\x1b[?25l",
            b"\x1b[?25h",
            b"\x1b[?1049l",
            b"raw off"
        ]
    );
}
