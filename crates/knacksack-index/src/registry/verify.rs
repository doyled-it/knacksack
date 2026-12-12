use std::collections::BTreeMap;

use semver::Version;

use super::{PackageFile, PackageKey, PublishRecord, YankKind, key::registry_source_owner};
use crate::{ApprovalKind, checksum::Checksum, source::SourceId};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Fetched {
    pub commit: String,
    pub tree_checksum: Checksum,
    pub manifest_name: String,
    pub executables: Vec<(ApprovalKind, String, Checksum, Checksum)>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Mismatch {
    Commit,
    Checksum,
    Name,
    SourceOwner,
    MissingExecutable(ApprovalKind, String),
    UnexpectedExecutable(ApprovalKind, String),
    DuplicateExecutable(ApprovalKind, String),
    ExecutableDigest(ApprovalKind, String),
    ExecutablePowers(ApprovalKind, String),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Disagreement {
    Source,
    Commit,
    Checksum,
}

/// Compare registry claims with the independently fetched package.
pub fn verify_record(
    key: &PackageKey,
    record: &PublishRecord,
    fetched: &Fetched,
) -> Result<(), Vec<Mismatch>> {
    let mut mismatches = Vec::new();
    if fetched.commit != record.commit {
        mismatches.push(Mismatch::Commit);
    }
    if fetched.tree_checksum != record.checksum {
        mismatches.push(Mismatch::Checksum);
    }
    if fetched.manifest_name != key.name {
        mismatches.push(Mismatch::Name);
    }
    if registry_source_owner(&record.source) != Some(key.owner.as_str()) {
        mismatches.push(Mismatch::SourceOwner);
    }

    let mut actual = BTreeMap::new();
    for (kind, id, digest, powers) in &fetched.executables {
        if actual
            .insert((*kind, id.as_str()), (digest, powers))
            .is_some()
        {
            mismatches.push(Mismatch::DuplicateExecutable(*kind, id.clone()));
        }
    }
    for executable in &record.executables {
        let kind = executable.kind;
        let id = &executable.id;
        let Some((digest, powers)) = actual.remove(&(kind, id.as_str())) else {
            mismatches.push(Mismatch::MissingExecutable(kind, id.clone()));
            continue;
        };
        if *digest != executable.digest {
            mismatches.push(Mismatch::ExecutableDigest(kind, id.clone()));
        }
        if *powers != executable.powers {
            mismatches.push(Mismatch::ExecutablePowers(kind, id.clone()));
        }
    }
    mismatches.extend(
        actual
            .into_keys()
            .map(|(kind, id)| Mismatch::UnexpectedExecutable(kind, id.to_owned())),
    );
    if mismatches.is_empty() {
        Ok(())
    } else {
        Err(mismatches)
    }
}

/// The locked package fields that a registry record must agree with.
#[derive(Clone, Copy, Debug)]
pub struct LockedFields<'a> {
    pub source: &'a SourceId,
    pub commit: Option<&'a str>,
    pub checksum: &'a Checksum,
}

pub fn compare_with_lock(record: &PublishRecord, locked: LockedFields<'_>) -> Vec<Disagreement> {
    let mut disagreements = Vec::new();
    if &record.source != locked.source {
        disagreements.push(Disagreement::Source);
    }
    if locked.commit != Some(record.commit.as_str()) {
        disagreements.push(Disagreement::Commit);
    }
    if &record.checksum != locked.checksum {
        disagreements.push(Disagreement::Checksum);
    }
    disagreements
}

pub fn malware_blocks_locked(file: &PackageFile, version: &Version) -> bool {
    file.version(version)
        .is_some_and(|state| state.yank == Some(YankKind::Malware))
}
