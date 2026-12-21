//! Approval records, change detection, and declared powers digests.

use std::collections::BTreeSet;

use knacksack_index::ApprovalKind;

use super::Lock;
use crate::{
    checksum::{Checksum, Entry, EntryKind, fold_package_path},
    executable::{ExecPart, markdown_hook_path},
    manifest::{self, Manifest, Powers},
    source::SourceId,
};

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Approval {
    pub kind: ApprovalKind,
    pub id: String,
    /// Digest of this part, its loader remainders, and shared package code.
    pub digest: Checksum,
    pub powers: Checksum,
}

impl Approval {
    pub(crate) fn excluded_by(&self, exclusion: &str) -> bool {
        approval_excluded_by(self.kind, &self.id, exclusion)
    }

    pub(crate) fn for_part<'a>(
        part: &ExecPart,
        manifest: &'a Manifest,
    ) -> (Self, Option<&'a Powers>) {
        let kind = ApprovalKind::from(part.kind);
        let powers = manifest.powers_table(kind).get(&part.id);
        (
            Self {
                kind,
                id: part.id.clone(),
                digest: Checksum::from_digest(part.digest),
                powers: powers.map_or_else(|| powers_digest(&Powers::default()), powers_digest),
            },
            powers,
        )
    }
}

pub(crate) fn hook_event(id: &str) -> Option<&str> {
    id.rsplit(':').nth(2)
}

pub(crate) fn approval_excluded_by(kind: ApprovalKind, id: &str, selector: &str) -> bool {
    match kind {
        ApprovalKind::Hook => {
            let Some(path) = markdown_hook_path(id).map(fold_package_path) else {
                return selector == "hooks"
                    || selector
                        .strip_prefix("hook:")
                        .is_some_and(|event| hook_event(id) == Some(event));
            };
            // Container exclusions remove the file regardless of how a manifest lists it.
            match selector {
                "hooks" | "commands" | "agents" => path
                    .split_once('/')
                    .is_some_and(|(root, _)| root == selector),
                _ if selector.starts_with("skills/") => {
                    path.starts_with(&format!("{}/", fold_package_path(selector)))
                }
                _ if selector.starts_with("commands/") || selector.starts_with("agents/") => {
                    path == format!("{}.md", fold_package_path(selector))
                }
                _ => false,
            }
        }
        ApprovalKind::Mcp
        | ApprovalKind::Lsp
        | ApprovalKind::Monitor
        | ApprovalKind::Module
        | ApprovalKind::Setting => {
            (kind == ApprovalKind::Module && selector == "hooks")
                || selector.split_once(':') == Some((kind.as_str(), id))
        }
    }
}

/// Read the powers declarations from the same tree listing as the executable parts.
pub(crate) fn approval_manifest(entries: &[Entry]) -> Result<Manifest, String> {
    let Some(entry) = entries.iter().find(|entry| entry.path == "ks.toml") else {
        return Ok(Manifest::default());
    };
    if entry.kind == EntryKind::Symlink {
        return Err("ks.toml cannot be a symlink".into());
    }
    let text = std::str::from_utf8(&entry.bytes).map_err(|error| format!("ks.toml: {error}"))?;
    manifest::parse(text).map_err(|error| error.to_string())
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
