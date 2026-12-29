//! Change descriptions for the prospective lock.

use std::collections::{BTreeMap, BTreeSet};

use knacksack_index::powers::PowerTable;

use super::trust::{ChangeReason, History, Needed};
use crate::{
    agents::Agent,
    checksum::Checksum,
    executable::{EntryFiles, ExecPart, PartSource, Runs, executable_parts, runs},
    lock::{Approval, Lock, LockedPackage, approval_manifest},
    manifest::Manifest,
    output::{powers, sync::part_label},
    store::Store,
};

// Keep the original text in the structured diff and notes arrays.
pub(crate) const LEGACY_JSON_POWER_NOTE: &str = "  Nothing enforces this yet.";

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
    reviewed: &[Needed],
) -> Vec<String> {
    approvals_for_agents(old, new, verbose, trees, reviewed, &BTreeMap::new(), false)
}

pub(super) fn approvals_for_agents(
    old: &Lock,
    new: &Lock,
    verbose: bool,
    mut trees: Option<&mut Trees<'_>>,
    reviewed: &[Needed],
    unavailable_hooks: &BTreeMap<String, BTreeSet<String>>,
    legacy_json_power_note: bool,
) -> Vec<String> {
    let mut lines = Vec::new();
    // Parts that keep their approval are noise unless something else asks, or with `-v`.
    let mut unchanged = Vec::new();
    let mut asks = false;
    for package in &new.packages {
        let mut new_hook_count = 0;
        let mut new_hook_details = Vec::new();
        let previous = previous_package(old, package);
        for approval in &package.approvals {
            if trees.is_some()
                && package
                    .without
                    .iter()
                    .any(|selector| approval.excluded_by(selector))
            {
                continue;
            }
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
                    part_label(approval.kind, &approval.id, None, verbose).replacen(": ", " ", 1),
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
            let state = match &review {
                History::New => {
                    if !verbose
                        && reviewed
                            .iter()
                            .any(|part| part.matches_approval(&package.name, approval))
                    {
                        continue;
                    }
                    let source = trees.part(&package.checksum, approval).map_or_else(
                        || PartSource::from_approval(approval.kind, &approval.id),
                        |part| part.source,
                    );
                    if unavailable_hooks
                        .get(&package.name)
                        .is_some_and(|ids| ids.contains(&approval.id))
                    {
                        continue;
                    }
                    if source == PartSource::PluginHook {
                        new_hook_count += 1;
                        if verbose {
                            let label = trees.label(&package.checksum, approval, verbose);
                            new_hook_details.push(format!("  {label}"));
                        }
                        continue;
                    }
                    "is new".to_owned()
                }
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
            let label = trees.label(&package.checksum, approval, verbose);
            lines.push(format!("{}'s {label} {state}", package.name));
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
                        let changes = powers::changes(before.as_ref(), after.as_ref());
                        let include_legacy_note =
                            legacy_json_power_note && after.is_some() && !changes.is_empty();
                        lines.extend(changes);
                        if include_legacy_note {
                            lines.push(LEGACY_JSON_POWER_NOTE.into());
                        }
                    }
                    (None, _) => lines.push("  earlier powers are not available".to_owned()),
                    (_, None) => lines.push("  updated powers are not available".to_owned()),
                }
            }
        }
        if new_hook_count > 0 {
            asks = true;
            let noun = if new_hook_count == 1 { "hook" } else { "hooks" };
            lines.push(format!("{new_hook_count} new {noun} in {}", package.name));
            lines.extend(new_hook_details);
        }
        if let (Some(previous), Some(trees)) = (previous, trees.as_deref_mut()) {
            for approval in &previous.approvals {
                if !package
                    .without
                    .iter()
                    .any(|selector| approval.excluded_by(selector))
                    && !package
                        .approvals
                        .iter()
                        .any(|kept| kept.kind == approval.kind && kept.id == approval.id)
                {
                    let label = trees.label(&previous.checksum, approval, verbose);
                    lines.push(format!("{}'s {label} is removed", package.name));
                }
            }
        }
        if let Some(trees) = trees.as_deref() {
            let current = trees.read_error(&package.checksum);
            let earlier = previous
                .filter(|previous| previous.checksum != package.checksum)
                .and_then(|previous| trees.read_error(&previous.checksum));
            if let Some(error) = earlier {
                lines.push(format!(
                    "could not read the previous executable parts for package {:?}: {error}",
                    package.name
                ));
            }
            if let Some(error) = current {
                lines.push(format!(
                    "could not read executable parts for package {:?}: {error}",
                    package.name
                ));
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
    cached: BTreeMap<Checksum, Result<Option<TreeDigests>, String>>,
}

struct TreeDigests {
    code: [u8; 32],
    parts: Vec<ExecPart>,
    manifest: Result<Manifest, String>,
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
                if !store.contains(checksum) {
                    return Ok(None);
                }
                let entries = store
                    .verified_entries(checksum)
                    .map_err(|error| error.to_string())?;
                let executable = executable_parts(&entries, &EntryFiles::new(&entries))
                    .map_err(|error| error.to_string())?;
                Ok(Some(TreeDigests {
                    code: executable.code_digest,
                    parts: executable.parts,
                    manifest: approval_manifest(&entries),
                }))
            })
            .as_ref()
            .ok()?
            .as_ref()
    }

    fn read_error(&self, checksum: &Checksum) -> Option<&str> {
        match self.cached.get(checksum)? {
            Err(error) => Some(error),
            Ok(Some(tree)) => tree.manifest.as_ref().err().map(String::as_str),
            Ok(None) => None,
        }
    }

    fn part(&mut self, checksum: &Checksum, approval: &Approval) -> Option<&ExecPart> {
        self.read(checksum)?
            .parts
            .iter()
            .find(|part| approval.kind == part.kind.into() && approval.id == part.id)
    }

    fn label(&mut self, checksum: &Checksum, approval: &Approval, verbose: bool) -> String {
        let definition = self
            .part(checksum, approval)
            .map(|part| (part.source, part.definition_path.as_str()));
        part_label(approval.kind, &approval.id, definition, verbose)
    }

    pub(super) fn previous_part_runs(
        &mut self,
        checksum: &Checksum,
        approval: &Approval,
        agent: Agent,
    ) -> bool {
        let source = if let Some(part) = self.part(checksum, approval) {
            part.source
        } else if self.read(checksum).is_none() {
            PartSource::from_approval(approval.kind, &approval.id)
        } else {
            return false;
        };
        runs(agent, source) == Runs::Yes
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
        let (current, declaration) = Approval::for_part(part, tree.manifest.as_ref().ok()?);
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
        approvals(
            old,
            new,
            verbose,
            Some(&mut Trees::new(&store, &store)),
            &[],
        )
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
    fn diff_keeps_the_lock_approval_and_reports_a_loader_failure() {
        use crate::{
            checksum::{Entry, EntryKind},
            store::{Limits, NamePolicy},
        };

        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let entries = [Entry {
            path: ".lsp.json".into(),
            kind: EntryKind::File,
            bytes: b"{".to_vec(),
        }];
        let checksum = checksum(Domain::Tree, &entries).unwrap();
        store
            .add_tree(&entries, &checksum, NamePolicy::Host, Limits::default())
            .unwrap();
        let mut broken = package(
            "demo",
            "1.0.0",
            "old",
            vec![approval(ApprovalKind::Hook, HOOK, "old")],
        );
        broken.checksum = checksum;
        let current = package(
            "demo",
            "1.0.1",
            "new",
            vec![approval(ApprovalKind::Hook, HOOK, "new")],
        );
        let lines = approvals(
            &Lock::new(vec![broken]),
            &Lock::new(vec![current]),
            false,
            Some(&mut Trees::new(&store, &store)),
            &[],
        );
        assert!(lines.iter().any(|line| line.contains("session_start")));
        assert_eq!(
            lines
                .iter()
                .filter(|line| line.contains("cannot read loader \".lsp.json\""))
                .count(),
            1,
            "{lines:?}"
        );
    }

    #[test]
    fn lock_diff_names_frontmatter_containers() {
        let lock = Lock::new(vec![package(
            "sample",
            "1.0.0",
            "new",
            vec![
                approval(
                    ApprovalKind::Hook,
                    "commandſ/check.md:pre_tool_use:0:0",
                    "new",
                ),
                approval(
                    ApprovalKind::Hook,
                    "skills/check/SKILL.md:pre_tool_use:0:0",
                    "new",
                ),
            ],
        )]);
        assert_eq!(
            approval_lines(&Lock::new(vec![]), &lock, false),
            [
                "sample's hook: pre_tool_use in command check (commandſ/check.md) is new",
                "sample's hook: pre_tool_use in skill check (skills/check/SKILL.md) is new",
            ]
        );
    }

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
        let changed = [
            "demo's MCP server: demo (the declared powers changed since you approved 1.0.0)",
            "  the publisher no longer says it writes `~/.cache/x`",
            "  the publisher now also says it connects to `example.org`",
        ];
        assert_eq!(
            approvals(
                &old,
                &new,
                false,
                Some(&mut Trees::new(&store, &preview)),
                &[]
            ),
            changed
        );
        assert_eq!(
            approvals_for_agents(
                &old,
                &new,
                false,
                Some(&mut Trees::new(&store, &preview)),
                &[],
                &BTreeMap::new(),
                true,
            ),
            [changed.as_slice(), &["  Nothing enforces this yet."]].concat()
        );
        std::fs::remove_dir_all(store.tree_path(&old.packages[0].checksum)).unwrap();
        assert_eq!(
            approvals(
                &old,
                &new,
                false,
                Some(&mut Trees::new(&store, &preview)),
                &[]
            ),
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
        let warnings = approvals(&old, &new, false, None, &[]);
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
