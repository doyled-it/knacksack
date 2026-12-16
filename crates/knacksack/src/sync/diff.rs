//! Change descriptions for the prospective lock.

use std::collections::{BTreeMap, BTreeSet};

use knacksack_index::powers::PowerTable;

use super::trust::{ChangeReason, History};
use crate::{
    checksum::Checksum,
    executable::{EntryFiles, ExecPart, executable_parts},
    lock::{Approval, ApprovalKind, Lock, LockedPackage, approval_manifest},
    manifest::Manifest,
    output::{powers, sync::executable_label},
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

/// Describe each executable part whose approval differs between the two locks.
/// A part present in both locks is described once. An update can keep an approval
/// even when the package tree changed.
pub(crate) fn approvals(
    old: &Lock,
    new: &Lock,
    verbose: bool,
    trees: Option<&mut Trees<'_>>,
) -> Vec<String> {
    approvals_for_agents(old, new, verbose, trees, &BTreeMap::new())
}

pub(super) fn approvals_for_agents(
    old: &Lock,
    new: &Lock,
    verbose: bool,
    mut trees: Option<&mut Trees<'_>>,
    unavailable_hooks: &BTreeMap<String, BTreeSet<String>>,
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
    // Parts that keep their approval are noise unless something else asks, or with `-v`.
    let mut unchanged = Vec::new();
    let mut asks = false;
    let lock_only = trees.is_none();
    for package in &new.packages {
        let mut new_hooks = Vec::new();
        let previous = previous_package(old, package);
        let skipped = |approval: &Approval| {
            package
                .without
                .iter()
                .any(|exclusion| approval.excluded_by(exclusion))
        };
        for approval in package
            .approvals
            .iter()
            .filter(|approval| lock_only || !skipped(approval))
        {
            let Some(trees) = trees.as_deref_mut() else {
                let (action, reason) =
                    match previous.and_then(|old| previous_approval(old, approval)) {
                        Some(earlier) => {
                            let reason = match (
                                earlier.digest != approval.digest,
                                earlier.powers != approval.powers,
                            ) {
                                (true, true) => {
                                    ", its code or definition and its declared powers changed"
                                }
                                (true, false) => ", its code or definition changed",
                                (false, true) => ", its declared powers changed",
                                (false, false) => continue,
                            };
                            ("changed", reason)
                        }
                        None => ("added", ""),
                    };
                let mut line = format!(
                    "{} {}: approval for {} {action}{reason}",
                    package.name,
                    revision(package),
                    label(approval).replacen(": ", " ", 1),
                );
                if verbose {
                    line.push_str(&format!(
                        " (executable digest {}, declaration digest {})",
                        approval.digest, approval.powers,
                    ));
                }
                lines.push(line);
                continue;
            };
            let review = history(previous, package, approval, trees);
            if matches!(review, History::New) && approval.kind == ApprovalKind::Hook {
                if !unavailable_hooks
                    .get(&package.name)
                    .is_some_and(|ids| ids.contains(&approval.id))
                {
                    new_hooks.push(&approval.id);
                }
                continue;
            }
            let state = match &review {
                History::New => "is new".to_owned(),
                History::Changed {
                    approved,
                    reason,
                    powers_changed,
                } => {
                    let description = reason.description(approved, *powers_changed);
                    if *reason == ChangeReason::Changed && !powers_changed {
                        description
                    } else {
                        format!("({description})")
                    }
                }
                History::Unchanged { approved } => {
                    let tree_changed = previous.is_some_and(|old| old.checksum != package.checksum);
                    if !tree_changed {
                        continue;
                    }
                    unchanged.push(lines.len());
                    format!("is unchanged since {approved}")
                }
            };
            asks |= unchanged.last() != Some(&lines.len());
            lines.push(format!("{}'s {} {state}", package.name, label(approval)));
            if matches!(
                review,
                History::Changed {
                    powers_changed: true,
                    ..
                }
            ) && let Some(previous) = previous
                && let Some(earlier) = previous_approval(previous, approval)
            {
                let before = trees.part_powers(&previous.checksum, earlier);
                let after = trees.part_powers(&package.checksum, approval);
                match (before, after) {
                    (Some(before), Some(after)) => {
                        lines.extend(powers::changes(before.as_ref(), after.as_ref()));
                    }
                    (None, _) => lines.push("  earlier powers are not available".to_owned()),
                    (_, None) => lines.push("  updated powers are not available".to_owned()),
                }
            }
        }
        if !new_hooks.is_empty() {
            asks = true;
            let count = new_hooks.len();
            let noun = if count == 1 { "hook" } else { "hooks" };
            lines.push(format!("{count} new {noun} in {}", package.name));
            if verbose {
                lines.extend(new_hooks.into_iter().map(|id| format!("  hook: {id}")));
            }
        }
        for approval in previous
            .into_iter()
            .filter(|_| trees.is_some())
            .flat_map(|old| &old.approvals)
            .filter(|approval| !skipped(approval))
        {
            if !package
                .approvals
                .iter()
                .any(|kept| kept.kind == approval.kind && kept.id == approval.id)
            {
                lines.push(format!("{}'s {} is removed", package.name, label(approval)));
            }
        }
    }
    if verbose || asks {
        return lines;
    }
    lines
        .into_iter()
        .enumerate()
        .filter(|(index, _)| !unchanged.contains(index))
        .map(|(_, line)| line)
        .collect()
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
    let Some(earlier) = previous_approval(previous, approval) else {
        return History::New;
    };
    let approved = revision(previous);
    let powers_changed = earlier.powers != approval.powers;
    let reason = if earlier.digest != approval.digest {
        if previous.checksum == current.checksum {
            ChangeReason::OlderDigestFormat
        } else {
            let before = trees.part_digests(&previous.checksum, earlier);
            let after = trees.part_digests(&current.checksum, approval);
            match (before, after) {
                (Some(before), Some(after)) if before.code != after.code => {
                    if before.definition != after.definition {
                        ChangeReason::CodeAndDefinitionChanged
                    } else {
                        ChangeReason::CodeChanged
                    }
                }
                (Some(_), Some(_)) => ChangeReason::DefinitionChanged,
                _ => ChangeReason::Changed,
            }
        }
    } else if powers_changed {
        ChangeReason::PowersChanged
    } else {
        return History::Unchanged { approved };
    };
    History::Changed {
        approved,
        reason,
        powers_changed,
    }
}

fn previous_approval<'a>(previous: &'a LockedPackage, approval: &Approval) -> Option<&'a Approval> {
    previous
        .approvals
        .iter()
        .find(|earlier| earlier.kind == approval.kind && earlier.id == approval.id)
}

