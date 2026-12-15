//! Package path, size, and symlink checks before extraction.

mod symlink;

use std::collections::HashMap;

use crate::checksum::{ChecksumError, Entry, EntryKind};

use super::StoreError;

const PACKAGE_HELP: &str = "ask the package author to fix the path and publish a corrected version";

pub(super) use symlink::check_disk_symlinks;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NamePolicy {
    /// Apply Windows filename rules only on Windows.
    /// On every platform, collision checks use the package path case fold.
    Host,
    /// Apply Windows filename rules on every platform.
    Strict,
}

/// Caps for adding a tree to the store. The fetch driver uses its Git reader
/// caps for the store unless the caller supplies a store override.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    pub max_entries: usize,
    pub max_total_bytes: usize,
    pub max_file_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_entries: 20_000,
            max_total_bytes: 256 * 1024 * 1024,
            max_file_bytes: 64 * 1024 * 1024,
        }
    }
}

/// Check the full entry list without accessing the filesystem.
pub fn check_entries(
    entries: &[Entry],
    policy: NamePolicy,
    limits: Limits,
) -> Result<(), StoreError> {
    if entries.len() > limits.max_entries {
        return Err(StoreError::new(
            format!(
                "package exceeds the limit of {} entries",
                limits.max_entries
            ),
            format!("the package contains {} entries", entries.len()),
            "reduce the package entry count or raise Limits::max_entries when calling the store",
        ));
    }
    let windows = cfg!(windows) || policy == NamePolicy::Strict;
    let mut total = 0;
    let mut paths = HashMap::new();
    let mut folded = HashMap::new();
    for entry in entries {
        let path = entry.path.as_str();
        check_path(path, windows)?;
        if paths.insert(path.as_bytes(), entry).is_some() {
            return Err(invalid_path(path, "duplicate path"));
        }
        for prefix in prefixes(path).chain(std::iter::once(path)) {
            let key = knacksack_index::checksum::fold_package_path(prefix);
            match folded.entry(key) {
                std::collections::hash_map::Entry::Occupied(occupied) => {
                    let original = *occupied.get();
                    if prefix != original {
                        return Err(StoreError::new(
                            format!(
                                "package paths {original} and {prefix} collide by case or Unicode form"
                            ),
                            "the names differ only by case or Unicode form",
                            "ask the package author to rename one path and publish a corrected version",
                        ));
                    }
                }
                std::collections::hash_map::Entry::Vacant(vacant) => {
                    vacant.insert(prefix);
                }
            }
        }
        let size = entry.bytes.len();
        if size > limits.max_file_bytes {
            let kind = if entry.kind == EntryKind::Symlink {
                "symlink target"
            } else {
                "file"
            };
            return Err(StoreError::new(
                format!(
                    "package {kind} {path} exceeds the size limit of {} bytes",
                    limits.max_file_bytes
                ),
                format!("the {kind} is {size} bytes"),
                "reduce the file or symlink target size, or raise Limits::max_file_bytes when calling the store",
            ));
        }
        if size > limits.max_total_bytes - total {
            return Err(StoreError::new(
                format!(
                    "package exceeds the total size limit of {} bytes at {path}",
                    limits.max_total_bytes
                ),
                format!("the package already uses {total} bytes and this entry adds {size} bytes"),
                "reduce the package size or raise Limits::max_total_bytes when calling the store",
            ));
        }
        total += size;
    }

    for entry in entries {
        for parent in prefixes(&entry.path) {
            if let Some(parent_entry) = paths.get(parent.as_bytes()) {
                return Err(occupied_parent(&entry.path, parent_entry));
            }
        }
        if entry.kind == EntryKind::Symlink {
            symlink::check_target(entry, |path| {
                Ok(paths
                    .get(path)
                    .filter(|entry| entry.kind == EntryKind::Symlink)
                    .map(|entry| entry.bytes.as_slice().into()))
            })?;
        }
    }
    Ok(())
}

