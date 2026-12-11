//! The ks.lock schema, canonical TOML, and approval comparison.

mod approval;
mod read;
mod write;

pub use approval::{AddedApproval, Approval, ApprovalKind, approvals_added, powers_digest};
pub use read::LockError;

use std::collections::BTreeMap;

use crate::{checksum::Checksum, manifest::Agent, source::SourceId};

const VERSION: u32 = 1;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Lock {
    /// Format version. Use [`Lock::new`] to construct a lock for writing.
    pub version: u32,
    pub packages: Vec<LockedPackage>,
}

impl Lock {
    /// Construct a lock using the current format version.
    pub fn new(packages: Vec<LockedPackage>) -> Self {
        Self {
            version: VERSION,
            packages,
        }
    }

    /// Compare canonical bytes regardless of input ordering.
    ///
    /// Both locks must use the current format, as returned by [`Self::new`]
    /// or [`Self::parse`].
    pub fn would_change(&self, new: &Self) -> bool {
        self.to_string() != new.to_string()
    }
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockedPackage {
    pub name: String,
    pub version: Option<semver::Version>,
    #[serde(deserialize_with = "read::source_id")]
    pub source: SourceId,
    pub via: Option<String>,
    pub commit: String,
    pub checksum: Checksum,
    #[serde(default, deserialize_with = "read::dependencies")]
    pub dependencies: Vec<DepRef>,
    #[serde(default)]
    pub without: Vec<String>,
    /// Requested targets, independent of which agents are present locally.
    #[serde(default)]
    pub agents: Vec<Agent>,
    #[serde(default, rename = "approval")]
    pub approvals: Vec<Approval>,
    /// Adapter data with no authority to grant approval.
    #[serde(default, rename = "agent")]
    pub agent_trust: BTreeMap<String, BTreeMap<String, String>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DepRef {
    pub name: String,
    pub source: SourceId,
}

#[cfg(test)]
mod tests;
