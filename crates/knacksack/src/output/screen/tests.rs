use anstream::adapter::strip_str;
use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use unicode_width::UnicodeWidthStr;

use super::keys::{ScreenKey, map};
use super::layout::{
    KeyHints, MAX_WIDTH, MIN_HEIGHT, MIN_WIDTH, Mode, Section, inner_width, page_size, render,
    scrolled, viewport_height,
};
use crate::output::theme::Theme;

const REVIEW_HINTS: KeyHints<'static> = KeyHints {
    wide: "↑↓ j k scroll   PgUp PgDn page   y yes   n no   c choose parts   Ctrl-C cancel",
    mid: "↑↓ scroll   PgUp/PgDn page   y n c   Ctrl-C cancel",
    narrow: "↑↓ scroll   y yes   n no   c choose",
};

fn section(title: &str, lines: &[&str]) -> Section {
    Section {
        title: title.to_owned(),
        lines: lines.iter().map(|line| (*line).to_owned()).collect(),
    }
}

fn review_decision() -> Section {
    section(
        "Decision",
        &[
            "? Let claude-security run this code?",
            "  y  yes, install everything",
            "  n  no, install nothing (default, same as Enter)",
            "  c  choose parts to leave out",
        ],
    )
}

fn wide_review() -> Vec<Section> {
    vec![
        section(
            "Source",
            &[
                "claude-security (untagged)   new source",
                "  from path+pk/claude-security. You have not installed anything from it before.",
                "  for Claude Code",
            ],
        ),
        section(
            "What it can do",
            &[
                "Runs code on your computer, as you, every time, without asking.",
                "It can read your files, your conversation and your environment, and use your network. What each",
                "script can do to the agent:",
                "  hooks/hooks.sh  8 hooks",
                "    can answer permission prompts for you, and change your permission rules and mode",
                "    can rewrite, block or approve Claude's actions before they run, without asking you",
                "    sees what Claude ran and got back, and can change or add to what Claude reads",
                "    sees actions that failed, and can add hidden text Claude reads",
                "    sees each command you type that becomes a prompt, and can block it or add hidden text Claude",
                "      reads",
                "  skill threat-model  1 hook, leaving it out removes the skill",
                "    can rewrite, block or approve Claude's actions before they run, without asking you",
                "  hooks/live/register.js  1 module",
                "    runs inside Claude Code itself, unsandboxed: sees every prompt and action, and can change or",
                "      approve them",
                "  For all capabilities, events and arguments, run again with -v.",
            ],
        ),
        section(
            "What the code does",
            &[
                "Not declared. The publisher does not say, and nothing limits it yet.",
                "ks cannot verify this code.",
            ],
        ),
    ]
}

fn narrow_review(plain: bool) -> Vec<Section> {
    let (source, capabilities): (&[&str], &[&str]) = if plain {
        (
            &[
                "claude-security (untagged)   new source",
                "  from path+pk/claude-security. You have not",
                "    installed anything from it before.",
                "  for Claude Code",
            ],
            &[
                "Runs code on your computer, as you, every",
                "time, without asking.",
                "It can read your files, your conversation",
                "and your environment, and use your network.",
                "What each script can do to the agent:",
                "  hooks/hooks.sh  8 hooks",
                "    can answer permission prompts for you,",
                "      and change your permission rules and",
                "      mode",
            ],
        )
    } else {
        (
            &[
                "claude-security (untagged)   new source",
                "  from path+pk/claude-security. You have not installed",
                "    anything from it before.",
                "  for Claude Code",
            ],
            &[
                "Runs code on your computer, as you, every time, without",
                "asking.",
                "It can read your files, your conversation and your",
                "environment, and use your network. What each script can",
                "do to the agent:",
                "  hooks/hooks.sh  8 hooks",
                "    can answer permission prompts for you, and change",
                "      your permission rules and mode",
                "    can rewrite, block or approve Claude's actions",
                "      before they run, without asking you",
            ],
        )
    };
    let mut capabilities = section("What it can do", capabilities);
    // Rows below the viewport affect the counters even though the frame cannot show them.
    let hidden_capability_lines = if plain { 22 } else { 16 };
    capabilities
        .lines
        .extend((1..=hidden_capability_lines).map(|line| format!("    hidden capability {line}")));
    vec![
        section("Source", source),
        capabilities,
        section(
            "What the code does",
            &[
                "Not declared. The publisher does not say,",
                "and nothing limits it yet.",
                "ks cannot verify this code.",
            ],
        ),
    ]
}

