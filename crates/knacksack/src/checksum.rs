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
    EmptyPath,
    AbsolutePath(String),
    DotSegment(String),
    DotDotSegment(String),
    EmptySegment(String),
    Backslash(String),
    GitSegment(String),
    Nul(String),
    DuplicatePath(String),
    DirectoryPrefix { parent: String, child: String },
    InvalidDigest,
}

impl ChecksumError {
    /// The error kind used by the checksum reference vectors.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::EmptyPath => "EmptyPath",
            Self::AbsolutePath(_) => "AbsolutePath",
            Self::DotSegment(_) => "DotSegment",
            Self::DotDotSegment(_) => "DotDotSegment",
            Self::EmptySegment(_) => "EmptySegment",
            Self::Backslash(_) => "Backslash",
            Self::GitSegment(_) => "GitSegment",
            Self::Nul(_) => "Nul",
            Self::DuplicatePath(_) => "DuplicatePath",
            Self::DirectoryPrefix { .. } => "DirectoryPrefix",
            Self::InvalidDigest => "InvalidDigest",
        }
    }
}

impl fmt::Display for ChecksumError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut invalid_path = |path: &str, reason| write!(f, "invalid path {path:?} ({reason})");
        match self {
            Self::EmptyPath => invalid_path("", "empty path"),
            Self::AbsolutePath(path) => invalid_path(path, "absolute path"),
            Self::DotSegment(path) => invalid_path(path, "'.' segment"),
            Self::DotDotSegment(path) => invalid_path(path, "'..' segment"),
            Self::EmptySegment(path) => invalid_path(path, "empty segment"),
            Self::Backslash(path) => invalid_path(path, "backslash"),
            Self::GitSegment(path) => invalid_path(path, "'.git' segment"),
            Self::Nul(path) => invalid_path(path, "NUL byte"),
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
        validate_path(path)?;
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

fn validate_path(path: &str) -> Result<(), ChecksumError> {
    match path.as_bytes() {
        [] => return Err(ChecksumError::EmptyPath),
        [b'/', ..] | [b'a'..=b'z' | b'A'..=b'Z', b':', b'/', ..] => {
            return Err(ChecksumError::AbsolutePath(path.into()));
        }
        _ => {}
    }
    if path.contains('\\') {
        return Err(ChecksumError::Backslash(path.into()));
    }
    if path.contains('\0') {
        return Err(ChecksumError::Nul(path.into()));
    }
    for segment in path.split('/') {
        let error = match segment {
            "" => ChecksumError::EmptySegment(path.into()),
            "." => ChecksumError::DotSegment(path.into()),
            ".." => ChecksumError::DotDotSegment(path.into()),
            ".git" => ChecksumError::GitSegment(path.into()),
            _ => continue,
        };
        return Err(error);
    }
    Ok(())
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
        if entry.metadata()?.permissions().mode() & 0o100 != 0 {
            return Ok(EntryKind::Executable);
        }
    }
    #[cfg(not(unix))]
    let _ = entry;
    Ok(EntryKind::File)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use serde::Deserialize;

    use super::*;
    use crate::ExitCode;
    use crate::output::diagnostic::Diagnostic;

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
        let doc = fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/checksum.md"),
        )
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
    fn checksum_ignores_input_order() {
        let mut entries = [
            entry("a", EntryKind::File, b"one"),
            entry("b", EntryKind::Executable, b"two"),
            entry("z", EntryKind::Symlink, b"a"),
        ];
        let expected = checksum(Domain::Tree, &entries).unwrap();
        entries.rotate_left(1);
        entries.swap(1, 2);
        assert_eq!(checksum(Domain::Tree, &entries).unwrap(), expected);
    }

    #[test]
    fn rejects_invalid_paths_and_reports_the_cause() {
        for (path, reason) in [
            ("", "empty path"),
            ("/a", "absolute path"),
            ("C:/a", "absolute path"),
            (".", "'.' segment"),
            ("a/../b", "'..' segment"),
            ("a//b", "empty segment"),
            ("a/", "empty segment"),
            ("a\\b", "backslash"),
            (".git", "'.git' segment"),
            ("a/.git/b", "'.git' segment"),
            ("a\0b", "NUL"),
        ] {
            let error = checksum(Domain::Tree, &[entry(path, EntryKind::File, b"")]).unwrap_err();
            let message = error.to_string();
            assert!(message.contains(reason), "{path:?}: {message}");
            let diagnostic = Diagnostic::from(error);
            assert_eq!(diagnostic.code, ExitCode::Failure);
            assert_eq!(diagnostic.causes, [message]);
        }
    }

    #[test]
    fn rejects_duplicate_paths_and_directory_prefixes() {
        let digest = |paths: &[&str]| {
            let entries: Vec<_> = paths
                .iter()
                .map(|path| entry(path, EntryKind::File, b""))
                .collect();
            checksum(Domain::Tree, &entries)
        };
        assert!(
            digest(&["a", "a"])
                .unwrap_err()
                .to_string()
                .contains("duplicate")
        );
        for child in ["a/b", "a/b/c"] {
            assert_eq!(
                digest(&[child, "a.b", "a-/x", "a"]).unwrap_err(),
                ChecksumError::DirectoryPrefix {
                    parent: "a".into(),
                    child: child.into(),
                },
            );
        }
        assert!(digest(&["a", "a.b", "a-/x", "A", "ab"]).is_ok());
        assert!(digest(&["C:foo", "C:", ".Git", "a/.GIT/b"]).is_ok());
    }

    #[test]
    fn checksum_string_round_trips_through_serde() {
        let digest = checksum(Domain::Tree, &[]).unwrap();
        let string = digest.to_string();
        assert_eq!(string.parse::<Checksum>().unwrap(), digest);
        let json = serde_json::to_string(&digest).unwrap();
        assert_eq!(json, format!("\"{string}\""));
        assert_eq!(serde_json::from_str::<Checksum>(&json).unwrap(), digest);
        for invalid in [
            string.to_uppercase(),
            format!("sha256:{}", "A".repeat(64)),
            format!("sha256:{}", "g".repeat(64)),
            string[..string.len() - 1].to_owned(),
            format!("{string}0"),
            string["sha256:".len()..].to_owned(),
        ] {
            assert!(invalid.parse::<Checksum>().is_err(), "{invalid}");
            let json = serde_json::to_string(&invalid).unwrap();
            assert!(
                serde_json::from_str::<Checksum>(&json).is_err(),
                "{invalid}"
            );
        }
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
}
