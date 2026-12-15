//! Change descriptions for the prospective lock.

use std::collections::BTreeMap;

use super::trust::{ChangeReason, History};
use crate::{
    checksum::Checksum,
    executable::{EntryFiles, ExecPart, executable_parts},
    lock::{Approval, ApprovalKind, Lock, LockedPackage},
    output::sync::executable_label,
    store::Store,
};

pub(super) fn packages(old: &Lock, new: &Lock) -> Vec<String> {
    let mut by_name: BTreeMap<_, (Option<&LockedPackage>, Option<&LockedPackage>)> =
        BTreeMap::new();
    for package in &old.packages {
        by_name.entry(package.name.as_str()).or_default().0 = Some(package);
    }
    for package in &new.packages {
        by_name.entry(package.name.as_str()).or_default().1 = Some(package);
    }
    by_name
        .into_iter()
        .filter_map(|(name, (old, new))| match (old, new) {
            (None, Some(new)) => Some(format!("added {name} {}", revision(new))),
            (Some(old), None) => Some(format!("removed {name} {}", revision(old))),
            (Some(old), Some(new))
                if old.version != new.version
                    || (old.version.is_none() && old.commit != new.commit) =>
            {
                Some(format!("{name} {} -> {}", revision(old), revision(new)))
            }
            (Some(old), Some(new)) if old.source != new.source || old.checksum != new.checksum => {
                Some(format!("changed contents for {name} {}", revision(new)))
            }
            _ => None,
        })
        .collect()
}

/// One line for each executable part whose approval differs between the two locks.
/// A part present in both locks is described once. An update can keep an approval
/// even when the package tree changed.
pub(super) fn approvals(
    old: &Lock,
    new: &Lock,
    verbose: bool,
    trees: &mut Trees<'_>,
) -> Vec<String> {
    let label = |approval: &Approval| {
        if verbose {
            let name = match approval.kind {
                ApprovalKind::Hook => "hook",
                ApprovalKind::Mcp => "MCP server",
            };
            format!("{name}: {}", approval.id)
        } else {
            executable_label(approval.kind, &approval.id)
        }
    };
    let mut lines = Vec::new();
    for package in &new.packages {
        let previous = previous_package(old, package);
        for approval in &package.approvals {
            let history = history(previous, package, approval, trees);
            let state = match &history {
                History::New => "is new".to_owned(),
                History::Changed { approved, reason } => reason.description(approved),
                History::Unchanged { approved } => {
                    let tree_changed = previous.is_some_and(|old| old.checksum != package.checksum);
                    if !tree_changed {
                        continue;
                    }
                    format!("is unchanged since {approved}")
                }
            };
            let separator = match history {
                History::Changed { reason, .. } if reason != ChangeReason::Changed => ": ",
                _ => " ",
            };
            lines.push(format!(
                "{}'s {}{separator}{state}",
                package.name,
                label(approval)
            ));
        }
        for approval in previous.into_iter().flat_map(|old| &old.approvals) {
            if !package
                .approvals
                .iter()
                .any(|kept| kept.kind == approval.kind && kept.id == approval.id)
            {
                lines.push(format!("{}'s {} is removed", package.name, label(approval)));
            }
        }
    }
    lines
}

/// What the previous lock says about this part.
pub(super) fn history(
    previous: Option<&LockedPackage>,
    current: &LockedPackage,
    approval: &Approval,
    trees: &mut Trees<'_>,
) -> History {
    let Some(previous) = previous else {
        return History::New;
    };
    let Some(earlier) = previous
        .approvals
        .iter()
        .find(|earlier| earlier.kind == approval.kind && earlier.id == approval.id)
    else {
        return History::New;
    };
    let approved = revision(previous);
    if earlier.digest != approval.digest {
        let before = trees.code_digest(&previous.checksum, earlier);
        let after = trees.code_digest(&current.checksum, approval);
        let reason = match (before, after) {
            (Some(before), Some(after)) if before != after => ChangeReason::CodeChanged,
            (Some(_), Some(_)) => ChangeReason::DefinitionChanged,
            _ => ChangeReason::Changed,
        };
        History::Changed { approved, reason }
    } else if earlier.powers != approval.powers {
        History::Changed {
            approved,
            reason: ChangeReason::PowersChanged,
        }
    } else {
        History::Unchanged { approved }
    }
}

pub(super) fn previous_package<'a>(
    old: &'a Lock,
    current: &LockedPackage,
) -> Option<&'a LockedPackage> {
    old.packages
        .iter()
        .find(|previous| previous.name == current.name && previous.source == current.source)
}

/// Recompute review history from verified trees, keeping only digests for each tree.
pub(super) struct Trees<'a> {
    store: &'a Store,
    preview: &'a Store,
    cached: BTreeMap<Checksum, Option<TreeDigests>>,
}

struct TreeDigests {
    code: [u8; 32],
    parts: Vec<ExecPart>,
}

impl<'a> Trees<'a> {
    pub(super) fn new(store: &'a Store, preview: &'a Store) -> Self {
        Self {
            store,
            preview,
            cached: BTreeMap::new(),
        }
    }

    fn code_digest(&mut self, checksum: &Checksum, approval: &Approval) -> Option<[u8; 32]> {
        let digests = self
            .cached
            .entry(checksum.clone())
            .or_insert_with(|| {
                let store = if self.store.contains(checksum) {
                    self.store
                } else {
                    self.preview
                };
                let entries = store.verified_entries(checksum).ok()?;
                let executable = executable_parts(&entries, &EntryFiles::new(&entries)).ok()?;
                Some(TreeDigests {
                    code: executable.code_digest,
                    parts: executable.parts,
                })
            })
            .as_ref()?;
        digests
            .parts
            .iter()
            .any(|part| {
                approval.kind == part.kind.into()
                    && approval.id == part.id
                    && approval.digest == Checksum::from_digest(part.digest)
            })
            .then_some(digests.code)
    }
}