fn assert_frame(
    size: (usize, usize),
    scroll: usize,
    sections: &[Section],
    decision: &Section,
    keys: &KeyHints<'_>,
    frame: &str,
) {
    let view = render(
        &Theme::plain(size.0),
        size,
        scroll,
        sections,
        decision,
        keys,
    );
    let expected: Vec<_> = frame
        .lines()
        .map(|row| format!("{row:<width$}", width = size.0))
        .collect();
    assert_eq!(view.rows.len(), size.1);
    assert_eq!(expected.len(), size.1);
    for (index, (row, expected)) in view.rows.iter().zip(&expected).enumerate() {
        assert_eq!(row, expected, "row {}", index + 1);
    }
}

#[test]
fn first_view_shows_rails_and_counts_lines_below() {
    assert_frame(
        (100, 24),
        0,
        &wide_review(),
        &review_decision(),
        &REVIEW_HINTS,
        FRAME_1,
    );
}

#[test]
fn scrolled_view_starts_mid_box_and_counts_lines_above() {
    assert_frame(
        (100, 24),
        usize::MAX,
        &wide_review(),
        &review_decision(),
        &REVIEW_HINTS,
        FRAME_2,
    );
}

#[test]
fn narrower_box_uses_the_rewrapped_content_and_shorter_key_hints() {
    assert_frame(
        (60, 24),
        0,
        &narrow_review(false),
        &review_decision(),
        &REVIEW_HINTS,
        FRAME_3,
    );
}

#[test]
fn plain_frame_has_headings_a_rule_and_a_wrapped_question() {
    let decision = section(
        "Decision",
        &[
            "? Let claude-security run this code?",
            "  y  yes, install everything",
            "  n  no, install nothing",
            "     (default, same as Enter)",
            "  c  choose parts to leave out",
        ],
    );
    assert_frame(
        (44, 24),
        0,
        &narrow_review(true),
        &decision,
        &REVIEW_HINTS,
        FRAME_4,
    );
}

#[test]
fn picker_decision_stays_pinned_below_unused_rows() {
    let picker = section(
        "Choose what to install from claude-security",
        &[
            "  Everything is selected. Clear the parts to leave out.",
            "",
            "    [x] answer permission prompts",
            "        permission_request hook in hooks/hooks.sh",
            "    [x] see results",
            "        post_tool_use hook in hooks/hooks.sh",
            "  > [ ] see failed actions",
            "        post_tool_use_failure hook in hooks/hooks.sh  left out",
            "    [x] rewrite, block or approve actions",
            "        pre_tool_use hook in hooks/hooks.sh",
            "    [x] see your commands",
            "        user_prompt_expansion hook in hooks/hooks.sh",
            "    [x] runs inside Claude Code",
            "        hooks/live/register.js",
            "    [x] rewrite, block or approve actions",
            "        skill threat-model",
        ],
    );
    let decision = section(
        "Decision",
        &[
            "Leaving out: see failed actions (post_tool_use_failure hook in hooks/hooks.sh)",
            "Enter returns to the question with this choice. Esc goes back and changes nothing.",
        ],
    );
    let keys = KeyHints {
        wide: "↑↓ j k move   Space select or clear   Enter continue   Esc back   Ctrl-C cancel",
        mid: "↑↓ move   Space select or clear   Enter continue   Esc back   Ctrl-C cancel",
        narrow: "↑↓ move   Space select   Enter continue   Esc back",
    };
    assert_frame((100, 26), 0, &[picker], &decision, &keys, FRAME_5);
}