pub(super) fn previous_package<'a>(
    old: &'a Lock,
    current: &LockedPackage,
) -> Option<&'a LockedPackage> {
    old.packages
        .iter()
        .find(|previous| previous.name == current.name && previous.source == current.source)
}

/// Recompute review history from verified trees.
pub(crate) struct Trees<'a> {
    store: &'a Store,
    preview: &'a Store,
    cached: BTreeMap<Checksum, Option<TreeDigests>>,
}

struct TreeDigests {
    code: [u8; 32],
    parts: Vec<ExecPart>,
    manifest: Option<Manifest>,
}

struct PartDigests {
    code: [u8; 32],
    definition: [u8; 32],
}

impl<'a> Trees<'a> {
    pub(super) fn new(store: &'a Store, preview: &'a Store) -> Self {
        Self {
            store,
            preview,
            cached: BTreeMap::new(),
        }
    }

    fn read(&mut self, checksum: &Checksum) -> Option<&TreeDigests> {
        self.cached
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
                    manifest: approval_manifest(&entries).ok(),
                })
            })
            .as_ref()
    }

    fn part_powers(
        &mut self,
        checksum: &Checksum,
        approval: &Approval,
    ) -> Option<Option<PowerTable>> {
        let tree = self.read(checksum)?;
        let part = tree
            .parts
            .iter()
            .find(|part| approval.kind == part.kind.into() && approval.id == part.id)?;
        let (current, declaration) = Approval::for_part(part, tree.manifest.as_ref()?);
        (current.powers == approval.powers).then(|| declaration.map(crate::manifest::Powers::table))
    }

    fn part_digests(&mut self, checksum: &Checksum, approval: &Approval) -> Option<PartDigests> {
        let digests = self.read(checksum)?;
        digests
            .parts
            .iter()
            .find(|part| {
                approval.kind == part.kind.into()
                    && approval.id == part.id
                    && approval.digest == Checksum::from_digest(part.digest)
            })
            .map(|part| PartDigests {
                code: digests.code,
                definition: part.definition_digest,
            })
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
        approvals(old, new, verbose, Some(&mut Trees::new(&store, &store)))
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
    fn a_skills_only_update_prints_no_part_lines_unless_verbose() {
        let parts = || {
            vec![
                approval(ApprovalKind::Hook, HOOK, "same"),
                approval(ApprovalKind::Mcp, "demo-mcp", "same"),
            ]
        };
        let old = Lock::new(vec![package("hooky", "1.0.0", "a", parts())]);
        let new = Lock::new(vec![package("hooky", "1.0.1", "b", parts())]);
        assert!(approval_lines(&old, &new, false).is_empty());
        assert_eq!(
            approval_lines(&old, &new, true),
            [
                "hooky's hook: hooks/hooks.json:session_start:0:0 is unchanged since 1.0.0",
                "hooky's MCP server: demo-mcp is unchanged since 1.0.0",
            ]
        );
    }

    #[test]
    fn changed_powers_name_additions_removals_and_missing_history() {
        use crate::{
            checksum::{Entry, EntryKind},
            lock::approval_manifest,
            store::{Limits, NamePolicy},
        };

        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("cache")).unwrap();
        let preview = Store::open(dir.path().join("preview")).unwrap();
        let locked = |version, powers: &str, store: &Store| {
            let entries = [
                Entry {
                    path: ".mcp.json".into(),
                    kind: EntryKind::File,
                    bytes: br#"{"demo":{"command":"git"}}"#.to_vec(),
                },
                Entry {
                    path: "ks.toml".into(),
                    kind: EntryKind::File,
                    bytes: format!("[mcp.demo]\n{powers}\n").into_bytes(),
                },
            ];
            let part = executable_parts(&entries, &EntryFiles::new(&entries))
                .unwrap()
                .parts
                .remove(0);
            let manifest = approval_manifest(&entries).unwrap();
            let mut package = package(
                "demo",
                version,
                "",
                vec![Approval::for_part(&part, &manifest).0],
            );
            package.checksum = checksum(Domain::Tree, &entries).unwrap();
            store
                .add_tree(
                    &entries,
                    &package.checksum,
                    NamePolicy::Host,
                    Limits::default(),
                )
                .unwrap();
            Lock::new(vec![package])
        };
        let old = locked("1.0.0", "fs.write=['~/.cache/x']", &store);
        let new = locked("1.1.0", "net=['example.org']", &preview);
        assert_eq!(
            approvals(&old, &new, false, Some(&mut Trees::new(&store, &preview))),
            [
                "demo's MCP server: demo (the declared powers changed since you approved 1.0.0)",
                "  the publisher no longer says it writes `~/.cache/x`",
                "  the publisher now also says it connects to `example.org`",
                &format!("  {}", crate::output::powers::DECLARED_NOTE),
            ]
        );
        std::fs::remove_dir_all(store.tree_path(&old.packages[0].checksum)).unwrap();
        assert_eq!(
            approvals(&old, &new, false, Some(&mut Trees::new(&store, &preview))),
            [
                "demo's MCP server: demo (the declared powers changed since you approved 1.0.0)",
                "  earlier powers are not available",
            ]
        );
    }

    #[test]
    fn skipped_hooks_make_no_diff_lines_even_if_their_approval_is_stale() {
        let hook = approval(ApprovalKind::Hook, HOOK, "old");
        let old = Lock::new(vec![package("demo", "1.0.0", "old", vec![hook.clone()])]);
        for approvals in [vec![hook], Vec::new()] {
            let mut updated = package("demo", "1.1.0", "new", approvals);
            updated.without.push("hooks".into());
            let new = Lock::new(vec![updated]);
            assert!(approval_lines(&old, &new, false).is_empty());
        }
    }

    #[test]
    fn lock_review_reports_an_added_approval_even_when_the_part_is_excluded() {
        let old = Lock::new(Vec::new());
        let mut updated = package(
            "demo",
            "1.1.0",
            "new",
            vec![approval(ApprovalKind::Hook, HOOK, "new")],
        );
        updated.without.push("hook:session_start".into());
        let new = Lock::new(vec![updated]);
        let warnings = approvals(&old, &new, false, None);
        assert_eq!(warnings.len(), 1);
        assert_eq!(
            warnings[0],
            "demo 1.1.0: approval for hook session_start (hooks/hooks.json) added"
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
            vec![
                approval(ApprovalKind::Hook, HOOK, "x"),
                approval(
                    ApprovalKind::Hook,
                    "hooks/hooks.json:session_start:0:1",
                    "y",
                ),
            ],
        )]);
        let none = Lock::new(Vec::new());
        assert_eq!(
            approval_lines(&none, &with, false),
            ["2 new hooks in hooky"]
        );
        assert_eq!(
            approval_lines(&none, &with, true),
            [
                "2 new hooks in hooky",
                "  hook: hooks/hooks.json:session_start:0:0",
                "  hook: hooks/hooks.json:session_start:0:1",
            ]
        );
        assert!(approval_lines(&with, &none, false).is_empty());
        assert!(approval_lines(&with, &with, false).is_empty());
    }

    #[test]
    fn same_tree_with_a_different_digest_reports_an_older_format() {
        let old = Lock::new(vec![package(
            "demo",
            "1.0.0",
            "same",
            vec![approval(ApprovalKind::Mcp, "server", "old")],
        )]);
        let new = Lock::new(vec![package(
            "demo",
            "1.1.0",
            "same",
            vec![approval(ApprovalKind::Mcp, "server", "new")],
        )]);
        assert_eq!(
            approval_lines(&old, &new, false),
            ["demo's MCP server: server (approved under an older digest format)"]
        );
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
            history(
                Some(current),
                &package("hooky", "1.1.0", "b", vec![]),
                &hook("new"),
                &mut trees
            ),
            History::Changed {
                approved: "1.0.0".into(),
                reason: ChangeReason::Changed,
                powers_changed: false,
            }
        );
        let mut more_powers = hook("old");
        more_powers.powers = digest("extra");
        assert_eq!(
            history(Some(current), current, &more_powers, &mut trees),
            History::Changed {
                approved: "1.0.0".into(),
                reason: ChangeReason::PowersChanged,
                powers_changed: true,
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
