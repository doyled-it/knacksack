use std::io::{self, IsTerminal};

use anstream::ColorChoice as StreamColour;
use anstyle::{AnsiColor, Style};
use terminal_size::{Height, Width, terminal_size_of};

use crate::Globals;

use super::colour::{ColorChoice, EnvView, decide_colour, stream_colour};
use super::width::{decide_width, wrap_width};

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub colour: bool,
    pub width: usize,
}

impl Theme {
    pub fn plain(width: usize) -> Self {
        Self {
            colour: false,
            width,
        }
    }

    pub fn coloured(width: usize) -> Self {
        Self {
            colour: true,
            width,
        }
    }

    pub fn for_stderr(globals: &Globals) -> Self {
        Self::stderr_with_stream_colour(globals).0
    }

    pub(crate) fn stderr_with_stream_colour(globals: &Globals) -> (Self, StreamColour) {
        let stderr = io::stderr();
        Self::from_process(
            globals.color,
            stderr.is_terminal(),
            terminal_size_of(stderr),
        )
    }

    pub fn for_stdout(globals: &Globals) -> Self {
        let stdout = io::stdout();
        Self::from_process(
            globals.color,
            stdout.is_terminal(),
            terminal_size_of(stdout),
        )
        .0
    }

    fn from_process(
        color: ColorChoice,
        is_tty: bool,
        size: Option<(Width, Height)>,
    ) -> (Self, StreamColour) {
        let env = EnvView::from_process();
        let columns = std::env::var("COLUMNS").ok();
        let choice = stream_colour(color, &env, is_tty);
        let theme = Self::with_width(
            choice != StreamColour::Never,
            columns.as_deref(),
            size.map(|(Width(width), _)| usize::from(width)),
        );
        (theme, choice)
    }

    pub fn for_terminal(
        color: ColorChoice,
        env: &EnvView,
        columns: Option<&str>,
        is_tty: bool,
        size: Option<usize>,
    ) -> Self {
        Self::with_width(decide_colour(color, env, is_tty), columns, size)
    }

    fn with_width(colour: bool, columns: Option<&str>, size: Option<usize>) -> Self {
        Self {
            colour,
            width: wrap_width(decide_width(columns, size)),
        }
    }

    pub fn verb() -> Style {
        AnsiColor::Green.on_default().bold()
    }

    pub fn bold() -> Style {
        Style::new().bold()
    }

    pub fn path() -> Style {
        AnsiColor::Cyan.on_default()
    }

    pub fn strong() -> Style {
        Self::warning()
    }

    pub fn undeclared() -> Style {
        Self::error_label()
    }

    pub fn key_yes() -> Style {
        Self::verb()
    }

    pub fn key_no() -> Style {
        Self::error_label()
    }

    pub fn key_choose() -> Style {
        Self::help_label()
    }

    pub fn check() -> Style {
        AnsiColor::Green.on_default()
    }

    pub fn error_label() -> Style {
        AnsiColor::Red.on_default().bold()
    }

    pub fn help_label() -> Style {
        AnsiColor::Cyan.on_default().bold()
    }

    pub fn dim() -> Style {
        Style::new().dimmed()
    }

    pub fn warning() -> Style {
        AnsiColor::Yellow.on_default().bold()
    }

    /// Apply one style across the entire text, preserving newlines. Empty text emits nothing.
    pub fn paint(&self, style: Style, text: &str) -> String {
        if self.colour && !text.is_empty() {
            format!("{style}{text}{}", style.render_reset())
        } else {
            text.to_owned()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Theme;
    use crate::output::colour::ColorChoice;

    #[test]
    fn paint_applies_only_the_requested_style_when_enabled() {
        let plain = Theme::plain(40);
        let coloured = Theme::coloured(120);

        for (style, escape) in [
            (Theme::verb(), "\x1b[1m\x1b[32m"),
            (Theme::bold(), "\x1b[1m"),
            (Theme::path(), "\x1b[36m"),
            (Theme::strong(), "\x1b[1m\x1b[33m"),
            (Theme::undeclared(), "\x1b[1m\x1b[31m"),
            (Theme::key_yes(), "\x1b[1m\x1b[32m"),
            (Theme::key_no(), "\x1b[1m\x1b[31m"),
            (Theme::key_choose(), "\x1b[1m\x1b[36m"),
            (Theme::check(), "\x1b[32m"),
            (Theme::error_label(), "\x1b[1m\x1b[31m"),
            (Theme::help_label(), "\x1b[1m\x1b[36m"),
            (Theme::dim(), "\x1b[2m"),
            (Theme::warning(), "\x1b[1m\x1b[33m"),
        ] {
            assert_eq!(plain.paint(style, "label"), "label");
            assert_eq!(
                coloured.paint(style, "label"),
                format!("{escape}label\x1b[0m")
            );
        }
    }

    #[test]
    fn terminal_themes_use_their_own_stream_and_cap_width() {
        use super::EnvView;

        let env = EnvView::default();
        let theme = |columns, is_tty, size| {
            Theme::for_terminal(ColorChoice::Auto, &env, columns, is_tty, size)
        };
        let stdout = theme(None, false, None);
        let stderr = theme(None, true, Some(160));
        assert_eq!((stdout.colour, stdout.width), (false, 80));
        assert_eq!((stderr.colour, stderr.width), (true, 100));

        let stdout = theme(Some("120"), true, Some(60));
        let stderr = theme(Some("120"), false, None);
        assert_eq!((stdout.colour, stdout.width), (true, 100));
        assert_eq!((stderr.colour, stderr.width), (false, 100));
    }

    #[test]
    fn paint_preserves_newlines_and_emits_nothing_for_empty_text() {
        let style = Theme::verb();
        assert_eq!(Theme::plain(80).paint(style, ""), "");
        assert_eq!(Theme::coloured(80).paint(style, ""), "");
        assert_eq!(Theme::plain(80).paint(style, "one\ntwo"), "one\ntwo");
        assert_eq!(
            Theme::coloured(80).paint(style, "one\ntwo"),
            "\x1b[1m\x1b[32mone\ntwo\x1b[0m"
        );
    }
}
