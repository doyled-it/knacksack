use super::*;
use crate::output::colour::{ColorChoice, EnvView};

fn input<'a>(answer: Answer, answer_word: &'a str) -> SummaryInput<'a> {
    SummaryInput {
        answered_text: "Let example run this code?",
        answer_word,
        answer,
        approved: vec!["7 hooks in hooks/hooks.sh".into(), "1 module".into()],
        left_out: vec!["see failed actions".into(), "see your commands".into()],
        pointer: Some("ks info example --local -v".into()),
    }
}

fn render(theme: Theme, input: &SummaryInput<'_>, utf8: bool) -> String {
    let symbols = Symbols::detect(&|name| match name {
        "TERM" => Some("xterm".into()),
        "LANG" if utf8 => Some("C.UTF-8".into()),
        _ => None,
    });
    let mut out = Vec::new();
    write_summary(&mut out, &theme, input, symbols).unwrap();
    String::from_utf8(out).unwrap()
}

#[test]
fn accepted_summary_includes_details_and_pointer() {
    assert_eq!(
        render(Theme::plain(100), &input(Answer::Yes, "yes"), true),
        concat!(
            "✔ Let example run this code? · yes\n",
            "  approved  7 hooks in hooks/hooks.sh, 1 module\n",
            "  left out  see failed actions, see your commands\n",
            "  Full review again: ks info example --local -v\n",
        )
    );
}

#[test]
fn plain_accepted_summary_omits_empty_lines() {
    let mut input = input(Answer::Yes, "yes");
    input.left_out.clear();
    input.pointer = None;
    assert_eq!(
        render(Theme::plain(100), &input, false),
        concat!(
            "Let example run this code? yes\n",
            "  approved  7 hooks in hooks/hooks.sh, 1 module\n",
        )
    );
    input.approved.clear();
    assert_eq!(
        render(Theme::plain(100), &input, false),
        "Let example run this code? yes\n"
    );
}

#[test]
fn decline_prints_only_the_answer() {
    assert_eq!(
        render(
            Theme::plain(100),
            &input(Answer::No, "no, leave them"),
            true
        ),
        "✔ Let example run this code? · no, leave them\n"
    );
}

#[test]
fn labels_wrap_on_display_columns_with_a_twelve_space_hang_under_no_color() {
    let theme = Theme::for_terminal(
        ColorChoice::Auto,
        &EnvView {
            no_color: Some("1".into()),
            ..EnvView::default()
        },
        None,
        true,
        Some(32),
    );
    let mut input = input(Answer::Yes, "yes");
    input.left_out = vec!["広い 文字".into(), "see your commands".into()];
    assert_eq!(
        render(theme, &input, true),
        concat!(
            "✔ Let example run this code? · yes\n",
            "  approved  7 hooks in\n",
            "            hooks/hooks.sh, 1\n",
            "            module\n",
            "  left out  広い 文字, see your\n",
            "            commands\n",
            "  Full review again: ks info example --local -v\n",
        )
    );
}
