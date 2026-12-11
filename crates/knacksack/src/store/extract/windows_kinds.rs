//! Record executable entry kinds that Windows filesystems cannot report.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::checksum::{Entry, EntryKind};

use super::{StoreError, create_dirs};

pub(super) fn executables(entries: &[Entry]) -> impl Iterator<Item = &str> {
    entries
        .iter()
        .filter(|entry| entry.kind == EntryKind::Executable)
        .map(|entry| entry.path.as_str())
}

pub(super) fn restore<'a>(paths: impl IntoIterator<Item = &'a str>, entries: &mut [Entry]) {
    let paths: HashSet<_> = paths.into_iter().collect();
    for entry in entries {
        if entry.kind == EntryKind::File && paths.contains(entry.path.as_str()) {
            entry.kind = EntryKind::Executable;
        }
    }
}

fn record(root: &Path, tree: &Path) -> PathBuf {
    root.join("exec")
        .join(tree.file_name().expect("tree path has a checksum"))
}

pub(super) fn read(root: &Path, tree: &Path, mut entries: Vec<Entry>) -> io::Result<Vec<Entry>> {
    match fs::read(record(root, tree)) {
        Ok(bytes) => {
            let paths: Vec<String> = serde_json::from_slice(&bytes)?;
            restore(paths.iter().map(String::as_str), &mut entries);
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => (),
        Err(error) => return Err(error),
    }
    Ok(entries)
}

pub(super) fn write(root: &Path, tree: &Path, entries: &[Entry]) -> Result<(), StoreError> {
    // The caller holds the publish lock. Write the record before making the
    // tree visible so a verifier can read it as soon as the tree exists.
    let path = record(root, tree);
    let paths: Vec<_> = executables(entries).collect();
    if paths.is_empty() {
        return match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(StoreError::io("remove executable record", &path, error)),
        };
    }
    create_dirs(path.parent().expect("record path has a parent"))?;
    let bytes = serde_json::to_vec(&paths).expect("a list of UTF-8 paths serializes");
    fs::write(&path, bytes).map_err(|error| StoreError::io("write executable record", &path, error))
}

pub(super) fn discard(root: &Path, tree: &Path) {
    let _ = fs::remove_file(record(root, tree));
}
