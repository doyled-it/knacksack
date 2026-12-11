use std::ffi::OsString;

use clap::Parser;

pub use exit::ExitCode;

mod cli;
mod commands;
mod exit;

/// Parse the command line and run the selected command.
pub fn run<I: IntoIterator<Item = OsString>>(args: I) -> ExitCode {
    match cli::Cli::try_parse_from(args).and_then(cli::Cli::validate) {
        Ok(cli) => commands::dispatch(cli.command),
        Err(error) => {
            let exit = if error.use_stderr() {
                ExitCode::Usage
            } else {
                ExitCode::Success
            };
            let _ = error.print();
            exit
        }
    }
}
