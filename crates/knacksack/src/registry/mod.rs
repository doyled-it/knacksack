//! Registry index records and validation.

mod hint;
mod key;
mod keys;
mod meta;
mod package;
mod snapshot;
mod strict;
mod time;
mod verify;

pub use hint::ShortNameHint;
pub use key::PackageKey;
pub(crate) use key::github_source_owner;
pub use keys::{KeysFile, OnlineKey};
pub use meta::{Meta, Signature};
pub use package::{
    DependencyRecord, ExecutableRecord, PackageFile, PackageIdentity, PublishChecks, PublishRecord,
    Publisher, VersionState, YankKind,
};
pub use snapshot::Snapshot;
pub use time::{Timestamp, cooling_elapsed, effective_now};
pub use verify::{
    Disagreement, Fetched, Mismatch, compare_with_lock, malware_blocks_locked, verify_record,
};

use std::fmt;

use crate::{ExitCode, output::diagnostic::Diagnostic};

const VERSION: u64 = 1;

#[derive(Debug)]
pub enum RegistryError {
    Invalid(String),
    Json(serde_json::Error),
    NewerVersion(u64),
    SnapshotUnlisted { path: String },
    SnapshotMismatch { path: String },
    Line { number: usize, error: Box<Self> },
}

impl RegistryError {
    fn invalid(reason: impl Into<String>) -> Self {
        Self::Invalid(reason.into())
    }

    fn at_line(self, number: usize) -> Self {
        Self::Line {
            number,
            error: Box::new(self),
        }
    }

    fn needs_update(&self) -> bool {
        match self {
            Self::NewerVersion(_) => true,
            Self::Line { error, .. } => error.needs_update(),
            _ => false,
        }
    }
}

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(reason) => f.write_str(reason),
            Self::Json(error) => error.fmt(f),
            Self::NewerVersion(found) => {
                write!(
                    f,
                    "registry format {found} is newer than supported format {VERSION}"
                )
            }
            Self::SnapshotUnlisted { path } => {
                write!(f, "{path:?} is not listed in the registry snapshot")
            }
            Self::SnapshotMismatch { path } => {
                write!(f, "{path:?} does not match its registry snapshot entry")
            }
            Self::Line { number, error } => write!(f, "line {number}: {error}"),
        }
    }
}

impl std::error::Error for RegistryError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Json(error) => Some(error),
            Self::Line { error, .. } => Some(error.as_ref()),
            _ => None,
        }
    }
}

impl From<serde_json::Error> for RegistryError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

impl From<RegistryError> for Diagnostic {
    fn from(error: RegistryError) -> Self {
        if error.needs_update() {
            Self::new("unsupported registry format", ExitCode::Failure)
                .cause(error.to_string())
                .help("run `ks self update`")
        } else {
            Self::new("invalid registry index", ExitCode::Failure).cause(error.to_string())
        }
    }
}

fn check_version(found: u64) -> Result<(), RegistryError> {
    match found.cmp(&VERSION) {
        std::cmp::Ordering::Equal => Ok(()),
        std::cmp::Ordering::Greater => Err(RegistryError::NewerVersion(found)),
        std::cmp::Ordering::Less => Err(RegistryError::invalid(format!(
            "unsupported registry format {found}"
        ))),
    }
}
