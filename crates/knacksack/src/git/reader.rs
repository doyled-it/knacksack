//! Read package entries directly from a cached Git commit.

use std::fmt;
use std::io::{BufRead, BufReader, Read, Write};

use sha2::{Digest, Sha256};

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
    SubdirIsFile(String),
    MissingSubdir {
        subdir: String,
        available: Vec<String>,
    },
    NonUtf8Path(String),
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
            Self::SubdirIsFile(subdir) => write!(f, "subdir {subdir:?} is a file, not a directory"),
            Self::MissingSubdir { subdir, .. } => {
                write!(f, "directory {subdir:?} is missing from the Git commit")
            }
            Self::NonUtf8Path(path) => {
                write!(f, "Git tree path {path:?} is not valid UTF-8")
            }
            Self::Submodule(path) => {
                write!(f, "Git submodules are not supported: {path:?}")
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
        let diagnostic = Self::new(error.to_string(), ExitCode::Failure);
        let (cause, help) = match error {
            ReadError::Git(inner) => return inner.into(),
            ReadError::InvalidSubdir(inner) => return inner.into(),
            ReadError::SubdirIsFile(_) => (
                "the selected path in the commit points to a Git blob",
                "set subdir to a directory or remove it to use the repository root".into(),
            ),
            ReadError::MissingSubdir { available, .. } => {
                let cause = "the selected commit does not contain the requested directory";
                let help = if available.is_empty() {
                    "remove subdir to use the repository root, which has no top-level directories"
                        .into()
                } else {
                    let names = available
                        .iter()
                        .map(|name| format!("{name:?}"))
                        .collect::<Vec<_>>();
                    format!(
                        "correct subdir using one of these top-level directories, or remove subdir to use the root: {}",
                        names.join(", ")
                    )
                };
                (cause, help)
            }
            ReadError::NonUtf8Path(_) => (
                "package paths must be valid UTF-8",
                "rename the path in the repository or select a subdir that excludes it".into(),
            ),
            ReadError::Submodule(_) => (
                "the tree entry points to a commit in a separate repository",
                "include the files directly or select a subdir that excludes the submodule".into(),
            ),
            ReadError::UnsupportedMode { .. } => (
                "packages only support regular files, executables, and symlinks",
                "remove the tree entry or replace it with a supported file type".into(),
            ),
            ReadError::Limit { name, max, .. } => (
                "the selected package tree exceeds its configured size limits",
                format!(
                    "select a smaller subdir or raise the {name} limit above {max} in the supplied Limits"
                ),
            ),
        };
        diagnostic.cause(cause).help(help)
    }
}

pub(crate) struct Blob {
    pub(crate) path: String,
    oid: Commit,
    pub(crate) kind: EntryKind,
    pub(crate) size: usize,
}

/// The Git index and working tree play no part in reading a commit.
pub fn read_entries(
    repo: &CacheRepo,
    commit: &Commit,
    subdir: Option<&str>,
    limits: &Limits,
) -> Result<Vec<Entry>, ReadError> {
    let blobs = list_blobs(repo, commit, subdir, limits)?;
    read_blobs(repo, blobs, |blob, bytes| Entry {
        path: blob.path,
        kind: blob.kind,
        bytes,
    })
}

pub(crate) fn list_blobs(
    repo: &CacheRepo,
    commit: &Commit,
    subdir: Option<&str>,
    limits: &Limits,
) -> Result<Vec<Blob>, ReadError> {
    let subdir = subdir
        .map(normalize_subdir)
        .transpose()
        .map_err(ReadError::InvalidSubdir)?;
    let treeish = subdir
        .as_ref()
        .map_or_else(|| commit.to_string(), |subdir| format!("{commit}:{subdir}"));
    // Allow for the record that exceeds the entry budget and for long paths.
    let cap = limits.max_entries.saturating_add(1).saturating_mul(8192);
    let listing = repo
        .git
        .run_tree(
            repo.path(),
            &["ls-tree", "-r", "-l", "-z", "--full-tree", &treeish, "--"],
            cap,
            limits.max_entries,
        )
        .map_err(|error| repo.classify_read_error(error, subdir.is_none()));
    let tree = match listing {
        Err(error @ GitError::CommandFailed { .. }) if subdir.is_some() => {
            let subdir = subdir.unwrap();
            return Err(subdir_error(repo, commit, subdir, error)?);
        }
        result => result?,
    };
    select_blobs(&tree, limits).map_err(|error| match error {
        ReadError::Git(error) => repo.classify_read_error(error, true).into(),
        other => other,
    })
}

pub(crate) fn blob_fingerprints(
    repo: &CacheRepo,
    blobs: Vec<Blob>,
) -> Result<Vec<[u8; 32]>, ReadError> {
    read_blobs(repo, blobs, |_, bytes| Sha256::digest(bytes).into())
}

