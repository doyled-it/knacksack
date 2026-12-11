use std::io::{self, IsTerminal};

use anstyle::{AnsiColor, Style};
use terminal_size::{Height, Width, terminal_size_of};

use crate::Globals;

use super::colour::{EnvView, decide_colour};
use super::width::decide_width;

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
        let stderr = io::stderr();
        Self::for_terminal(globals, stderr.is_terminal(), terminal_size_of(stderr))
    }

    pub fn for_stdout(globals: &Globals) -> Self {
        let stdout = io::stdout();
        Self::for_terminal(globals, stdout.is_terminal(), terminal_size_of(stdout))
    }

    fn for_terminal(globals: &Globals, is_tty: bool, size: Option<(Width, Height)>) -> Self {
        let env = EnvView::from_process();
        let columns = std::env::var("COLUMNS").ok();
        Self {
            colour: decide_colour(globals.color, &env, is_tty),
            width: decide_width(
                columns.as_deref(),
                size.map(|(Width(width), _)| usize::from(width)),
            ),
        }
    }

    pub fn verb() -> Style {
        AnsiColor::Green.on_default().bold()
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

    pub fn paint(&self, style: Style, text: &str) -> String {
        if self.colour {
            format!("{style}{text}{}", style.render_reset())
        } else {
            text.to_owned()
        }
    }
}