#[test]
fn adoption_has_its_own_hints_and_no_position_when_everything_fits() {
    let preview = section(
        "Adopt into ks",
        &[
            "Claude Code and Codex, user scope",
            "",
            "  adopt  2  match what is installed now",
            "  leave  0  not adoptable, left as they are",
            "",
            "  Names of all 2: ks adopt -g --dry-run -v",
        ],
    );
    let decision = section(
        "Decision",
        &[
            "? Adopt these 2 packages: demo, notes, whose code matches what runs now?",
            "  y  yes, adopt them",
            "  n  no, adopt nothing (default, same as Enter)",
            "  c  choose plugins to leave out",
        ],
    );
    let keys = KeyHints {
        wide: "↑↓ j k scroll   y yes   n no   c choose plugins   Ctrl-C cancel",
        ..REVIEW_HINTS
    };
    assert_frame((100, 15), 0, &[preview], &decision, &keys, FRAME_6);
}

#[test]
fn colours_distinguish_borders_titles_notices_and_footer() {
    let theme = Theme::coloured(100);
    let view = render(
        &theme,
        (100, 24),
        1,
        &wide_review(),
        &review_decision(),
        &REVIEW_HINTS,
    );
    assert!(view.rows[4].starts_with("\x1b[2m╭─\x1b[0m \x1b[1mWhat it can do\x1b[0m "));
    assert!(view.rows[17].starts_with("\x1b[33m╭─\x1b[0m \x1b[1mDecision\x1b[0m "));
    assert!(view.rows[17].contains("\x1b[2m ↑ 1 above   ↓ 9 below \x1b[0m"));
    assert!(view.rows[23].starts_with("\x1b[2m ↑↓"));
    assert!(view.rows[23].ends_with("2-18 of 27 \x1b[0m"));
}

#[test]
fn resize_preserves_the_top_row_until_the_viewport_can_show_more() {
    let sections = wide_review();
    let decision = review_decision();
    let theme = Theme::plain(100);
    let first = render(&theme, (100, 24), 7, &sections, &decision, &REVIEW_HINTS);
    let taller = render(
        &theme,
        (100, 26),
        first.scroll,
        &sections,
        &decision,
        &REVIEW_HINTS,
    );
    let largest = render(
        &theme,
        (100, 30),
        taller.scroll,
        &sections,
        &decision,
        &REVIEW_HINTS,
    );
    assert_eq!((first.scroll, first.max_scroll), (7, 10));
    assert_eq!((taller.scroll, taller.max_scroll), (7, 8));
    assert_eq!(first.rows[0], taller.rows[0]);
    assert_eq!((largest.scroll, largest.max_scroll), (4, 4));
    let viewport = viewport_height(24, &decision);
    assert_eq!(viewport, 17);
    assert_eq!(page_size(viewport), 16);
    assert_eq!(page_size(0), 0);
    assert_eq!(scrolled(7, -16, 10), 0);
    assert_eq!(scrolled(7, 16, 10), 10);
    assert_eq!(scrolled(usize::MAX, 1, 10), 10);
}

#[test]
fn row_dimensions_hold_at_small_sizes_and_with_painted_wide_text() {
    let theme = Theme::coloured(100);
    let decision = section("Decision", &["n"]);
    let section = Section {
        title: "長い見出し".repeat(16),
        lines: vec![theme.paint(Theme::bold(), &"界".repeat(100))],
    };
    for width in (2..=60).chain([104, 120]) {
        for height in 1..=40 {
            let view = render(
                &theme,
                (width, height),
                0,
                std::slice::from_ref(&section),
                &decision,
                &REVIEW_HINTS,
            );
            assert_eq!(view.rows.len(), height);
            for row in view.rows {
                assert_eq!(
                    strip_str(&row).to_string().width(),
                    width.min(104),
                    "{row:?}"
                );
            }
        }
    }
    assert_eq!(MIN_HEIGHT, 10);
    assert_eq!(Mode::for_width(MIN_WIDTH - 1), Mode::Plain);
    assert_eq!(Mode::for_width(MIN_WIDTH), Mode::Boxed);
    assert_eq!(inner_width(MIN_WIDTH - 1), MIN_WIDTH - 1);
    assert_eq!(inner_width(MIN_WIDTH), MIN_WIDTH - 4);
    assert_eq!(inner_width(MAX_WIDTH + 10), MAX_WIDTH - 4);
}

