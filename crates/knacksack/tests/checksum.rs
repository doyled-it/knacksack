use std::{fs, path::Path};

use knacksack::checksum::{Domain, Entry, EntryKind, checksum, entries_from_dir};
use serde::Deserialize;

#[derive(Deserialize)]
struct Vector {
    name: String,
    domain: String,
    #[serde(flatten)]
    outcome: VectorOutcome,
    entries: Vec<VectorEntry>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum VectorOutcome {
    Digest { checksum: String },
    Error { expect_error: String },
}

#[derive(Deserialize)]
struct VectorEntry {
    path: String,
    kind: String,
    bytes_hex: String,
}

fn entry(path: &str, kind: EntryKind, bytes: &[u8]) -> Entry {
    Entry {
        path: path.into(),
        kind,
        bytes: bytes.into(),
    }
}

#[test]
fn matches_public_vectors() {
    let doc =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/checksum.md"))
            .unwrap();
    let mut names = Vec::new();
    for block in doc.split("```checksum-vector").skip(1) {
        let (json, _) = block.split_once("```").expect("unclosed checksum vector");
        let vector: Vector = serde_json::from_str(json).unwrap();
        let domain = match vector.domain.as_str() {
            "tree" => Domain::Tree,
            "exec" => Domain::Exec,
            other => panic!("unknown domain {other}"),
        };
        let entries: Vec<_> = vector
            .entries
            .iter()
            .map(|input| {
                let kind = match input.kind.as_str() {
                    "f" => EntryKind::File,
                    "x" => EntryKind::Executable,
                    "l" => EntryKind::Symlink,
                    other => panic!("unknown kind {other}"),
                };
                assert_eq!(input.bytes_hex.len() % 2, 0);
                let bytes: Vec<_> = (0..input.bytes_hex.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&input.bytes_hex[i..i + 2], 16).unwrap())
                    .collect();
                entry(&input.path, kind, &bytes)
            })
            .collect();
        let result = checksum(domain, &entries);
        match vector.outcome {
            VectorOutcome::Digest { checksum } => {
                assert_eq!(result.unwrap().to_string(), checksum, "{}", vector.name);
            }
            VectorOutcome::Error { expect_error } => {
                let error = result.expect_err(&vector.name);
                assert_eq!(error.kind(), expect_error, "{}", vector.name);
            }
        }
        names.push(vector.name);
    }
    assert_eq!(
        names,
        [
            "V1", "V2", "V3", "V4", "V5", "V6", "V7", "E1", "E2", "E3", "E4", "E5", "E6", "E7",
            "E8", "E9", "E10", "E11",
        ],
    );
}

#[test]
fn reads_directory_files_and_skips_git_metadata_and_empty_dirs() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("sub/.git")).unwrap();
    fs::create_dir(root.join("empty")).unwrap();
    fs::write(root.join("sub/.git/config"), b"ignore").unwrap();
    fs::write(root.join(".git"), b"gitdir: elsewhere").unwrap();
    fs::write(root.join("sub/file"), b"data\r\n").unwrap();
    assert_eq!(
        entries_from_dir(root).unwrap(),
        [entry("sub/file", EntryKind::File, b"data\r\n")],
    );
}

#[cfg(unix)]
#[test]
fn reads_owner_execute_bit_and_dangling_symlink_targets_verbatim() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for (name, mode) in [("run", 0o744), ("other", 0o641), ("group", 0o610)] {
        let path = root.join(name);
        fs::write(&path, name.as_bytes()).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
    }
    symlink("../missing", root.join("link")).unwrap();

    let mut entries = entries_from_dir(root).unwrap();
    entries.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    assert_eq!(
        entries,
        [
            entry("group", EntryKind::File, b"group"),
            entry("link", EntryKind::Symlink, b"../missing"),
            entry("other", EntryKind::File, b"other"),
            entry("run", EntryKind::Executable, b"run"),
        ],
    );
}

#[cfg(target_os = "linux")]
#[test]
fn rejects_directory_entries_with_non_utf8_names() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join(OsStr::from_bytes(b"bad\xff")), []).unwrap();
    assert_eq!(
        entries_from_dir(dir.path()).unwrap_err().kind(),
        std::io::ErrorKind::InvalidData,
    );
}
