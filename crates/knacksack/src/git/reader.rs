//! Read package entries directly from a cached Git commit.

use std::collections::BTreeSet;
use std::fmt;
use std::io::{BufRead, BufReader, Read, Write};

use super::{CacheRepo, Commit, GitError};
use crate::checksum::{Entry, EntryKind};
use crate::source::{SourceError, normalize_subdir};
use crate::{ExitCode, output::diagnostic::Diagnostic};

#[derive(Clone, Debug, Eq, PartialEq)]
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

#[derive(Debug)]
pub enum ReadError {
    Git(GitError),
    InvalidSubdir(SourceError),
    MissingSubdir {
        subdir: String,
        available: Vec<String>,
    },
    NonUtf8Path,
    Submodule(String),
    UnsupportedMode {
        path: String,
        mode: String,
    },
    Limit {
        path: String,
        name: &'static str,
        max: usize,
    },
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Git(error) => write!(f, "{error}"),
            Self::InvalidSubdir(error) => write!(f, "{error}"),
            Self::MissingSubdir { subdir, .. } => {
                write!(f, "directory {subdir:?} is missing from the Git commit")
            }
            Self::NonUtf8Path => {
                f.write_str("the Git tree contains a path that is not valid UTF-8")
            }
            Self::Submodule(path) => {
                write!(f, "Git submodule {path:?} cannot be included in a package")
            }
            Self::UnsupportedMode { path, mode } => {
                write!(f, "Git tree entry {path:?} has unsupported mode {mode:?}")
            }
            Self::Limit { path, name, max } => write!(
                f,
                "Git tree entry {path:?} exceeds the {name} limit of {max}"
            ),
        }
    }
}

impl std::error::Error for ReadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Git(error) => Some(error),
            Self::InvalidSubdir(error) => Some(error),
            _ => None,
        }
    }
}

impl From<GitError> for ReadError {
    fn from(error: GitError) -> Self {
        Self::Git(error)
    }
}

impl From<ReadError> for Diagnostic {
    fn from(error: ReadError) -> Self {
        match error {
            ReadError::Git(inner) => inner.into(),
            ReadError::InvalidSubdir(inner) => inner.into(),
            ReadError::MissingSubdir { ref available, .. } => {
                let diagnostic = Self::new(error.to_string(), ExitCode::Failure);
                if available.is_empty() {
                    diagnostic.cause("the commit has no top-level directories")
                } else {
                    let names = available
                        .iter()
                        .map(|name| format!("{name:?}"))
                        .collect::<Vec<_>>();
                    diagnostic.cause(format!(
                        "available top-level directories are {}",
                        names.join(", ")
                    ))
                }
            }
            _ => Self::new(error.to_string(), ExitCode::Failure),
        }
    }
}

struct Blob {
    path: String,
    oid: Commit,
    kind: EntryKind,
    size: usize,
}

/// The Git index and working tree play no part in reading a commit.
pub fn read_entries(
    repo: &CacheRepo,
    commit: &Commit,
    subdir: Option<&str>,
    limits: &Limits,
) -> Result<Vec<Entry>, ReadError> {
    let subdir = subdir
        .map(normalize_subdir)
        .transpose()
        .map_err(ReadError::InvalidSubdir)?;
    let tree = repo.git.run(
        Some(repo.path()),
        &[
            "ls-tree",
            "-r",
            "-t",
            "-l",
            "-z",
            "--full-tree",
            commit.as_str(),
            "--",
        ],
        false,
    )?;
    let blobs = select_blobs(&tree, subdir.as_deref(), limits)?;
    if blobs.is_empty() {
        return Ok(Vec::new());
    }
    let mut requests = Vec::with_capacity(blobs.len() * 41);
    for blob in &blobs {
        writeln!(requests, "{}", blob.oid).expect("writing to Vec cannot fail");
    }
    Ok(repo.git.batch(repo.path(), requests, move |stdout| {
        read_blobs(BufReader::new(stdout), blobs)
    })?)
}

