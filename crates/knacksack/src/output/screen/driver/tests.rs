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
    long_question: bool,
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
        if self.long_question {
            return crate::output::screen::question_view(
                &Theme::plain(inner),
                &crate::output::prompt::Question {
                    text: "Let package-with-a-very-long-name run its executable code on this machine?",
                    yes: "yes, install everything",
                    no: "no, install nothing",
                    choose: Some("choose parts to leave out"),
                },
                &[],
                HINTS,
            );
        }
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

#[cfg(unix)]
fn run_signal_stage(stage: &str) {
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../proof/pty-answer.py");
    let home = tempfile::tempdir().unwrap();
    let mut child = std::process::Command::new("python3");
    child
        .env_clear()
        .env("HOME", home.path())
        .env("PATH", "/usr/bin:/bin")
        .env("KNACKSACK_TEST_PTY_SIGNAL", "SIGTERM")
        .env("KNACKSACK_TEST_PTY_STAGE", stage)
        .arg(script)
        .arg("n")
        .arg(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "output::screen::driver::tests::signal_test_child",
            "--ignored",
            "--nocapture",
        ]);
    assert_cmd::Command::from_std(child).assert().success();
}

#[cfg(unix)]
#[test]
fn terminal_signal_second_signal_terminates_after_restore() {
    run_signal_stage("repeat");
}

#[cfg(unix)]
#[test]
fn terminal_signal_pending_skips_raw_and_fullscreen_entry() {
    run_signal_stage("pending");
}

#[cfg(unix)]
#[test]
fn terminal_signal_keeps_delivery_order_before_the_next_poll() {
    run_signal_stage("order");
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess entry point for the signal PTY tests"]
fn signal_test_child() {
    use crate::output::{prompt::Choice, selector::read_key_choice};
    use crossterm::terminal::is_raw_mode_enabled;

    let stage = std::env::var("KNACKSACK_TEST_PTY_STAGE").unwrap();
    let read = read_key_choice().unwrap();
    println!("(default, same as Enter)");
    if stage == "order" {
        use signal_hook::{
            consts::{SIGHUP, SIGTERM},
            low_level::raise,
        };
        use std::io::Read;

        // Deliver both signals on this thread before the prompt can poll.
        io::stdin().read_exact(&mut [0]).unwrap();
        raise(SIGHUP).unwrap();
        raise(SIGTERM).unwrap();
    }
    assert_eq!(read(false).unwrap(), Choice::No);
    println!("installation declined");

    if stage == "repeat" {
        println!("ready for second signal");
        std::thread::park();
    } else {
        let read = read_key_choice().unwrap();
        assert!(!is_raw_mode_enabled().unwrap());
        assert_eq!(read(false).unwrap(), Choice::No);
        let mut terminal = FakeTerminal::new((80, 24), []);
        let answer = drive(&mut terminal, &Model::default(), false)
            .unwrap()
            .answer;
        assert_eq!(answer, Answer::No);
        assert!(binary_writes(&terminal).is_empty());
        terminal_signal::reraise();
    }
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
fn a_question_that_leaves_too_little_body_falls_back_before_entering() {
    let model = Model {
        long_question: true,
        ..Model::default()
    };
    for size in [(24, 10), (40, 10), (20, 12)] {
        let mut terminal = FakeTerminal::new(size, [chr('y')]);
        assert!(
            matches!(
                drive(&mut terminal, &model, true),
                Err(RunError::BeforeFrame)
            ),
            "{size:?}"
        );
        assert!(binary_writes(&terminal).is_empty());
    }
}

#[test]
fn cramped_decision_ignores_yes_and_choose_until_resize() {
    let model = Model {
        rows: 2,
        offer: true,
        long_question: true,
        ..Model::default()
    };
    let mut terminal = FakeTerminal::new(
        (100, 24),
        [
            Event::Resize(20, 12),
            chr('y'),
            chr('c'),
            Event::Resize(80, 24),
            chr('y'),
        ],
    );
    assert_eq!(
        drive(&mut terminal, &model, true).unwrap().answer,
        Answer::Yes
    );
    let frames = frames(&terminal);
    assert_eq!(frames.len(), 3);
    assert_eq!(frames[1], TOO_SMALL);
    assert!(frames[2].contains("Source"));
}

#[test]
fn a_too_small_window_keeps_the_picker_state_when_enter_or_escape_arrive() {
    let model = Model {
        rows: 2,
        offer: true,
        ..Model::default()
    };
    let mut terminal = FakeTerminal::new(
        (100, 24),
        [
            chr('c'),
            Event::Resize(40, 9),
            key(KeyCode::Enter),
            key(KeyCode::Esc),
            Event::Resize(100, 24),
            key(KeyCode::Down),
            interrupt(),
        ],
    );
    let outcome = drive(&mut terminal, &model, true).unwrap();
    assert_eq!(outcome.answer, Answer::No);
    let frames = frames(&terminal);
    assert_eq!(
        frames
            .iter()
            .filter(|frame| frame.as_str() == TOO_SMALL)
            .count(),
        1
    );
    assert!(
        frames.last().unwrap().contains("Choose"),
        "{}",
        frames.last().unwrap()
    );
}

#[test]
fn queued_input_cannot_accept_and_latest_pending_resize_is_used() {
    let mut terminal = FakeTerminal::new((80, 24), [chr('n')]);
    terminal
        .pending
        .extend([chr('y'), Event::Resize(70, 20), Event::Resize(60, 16)]);
    assert_eq!(
        drive(&mut terminal, &Model::default(), false)
            .unwrap()
            .answer,
        Answer::No
    );
    assert!(frames(&terminal)[0].contains("? Continue at 56"));
}

#[test]
fn first_frame_uses_the_size_after_entering_the_screen() {
    let mut terminal = FakeTerminal::new((80, 24), [chr('n')]);
    terminal.size_after_start = Some((60, 16));
    drive(&mut terminal, &Model::default(), false).unwrap();
    assert!(frames(&terminal)[0].contains("? Continue at 56"));
}

#[test]
fn a_timed_out_read_rechecks_size_and_restores_after_hangup() {
    let mut terminal = FakeTerminal::new((80, 24), []);
    terminal.hang_up = true;
    assert!(
        matches!(drive(&mut terminal, &Model::default(), false), Err(RunError::DuringReview(error))
            if error.to_string() == "size unavailable")
    );
    let writes = binary_writes(&terminal);
    assert_eq!(
        &writes[writes.len() - 3..],
        [b"\x1b[?25h".as_slice(), b"\x1b[?1049l", b"raw off"]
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
