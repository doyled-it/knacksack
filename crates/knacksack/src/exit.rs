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
}

impl Termination for ExitCode {
    fn report(self) -> ProcessExitCode {
        ProcessExitCode::from(self as u8)
    }
}