fn select_blobs(
    tree: &[u8],
    subdir: Option<&str>,
    limits: &Limits,
) -> Result<Vec<Blob>, ReadError> {
    let mut available = BTreeSet::new();
    let mut found = subdir.is_none();
    let prefix = subdir.map(|path| format!("{path}/"));
    let mut blobs = Vec::new();
    let mut total = 0usize;
    let rows = if tree.is_empty() {
        tree
    } else {
        tree.strip_suffix(&[0])
            .ok_or(GitError::InvalidOutput("unterminated ls-tree record"))?
    };
    for row in rows.split(|&byte| byte == 0).filter(|row| !row.is_empty()) {
        let tab = row
            .iter()
            .position(|&byte| byte == b'\t')
            .ok_or(GitError::InvalidOutput("missing ls-tree tab"))?;
        let (metadata, path) = (&row[..tab], &row[tab + 1..]);
        let is_tree = metadata.starts_with(b"040000 tree ");
        if is_tree && !path.contains(&b'/') {
            available.insert(String::from_utf8_lossy(path).into_owned());
        }
        let relative = if let (Some(subdir), Some(prefix)) = (subdir, prefix.as_ref()) {
            if path == subdir.as_bytes() {
                if is_tree {
                    found = true;
                    continue;
                }
                if metadata.starts_with(b"160000 ") {
                    return Err(ReadError::Submodule(subdir.to_owned()));
                }
            }
            let Some(relative) = path.strip_prefix(prefix.as_bytes()) else {
                continue;
            };
            relative
        } else {
            path
        };
        let path = std::str::from_utf8(relative).map_err(|_| ReadError::NonUtf8Path)?;
        if is_tree {
            continue;
        }
        let blob = parse_blob(metadata, path)?;
        check_limit(
            path,
            "entry count",
            blobs.len().saturating_add(1),
            limits.max_entries,
        )?;
        check_limit(path, "file byte", blob.size, limits.max_file_bytes)?;
        total = total
            .checked_add(blob.size)
            .ok_or_else(|| ReadError::Limit {
                path: path.to_owned(),
                name: "total byte",
                max: limits.max_total_bytes,
            })?;
        check_limit(path, "total byte", total, limits.max_total_bytes)?;
        blobs.push(blob);
    }

    if !found {
        return Err(ReadError::MissingSubdir {
            subdir: subdir
                .expect("only a specified directory might be missing")
                .to_owned(),
            available: available.into_iter().collect(),
        });
    }
    Ok(blobs)
}

fn parse_blob(metadata: &[u8], path: &str) -> Result<Blob, ReadError> {
    let invalid = GitError::InvalidOutput("invalid ls-tree metadata");
    let fields = std::str::from_utf8(metadata)
        .map_err(|_| GitError::InvalidOutput("non-ASCII ls-tree metadata"))?;
    let mut fields = fields.split_ascii_whitespace();
    let mode = fields
        .next()
        .ok_or(GitError::InvalidOutput("missing ls-tree mode"))?;
    let kind = match mode {
        "100644" => EntryKind::File,
        "100755" => EntryKind::Executable,
        "120000" => EntryKind::Symlink,
        "160000" => return Err(ReadError::Submodule(path.to_owned())),
        mode => {
            return Err(ReadError::UnsupportedMode {
                path: path.to_owned(),
                mode: mode.to_owned(),
            });
        }
    };
    if fields.next() != Some("blob") {
        return Err(invalid.into());
    }
    let oid = fields
        .next()
        .and_then(|oid| oid.parse().ok())
        .ok_or(GitError::InvalidOutput("missing blob object ID"))?;
    let size = fields
        .next()
        .and_then(|size| size.parse().ok())
        .ok_or(GitError::InvalidOutput("missing blob size"))?;
    if fields.next().is_some() {
        return Err(invalid.into());
    }
    Ok(Blob {
        path: path.to_owned(),
        oid,
        kind,
        size,
    })
}

fn check_limit(path: &str, name: &'static str, value: usize, max: usize) -> Result<(), ReadError> {
    if value > max {
        return Err(ReadError::Limit {
            path: path.to_owned(),
            name,
            max,
        });
    }
    Ok(())
}

fn read_blobs(mut stream: impl BufRead, blobs: Vec<Blob>) -> Result<Vec<Entry>, GitError> {
    let mut entries = Vec::with_capacity(blobs.len());
    let mut header = Vec::with_capacity(80);
    for blob in blobs {
        header.clear();
        stream.by_ref().take(128).read_until(b'\n', &mut header)?;
        let expected = format!("{} blob {}\n", blob.oid, blob.size);
        if header != expected.as_bytes() {
            return Err(GitError::InvalidOutput(
                "cat-file returned an unexpected blob or size",
            ));
        }
        let mut bytes = vec![0; blob.size];
        stream.read_exact(&mut bytes)?;
        let mut separator = [0];
        stream.read_exact(&mut separator)?;
        if &separator != b"\n" {
            return Err(GitError::InvalidOutput("missing cat-file blob separator"));
        }
        entries.push(Entry {
            path: blob.path,
            kind: blob.kind,
            bytes,
        });
    }
    if !stream.fill_buf()?.is_empty() {
        return Err(GitError::InvalidOutput(
            "unexpected cat-file data after the requested blobs",
        ));
    }
    Ok(entries)
}
