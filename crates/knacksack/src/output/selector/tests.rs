use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    io,
    panic::AssertUnwindSafe,
};

use anstream::adapter::strip_str;

use super::*;
use crate::{output::sync::LinePicker, sync::trust::PartKey};

fn rows() -> [PickRow; 2] {
    [
        PickRow {
            key: PartKey {
                package: "demo".into(),
                selector: "hooks/check.js".into(),
            },
            name: "hooks/check.js".into(),
            is_path: true,
            capability_first: true,
            description: "before commands".into(),
            removes: "also removes 1 hook you already approved".into(),
        },
        PickRow {
            key: PartKey {
                package: "demo".into(),
                selector: "skills/check".into(),
            },
            name: "skill check".into(),
            is_path: false,
            capability_first: true,
            description: "when a skill loads".into(),
            removes: "leaves out the whole skill check".into(),
        },
    ]
}

const FIRST_FRAME: &str = concat!(
    "? Choose what to install from demo\n",
    "  Everything is selected. Clear the parts to leave out.\n",
    "\n",
    "  > [x] before commands     hooks/check.js\n",
    "        also removes 1 hook you already approved\n",
    "    [x] when a skill loads  skill check\n",
    "\n",
    "  Up and down arrows, or j and k, move. Space selects or clears. Enter\n",
    "  continues. Esc goes back and changes nothing.\n",
    "  Installing everything.\n",
);

const COLOURED_FRAME: &str = concat!(
    "\x1b[1m\x1b[33m?\x1b[0m \x1b[1mChoose what to install from demo\x1b[0m\n",
    "  Everything is selected. Clear the parts to leave out.\n",
    "\n",
    "  \x1b[1m>\x1b[0m \x1b[1m[x]\x1b[0m before commands     \x1b[36mhooks/check.js\x1b[0m\n",
    "        also removes 1 hook you already approved\n",
    "    \x1b[1m[x]\x1b[0m when a skill loads  \x1b[2mskill check\x1b[0m\n",
    "\n",
    "  Up and down arrows, or j and k, move. Space selects or clears. Enter\n",
    "  continues. Esc goes back and changes nothing.\n",
    "  \x1b[1mInstalling everything.\x1b[0m\n",
);

fn render(theme: Theme, checked: &[bool], focus: usize) -> String {
    let mut out = Vec::new();
    write_frame(&mut out, theme, &rows(), checked, focus).unwrap();
    String::from_utf8(out).unwrap()
}

#[test]
fn first_frame_has_exact_plain_and_coloured_text() {
    assert_eq!(render(Theme::plain(80), &[true; 2], 0), FIRST_FRAME);
    assert_eq!(render(Theme::coloured(80), &[true; 2], 0), COLOURED_FRAME);
}

#[test]
fn narrower_frames_wrap_descriptions_and_bound_every_line() {
    let text = render(Theme::plain(31), &[true, false], 1);
    assert!(text.contains("  > [ ] when a skill loads\n        skill check  left out\n"));
    assert!(text.contains("        leaves out the whole\n        skill check\n"));
    assert!(text.ends_with("  Leaving out: when a skill\n    loads (skill check)\n"));
    let mut rows = rows();
    rows[0].name = "directory/".repeat(20);
    for width in [31, 12, 1] {
        let mut out = Vec::new();
        write_frame(&mut out, Theme::coloured(width), &rows, &[true; 2], 0).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(
            strip_str(&text)
                .to_string()
                .lines()
                .all(|line| line.width() <= width)
        );
    }
}

struct Keys(VecDeque<Key>);

impl KeySource for Keys {
    fn next(&mut self) -> Option<Key> {
        self.0.pop_front()
    }

