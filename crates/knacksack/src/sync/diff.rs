//! Change descriptions for the prospective lock.

use std::collections::BTreeMap;

use super::trust;
use crate::{
    lock::{Approval, ApprovalKind, Lock, LockedPackage},
    output::sync::executable_label,
    source::SourceId,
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
/// A part present in both is described once: changed, or unchanged but still asking
/// because the package tree changed. `new` is only for parts the old lock lacked and
/// `removed` only for parts a surviving package dropped.
pub(super) fn approvals(old: &Lock, new: &Lock, verbose: bool) -> Vec<String> {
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
        let previous = old
            .packages
            .iter()
            .find(|previous| previous.name == package.name && previous.source == package.source);
        for approval in &package.approvals {
            let state = match history(old, &package.name, &package.source, approval) {
                trust::History::New => "is new".to_owned(),
                trust::History::Changed { approved } => {
                    format!("changed since you approved {approved}")
                }
                trust::History::Unchanged { approved } => {
                    let tree_changed = previous.is_some_and(|old| old.checksum != package.checksum);
                    if !tree_changed {
                        continue;
                    }
                    format!("is unchanged since {approved}, but still needs your confirmation")
                }
            };
            lines.push(format!("{}'s {} {state}", package.name, label(approval)));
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

/// What `old` says about an approval that `new` now carries for a package.
pub(super) fn history(
    old: &Lock,
    name: &str,
    source: &SourceId,
    approval: &Approval,
) -> trust::History {
    let Some(previous) = old
        .packages
        .iter()
        .find(|previous| previous.name == name && &previous.source == source)
    else {
        return trust::History::New;
    };
    let Some(earlier) = previous
        .approvals
        .iter()
        .find(|earlier| earlier.kind == approval.kind && earlier.id == approval.id)
    else {
        return trust::History::New;
    };
    let approved = revision(previous);
    if earlier.digest == approval.digest && earlier.powers == approval.powers {
        trust::History::Unchanged { approved }
    } else {
        trust::History::Changed { approved }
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
            approvals(&old, &new, false),
            [
                "hooky's hook: session_start (hooks/hooks.json) changed since you approved 1.0.0",
                "hooky's MCP server: demo-mcp is unchanged since 1.0.0, but still needs your confirmation",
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
            approvals(&old, &new, false),
            [
                "hooky's MCP server: demo-mcp is new",
                "hooky's hook: session_start (hooks/hooks.json) is removed",
            ]
        );
        assert_eq!(
            approvals(&old, &new, true),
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
            approvals(&none, &with, false),
            ["hooky's hook: session_start (hooks/hooks.json) is new"]
        );
        assert!(approvals(&with, &none, false).is_empty());
        assert!(approvals(&with, &with, false).is_empty());
    }

    #[test]
    fn history_tells_new_changed_and_unchanged_apart() {
        let old = Lock::new(vec![package(
            "hooky",
            "1.0.0",
            "a",
            vec![approval(ApprovalKind::Hook, HOOK, "old")],
        )]);
        let source = old.packages[0].source.clone();
        let hook = |content| approval(ApprovalKind::Hook, HOOK, content);
        assert_eq!(
            history(&old, "hooky", &source, &hook("old")),
            trust::History::Unchanged {
                approved: "1.0.0".into()
            }
        );
        assert_eq!(
            history(&old, "hooky", &source, &hook("new")),
            trust::History::Changed {
                approved: "1.0.0".into()
            }
        );
        assert_eq!(
            history(&old, "other", &source, &hook("old")),
            trust::History::New
        );
        assert_eq!(
            history(
                &old,
                "hooky",
                &source,
                &approval(ApprovalKind::Mcp, "demo-mcp", "x")
            ),
            trust::History::New
        );
    }
}