fn read_blobs<T: Send + 'static>(
    repo: &CacheRepo,
    blobs: Vec<Blob>,
    map: impl Fn(Blob, Vec<u8>) -> T + Send + 'static,
) -> Result<Vec<T>, ReadError> {
    if blobs.is_empty() {
        return Ok(Vec::new());
    }
    let mut requests = Vec::with_capacity(blobs.len() * 41);
    for blob in &blobs {
        writeln!(requests, "{}", blob.oid).expect("writing to Vec cannot fail");
    }
    Ok(repo
        .git
        .batch(repo.path(), requests, move |stdout| {
            read_batch(stdout, blobs, map)
        })
        .map_err(|error| repo.classify_read_error(error, true))?)
}

fn subdir_error(
    repo: &CacheRepo,
    commit: &Commit,
    subdir: String,
    original: GitError,
) -> Result<ReadError, GitError> {
    let pathspec = format!(":(top,literal){subdir}");
    let object = repo
        .git
        .run(
            repo.path(),
            &[
                "ls-tree",
                "-z",
                "--full-tree",
                commit.as_str(),
                "--",
                &pathspec,
            ],
            false,
        )
        .map_err(|error| repo.classify_read_error(error, true))?;
    if object.starts_with(b"160000 ") {
        return Ok(ReadError::Submodule(subdir));
    }
    if object.starts_with(b"040000 ") {
        return Ok(repo.classify_read_error(original, true).into());
    }
    if !object.is_empty() {
        return Ok(ReadError::SubdirIsFile(subdir));
    }
    let dirs = repo
        .git
        .run(
            repo.path(),
            &["ls-tree", "-d", "-z", "--full-tree", commit.as_str(), "--"],
            false,
        )
        .map_err(|error| repo.classify_read_error(error, true))?;
    let available = tree_rows(&dirs)?
        .filter_map(|row| row.ok())
        .filter(|(metadata, _)| metadata.starts_with(b"040000 "))
        .map(|(_, path)| String::from_utf8_lossy(path).into_owned())
        .collect();
    Ok(ReadError::MissingSubdir { subdir, available })
}

type TreeRow<'a> = (&'a [u8], &'a [u8]);

fn tree_rows(tree: &[u8]) -> Result<impl Iterator<Item = Result<TreeRow<'_>, GitError>>, GitError> {
    let rows = if tree.is_empty() {
        tree
    } else {
        tree.strip_suffix(&[0])
            .ok_or(GitError::InvalidOutput("unterminated ls-tree record"))?
    };
    Ok(rows
        .split(|&byte| byte == 0)
        .filter(|row| !row.is_empty())
        .map(|row| {
            let tab = row
                .iter()
                .position(|&byte| byte == b'\t')
                .ok_or(GitError::InvalidOutput("missing ls-tree tab"))?;
            Ok((&row[..tab], &row[tab + 1..]))
        }))
}

fn select_blobs(tree: &[u8], limits: &Limits) -> Result<Vec<Blob>, ReadError> {
    let mut blobs = Vec::new();
    let mut total = 0usize;
    for row in tree_rows(tree)? {
        let (metadata, path) = row?;
        let path = std::str::from_utf8(path)
            .map_err(|_| ReadError::NonUtf8Path(String::from_utf8_lossy(path).into_owned()))?;
        check_limit(
            path,
            "entry count",
            blobs.len().saturating_add(1),
            limits.max_entries,
        )?;
        let blob = parse_blob(metadata, path)?;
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
        .ok_or(GitError::InvalidOutput("missing blob size"))?;
    if matches!(size, "-" | "BAD") {
        return Err(GitError::InvalidOutput("missing cached blob").into());
    }
    let size = size
        .parse()
        .ok()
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

fn read_batch<T>(
    stream: &mut BufReader<impl Read>,
    blobs: Vec<Blob>,
    map: impl Fn(Blob, Vec<u8>) -> T,
) -> Result<Vec<T>, GitError> {
    let mut entries = Vec::with_capacity(blobs.len());
    let mut header = Vec::with_capacity(80);
    for blob in blobs {
        let bytes = read_batch_blob(stream, &blob.oid, blob.size, &mut header)?;
        entries.push(map(blob, bytes));
    }
    if !stream.buffer().is_empty() {
        return Err(GitError::InvalidOutput(
            "unexpected cat-file data after the requested blobs",
        ));
    }
    Ok(entries)
}

pub(super) fn read_batch_blob(
    stream: &mut BufReader<impl Read>,
    oid: &Commit,
    size: usize,
    header: &mut Vec<u8>,
) -> Result<Vec<u8>, GitError> {
    header.clear();
    stream.by_ref().take(128).read_until(b'\n', header)?;
    if header.ends_with(b" missing\n") {
        return Err(GitError::InvalidOutput("missing cached blob"));
    }
    let expected = format!("{oid} blob {size}\n");
    if *header != expected.as_bytes() {
        return Err(GitError::InvalidOutput(
            "cat-file returned an unexpected blob or size",
        ));
    }
    let mut bytes = vec![0; size];
    stream.read_exact(&mut bytes)?;
    let mut separator = [0];
    stream.read_exact(&mut separator)?;
    if &separator != b"\n" {
        return Err(GitError::InvalidOutput("missing cat-file blob separator"));
    }
    Ok(bytes)
}