pub(crate) fn revision(package: &LockedPackage) -> String {
    package
        .version
        .as_ref()
        .map(ToString::to_string)
        .or_else(|| package.commit.as_deref().map(short_commit))
        .unwrap_or_else(|| package.source.to_string())
}

pub(crate) fn short_commit(commit: &str) -> String {
    commit.chars().take(7).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        checksum::{Domain, checksum},
        lock::{Approval, ApprovalKind},
        source::SourceId,
    };

    fn approval_lines(old: &Lock, new: &Lock, verbose: bool) -> Vec<String> {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        approvals(old, new, verbose, &mut Trees::new(&store, &store))
    }

    fn digest(text: &str) -> crate::checksum::Checksum {
        let entry = crate::checksum::Entry {
            path: "f".into(),
            kind: crate::checksum::EntryKind::File,
            bytes: text.as_bytes().to_vec(),
        };
        checksum(Domain::Tree, &[entry]).unwrap()
    }

    fn approval(kind: ApprovalKind, id: &str, content: &str) -> Approval {
        Approval {
            kind,
            id: id.into(),
            digest: digest(content),
            powers: digest("none"),
        }
    }

    fn package(name: &str, version: &str, tree: &str, approvals: Vec<Approval>) -> LockedPackage {
        LockedPackage {
            name: name.into(),
            version: Some(version.parse().unwrap()),
            source: SourceId::parse_git("https://example.test/team/demo", None).unwrap(),
            via: None,
            commit: None,
            checksum: digest(tree),
            dependencies: Vec::new(),
            without: Vec::new(),
            agents: Vec::new(),
            approvals,
            agent_trust: Default::default(),
        }
    }

    const HOOK: &str = "hooks/hooks.json:session_start:0:0";

    #[test]
    fn a_part_in_both_locks_prints_one_line_and_never_added_then_dropped() {
        let old = Lock::new(vec![package(
            "hooky",
            "1.0.0",
            "a",
            vec![
                approval(ApprovalKind::Hook, HOOK, "old"),
                approval(ApprovalKind::Mcp, "demo-mcp", "same"),
            ],
        )]);
        let new = Lock::new(vec![package(
            "hooky",
            "1.1.0",
            "b",
            vec![
                approval(ApprovalKind::Hook, HOOK, "new"),
                approval(ApprovalKind::Mcp, "demo-mcp", "same"),
            ],
        )]);
        assert_eq!(
            approval_lines(&old, &new, false),
            [
                "hooky's hook: session_start (hooks/hooks.json) changed since you approved 1.0.0",
                "hooky's MCP server: demo-mcp is unchanged since 1.0.0",
            ]
        );
    }

    #[test]
    fn parts_the_old_lock_lacked_are_new_and_parts_the_new_lock_drops_are_removed() {
        let old = Lock::new(vec![package(
            "hooky",
            "1.0.0",
            "a",
            vec![approval(ApprovalKind::Hook, HOOK, "old")],
        )]);
        let new = Lock::new(vec![package(
            "hooky",
            "1.1.0",
            "b",
            vec![approval(ApprovalKind::Mcp, "demo-mcp", "new")],
        )]);
        assert_eq!(
            approval_lines(&old, &new, false),
            [
                "hooky's MCP server: demo-mcp is new",
                "hooky's hook: session_start (hooks/hooks.json) is removed",
            ]
        );
        assert_eq!(
            approval_lines(&old, &new, true),
            [
                "hooky's MCP server: demo-mcp is new",
                "hooky's hook: hooks/hooks.json:session_start:0:0 is removed",
            ]
        );
    }

    #[test]
    fn a_package_that_is_added_or_removed_gets_no_part_lines_beyond_new() {
        let with = Lock::new(vec![package(
            "hooky",
            "1.0.0",
            "a",
            vec![approval(ApprovalKind::Hook, HOOK, "x")],
        )]);
        let none = Lock::new(Vec::new());
        assert_eq!(
            approval_lines(&none, &with, false),
            ["hooky's hook: session_start (hooks/hooks.json) is new"]
        );
        assert!(approval_lines(&with, &none, false).is_empty());
        assert!(approval_lines(&with, &with, false).is_empty());
    }

    #[test]
    fn history_tells_new_changed_and_unchanged_apart() {
        let old = Lock::new(vec![package(
            "hooky",
            "1.0.0",
            "a",
            vec![approval(ApprovalKind::Hook, HOOK, "old")],
        )]);
        let current = &old.packages[0];
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let mut trees = Trees::new(&store, &store);
        let hook = |content| approval(ApprovalKind::Hook, HOOK, content);
        assert_eq!(
            history(Some(current), current, &hook("old"), &mut trees),
            History::Unchanged {
                approved: "1.0.0".into()
            }
        );
        assert_eq!(
            history(Some(current), current, &hook("new"), &mut trees),
            History::Changed {
                approved: "1.0.0".into(),
                reason: ChangeReason::Changed
            }
        );
        let mut more_powers = hook("old");
        more_powers.powers = digest("extra");
        assert_eq!(
            history(Some(current), current, &more_powers, &mut trees),
            History::Changed {
                approved: "1.0.0".into(),
                reason: ChangeReason::PowersChanged
            }
        );
        assert_eq!(
            history(None, current, &hook("old"), &mut trees),
            History::New
        );
        assert_eq!(
            history(
                Some(current),
                current,
                &approval(ApprovalKind::Mcp, "demo-mcp", "x"),
                &mut trees
            ),
            History::New
        );
    }
}