#[test]
fn all_columns_of_a_long_painted_row_are_reachable_by_scrolling() {
    let theme = Theme::coloured(100);
    let text = format!("`{}visible-tail`", "界x".repeat(100));
    let sections = [Section {
        title: "Source".into(),
        lines: vec![theme.paint(Theme::bold(), &text)],
    }];
    let decision = section("Decision", &["? Continue"]);
    for width in [12, 44, 51, 80, 104, 120] {
        let frame = |scroll| {
            render(
                &theme,
                (width, 10),
                scroll,
                &sections,
                &decision,
                &REVIEW_HINTS,
            )
        };
        let first = frame(0);
        let viewport = viewport_height(10, &decision);
        let mut recovered = String::new();
        for row in first.rows[..viewport]
            .iter()
            .cloned()
            .chain((1..=first.max_scroll).map(|scroll| frame(scroll).rows[viewport - 1].clone()))
        {
            let visible = strip_str(&row).to_string();
            let body = visible
                .trim_end()
                .strip_prefix("│ ")
                .and_then(|line| line.strip_suffix(" │"))
                .unwrap_or(visible.as_str())
                .trim();
            if !body.is_empty()
                && row.contains("\x1b[1m")
                && body != "Source"
                && !visible.starts_with("╭")
            {
                assert!(row.contains(&format!("\x1b[1m{body}")));
                recovered.push_str(body);
            }
        }
        assert_eq!(recovered, text, "{width} columns");
    }
}

#[test]
fn a_variation_selector_stays_with_the_character_when_it_makes_it_wide() {
    let sections = [section("Source", &["12345678901\u{2708}\u{fe0f}tail"])];
    let view = render(
        &Theme::plain(12),
        (12, 10),
        0,
        &sections,
        &section("Decision", &["n"]),
        &REVIEW_HINTS,
    );
    assert_eq!(view.rows[1], "12345678901 ");
    assert_eq!(view.rows[2], "    \u{2708}\u{fe0f}tail  ");
    assert!(view.rows.iter().all(|row| row.width() == 12));
}

#[test]
fn empty_content_leaves_the_decision_pinned_without_a_position() {
    let view = render(
        &Theme::plain(60),
        (60, 10),
        10,
        &[],
        &review_decision(),
        &REVIEW_HINTS,
    );
    assert_eq!((view.scroll, view.max_scroll), (0, 0));
    assert_eq!(view.rows[0], " ".repeat(60));
    assert_eq!(view.rows[2], " ".repeat(60));
    assert!(view.rows[3].starts_with("╭─ Decision ─"));
    assert!(!view.rows[9].contains(" of "));
}

#[test]
fn key_mapping_passes_through_characters_and_ignores_release_and_alt() {
    for (code, key) in [
        (KeyCode::Up, ScreenKey::Up),
        (KeyCode::Down, ScreenKey::Down),
        (KeyCode::PageUp, ScreenKey::PageUp),
        (KeyCode::PageDown, ScreenKey::PageDown),
        (KeyCode::Home, ScreenKey::Home),
        (KeyCode::End, ScreenKey::End),
        (KeyCode::Char(' '), ScreenKey::Space),
        (KeyCode::Enter, ScreenKey::Enter),
        (KeyCode::Esc, ScreenKey::Esc),
        (KeyCode::Char('g'), ScreenKey::Char('g')),
        (KeyCode::Char('G'), ScreenKey::Char('G')),
        (KeyCode::Char('j'), ScreenKey::Char('j')),
        (KeyCode::Char('k'), ScreenKey::Char('k')),
        (KeyCode::Tab, ScreenKey::Other),
    ] {
        assert_eq!(
            map(Event::Key(KeyEvent::new(code, KeyModifiers::NONE))),
            key
        );
    }
    let key_with = |character, modifiers, kind| {
        map(Event::Key(KeyEvent::new_with_kind(
            KeyCode::Char(character),
            modifiers,
            kind,
        )))
    };
    assert_eq!(
        key_with('c', KeyModifiers::CONTROL, KeyEventKind::Press),
        ScreenKey::CtrlC
    );
    assert_eq!(
        key_with(
            'C',
            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
            KeyEventKind::Press
        ),
        ScreenKey::CtrlC
    );
    assert_eq!(
        key_with(
            'c',
            KeyModifiers::CONTROL | KeyModifiers::ALT,
            KeyEventKind::Press
        ),
        ScreenKey::Other
    );
    assert_eq!(
        key_with('c', KeyModifiers::CONTROL, KeyEventKind::Release),
        ScreenKey::Other
    );
    assert_eq!(
        key_with('y', KeyModifiers::ALT, KeyEventKind::Press),
        ScreenKey::Other
    );
    assert_eq!(
        key_with('k', KeyModifiers::NONE, KeyEventKind::Repeat),
        ScreenKey::Char('k')
    );
    assert_eq!(
        key_with('y', KeyModifiers::NONE, KeyEventKind::Release),
        ScreenKey::Other
    );
    assert_eq!(map(Event::FocusGained), ScreenKey::Other);
    assert_eq!(map(Event::Resize(60, 20)), ScreenKey::Resize(60, 20));
}

