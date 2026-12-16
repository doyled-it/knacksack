//! Approval records, change detection, and declared powers digests.

use std::collections::BTreeSet;

use knacksack_index::ApprovalKind;

use super::Lock;
use crate::{
    checksum::{Checksum, Entry, EntryKind},
    executable::ExecPart,
    manifest::{self, Manifest, Powers},
    source::SourceId,
};

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Approval {
    pub kind: ApprovalKind,
    pub id: String,
    /// Digest of this part, its loader remainders, and shared package code.
    pub digest: Checksum,
    pub powers: Checksum,
}

impl Approval {
    pub(crate) fn hook_event(&self) -> Option<&str> {
        (self.kind == ApprovalKind::Hook)
            .then(|| hook_event(&self.id))
            .flatten()
    }

    pub(crate) fn excluded_by(&self, exclusion: &str) -> bool {
        match self.kind {
            ApprovalKind::Hook if is_markdown_hook_id(&self.id) => {
                // Loader-event exclusions do not mask Markdown frontmatter. A whole
                // hooks-directory exclusion still removes Markdown inside that directory.
                exclusion == "hooks"
                    && hook_file(&self.id).is_some_and(|path| {
                        knacksack_index::checksum::fold_package_path(path).starts_with("hooks/")
                    })
            }
            ApprovalKind::Hook => {
                exclusion == "hooks"
                    || exclusion
                        .strip_prefix("hook:")
                        .is_some_and(|event| self.hook_event() == Some(event))
            }
            kind => exclusion.split_once(':') == Some((kind.as_str(), self.id.as_str())),
        }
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

/// Recognize a Markdown hook when only its lock ID is available.
pub(crate) fn is_markdown_hook_id(id: &str) -> bool {
    hook_file(id).is_some_and(|path| {
        path.rsplit_once('.').is_some_and(|(_, ext)| {
            ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("mdx")
        })
    })
}

fn hook_file(id: &str) -> Option<&str> {
    id.rsplitn(4, ':').nth(3)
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
