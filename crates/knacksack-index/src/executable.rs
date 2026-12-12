//! PROVISIONAL executable selection. Issue #17 owns the final rule, which may change before 0.1.0.

use crate::checksum::{Checksum, ChecksumError, Domain, Entry, EntryKind, checksum_entries};

/// Package-relative directory prefixes for the PROVISIONAL rule in issue #17.
pub const EXECUTABLE_DIRS: [&str; 4] = ["hooks/", "bin/", "scripts/", "mcp/"];

/// Select an executable entry or any entry with a case-sensitive executable directory prefix.
pub fn is_executable_part(path: &str, kind: EntryKind) -> bool {
    kind == EntryKind::Executable
        || EXECUTABLE_DIRS
            .iter()
            .any(|prefix| path.starts_with(prefix))
}

/// Return the selected package-relative paths in lexicographic UTF-8 byte order.
pub fn select_executable_paths<'a>(
    listing: impl IntoIterator<Item = (&'a str, EntryKind)>,
) -> Vec<String> {
    let mut selected: Vec<_> = listing
        .into_iter()
        .filter(|(path, kind)| is_executable_part(path, *kind))
        .map(|(path, _)| path.to_owned())
        .collect();
    selected.sort_unstable();
    selected
}

/// Hash the selected entries in the exec domain, including when the selection is empty.
///
/// Every hook and MCP server in a package shares this digest under the PROVISIONAL rule.
pub fn executable_parts_digest(entries: &[Entry]) -> Result<Checksum, ChecksumError> {
    let selected = entries
        .iter()
        .filter(|entry| is_executable_part(&entry.path, entry.kind));
    checksum_entries(Domain::Exec, selected)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checksum::checksum;

    #[test]
    fn selects_executable_kinds_and_case_sensitive_directory_prefixes() {
        let listing = [
            ("hooks", EntryKind::File),
            ("hooks/nested/run", EntryKind::File),
            ("bin/link", EntryKind::Symlink),
            ("run", EntryKind::Executable),
            ("Hooks/x", EntryKind::File),
            ("docs/hooks/run", EntryKind::File),
            ("./hooks/x", EntryKind::File),
            ("/hooks/x", EntryKind::File),
            ("hooks/../run", EntryKind::File),
        ];
        assert!(!is_executable_part("hooks", EntryKind::File));
        assert_eq!(
            select_executable_paths(listing),
            ["bin/link", "hooks/../run", "hooks/nested/run", "run"]
        );
    }

    #[test]
    fn digest_rejects_an_invalid_selected_path() {
        let entry = Entry {
            path: "hooks/../run".into(),
            kind: EntryKind::File,
            bytes: Vec::new(),
        };
        assert_eq!(
            executable_parts_digest(&[entry]),
            Err(ChecksumError::DotDotSegment("hooks/../run".into()))
        );
    }

    #[test]
    fn digests_only_selected_entries_in_the_exec_domain() {
        let entries = [
            Entry {
                path: "run".into(),
                kind: EntryKind::Executable,
                bytes: b"run".to_vec(),
            },
            Entry {
                path: "SKILL.md".into(),
                kind: EntryKind::File,
                bytes: b"skill".to_vec(),
            },
            Entry {
                path: "bin/link".into(),
                kind: EntryKind::Symlink,
                bytes: b"../run".to_vec(),
            },
        ];
        let selected = [entries[2].clone(), entries[0].clone()];
        assert_eq!(
            executable_parts_digest(&entries).unwrap(),
            checksum(Domain::Exec, &selected).unwrap()
        );
        assert_eq!(
            executable_parts_digest(&entries[1..2]).unwrap(),
            checksum(Domain::Exec, &[]).unwrap()
        );
    }
}