const FRAME_1: &str = r"╭─ Source ─────────────────────────────────────────────────────────────────────────────────────────╮
│ claude-security (untagged)   new source                                                          │
│   from path+pk/claude-security. You have not installed anything from it before.                  │
│   for Claude Code                                                                                │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
╭─ What it can do ─────────────────────────────────────────────────────────────────────────────────╮
│ Runs code on your computer, as you, every time, without asking.                                  │
│ It can read your files, your conversation and your environment, and use your network. What each  │
│ script can do to the agent:                                                                      │
│   hooks/hooks.sh  8 hooks                                                                        │
│     can answer permission prompts for you, and change your permission rules and mode             │
│     can rewrite, block or approve Claude's actions before they run, without asking you           │
│     sees what Claude ran and got back, and can change or add to what Claude reads                │
│     sees actions that failed, and can add hidden text Claude reads                               │
│     sees each command you type that becomes a prompt, and can block it or add hidden text Claude │
│       reads                                                                                      │
│   skill threat-model  1 hook, leaving it out removes the skill                                   │
╭─ Decision ───────────────────────────────────────────────────────────────────── ↓ 10 more lines ─╮
│ ? Let claude-security run this code?                                                             │
│   y  yes, install everything                                                                     │
│   n  no, install nothing (default, same as Enter)                                                │
│   c  choose parts to leave out                                                                   │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
 ↑↓ j k scroll   PgUp PgDn page   y yes   n no   c choose parts   Ctrl-C cancel          1-17 of 27";

const FRAME_2: &str = r"│     can answer permission prompts for you, and change your permission rules and mode             │
│     can rewrite, block or approve Claude's actions before they run, without asking you           │
│     sees what Claude ran and got back, and can change or add to what Claude reads                │
│     sees actions that failed, and can add hidden text Claude reads                               │
│     sees each command you type that becomes a prompt, and can block it or add hidden text Claude │
│       reads                                                                                      │
│   skill threat-model  1 hook, leaving it out removes the skill                                   │
│     can rewrite, block or approve Claude's actions before they run, without asking you           │
│   hooks/live/register.js  1 module                                                               │
│     runs inside Claude Code itself, unsandboxed: sees every prompt and action, and can change or │
│       approve them                                                                               │
│   For all capabilities, events and arguments, run again with -v.                                 │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
╭─ What the code does ─────────────────────────────────────────────────────────────────────────────╮
│ Not declared. The publisher does not say, and nothing limits it yet.                             │
│ ks cannot verify this code.                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
╭─ Decision ────────────────────────────────────────────────────────────────────────── ↑ 10 above ─╮
│ ? Let claude-security run this code?                                                             │
│   y  yes, install everything                                                                     │
│   n  no, install nothing (default, same as Enter)                                                │
│   c  choose parts to leave out                                                                   │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
 ↑↓ j k scroll   PgUp PgDn page   y yes   n no   c choose parts   Ctrl-C cancel         11-27 of 27";

