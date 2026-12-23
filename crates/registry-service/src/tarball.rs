use std::{
    collections::{HashMap, hash_map::Entry as MapEntry},
    fmt,
    io::{self, Read},
};

use flate2::read::MultiGzDecoder;
use knacksack_index::{
    checksum::{Entry, EntryKind},
    source::normalize_subdir,
};
use tar::Archive;

pub use crate::config::TarballLimits;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TarballErrorKind {
    CompressedSize,
    InflatedSize,
    EntryCount,
    NameLength,
    Depth,
    Path,
    DuplicatePath,
    EntryType,
    Symlink,
    Archive,
}

#[derive(Debug)]
pub struct TarballError {
    kind: TarballErrorKind,
    detail: String,
}

impl TarballError {
    fn new(kind: TarballErrorKind, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: detail.into(),
        }
    }

    pub fn kind(&self) -> TarballErrorKind {
        self.kind
    }
}

impl fmt::Display for TarballError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.detail)
    }
}

impl std::error::Error for TarballError {}

impl From<io::Error> for TarballError {
    fn from(error: io::Error) -> Self {
        Self::new(TarballErrorKind::Archive, error.to_string())
    }
}

pub fn read_tarball(
    gz_bytes: &[u8],
    subdir: Option<&str>,
    limits: &TarballLimits,
) -> Result<Vec<Entry>, TarballError> {
    if gz_bytes.len() > limits.max_tarball_bytes {
        return Err(TarballError::new(
            TarballErrorKind::CompressedSize,
            "compressed archive exceeds its byte limit",
        ));
    }
    let subdir = subdir
        .map(normalize_subdir)
        .transpose()
        .map_err(|error| TarballError::new(TarballErrorKind::Path, error.to_string()))?;

    // Read one extra byte to distinguish the exact limit from an oversized stream.
    let mut reader =
        MultiGzDecoder::new(gz_bytes).take(limits.max_inflated_bytes.saturating_add(1));
    let result = read_entries(&mut reader, subdir.as_deref(), limits);
    if reader.limit() == 0 && limits.max_inflated_bytes < u64::MAX {
        return Err(TarballError::new(
            TarballErrorKind::InflatedSize,
            "inflated archive exceeds its byte limit",
        ));
    }
    result
}

fn read_entries(
    reader: &mut impl Read,
    subdir: Option<&str>,
    limits: &TarballLimits,
) -> Result<Vec<Entry>, TarballError> {
    let mut archive = Archive::new(reader);
    let mut entries = Vec::new();
    let mut root = None;
    let mut paths = HashMap::new();
    for (index, entry) in archive.entries()?.enumerate() {
        if index >= limits.max_entries {
            return Err(TarballError::new(
                TarballErrorKind::EntryCount,
                "archive contains too many entries",
            ));
        }
        let mut entry = entry?;
        let kind = entry.header().entry_type();
        // git archive writes a global PAX comment containing the commit ID.
        if kind.is_pax_global_extensions() {
            continue;
        }
        if !(kind.is_file() || kind.is_dir() || kind.is_symlink()) {
            return Err(TarballError::new(
                TarballErrorKind::EntryType,
                format!(
                    "unsupported archive entry type for {:?}",
                    entry.path_bytes()
                ),
            ));
        }

        let raw_path = entry.path_bytes();
        let path = archive_path(&raw_path, kind.is_dir(), limits)?;
        let (top, relative) = path.split_once('/').unwrap_or((path, ""));
        if root.get_or_insert_with(|| top.to_owned()) != top
            || (relative.is_empty() && !kind.is_dir())
        {
            return Err(TarballError::new(
                TarballErrorKind::Path,
                "archive entries must share a single top-level directory",
            ));
        }
        record_path(&mut paths, path, kind.is_dir())?;

        let selected = match subdir {
            Some(folder) => relative
                .strip_prefix(folder)
                .and_then(|suffix| suffix.strip_prefix('/')),
            None => Some(relative),
        };
        if kind.is_symlink() {
            let link = entry.link_name_bytes().unwrap_or_default();
            let target = std::str::from_utf8(&link).ok();
            if !target.is_some_and(|target| in_package(selected.unwrap_or(relative), target)) {
                return Err(TarballError::new(
                    TarballErrorKind::Symlink,
                    format!("symlink {path:?} must stay inside its package"),
                ));
            }
            if let Some(path) = selected {
                entries.push(Entry {
                    path: path.into(),
                    kind: EntryKind::Symlink,
                    bytes: link.into_owned(),
                });
            }
        } else if kind.is_file()
            && let Some(path) = selected
        {
            let path = path.to_owned();
            let kind = if entry.header().mode()? & 0o100 != 0 {
                EntryKind::Executable
            } else {
                EntryKind::File
            };
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes)?;
            if bytes.len() as u64 != entry.size() {
                return Err(TarballError::new(
                    TarballErrorKind::Archive,
                    format!("truncated archive entry {path:?}"),
                ));
            }
            entries.push(Entry { path, kind, bytes });
        }
    }

    // The tar reader stops at the first zero block. Consume padding and verify
    // the gzip trailer, counting all remaining bytes against the same limit.
    let reader = archive.into_inner();
    let mut padding = [0; 8192];
    loop {
        let count = reader.read(&mut padding)?;
        if count == 0 {
            break;
        }
        if padding[..count].iter().any(|&byte| byte != 0) {
            return Err(TarballError::new(
                TarballErrorKind::Archive,
                "unexpected data after the tar terminator",
            ));
        }
    }
    Ok(entries)
}

