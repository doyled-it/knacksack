use anstream::ColorChoice as StreamColour;
use clap::ValueEnum;

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub enum ColorChoice {
    Auto,
    Always,
    Never,
}

#[derive(Clone, Debug, Default)]
pub struct EnvView {
    pub no_color: Option<String>,
    pub force_color: Option<String>,
    pub clicolor_force: Option<String>,
    pub term: Option<String>,
}

impl EnvView {
    pub fn from_process() -> Self {
        let read =
            |name: &str| std::env::var_os(name).map(|value| value.to_string_lossy().into_owned());
        Self {
            no_color: read("NO_COLOR"),
            force_color: read("FORCE_COLOR"),
            clicolor_force: read("CLICOLOR_FORCE"),
            term: read("TERM"),
        }
    }
}

pub fn decide_colour(flag: ColorChoice, env: &EnvView, is_tty: bool) -> bool {
    stream_colour(flag, env, is_tty) != StreamColour::Never
}

pub(crate) fn stream_colour(flag: ColorChoice, env: &EnvView, is_tty: bool) -> StreamColour {
    match flag {
        ColorChoice::Always => StreamColour::Always,
        ColorChoice::Never => StreamColour::Never,
        ColorChoice::Auto => {
            if env
                .no_color
                .as_deref()
                .is_some_and(|value| !value.is_empty())
            {
                return StreamColour::Never;
            }

            let forced = [env.force_color.as_deref(), env.clicolor_force.as_deref()]
                .into_iter()
                .flatten()
                .any(|value| !value.is_empty() && value != "0");
            if forced {
                StreamColour::Always
            } else if is_tty && env.term.as_deref() != Some("dumb") {
                if cfg!(windows) {
                    StreamColour::Auto
                } else {
                    // Keep the CLI's terminal policy on Unix.
                    StreamColour::AlwaysAnsi
                }
            } else {
                StreamColour::Never
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use anstream::ColorChoice as StreamColour;

    use super::{ColorChoice, EnvView, decide_colour, stream_colour};
    use ColorChoice::{Always, Auto, Never};

    #[test]
    fn stream_colour_distinguishes_terminal_and_forced_colour() {
        let terminal = if cfg!(windows) {
            StreamColour::Auto
        } else {
            StreamColour::AlwaysAnsi
        };
        let env = EnvView::default();
        assert_eq!(stream_colour(Auto, &env, true), terminal);
        assert_eq!(stream_colour(Auto, &env, false), StreamColour::Never);
        assert_eq!(stream_colour(Always, &env, false), StreamColour::Always);
        assert_eq!(stream_colour(Never, &env, true), StreamColour::Never);

        let forced = EnvView {
            force_color: Some("1".into()),
            ..EnvView::default()
        };
        assert_eq!(stream_colour(Auto, &forced, true), StreamColour::Always);
        assert_eq!(stream_colour(Auto, &forced, false), StreamColour::Always);

        let clicolor = EnvView {
            clicolor_force: Some("1".into()),
            ..EnvView::default()
        };
        assert_eq!(stream_colour(Auto, &clicolor, true), StreamColour::Always);
        let no_colour = EnvView {
            no_color: Some("1".into()),
            ..clicolor
        };
        assert_eq!(stream_colour(Auto, &no_colour, true), StreamColour::Never);
        assert_eq!(
            stream_colour(Always, &no_colour, true),
            StreamColour::Always
        );
    }

    #[test]
    fn colour_precedence_is_decided_for_each_stream() {
        struct Case {
            flag: ColorChoice,
            no_color: Option<&'static str>,
            force_color: Option<&'static str>,
            clicolor_force: Option<&'static str>,
            term: Option<&'static str>,
            terminal_and_pipe: [bool; 2],
        }

        let defaults = Case {
            flag: Auto,
            no_color: None,
            force_color: None,
            clicolor_force: None,
            term: None,
            terminal_and_pipe: [true, false],
        };

        let cases = [
            ("unset environment", Case { ..defaults }),
            (
                "normal terminal",
                Case {
                    term: Some("xterm"),
                    ..defaults
                },
            ),
            (
                "dumb terminal",
                Case {
                    term: Some("dumb"),
                    terminal_and_pipe: [false, false],
                    ..defaults
                },
            ),
            (
                "always beats NO_COLOR",
                Case {
                    flag: Always,
                    no_color: Some("1"),
                    term: Some("dumb"),
                    terminal_and_pipe: [true, true],
                    ..defaults
                },
            ),
            (
                "never beats forcing",
                Case {
                    flag: Never,
                    force_color: Some("1"),
                    clicolor_force: Some("1"),
                    terminal_and_pipe: [false, false],
                    ..defaults
                },
            ),
            (
                "NO_COLOR beats forcing",
                Case {
                    no_color: Some("0"),
                    force_color: Some("1"),
                    clicolor_force: Some("1"),
                    terminal_and_pipe: [false, false],
                    ..defaults
                },
            ),
            (
                "NO_COLOR disables color on a terminal",
                Case {
                    no_color: Some("1"),
                    terminal_and_pipe: [false, false],
                    ..defaults
                },
            ),
            (
                "NO_COLOR disables color on an xterm terminal",
                Case {
                    no_color: Some("1"),
                    term: Some("xterm"),
                    terminal_and_pipe: [false, false],
                    ..defaults
                },
            ),
            (
                "empty NO_COLOR allows forcing",
                Case {
                    no_color: Some(""),
                    force_color: Some("1"),
                    terminal_and_pipe: [true, true],
                    ..defaults
                },
            ),
            (
                "FORCE_COLOR beats dumb terminal",
                Case {
                    force_color: Some("2"),
                    term: Some("dumb"),
                    terminal_and_pipe: [true, true],
                    ..defaults
                },
            ),
            (
                "CLICOLOR_FORCE beats dumb terminal",
                Case {
                    force_color: Some("0"),
                    clicolor_force: Some("1"),
                    term: Some("dumb"),
                    terminal_and_pipe: [true, true],
                    ..defaults
                },
            ),
            (
                "either force variable is sufficient",
                Case {
                    force_color: Some("1"),
                    clicolor_force: Some("0"),
                    terminal_and_pipe: [true, true],
                    ..defaults
                },
            ),
            (
                "empty values fall through",
                Case {
                    no_color: Some(""),
                    force_color: Some(""),
                    clicolor_force: Some(""),
                    ..defaults
                },
            ),
            (
                "zero force values fall through",
                Case {
                    force_color: Some("0"),
                    clicolor_force: Some("0"),
                    ..defaults
                },
            ),
        ];

        for (name, case) in cases {
            let env = EnvView {
                no_color: case.no_color.map(str::to_owned),
                force_color: case.force_color.map(str::to_owned),
                clicolor_force: case.clicolor_force.map(str::to_owned),
                term: case.term.map(str::to_owned),
            };

            for (stdout_is_tty, stderr_is_tty) in [(true, false), (false, true)] {
                let stdout = decide_colour(case.flag, &env, stdout_is_tty);
                let stderr = decide_colour(case.flag, &env, stderr_is_tty);
                let [tty, pipe] = case.terminal_and_pipe;
                let expected = if stdout_is_tty {
                    [tty, pipe]
                } else {
                    [pipe, tty]
                };
                assert_eq!([stdout, stderr], expected, "{name}");
            }
        }
    }
}
