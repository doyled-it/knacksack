use std::collections::BTreeMap;

use crate::{
    agents::{Agent, PackageKind, build, codex::CodexAdapter, parts::unsupported_codex_hook_event},
    checksum::entries_from_dir,
    executable::{EntryFiles, ExecPart, PartKind, PartSource, Runs, executable_parts, runs},
    output::diagnostic::Diagnostic,
};

use super::{Adoption, Candidate, Package, plan::failure};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CodeChange {
    DisabledNative,
    UnknownNativeHookTrust,
    UnknownRevision,
    DifferentRevision,
    DifferentParts,
    UncheckedParts,
    TimedOut,
}

pub(super) fn compare(
    adoption: &Adoption<'_>,
    package: &Package,
) -> Result<Option<CodeChange>, Diagnostic> {
    let locked = &package.locked;
    let entries = adoption.store.verified_entries(&locked.checksum)?;
    let tree = adoption.store.tree_path(&locked.checksum);
    let kind = build::package_kind_on_disk(&tree)?;
    let parts = if locked.without.is_empty() {
        executable_parts(&entries, &EntryFiles::new(&entries)).map_err(|error| {
            failure(format!(
                "could not verify executable parts for {}",
                locked.name
            ))
            .cause(error.to_string())
        })?
    } else {
        build::executable_after_without(&tree, &locked.without)?
    };
    let changes = package.rows.iter().filter_map(|row| {
        if !row.native.enabled {
            return Some(CodeChange::DisabledNative);
        }
        let native = native_parts(adoption, row);
        // The Codex native inventory contains enablement but no hook trust evidence.
        if row.agent == Agent::Codex && native.as_ref().is_some_and(|parts| parts.has_hooks) {
            return Some(CodeChange::UnknownNativeHookTrust);
        }
        let selected = fingerprints(parts.parts.iter().filter(|part| {
            build::part_survives_wrapping(kind, part.source) && runs_for(row.agent, part)
        }));
        if kind == PackageKind::BareSkill && !selected.is_empty() {
            return Some(CodeChange::DifferentParts);
        }
        change(
            native.as_ref().map(|parts| &parts.runnable),
            &selected,
            row.installed_revision(),
            locked.commit.as_deref(),
            row.history_timed_out || package.comparison_timed_out,
        )
    });
    Ok(changes.min_by_key(|change| match change {
        CodeChange::DisabledNative => 0,
        CodeChange::UnknownNativeHookTrust => 1,
        CodeChange::TimedOut => 2,
        CodeChange::UncheckedParts => 3,
        CodeChange::DifferentParts => 4,
        CodeChange::UnknownRevision => 5,
        CodeChange::DifferentRevision => 6,
    }))
}

type Fingerprints = BTreeMap<(PartKind, PartSource, String), [u8; 32]>;

fn fingerprints<'a>(parts: impl Iterator<Item = &'a ExecPart>) -> Fingerprints {
    parts
        .map(|part| ((part.kind, part.source, part.id.clone()), part.digest))
        .collect()
}

struct NativeParts {
    runnable: Fingerprints,
    has_hooks: bool,
}

fn native_parts(adoption: &Adoption<'_>, row: &Candidate) -> Option<NativeParts> {
    let path = match row.agent {
        Agent::Codex => CodexAdapter::native_cache(adoption.env, &row.native),
        Agent::Claude => row
            .native
            .install_path
            .clone()
            .filter(|path| path.is_absolute()),
    }?;
    let entries = entries_from_dir(&path).ok()?;
    let parts = executable_parts(&entries, &EntryFiles::new(&entries)).ok()?;
    Some(NativeParts {
        has_hooks: parts.parts.iter().any(|part| part.kind == PartKind::Hook),
        runnable: fingerprints(parts.parts.iter().filter(|part| runs_for(row.agent, part))),
    })
}

fn runs_for(agent: Agent, part: &ExecPart) -> bool {
    runs(agent, part.source) == Runs::Yes
        && (agent != Agent::Codex || unsupported_codex_hook_event(part).is_none())
}

