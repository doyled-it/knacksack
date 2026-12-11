use clap::ValueEnum;

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub enum ColorChoice {
    Auto,
    Always,
    Never,
}

#[derive(Default)]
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
    match flag {
        ColorChoice::Always => true,
        ColorChoice::Never => false,
        ColorChoice::Auto => {
            if env
                .no_color
                .as_deref()
                .is_some_and(|value| !value.is_empty())
            {
                return false;
            }

            let forced = [env.force_color.as_deref(), env.clicolor_force.as_deref()]
                .into_iter()
                .flatten()
                .any(|value| !value.is_empty() && value != "0");
            forced || (is_tty && env.term.as_deref() != Some("dumb"))
        }
    }
}
