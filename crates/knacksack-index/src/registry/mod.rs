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
pub use key::github_source_owner;
pub use keys::{KeysFile, OnlineKey};
pub use meta::{Meta, Signature};
pub use package::{
    DependencyRecord, ExecutableRecord, PackageFile, PackageIdentity, PublishChecks, PublishRecord,
    Publisher, VersionState, YankKind,
};
pub use snapshot::Snapshot;
pub use time::{Timestamp, cooling_elapsed, effective_now};
pub use verify::{
    Disagreement, Fetched, LockedFields, Mismatch, compare_with_lock, malware_blocks_locked,
    verify_record,
};

use std::fmt;

const VERSION: u64 = 1;
pub const MAX_PACKAGE_LINE_BYTES: usize = 65_536;
/// Start of the service's flag that carries a digest of what undeclared hook and MCP
/// files load. The service compares it between versions and clients hide it by default.
pub const UNDECLARED_CONTENT_FLAG: &str = "undeclared content: ";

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

    /// Whether this error reports an index format newer than the supported version.
    pub fn needs_update(&self) -> bool {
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

fn check_version(found: u64) -> Result<(), RegistryError> {
    match found.cmp(&VERSION) {
        std::cmp::Ordering::Equal => Ok(()),
        std::cmp::Ordering::Greater => Err(RegistryError::NewerVersion(found)),
        std::cmp::Ordering::Less => Err(RegistryError::invalid(format!(
            "unsupported registry format {found}"
        ))),
    }
}
