use clap::{ArgAction, ArgGroup, CommandFactory, Parser, Subcommand, ValueEnum, error::ErrorKind};

use crate::output::colour::ColorChoice;

pub struct Globals {
    pub quiet: bool,
    pub verbose: u8,
    pub json: bool,
    pub locked: bool,
    pub global: bool,
    pub color: ColorChoice,
}

#[derive(Parser)]
#[command(version, propagate_version = true, disable_version_flag = true)]
pub(crate) struct Cli {
    /// Use the global installation.
    #[arg(short, long, global = true)]
    pub(crate) global: bool,

    /// Hide status messages.
    #[arg(short, long, global = true, conflicts_with = "verbose")]
    pub(crate) quiet: bool,

    /// Show more detail. Repeat to increase verbosity.
    #[arg(short, long, global = true, action = ArgAction::Count)]
    pub(crate) verbose: u8,

    /// Emit machine-readable output.
    #[arg(long, global = true)]
    pub(crate) json: bool,

    /// Require the lockfile to stay unchanged.
    #[arg(long, global = true)]
    pub(crate) locked: bool,

    /// Control when to use color.
    #[arg(long, global = true, value_enum, default_value = "auto")]
    pub(crate) color: ColorChoice,

    /// Print version.
    #[arg(short = 'V', long, global = true, action = ArgAction::Version)]
    version: Option<bool>,

    #[command(subcommand)]
    pub(crate) command: Command,
}

impl Cli {
    pub(crate) fn globals(&self) -> Globals {
        Globals {
            quiet: self.quiet,
            verbose: self.verbose,
            json: self.json,
            locked: self.locked,
            global: self.global,
            color: self.color,
        }
    }

    pub(crate) fn validate(self) -> Result<Self, clap::Error> {
        // Clap checks conflicts at each command level before propagating global values.
        if self.quiet && self.verbose > 0 {
            return Err(Self::command().error(
                ErrorKind::ArgumentConflict,
                "the argument '--quiet' cannot be used with '--verbose'",
            ));
        }
        Ok(self)
    }
}

#[derive(Subcommand)]
pub(crate) enum Command {
    Init,
    Add {
        #[arg(required = true)]
        pkg: Vec<String>,
    },
    Remove {
        #[arg(required = true)]
        pkg: Vec<String>,
    },
    Sync,
    Lock,
    Update {
        pkg: Option<String>,
    },
    Outdated,
    Tree,
    Why {
        pkg: String,
    },
    List,
    Search {
        query: String,
    },
    Info {
        pkg: String,
    },
    Doctor,
    Adopt,
    #[command(group(ArgGroup::new("kind").required(true).args(["skill", "plugin", "marketplace"])))]
    New {
        #[arg(long)]
        skill: bool,
        #[arg(long)]
        plugin: bool,
        #[arg(long)]
        marketplace: bool,
        name: Option<String>,
    },
    Check,
    Version {
        #[arg(value_enum)]
        bump: VersionBump,
    },
    Release,
    Publish,
    #[command(subcommand)]
    Marketplace(MarketplaceCommand),
    #[command(name = "self", subcommand)]
    SelfManagement(SelfCommand),
    #[command(subcommand)]
    Cache(CacheCommand),
    Completions {
        shell: String,
    },
    #[command(name = "__style-demo", hide = true)]
    StyleDemo,
}

#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum VersionBump {
    Major,
    Minor,
    Patch,
}

#[derive(Subcommand)]
pub(crate) enum MarketplaceCommand {
    Build,
}

#[derive(Subcommand)]
pub(crate) enum SelfCommand {
    Update,
}

#[derive(Subcommand)]
pub(crate) enum CacheCommand {
    Clean,
}

#[cfg(test)]
mod tests {
    use super::{Cli, ColorChoice};
    use clap::Parser;

    #[test]
    fn globals_capture_parsed_options() {
        let cli = Cli::try_parse_from([
            "ks", "sync", "-vv", "--json", "--locked", "--global", "--color", "always",
        ])
        .unwrap()
        .validate()
        .unwrap();
        let globals = cli.globals();
        assert!(!globals.quiet);
        assert_eq!(globals.verbose, 2);
        assert!(globals.json);
        assert!(globals.locked);
        assert!(globals.global);
        assert_eq!(globals.color, ColorChoice::Always);

        let cli = Cli::try_parse_from(["ks", "sync", "-q"]).unwrap();
        let globals = cli.globals();
        assert!(globals.quiet);
        assert_eq!(globals.verbose, 0);
        assert!(!globals.json);
        assert!(!globals.locked);
        assert!(!globals.global);
        assert_eq!(globals.color, ColorChoice::Auto);
    }
}
