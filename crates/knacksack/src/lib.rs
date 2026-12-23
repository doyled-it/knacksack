use std::ffi::OsString;
use std::io::{self, IsTerminal, Write};

use anstream::AutoStream;
use clap::{CommandFactory, FromArgMatches, ValueEnum, builder::Styles};
use terminal_size::{Width, terminal_size_of};

pub use cli::Globals;
pub use exit::ExitCode;
pub use knacksack_index::{checksum, executable, names, powers, source, text};
use output::{
    colour::{ColorChoice, EnvView, stream_colour},
    theme::Theme,
    width::{decide_width, wrap_width},
};

mod adopt;
pub mod agents;
pub mod author;
mod cli;
mod commands;
#[doc(hidden)]
pub mod exec_support;
mod exit;
pub mod fetch;
mod fs_lock;
pub mod git;
pub mod https_marketplace;
mod index_diagnostics;
pub mod lock;
pub mod manifest;
pub mod marketplace;
pub mod output;
mod progress;
pub mod registry {
    //! Registry index records and validation for the CLI.

    pub use knacksack_index::registry::*;

    use crate::lock::LockedPackage;

    pub fn compare_with_lock(record: &PublishRecord, locked: &LockedPackage) -> Vec<Disagreement> {
        knacksack_index::registry::compare_with_lock(
            record,
            LockedFields {
                source: &locked.source,
                commit: locked.commit.as_deref(),
                checksum: &locked.checksum,
            },
        )
    }
}
mod doctor;
pub mod registry_client;
pub mod resolve;
mod sandbox;
pub mod scope;
pub mod store;
pub mod sync;
#[cfg(target_os = "macos")]
#[doc(hidden)]
pub mod test_support;

/// List the visible leaf commands as space-separated paths.
pub fn command_paths() -> Vec<String> {
    fn collect(command: &clap::Command, parents: &mut Vec<String>, paths: &mut Vec<String>) {
        for child in command
            .get_subcommands()
            .filter(|child| !child.is_hide_set())
        {
            parents.push(child.get_name().to_owned());
            if child.has_subcommands() {
                collect(child, parents, paths);
            } else {
                paths.push(parents.join(" "));
            }
            parents.pop();
        }
    }

    let mut paths = Vec::new();
    collect(&cli::Cli::command(), &mut Vec::new(), &mut paths);
    paths
}

/// Parse the command line and run the selected command.
pub fn run<I: IntoIterator<Item = OsString>>(args: I) -> ExitCode {
    let args: Vec<_> = args.into_iter().collect();
    let columns = std::env::var("COLUMNS").ok();
    let size = terminal_size_of(io::stderr()).map(|(Width(width), _)| usize::from(width));
    let styles = Styles::styled()
        .header(Theme::help_label())
        .usage(Theme::help_label())
        .error(Theme::error_label());
    let width = wrap_width(decide_width(columns.as_deref(), size));
    let mut command = cli::grouped_help(
        cli::Cli::command().styles(styles.clone()).term_width(width),
        styles,
        width,
    );
    let parsed = command
        .try_get_matches_from_mut(&args)
        .and_then(|mut matches| cli::Cli::from_arg_matches_mut(&mut matches))
        .and_then(|cli| cli.validate(&mut command));
    match parsed {
        Ok(cli) => {
            let globals = cli.globals();
            let exit = {
                let _progress = progress::install(&globals);
                commands::dispatch(cli.command, &globals)
            };
            // Give the command time to report the decline and release its locks.
            // Re-raise here so the shell still sees a signal termination.
            #[cfg(unix)]
            output::terminal_signal::reraise();
            exit
        }
        Err(error) => print_clap_error(&error, colour_arg(&args)),
    }
}

// Help and usage errors can return before clap produces argument matches.
fn colour_arg(args: &[OsString]) -> ColorChoice {
    let mut colour = ColorChoice::Auto;
    for (index, arg) in args.iter().enumerate().skip(1) {
        let Some(arg) = arg.to_str() else { continue };
        if arg == "--" {
            break;
        }
        let value = if arg == "--color" {
            args.get(index + 1).and_then(|value| value.to_str())
        } else {
            arg.strip_prefix("--color=")
        };
        if let Some(value) = value {
            colour = ColorChoice::from_str(value, false).unwrap_or(ColorChoice::Auto);
        }
    }
    colour
}

fn print_clap_error(error: &clap::Error, colour: ColorChoice) -> ExitCode {
    let env = EnvView::from_process();
    let message = error.render().ansi().to_string();
    let line = message.strip_suffix('\n').unwrap_or(&message);
    // A closed pipe leaves the outcome of the parsed command unchanged.
    if error.use_stderr() {
        let stderr = io::stderr();
        let colour = stream_colour(colour, &env, stderr.is_terminal());
        let mut writer = AutoStream::new(stderr.lock(), colour);
        let _ = writeln!(writer, "{line}");
        ExitCode::Usage
    } else {
        let stdout = io::stdout();
        let colour = stream_colour(colour, &env, stdout.is_terminal());
        let mut writer = AutoStream::new(stdout.lock(), colour);
        let _ = writeln!(writer, "{line}");
        ExitCode::Success
    }
}
