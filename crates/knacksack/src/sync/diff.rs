//! Change descriptions for the prospective lock.

use std::collections::BTreeMap;

use crate::lock::{Lock, LockedPackage, approvals_added};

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

pub(super) fn approvals(old: &Lock, new: &Lock) -> Vec<String> {
    let mut lines = Vec::new();
    for (label, entries) in [
        ("added approval", approvals_added(old, new)),
        ("dropped approval", approvals_added(new, old)),
    ] {
        for entry in entries {
            lines.push(format!(
                "{label} for {} {} {}",
                entry.name,
                entry.approval.kind.as_str(),
                entry.approval.id
            ));
        }
    }
    for package in &new.packages {
        let Some(previous) = old.packages.iter().find(|previous| {
            previous.name == package.name
                && previous.source == package.source
                && previous.checksum != package.checksum
        }) else {
            continue;
        };
        for approval in &package.approvals {
            if previous.approvals.iter().any(|old| {
                old.kind == approval.kind && old.id == approval.id && old.digest == approval.digest
            }) {
                lines.push(format!(
                    "{} {} {} executable parts unchanged since the last approval",
                    package.name,
                    approval.kind.as_str(),
                    approval.id
                ));
            }
        }
    }
    lines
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