const FRAME_3: &str = r"╭─ Source ─────────────────────────────────────────────────╮
│ claude-security (untagged)   new source                  │
│   from path+pk/claude-security. You have not installed   │
│     anything from it before.                             │
│   for Claude Code                                        │
╰──────────────────────────────────────────────────────────╯
╭─ What it can do ─────────────────────────────────────────╮
│ Runs code on your computer, as you, every time, without  │
│ asking.                                                  │
│ It can read your files, your conversation and your       │
│ environment, and use your network. What each script can  │
│ do to the agent:                                         │
│   hooks/hooks.sh  8 hooks                                │
│     can answer permission prompts for you, and change    │
│       your permission rules and mode                     │
│     can rewrite, block or approve Claude's actions       │
│       before they run, without asking you                │
╭─ Decision ───────────────────────────── ↓ 22 more lines ─╮
│ ? Let claude-security run this code?                     │
│   y  yes, install everything                             │
│   n  no, install nothing (default, same as Enter)        │
│   c  choose parts to leave out                           │
╰──────────────────────────────────────────────────────────╯
 ↑↓ scroll   y yes   n no   c choose             1-17 of 39";

const FRAME_4: &str = r"Source
claude-security (untagged)   new source
  from path+pk/claude-security. You have not
    installed anything from it before.
  for Claude Code

What it can do
Runs code on your computer, as you, every
time, without asking.
It can read your files, your conversation
and your environment, and use your network.
What each script can do to the agent:
  hooks/hooks.sh  8 hooks
    can answer permission prompts for you,
      and change your permission rules and
      mode
────────────────────────────────────────────
Decision
? Let claude-security run this code?
  y  yes, install everything
  n  no, install nothing
     (default, same as Enter)
  c  choose parts to leave out
 ↑↓ scroll   y yes   n no        1-16 of 43";

const FRAME_5: &str = r"╭─ Choose what to install from claude-security ────────────────────────────────────────────────────╮
│   Everything is selected. Clear the parts to leave out.                                          │
│                                                                                                  │
│     [x] answer permission prompts                                                                │
│         permission_request hook in hooks/hooks.sh                                                │
│     [x] see results                                                                              │
│         post_tool_use hook in hooks/hooks.sh                                                     │
│   > [ ] see failed actions                                                                       │
│         post_tool_use_failure hook in hooks/hooks.sh  left out                                   │
│     [x] rewrite, block or approve actions                                                        │
│         pre_tool_use hook in hooks/hooks.sh                                                      │
│     [x] see your commands                                                                        │
│         user_prompt_expansion hook in hooks/hooks.sh                                             │
│     [x] runs inside Claude Code                                                                  │
│         hooks/live/register.js                                                                   │
│     [x] rewrite, block or approve actions                                                        │
│         skill threat-model                                                                       │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯



╭─ Decision ───────────────────────────────────────────────────────────────────────────────────────╮
│ Leaving out: see failed actions (post_tool_use_failure hook in hooks/hooks.sh)                   │
│ Enter returns to the question with this choice. Esc goes back and changes nothing.               │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
 ↑↓ j k move   Space select or clear   Enter continue   Esc back   Ctrl-C cancel";

const FRAME_6: &str = r"╭─ Adopt into ks ──────────────────────────────────────────────────────────────────────────────────╮
│ Claude Code and Codex, user scope                                                                │
│                                                                                                  │
│   adopt  2  match what is installed now                                                          │
│   leave  0  not adoptable, left as they are                                                      │
│                                                                                                  │
│   Names of all 2: ks adopt -g --dry-run -v                                                       │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
╭─ Decision ───────────────────────────────────────────────────────────────────────────────────────╮
│ ? Adopt these 2 packages: demo, notes, whose code matches what runs now?                         │
│   y  yes, adopt them                                                                             │
│   n  no, adopt nothing (default, same as Enter)                                                  │
│   c  choose plugins to leave out                                                                 │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
 ↑↓ j k scroll   y yes   n no   c choose plugins   Ctrl-C cancel";

#[test]
fn an_overlong_row_breaks_at_a_space_and_never_inside_a_short_word() {
    let theme = Theme::plain(30);
    let sections = [Section {
        title: "Source".into(),
        lines: vec!["claude-security (untagged)   new source".into()],
    }];
    let decision = section("Decision", &["? Continue"]);
    let frame = render(&theme, (30, 14), 0, &sections, &decision, &REVIEW_HINTS);
    let text = frame.rows.join("\n");
    assert!(!text.contains("n\n"), "{text}");
    assert!(text.contains("new source"), "{text}");
}