pub(crate) fn revisions_match(installed: &str, selected: &str) -> bool {
    !installed.is_empty()
        && (installed.eq_ignore_ascii_case(selected)
            || (installed.len() >= 7
                && installed.bytes().all(|byte| byte.is_ascii_hexdigit())
                && selected
                    .get(..installed.len())
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case(installed))))
}

fn change(
    native: Option<&Fingerprints>,
    selected: &Fingerprints,
    installed_revision: Option<&str>,
    selected_revision: Option<&str>,
    timed_out: bool,
) -> Option<CodeChange> {
    if selected.is_empty() && native.is_some_and(BTreeMap::is_empty) {
        return None;
    }
    if timed_out {
        return Some(CodeChange::TimedOut);
    }
    match native {
        None => return Some(CodeChange::UncheckedParts),
        Some(native) if native != selected => return Some(CodeChange::DifferentParts),
        Some(_) => {}
    }
    let Some(installed) = installed_revision.filter(|rev| !rev.is_empty()) else {
        return Some(CodeChange::UnknownRevision);
    };
    if !selected_revision.is_some_and(|selected| revisions_match(installed, selected)) {
        return Some(CodeChange::DifferentRevision);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checksum::{Entry, EntryKind};

    fn digests(parts: u8, body: u8) -> Fingerprints {
        let servers = (0..3)
            .filter(|index| parts & (1 << index) != 0)
            .map(|index| {
                (
                    format!("server-{index}"),
                    serde_json::json!({"command": "node"}),
                )
            })
            .collect::<serde_json::Map<_, _>>();
        let entries = [
            Entry {
                path: ".mcp.json".into(),
                kind: EntryKind::File,
                bytes: serde_json::to_vec(&servers).unwrap(),
            },
            Entry {
                path: "run.js".into(),
                kind: EntryKind::File,
                bytes: vec![body],
            },
        ];
        let executable = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
        fingerprints(executable.parts.iter())
    }

    #[test]
    fn no_difference_in_part_ids_or_digests_can_enter_the_matching_group() {
        let fixtures: Vec<_> = (0..8)
            .flat_map(|parts| (0..3).map(move |body| digests(parts, body)))
            .collect();
        assert_eq!(fixtures[3].len(), 1);
        assert_ne!(fixtures[3], fixtures[4]);
        for native in &fixtures {
            for selected in &fixtures {
                let result = change(
                    Some(native),
                    selected,
                    Some("aaaaaaa"),
                    Some("aaaaaaaa"),
                    false,
                );
                assert_eq!(result.is_none(), native == selected);
            }
        }
    }

    #[test]
    fn revision_abbreviations_must_have_at_least_seven_hex_digits() {
        let parts = digests(1, 0);
        for (installed, selected, matches) in [
            ("a", "aaaaaaaa", false),
            ("aaaaaa", "aaaaaaaa", false),
            ("AaAaAaA", "aaaaaaaa", true),
            ("abcdefg", "abcdefgh", false),
            ("aaaaaaaa", "aaaaaaaa", true),
        ] {
            assert_eq!(
                change(Some(&parts), &parts, Some(installed), Some(selected), false),
                (!matches).then_some(CodeChange::DifferentRevision),
                "{installed} against {selected}"
            );
        }
    }

    #[test]
    fn equal_parts_with_uncertain_source_history_still_need_review() {
        let parts = digests(1, 0);
        for (installed, timeout, expected) in [
            (None, false, CodeChange::UnknownRevision),
            (Some("bbbbbbb"), false, CodeChange::DifferentRevision),
            (Some("aaaaaaa"), true, CodeChange::TimedOut),
        ] {
            assert_eq!(
                change(Some(&parts), &parts, installed, Some("aaaaaaaa"), timeout),
                Some(expected)
            );
        }
        assert_eq!(
            change(None, &parts, Some("aaaaaaa"), Some("aaaaaaaa"), false),
            Some(CodeChange::UncheckedParts)
        );
        let empty = Fingerprints::new();
        assert_eq!(
            change(Some(&empty), &empty, None, Some("aaaaaaaa"), true),
            None
        );
    }
}