fn archive_path<'a>(
    bytes: &'a [u8],
    directory: bool,
    limits: &TarballLimits,
) -> Result<&'a str, TarballError> {
    let path = std::str::from_utf8(bytes)
        .map_err(|_| TarballError::new(TarballErrorKind::Path, "archive path is not UTF-8"))?;
    let path = if directory {
        path.strip_suffix('/').unwrap_or(path)
    } else {
        path
    };
    if path.len() > limits.max_name_bytes {
        return Err(TarballError::new(
            TarballErrorKind::NameLength,
            format!("archive path exceeds {} bytes", limits.max_name_bytes),
        ));
    }
    if path.contains(['\\', '\0'])
        || path
            .split('/')
            .any(|part| matches!(part, "" | "." | "..") || forbidden_component(part))
    {
        return Err(TarballError::new(
            TarballErrorKind::Path,
            format!("invalid archive path {path:?}"),
        ));
    }
    // Count the package path depth after dropping the archive wrapper.
    if path.bytes().filter(|&byte| byte == b'/').count() > limits.max_depth {
        return Err(TarballError::new(
            TarballErrorKind::Depth,
            format!("archive path {path:?} is too deep"),
        ));
    }
    Ok(path)
}

fn forbidden_component(part: &str) -> bool {
    part.eq_ignore_ascii_case(".git")
        || matches!(part.as_bytes(), [drive, b':', ..] if drive.is_ascii_alphabetic())
}

struct PathRecord {
    spelling: String,
    directory: bool,
    explicit: bool,
}

fn record_path(
    paths: &mut HashMap<String, PathRecord>,
    path: &str,
    directory: bool,
) -> Result<(), TarballError> {
    for end in path
        .match_indices('/')
        .map(|(offset, _)| offset)
        .chain([path.len()])
    {
        let prefix = &path[..end];
        let explicit = end == path.len();
        let dir = !explicit || directory;
        // Uppercase expansions also catch aliases such as "straße" and "STRASSE".
        match paths.entry(prefix.to_lowercase().to_uppercase()) {
            MapEntry::Vacant(slot) => {
                slot.insert(PathRecord {
                    spelling: prefix.into(),
                    directory: dir,
                    explicit,
                });
            }
            MapEntry::Occupied(mut slot) => {
                let prior = slot.get_mut();
                if prior.spelling != prefix
                    || prior.directory != dir
                    || (prior.explicit && explicit)
                {
                    return Err(TarballError::new(
                        TarballErrorKind::DuplicatePath,
                        format!("archive path {path:?} conflicts with {:?}", prior.spelling),
                    ));
                }
                prior.explicit |= explicit;
            }
        }
    }
    Ok(())
}

fn in_package(link_path: &str, target: &str) -> bool {
    if target.is_empty() || target.starts_with('/') || target.contains(['\\', '\0']) {
        return false;
    }
    let mut depth = link_path.bytes().filter(|&byte| byte == b'/').count();
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." if depth == 0 => return false,
            ".." => depth -= 1,
            _ if forbidden_component(part) => return false,
            _ => depth += 1,
        }
    }
    true
}

#[cfg(test)]
mod tests;
