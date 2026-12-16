//! `ks completions <shell>`: print a completion script to stdout.
//!
//! One script registers both command names, `ks` and `knacksack`, so either
//! binary prints the same text. The script is the command's data, so `--json`,
//! `--quiet` and `--verbose` do not change it.

use std::io::{self, Write};

use clap::CommandFactory;
use clap_complete::{Shell, generate};

use crate::{ExitCode, Globals, cli::Cli, output::diagnostic::Diagnostic};

const NAMES: [&str; 2] = ["ks", "knacksack"];

pub(super) fn run(globals: &Globals, shell: Shell) -> ExitCode {
    let result = write_script(&mut io::stdout().lock(), shell);
    match finish(result) {
        Ok(()) => ExitCode::Success,
        Err(error) => super::report(
            globals,
            &Diagnostic::new("cannot write the completion script", ExitCode::Failure)
                .cause(error.to_string()),
            None,
        ),
    }
}

/// A reader that stops early, such as `| head -1`, is not an error.
fn finish(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        other => other,
    }
}

fn write_script(out: &mut impl Write, shell: Shell) -> io::Result<()> {
    out.write_all(script(shell).as_bytes())?;
    out.flush()
}

/// The command tree without hidden commands, which the generator would list.
fn visible_command() -> clap::Command {
    let full = Cli::command();
    let mut command = clap::Command::new("ks")
        .args(full.get_arguments().cloned())
        .version(env!("CARGO_PKG_VERSION"))
        .propagate_version(full.is_propagate_version_set())
        .subcommands(full.get_subcommands().filter(|c| !c.is_hide_set()).cloned());
    if let Some(about) = full.get_about() {
        command = command.about(about.clone());
    }
    command
}

/// The completion script for `shell`, covering every name in [`NAMES`].
pub(crate) fn script(shell: Shell) -> String {
    let mut text = String::new();
    for name in NAMES {
        let mut buffer = Vec::new();
        generate(shell, &mut visible_command(), name, &mut buffer);
        let part = String::from_utf8_lossy(&buffer).into_owned();
        if shell == Shell::Zsh {
            // One `#compdef` line at the top serves a file in `$fpath` for both names.
            let body = part
                .strip_prefix("#compdef ")
                .map_or(part.as_str(), |rest| {
                    rest.split_once('\n').map_or("", |(_, body)| body)
                });
            if text.is_empty() {
                text.push_str("#compdef ks knacksack\n");
            }
            text.push_str(body);
        } else {
            text.push_str(&part);
        }
        if !text.ends_with('\n') {
            text.push('\n');
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use std::io::{self, Write};

    use clap_complete::Shell;

    use super::{finish, script, write_script};

    struct Closed;

    impl Write for Closed {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_closed_pipe_is_success_and_other_errors_are_not() {
        assert!(finish(write_script(&mut Closed, Shell::Bash)).is_ok());
        let other = io::Error::from(io::ErrorKind::PermissionDenied);
        assert!(finish(Err(other)).is_err());
    }

    #[test]
    fn scripts_are_deterministic_and_skip_hidden_commands() {
        for shell in [
            Shell::Bash,
            Shell::Elvish,
            Shell::Fish,
            Shell::PowerShell,
            Shell::Zsh,
        ] {
            let text = script(shell);
            assert_eq!(text, script(shell));
            assert!(!text.contains("__style-demo"));
            assert!(text.ends_with('\n'));
        }
    }
}