    fn discard_pending(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct QueuedKeys {
    pending: Option<Key>,
    next: Key,
}

impl KeySource for QueuedKeys {
    fn next(&mut self) -> Option<Key> {
        self.pending.take().or(Some(self.next))
    }

    fn discard_pending(&mut self) -> io::Result<()> {
        self.pending = None;
        Ok(())
    }
}

#[test]
fn the_raw_question_discards_queued_answers() {
    let keys = QueuedKeys {
        pending: Some(Key::Char('y')),
        next: Key::Char('n'),
    };
    assert_eq!(
        prepare_key_choice(keys).unwrap()(false).unwrap(),
        Choice::No
    );
}

#[test]
fn the_checkbox_picker_discards_queued_keys() {
    let mut out = Vec::new();
    let mut terminal = TerminalSession::new(&mut out, || {});
    let mut keys = QueuedKeys {
        pending: Some(Key::Space),
        next: Key::Enter,
    };
    assert_eq!(
        select(
            &mut terminal,
            &mut keys,
            &|| (80, 24),
            Theme::plain(80),
            &rows(),
            &[true, true]
        ),
        Some(Selection::Checked(vec![true, true]))
    );
}

fn drive(keys: &[Key], checked: &[bool]) -> (Option<Vec<bool>>, String) {
    let mut out = Vec::new();
    let restored = Cell::new(false);
    let selection = {
        let mut terminal = TerminalSession::new(&mut out, || restored.set(true));
        select(
            &mut terminal,
            &mut Keys(keys.iter().copied().collect()),
            &|| (80, 24),
            Theme::plain(80),
            &rows(),
            checked,
        )
    };
    assert!(restored.get());
    let out = String::from_utf8(out).unwrap();
    assert!(out.ends_with("\x1b[?25h"));
    let selected = selection.map(|selection| match selection {
        Selection::Checked(checked) => checked,
        Selection::UseLinePicker(_) => panic!("the frame fits"),
    });
    (selected, out)
}

#[test]
fn arrows_and_j_k_move_without_wrapping_and_space_toggles() {
    use Key::*;
    let (selected, out) = drive(
        &[
            Up,
            Char('k'),
            Down,
            Char('j'),
            Space,
            Up,
            Down,
            Char('k'),
            Other,
            Enter,
        ],
        &[true; 2],
    );
    assert_eq!(selected, Some(vec![true, false]));
    assert!(out.contains("\x1b[?25l\x1b[10A\x1b[J"));
    assert!(out.contains("  > [ ] when a skill loads  skill check  left out"));
    assert!(out.contains("  Leaving out: when a skill loads (skill check)\r\n"));
    assert!(out.ends_with("\x1b[10A\x1b[J\x1b[?25h"));
}

#[test]
fn all_unchecked_and_reopened_selections_are_visible() {
    let (selected, out) = drive(&[Key::Space, Key::Enter], &[true, false]);
    assert_eq!(selected, Some(vec![false, false]));
    assert!(out.contains("  Nothing selected. Enter declines the install.\r\n"));
    assert!(out.contains("  Leaving out: when a skill loads (skill check)\r\n"));
    let text = render(Theme::coloured(80), &[false, true], 0);
    assert!(text.contains("\x1b[1m\x1b[33mleft out\x1b[0m"));
    assert!(
        text.ends_with("  \x1b[1m\x1b[33mLeaving out:\x1b[0m before commands (hooks/check.js)\n")
    );
    let mut out = Vec::new();
    write_frame(&mut out, Theme::plain(80), &[], &[], 0).unwrap();
}

#[test]
fn cancellation_restores_the_terminal() {
    for keys in [&[Key::Space, Key::Escape][..], &[Key::CtrlC], &[]] {
        assert_eq!(drive(keys, &[true; 2]).0, None);
    }
}

#[test]
fn output_errors_and_panics_restore_raw_mode() {
    struct Broken;
    impl Write for Broken {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::other("output closed"))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let restores = Cell::new(0);
    let restore = || restores.set(restores.get() + 1);
    {
        let mut broken = Broken;
        let mut terminal = TerminalSession::new(&mut broken, restore);
        assert_eq!(
            select(
                &mut terminal,
                &mut Keys(VecDeque::new()),
                &|| (80, 24),
                Theme::plain(80),
                &rows(),
                &[true; 2],
            ),
            None
        );
    }
    let panicked = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let mut out = Vec::new();
        let _terminal = TerminalSession::new(&mut out, restore);
        panic!("unexpected panic");
    }));
    assert!(panicked.is_err());
    assert_eq!(restores.get(), 2);
}

#[test]
fn width_is_read_again_for_the_next_frame() {
    let mut out = Vec::new();
    let mut keys = Keys(VecDeque::from([Key::Down, Key::Enter]));
    let widths = Cell::new(0);
    let width = || {
        let call = widths.get();
        widths.set(call + 1);
        ([80, 31][call], 24)
    };
    {
        let mut terminal = TerminalSession::new(&mut out, || {});
        select(
            &mut terminal,
            &mut keys,
            &width,
            Theme::plain(80),
            &rows(),
            &[true; 2],
        );
    }
    assert_eq!(widths.get(), 2);
    assert!(
        String::from_utf8(out)
            .unwrap()
            .contains("  > [x] when a skill loads\r\n        skill check")
    );
}

#[test]
fn a_frame_needs_room_for_its_lines_and_the_cursor() {
    for (height, expected, has_frame) in [
        (10, Selection::UseLinePicker(vec![true; 2]), false),
        (11, Selection::Checked(vec![true; 2]), true),
    ] {
        let mut out = Vec::new();
        let mut keys = Keys(VecDeque::from([Key::Enter]));
        {
            let mut terminal = TerminalSession::new(&mut out, || {});
            assert_eq!(
                select(
                    &mut terminal,
                    &mut keys,
                    &|| (80, height),
                    Theme::plain(80),
                    &rows(),
                    &[true; 2],
                ),
                Some(expected),
            );
        }
        assert_eq!(keys.0.is_empty(), has_frame);
        assert_eq!(out.starts_with(b"\x1b[?25l"), has_frame);
    }
}

