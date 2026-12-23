use std::process::{ExitCode as ProcessExitCode, Termination};

/// Process exit codes for both command-line binaries.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum ExitCode {
    /// The command succeeded, or help or version information was printed.
    Success = 0,
    /// The command failed.
    Failure = 1,
    /// The command line contained invalid arguments.
    Usage = 2,
    /// The command exists but is not implemented yet.
    NotImplemented = 3,
    /// Reserved for a lockfile change that `--locked` would prevent.
    LockedWouldChange = 4,
    /// The sandbox launcher could not start an executable part.
    CannotExecute = 126,
}

impl Termination for ExitCode {
    fn report(self) -> ProcessExitCode {
        ProcessExitCode::from(self as u8)
    }
}

#[cfg(test)]
mod tests {
    use super::ExitCode;

    #[test]
    fn exit_code_values_match_the_cli_contract() {
        assert_eq!(ExitCode::Success as u8, 0);
        assert_eq!(ExitCode::Failure as u8, 1);
        assert_eq!(ExitCode::Usage as u8, 2);
        assert_eq!(ExitCode::NotImplemented as u8, 3);
        assert_eq!(ExitCode::LockedWouldChange as u8, 4);
    }
}
