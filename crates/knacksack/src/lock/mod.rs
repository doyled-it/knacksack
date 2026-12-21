//! The ks.lock schema, canonical TOML, and approval comparison.

mod approval;
mod read;
mod write;

pub use knacksack_index::ApprovalKind;

pub use approval::{AddedApproval, Approval, approvals_added, powers_digest};
pub(crate) use approval::{approval_excluded_by, approval_manifest, hook_event};
pub use read::LockError;

use std::collections::BTreeMap;

use crate::{checksum::Checksum, manifest::Agent, source::SourceId};

const VERSION: u32 = 1;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Lock {
    /// Format version. Use [`Lock::new`] to construct a lock for writing.
    pub version: u32,
    pub marketplaces: Vec<LockedMarketplace>,
    pub path_marketplaces: Vec<LockedPathMarketplace>,
    pub packages: Vec<LockedPackage>,
}

impl Lock {
    /// Construct a lock using the current format version.
    pub fn new(packages: Vec<LockedPackage>) -> Self {
        Self {
            version: VERSION,
            marketplaces: Vec::new(),
            path_marketplaces: Vec::new(),
            packages,
        }
    }

    /// Compare canonical bytes, treating a noncurrent version as a change.
    pub fn would_change(&self, new: &Self) -> bool {
        match (self.write(), new.write()) {
            (Ok(current), Ok(proposed)) => current != proposed,
            _ => true,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockedMarketplace {
    pub url: String,
    /// Checksum of the exact bytes of the HTTPS manifest.
    pub checksum: Checksum,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockedPathMarketplace {
    /// Folder path as declared in the root manifest.
    pub path: String,
    /// Checksum of the exact bytes of the working-tree marketplace manifest.
    pub checksum: Checksum,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockedPackage {
    pub name: String,
    pub version: Option<semver::Version>,
    #[serde(deserialize_with = "read::source_id")]
    pub source: SourceId,
    pub via: Option<String>,
    /// Resolved Git commit. Path packages leave this field empty.
    pub commit: Option<String>,
    /// Tree checksum, computed from the working-tree directory for path packages.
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