#[test]
fn a_shrinking_terminal_falls_back_with_the_current_selection() {
    let mut out = Vec::new();
    let mut keys = Keys(VecDeque::from([Key::Space, Key::Enter]));
    let heights = Cell::new(24);
    let restored = Cell::new(false);
    let selection = {
        let mut terminal = TerminalSession::new(&mut out, || restored.set(true));
        select(
            &mut terminal,
            &mut keys,
            &|| (80, heights.replace(5)),
            Theme::plain(80),
            &rows(),
            &[true; 2],
        )
    };
    assert!(restored.get());
    assert_eq!(selection, Some(Selection::UseLinePicker(vec![false, true])));
    assert!(matches!(keys.next(), Some(Key::Enter)));
    let out = String::from_utf8(out).unwrap();
    assert!(!out.contains("\x1b[10A"));
    assert!(out.ends_with("\x1b[?25h"));
}

#[test]
fn a_raw_mode_error_uses_the_line_picker() {
    let theme = Theme::plain(80);
    let io = RefCell::new((&b"y\nn\n"[..], Vec::new()));
    let line = LinePicker {
        io: &io,
        theme: &theme,
    };
    let mut out = Vec::new();
    let mut keys = Keys(VecDeque::from([Key::Enter]));
    let rows = rows();
    let checked = [true; 2];
    let attempt = TerminalSession::start(
        &mut out,
        || Err(io::Error::other("no raw mode")),
        || panic!("raw mode was never enabled"),
    )
    .map(|mut terminal| {
        select(
            &mut terminal,
            &mut keys,
            &|| (80, 24),
            theme,
            &rows,
            &checked,
        )
    });
    assert_eq!(
        finish_pick(attempt, &line, &rows, &checked),
        Some(vec![false, true]),
    );
    assert!(out.is_empty());
    assert!(matches!(keys.next(), Some(Key::Enter)));
    assert_eq!(
        String::from_utf8(io.into_inner().1)
            .unwrap()
            .matches("Leave out? [y/N]")
            .count(),
        2,
    );
}

#[test]
fn selector_width_respects_columns_without_exceeding_the_terminal() {
    assert_eq!(selector_width(Some("30"), Some(80), 80), 30);
    assert_eq!(selector_width(Some("120"), Some(80), 80), 80);
    assert_eq!(selector_width(None, Some(8), 80), 8);
    assert_eq!(selector_width(None, Some(180), 80), 100);
    assert_eq!(selector_width(Some("invalid"), None, 60), 60);
}

#[test]
fn terminal_selection_depends_on_term_and_ttys_only() {
    for (stdin, stderr, term, expected) in [
        (true, true, Some("xterm-256color"), true),
        (true, false, Some("xterm"), false),
        (false, true, Some("xterm"), false),
        (true, true, Some("dumb"), false),
        (true, true, None, false),
        (true, true, Some(""), false),
    ] {
        for no_color in [None, Some("1")] {
            let env = |name: &str| match name {
                "TERM" => term.map(str::to_owned),
                "NO_COLOR" => no_color.map(str::to_owned),
                _ => None,
            };
            assert_eq!(use_checkbox(stdin, stderr, &env), expected);
        }
    }
}

fn answer(keys: &[Key], can_choose: bool) -> Option<Choice> {
    choice_from_keys(&mut Keys(keys.iter().copied().collect()), can_choose)
}

#[test]
fn one_keypress_answers_a_question_without_a_line() {
    assert_eq!(answer(&[Key::Char('y')], false), Some(Choice::Yes));
    assert_eq!(answer(&[Key::Char('Y')], false), Some(Choice::Yes));
    assert_eq!(answer(&[Key::Char('n')], false), Some(Choice::No));
    assert_eq!(answer(&[Key::Enter], true), Some(Choice::No));
    assert_eq!(answer(&[Key::Escape], true), Some(Choice::No));
    assert_eq!(answer(&[Key::CtrlC], true), Some(Choice::No));
    assert_eq!(answer(&[Key::Char('c')], true), Some(Choice::Choose));
}

#[test]
fn keys_that_are_not_an_answer_are_ignored() {
    assert_eq!(
        answer(
            &[
                Key::Up,
                Key::Space,
                Key::Char('x'),
                Key::Other,
                Key::Char('y')
            ],
            false
        ),
        Some(Choice::Yes)
    );
    // c is not offered, so it waits for a real answer.
    assert_eq!(
        answer(&[Key::Char('c'), Key::Char('n')], false),
        Some(Choice::No)
    );
}

#[test]
fn a_closed_key_source_reports_no_answer() {
    assert_eq!(answer(&[], true), None);
    assert_eq!(answer(&[Key::Char('x')], true), None);
}

#[test]
fn every_row_uses_two_lines_when_one_would_not_fit_and_clearing_does_not_reflow() {
    let wide = render(Theme::plain(80), &[true, true], 0);
    assert!(
        wide.contains("[x] before commands     hooks/check.js\n"),
        "{wide}"
    );
    for checked in [[true, true], [false, true], [true, false]] {
        let text = render(Theme::plain(50), &checked, 0);
        // Capability first, the event or script on the line below it.
        assert!(
            text.contains("[x] before commands\n        hooks/check.js\n")
                || text.contains("[ ] before commands\n        hooks/check.js  left out\n"),
            "{text}"
        );
        assert!(
            text.contains("[x] when a skill loads\n        skill check\n")
                || text.contains("[ ] when a skill loads\n        skill check  left out\n"),
            "{text}"
        );
    }
}
