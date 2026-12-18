use std::{cell::Cell, collections::VecDeque, io, panic::AssertUnwindSafe};

use anstream::adapter::strip_str;

use super::*;
use crate::sync::trust::PartKey;

fn rows() -> [PickRow; 2] {
    [
        PickRow {
            key: PartKey {
                package: "demo".into(),
                selector: "hooks/check.js".into(),
            },
            name: "hooks/check.js".into(),
            is_path: true,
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
            description: "when a skill loads".into(),
            removes: "leaves out the whole skill check".into(),
        },
    ]
}

const FIRST_FRAME: &str = concat!(
    "? Choose what to install from demo\n",
    "  Everything is selected. Clear the parts to leave out.\n",
    "\n",
    "  > [x] hooks/check.js  before commands\n",
    "        also removes 1 hook you already approved\n",
    "    [x] skill check     when a skill loads\n",
    "\n",
    "  Up and down arrows, or j and k, move. Space selects or clears. Enter\n",
    "  continues. Esc goes back and changes nothing.\n",
    "  Installing everything.\n",
);

const COLOURED_FRAME: &str = concat!(
    "\x1b[1m\x1b[33m?\x1b[0m \x1b[1mChoose what to install from demo\x1b[0m\n",
    "  Everything is selected. Clear the parts to leave out.\n",
    "\n",
    "  \x1b[1m>\x1b[0m \x1b[1m[x]\x1b[0m \x1b[36mhooks/check.js\x1b[0m  before commands\n",
    "        also removes 1 hook you already approved\n",
    "    \x1b[1m[x]\x1b[0m skill check     when a skill loads\n",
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
    assert!(text.contains("  > [ ] skill check\n        when a skill loads\n        left out\n"));
    assert!(text.contains("        leaves out the whole\n        skill check\n"));
    assert!(text.ends_with("  Leaving out: skill check\n"));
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
}

fn drive(keys: &[Key], checked: &[bool]) -> (Option<Vec<bool>>, String) {
    let mut out = Vec::new();
    let restored = Cell::new(false);
    let result = {
        let mut terminal = TerminalSession::new(&mut out, || restored.set(true));
        select(
            &mut terminal,
            &mut Keys(keys.iter().copied().collect()),
            &|| 80,
            Theme::plain(80),
            &rows(),
            checked,
        )
    };
    assert!(restored.get());
    let out = String::from_utf8(out).unwrap();
    assert!(out.ends_with("\x1b[?25h"));
    (result, out)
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
    assert!(out.contains("  > [ ] skill check     when a skill loads  left out"));
    assert!(out.contains("  Leaving out: skill check\r\n"));
    assert!(out.ends_with("\x1b[10A\x1b[J\x1b[?25h"));
}

#[test]
fn all_unchecked_and_reopened_selections_are_visible() {
    let (selected, out) = drive(&[Key::Space, Key::Enter], &[true, false]);
    assert_eq!(selected, Some(vec![false, false]));
    assert!(out.contains("  Nothing selected. Enter declines the install.\r\n"));
    assert!(out.contains("  Leaving out: skill check\r\n"));
    let text = render(Theme::coloured(80), &[false, true], 0);
    assert!(text.contains("\x1b[1m\x1b[33mleft out\x1b[0m"));
    assert!(text.ends_with("  \x1b[1m\x1b[33mLeaving out:\x1b[0m hooks/check.js\n"));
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
                &|| 80,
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
        [80, 31][call]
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
            .contains("  > [x] skill check\r\n        when a skill loads")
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
