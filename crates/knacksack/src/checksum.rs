//! Content checksum of a package tree. Format: docs/checksum.md.

use std::fmt;
use std::fs;
use std::io;
use std::path::Path;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::ExitCode;
use crate::output::diagnostic::Diagnostic;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EntryKind {
    File,
    Executable,
    Symlink,
}

impl EntryKind {
    fn tag(self) -> u8 {
        match self {
            Self::File => b'f',
            Self::Executable => b'x',
            Self::Symlink => b'l',
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    pub path: String,
    pub kind: EntryKind,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Domain {
    Tree,
    Exec,
}

impl Domain {
    fn tag(self) -> &'static [u8] {
        match self {
            Self::Tree => b"knacksack-tree-v1\0",
            Self::Exec => b"knacksack-exec-v1\0",
        }
    }
}

/// A SHA-256 checksum in its canonical text form.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct Checksum(String);

impl fmt::Display for Checksum {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for Checksum {
    type Err = ChecksumError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::try_from(value.to_owned())
    }
}

impl TryFrom<String> for Checksum {
    type Error = ChecksumError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        let valid = value.strip_prefix("sha256:").is_some_and(|hex| {
            hex.len() == 64
                && hex
                    .bytes()
                    .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        });
        if !valid {
            return Err(ChecksumError::InvalidDigest);
        }
        Ok(Self(value))
    }
}

#[derive(Debug, Eq, PartialEq)]
pub enum ChecksumError {
    InvalidPath { path: String, reason: &'static str },
    DuplicatePath(String),
    DirectoryPrefix { parent: String, child: String },
    InvalidDigest,
}

impl fmt::Display for ChecksumError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPath { path, reason } => write!(f, "invalid path {path:?} ({reason})"),
            Self::DuplicatePath(path) => write!(f, "duplicate path {path:?}"),
            Self::DirectoryPrefix { parent, child } => {
                write!(f, "path {parent:?} is a directory prefix of {child:?}")
            }
            Self::InvalidDigest => {
                f.write_str("expected sha256: followed by 64 lowercase hex digits")
            }
        }
    }
}

impl std::error::Error for ChecksumError {}

impl From<ChecksumError> for Diagnostic {
    fn from(error: ChecksumError) -> Self {
        let headline = match error {
            ChecksumError::InvalidDigest => "invalid checksum",
            _ => "cannot checksum package entries",
        };
        Self::new(headline, ExitCode::Failure).cause(error.to_string())
    }
}

/// Hash the framed entries in lexicographic UTF-8 path order.
pub fn checksum(domain: Domain, entries: &[Entry]) -> Result<Checksum, ChecksumError> {
    let mut sorted: Vec<_> = entries.iter().collect();
    sorted.sort_unstable_by_key(|entry| entry.path.as_bytes());

    let mut hasher = Sha256::new();
    hasher.update(domain.tag());
    let mut previous = None;
    for entry in &sorted {
        let path = entry.path.as_str();
        if let Some(reason) = invalid_path_reason(path) {
            return Err(ChecksumError::InvalidPath {
                path: path.into(),
                reason,
            });
        }
        if previous == Some(path) {
            return Err(ChecksumError::DuplicatePath(path.into()));
        }
        previous = Some(path);
        for (i, _) in path.match_indices('/') {
            let parent = &path.as_bytes()[..i];
            if sorted
                .binary_search_by_key(&parent, |entry| entry.path.as_bytes())
                .is_ok()
            {
                return Err(ChecksumError::DirectoryPrefix {
                    parent: path[..i].into(),
                    child: path.into(),
                });
            }
        }

        hasher.update([entry.kind.tag()]);
        for field in [path.as_bytes(), entry.bytes.as_slice()] {
            hasher.update((field.len() as u64).to_be_bytes());
            hasher.update(field);
        }
    }
    Ok(Checksum(format!("sha256:{:x}", hasher.finalize())))
}

fn invalid_path_reason(path: &str) -> Option<&'static str> {
    match path.as_bytes() {
        [] => return Some("empty path"),
        [b'/', ..] | [b'a'..=b'z' | b'A'..=b'Z', b':', b'/', ..] => {
            return Some("absolute path");
        }
        _ => {}
    }
    if path.contains('\\') {
        return Some("backslash");
    }
    if path.contains('\0') {
        return Some("NUL byte");
    }
    path.split('/').find_map(|segment| match segment {
        "" => Some("empty segment"),
        "." => Some("'.' segment"),
        ".." => Some("'..' segment"),
        ".git" => Some("'.git' segment"),
        _ => None,
    })
}

/// Read a local tree for fixtures or path dependencies.
///
/// Skip `.git` entries at any depth. Read symlink targets without following
/// them. Only Unix directory readers report executable files.
pub fn entries_from_dir(root: &Path) -> io::Result<Vec<Entry>> {
    let mut entries = Vec::new();
    let mut directories = vec![(root.to_path_buf(), String::new())];
    while let Some((directory, prefix)) = directories.pop() {
        for child in fs::read_dir(directory)? {
            let child = child?;
            let name = child.file_name().into_string().map_err(|name| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("non-UTF-8 name {name:?}"),
                )
            })?;
            if name == ".git" {
                continue;
            }
            let path = format!("{prefix}{name}");
            let kind = child.file_type()?;
            let disk_path = child.path();
            if kind.is_dir() {
                directories.push((disk_path, format!("{path}/")));
                continue;
            }
            let (kind, bytes) = if kind.is_symlink() {
                let target = fs::read_link(disk_path)?;
                (
                    EntryKind::Symlink,
                    target.as_os_str().as_encoded_bytes().to_vec(),
                )
            } else if kind.is_file() {
                (file_kind(&child)?, fs::read(disk_path)?)
            } else {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("unsupported file type at {path:?}"),
                ));
            };
            entries.push(Entry { path, kind, bytes });
        }
    }
    Ok(entries)
}

fn file_kind(entry: &fs::DirEntry) -> io::Result<EntryKind> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if entry.metadata()?.permissions().mode() & 0o111 != 0 {
            return Ok(EntryKind::Executable);
        }
    }
    #[cfg(not(unix))]
    let _ = entry;
    Ok(EntryKind::File)
}
