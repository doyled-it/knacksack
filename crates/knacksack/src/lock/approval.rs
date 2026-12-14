//! Approval records, change detection, and declared powers digests.

use std::collections::BTreeSet;

use knacksack_index::ApprovalKind;

use super::Lock;
use crate::{checksum::Checksum, manifest::Powers, source::SourceId};

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Approval {
    pub kind: ApprovalKind,
    pub id: String,
    pub digest: Checksum,
    pub powers: Checksum,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AddedApproval {
    pub name: String,
    pub source: SourceId,
    pub approval: Approval,
}

impl Lock {
    /// Check the recorded approval against both the executable and powers digests.
    pub fn is_approved(
        &self,
        package: &str,
        source: &SourceId,
        kind: ApprovalKind,
        id: &str,
        exec: &Checksum,
        powers: &Checksum,
    ) -> bool {
        self.packages.iter().any(|pkg| {
            pkg.name == package
                && &pkg.source == source
                && pkg.approvals.iter().any(|approval| {
                    approval.kind == kind
                        && approval.id == id
                        && &approval.digest == exec
                        && &approval.powers == powers
                })
        })
    }
}

/// Compare approval identities independently of package and approval order.
pub fn approvals_added(old: &Lock, new: &Lock) -> Vec<AddedApproval> {
    fn identities(lock: &Lock) -> BTreeSet<(&String, &SourceId, &Approval)> {
        lock.packages
            .iter()
            .flat_map(|pkg| {
                pkg.approvals
                    .iter()
                    .map(|approval| (&pkg.name, &pkg.source, approval))
            })
            .collect()
    }

    identities(new)
        .difference(&identities(old))
        .map(|&(name, source, approval)| AddedApproval {
            name: name.clone(),
            source: source.clone(),
            approval: approval.clone(),
        })
        .collect()
}

/// Hash the declared powers in the v1 powers domain.
pub fn powers_digest(p: &Powers) -> Checksum {
    p.table().digest()
}
