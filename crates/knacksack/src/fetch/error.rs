//! Fetch failures retain the diagnostics supplied by their source layers.

use std::fmt;

use crate::ExitCode;
use crate::checksum::{Checksum, ChecksumError};
use crate::git::{Commit, GitError, ReadError};
use crate::output::diagnostic::Diagnostic;
use crate::source::{SourceError, SourceId};
use crate::store::StoreError;

#[derive(Clone, Debug)]
pub enum FetchError {
    Git(FetchDiagnostic),
    Read(FetchDiagnostic),
    Store(FetchDiagnostic),
    Source(FetchDiagnostic),
    Checksum(FetchDiagnostic),
    ChecksumMismatch {
        name: String,
        source: SourceId,
        commit: Box<Commit>,
        expected: Checksum,
        actual: Checksum,
    },
    Internal {
        name: String,
        cause: Option<String>,
    },
}

/// The original failure diagnostic, owned so duplicate requests can share its details.
#[derive(Clone, Debug)]
pub struct FetchDiagnostic {
    headline: String,
    causes: Vec<String>,
    help: Vec<String>,
    code: ExitCode,
    display: Option<&'static str>,
}

impl FetchDiagnostic {
    fn new(diagnostic: Diagnostic, display: Option<&'static str>) -> Self {
        Self {
            headline: diagnostic.headline,
            causes: diagnostic.causes,
            help: diagnostic.help,
            code: diagnostic.code,
            display,
        }
    }
}

impl From<FetchDiagnostic> for Diagnostic {
    fn from(error: FetchDiagnostic) -> Self {
        Self {
            headline: error.headline,
            causes: error.causes,
            help: error.help,
            code: error.code,
        }
    }
}

impl FetchError {
    pub(super) fn set_name(&mut self, name: &str) {
        if let Self::ChecksumMismatch { name: current, .. } | Self::Internal { name: current, .. } =
            self
        {
            name.clone_into(current);
        }
    }
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Git(error)
            | Self::Read(error)
            | Self::Store(error)
            | Self::Source(error)
            | Self::Checksum(error) => f.write_str(error.display.unwrap_or(&error.headline)),
            Self::ChecksumMismatch { name, .. } => write!(f, "checksum mismatch for {name}"),
            Self::Internal { name, .. } => write!(f, "internal error fetching {name}"),
        }
    }
}

impl std::error::Error for FetchError {}

fn git_display(error: &GitError) -> Option<&'static str> {
    match error {
        GitError::Io(_) => Some("Git I/O failed"),
        GitError::LockTimeout { .. } => Some("timed out waiting for Git cache lock"),
        _ => None,
    }
}

impl From<GitError> for FetchError {
    fn from(error: GitError) -> Self {
        let display = git_display(&error);
        Self::Git(FetchDiagnostic::new(error.into(), display))
    }
}

impl From<ReadError> for FetchError {
    fn from(error: ReadError) -> Self {
        match error {
            ReadError::InvalidSubdir(error) => error.into(),
            _ => {
                let display = match &error {
                    ReadError::Git(error) => git_display(error),
                    _ => None,
                };
                Self::Read(FetchDiagnostic::new(error.into(), display))
            }
        }
    }
}

impl From<StoreError> for FetchError {
    fn from(error: StoreError) -> Self {
        Self::Store(FetchDiagnostic::new(
            error.into(),
            Some("cannot store package tree"),
        ))
    }
}

impl From<SourceError> for FetchError {
    fn from(error: SourceError) -> Self {
        Self::Source(FetchDiagnostic::new(error.into(), None))
    }
}

impl From<ChecksumError> for FetchError {
    fn from(error: ChecksumError) -> Self {
        Self::Checksum(FetchDiagnostic::new(error.into(), None))
    }
}

impl From<FetchError> for Diagnostic {
    fn from(error: FetchError) -> Self {
        match error {
            FetchError::Git(error)
            | FetchError::Read(error)
            | FetchError::Store(error)
            | FetchError::Source(error)
            | FetchError::Checksum(error) => error.into(),
            FetchError::ChecksumMismatch {
                ref expected,
                ref actual,
                ref commit,
                ref source,
                ..
            } => Self::new(error.to_string(), ExitCode::Failure)
                .cause(format!("expected {expected}"))
                .cause(format!("computed {actual}"))
                .cause(format!("commit {commit} from {source}"))
                .cause("the upstream ref may have moved or the lock may have been edited")
                .help("run `ks lock` to refresh the lock if you trust the new content"),
            FetchError::Internal { ref cause, .. } => {
                let mut diagnostic = Self::new(error.to_string(), ExitCode::Failure)
                    .cause("this is a Knacksack bug");
                if let Some(cause) = cause {
                    diagnostic = diagnostic.cause(cause);
                }
                diagnostic.help("report the bug at https://github.com/doyled-it/knacksack/issues")
            }
        }
    }
}