pub(super) fn checksum_error(error: ChecksumError, entries: &[Entry]) -> StoreError {
    use ChecksumError::*;
    match error {
        EmptyPath => invalid_path("", "empty segment"),
        AbsolutePath(path) => invalid_path(&path, "absolute path"),
        DotSegment(path) => invalid_path(&path, "'.' segment"),
        DotDotSegment(path) => invalid_path(&path, "'..' segment"),
        EmptySegment(path) => invalid_path(&path, "empty segment"),
        Backslash(path) => invalid_path(&path, "backslash"),
        GitSegment(path) => invalid_path(&path, "'.git' segment"),
        Nul(path) => invalid_path(&path, "NUL byte"),
        DuplicatePath(path) => invalid_path(&path, "duplicate path"),
        DirectoryPrefix { parent, child } => entries
            .iter()
            .find(|entry| entry.path == parent)
            .map_or_else(
                || {
                    StoreError::new(
                        format!("package path {child} has an occupied parent {parent}"),
                        "a package entry needs a directory at the same path",
                        PACKAGE_HELP,
                    )
                },
                |entry| occupied_parent(&child, entry),
            ),
        InvalidDigest => StoreError::new(
            "invalid package checksum",
            error.to_string(),
            "run `ks lock` to regenerate the package checksum",
        ),
    }
}

fn prefixes(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/')
        .map(|(separator, _)| &path[..separator])
}

fn occupied_parent(child: &str, parent: &Entry) -> StoreError {
    let path = &parent.path;
    let kind = if parent.kind == EntryKind::Symlink {
        "symlink"
    } else {
        "file"
    };
    StoreError::new(
        format!("package path {child} is inside {kind} {path}"),
        format!("{path} must be a directory to contain {child}"),
        PACKAGE_HELP,
    )
}

fn invalid_path(path: &str, rule: &str) -> StoreError {
    StoreError::new(
        format!("invalid package path {path} ({rule})"),
        format!("the path contains a disallowed {rule}"),
        PACKAGE_HELP,
    )
}

fn check_path(path: &str, windows: bool) -> Result<(), StoreError> {
    if starts_at_root(path.as_bytes()) {
        return Err(invalid_path(path, "absolute path"));
    }
    for segment in path.split('/') {
        let rule = match segment {
            "" => "empty segment",
            "." => "'.' segment",
            ".." => "'..' segment",
            _ if segment.eq_ignore_ascii_case(".git") => "'.git' segment",
            _ if segment.contains('\\') => "backslash",
            _ if segment.contains('\0') => "NUL byte",
            _ if windows => {
                let Some(rule) = windows_rule(segment) else {
                    continue;
                };
                rule
            }
            _ => continue,
        };
        return Err(invalid_path(path, rule));
    }
    Ok(())
}

fn starts_at_root(path: &[u8]) -> bool {
    matches!(path, [b'/', ..] | [b'a'..=b'z' | b'A'..=b'Z', b':', b'/', ..])
}

fn windows_rule(segment: &str) -> Option<&'static str> {
    let lower = segment.to_ascii_lowercase();
    let stem = lower
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ');
    if matches!(stem, "con" | "prn" | "aux" | "nul" | "conin$" | "conout$")
        || stem
            .strip_prefix("com")
            .or_else(|| stem.strip_prefix("lpt"))
            .is_some_and(|suffix| {
                matches!(
                    suffix,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
    {
        Some("Windows reserved device name")
    } else if segment.ends_with(['.', ' ']) {
        Some("Windows trailing dot or space")
    } else if segment.contains(':') {
        Some("Windows colon")
    } else if segment
        .bytes()
        .any(|byte| matches!(byte, 1..=31 | b'<' | b'>' | b'"' | b'|' | b'?' | b'*'))
    {
        Some("Windows forbidden character")
    } else if lower == "git~1" {
        Some("Windows short name for '.git'")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_loader_paths_that_collide_under_simple_case_folding() {
        let entries = ["hooks/hooks.json", "hooks/hookſ.json"].map(|path| Entry {
            path: path.into(),
            kind: EntryKind::File,
            bytes: b"{}".to_vec(),
        });
        let error = check_entries(&entries, NamePolicy::Host, Limits::default()).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("collide by case or Unicode form")
        );
    }
}
