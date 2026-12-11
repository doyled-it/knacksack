use std::ffi::OsString;

use clap::Parser;

pub use cli::Globals;
pub use exit::ExitCode;

mod cli;
mod commands;
mod exit;
pub mod output;

/// Parse the command line and run the selected command.
pub fn run<I: IntoIterator<Item = OsString>>(args: I) -> ExitCode {
    match cli::Cli::try_parse_from(args).and_then(cli::Cli::validate) {
        Ok(cli) => {
            let globals = cli.globals();
            commands::dispatch(cli.command, &globals)
        }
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
