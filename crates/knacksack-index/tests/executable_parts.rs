use std::{fs, path::Path};

use knacksack_index::{
    checksum::{Checksum, Entry, EntryKind},
    executable::{executable_parts_digest, select_executable_paths},
};
use serde::Deserialize;

#[derive(Deserialize)]
struct Vector {
    name: String,
    entries: Vec<VectorEntry>,
    selected: Vec<String>,
    checksum: Checksum,
}

#[derive(Deserialize)]
struct VectorEntry {
    path: String,
    kind: String,
    bytes_hex: String,
}

impl From<VectorEntry> for Entry {
    fn from(entry: VectorEntry) -> Self {
        let kind = match entry.kind.as_str() {
            "f" => EntryKind::File,
            "x" => EntryKind::Executable,
            "l" => EntryKind::Symlink,
            other => panic!("unknown kind {other}"),
        };
        assert_eq!(entry.bytes_hex.len() % 2, 0);
        let bytes = (0..entry.bytes_hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&entry.bytes_hex[i..i + 2], 16).unwrap())
            .collect();
        Entry {
            path: entry.path,
            kind,
            bytes,
        }
    }
}

#[test]
fn matches_public_executable_parts_vectors() {
    let doc = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/executable-parts.md"),
    )
    .unwrap();
    let mut names = Vec::new();
    for block in doc.split("```executable-parts-vector").skip(1) {
        let (json, _) = block
            .split_once("```")
            .expect("unclosed executable parts vector");
        let vector: Vector = serde_json::from_str(json).unwrap();
        let entries: Vec<Entry> = vector.entries.into_iter().map(Entry::from).collect();
        let listing = entries
            .iter()
            .map(|entry| (entry.path.as_str(), entry.kind));
        assert_eq!(
            select_executable_paths(listing),
            vector.selected,
            "{} selected paths",
            vector.name
        );
        assert_eq!(
            executable_parts_digest(&entries).expect(&vector.name),
            vector.checksum,
            "{} checksum",
            vector.name
        );
        names.push(vector.name);
    }
    assert_eq!(names, ["P1", "P2", "P3", "P4", "P5", "P6"]);
}
