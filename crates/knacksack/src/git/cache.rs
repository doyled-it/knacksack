//! Ref discovery and a locked bare Git cache per source identity.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fmt;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::thread;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use super::process::POLL;
use super::{FetchUrl, Git, GitError};
use crate::source::SourceId;

/// A SHA-1 commit ID, with an optional source ref for servers that require one.
#[derive(Clone, Debug)]
pub struct Commit {
    oid: String,
    fetch_ref: Option<String>,
}

impl Commit {
    pub fn as_str(&self) -> &str {
        &self.oid
    }

    fn with_ref(mut self, name: String) -> Self {
        self.fetch_ref = Some(name);
        self
    }
}

impl PartialEq for Commit {
    fn eq(&self, other: &Self) -> bool {
        self.oid == other.oid
    }
}

impl Eq for Commit {}

impl fmt::Display for Commit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Commit {
    type Err = GitError;

    fn from_str(oid: &str) -> Result<Self, GitError> {
        if oid.len() != 40 || !oid.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(GitError::InvalidRef(oid.to_owned()));
        }
        Ok(Self {
            oid: oid.to_ascii_lowercase(),
            fetch_ref: None,
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RefSpec {
    DefaultBranch,
    Branch(String),
    Tag(String),
    Rev(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TagRef {
    pub name: String,
    pub commit: Commit,
}

#[derive(Clone, Debug)]
pub struct CacheRepo {
    pub(super) git: Git,
    path: PathBuf,
    lock_timeout: Duration,
}

impl CacheRepo {
    pub fn new(cache: &Path, identity: &SourceId, git: Git) -> Self {
        let digest = format!("{:x}", Sha256::digest(identity.as_str().as_bytes()));
        Self {
            git,
            path: cache.join("git").join(&digest[..16]),
            lock_timeout: Duration::from_secs(120),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn with_lock_timeout(mut self, timeout: Duration) -> Self {
        self.lock_timeout = timeout;
        self
    }

    pub fn list_tags(&self, url: &FetchUrl) -> Result<Vec<TagRef>, GitError> {
        let output = self.ls_remote(url, &["--tags"], None)?;
        let mut tags = BTreeMap::new();
        for (reference, oid) in remote_refs(&output)? {
            let Some(name) = reference.strip_prefix("refs/tags/") else {
                continue;
            };
            let (name, peeled) = match name.strip_suffix("^{}") {
                Some(name) => (name, true),
                None => (name, false),
            };
            validate_ref(name)?;
            let pair: &mut (Option<Commit>, Option<Commit>) = tags.entry(name).or_default();
            if peeled {
                pair.1 = Some(oid);
            } else {
                pair.0 = Some(oid);
            }
        }
        tags.into_iter()
            .map(|(name, (direct, peeled))| {
                let commit = peeled
                    .or(direct)
                    .ok_or(GitError::InvalidOutput("missing tag object"))?;
                Ok(TagRef {
                    name: name.to_owned(),
                    commit: commit.with_ref(format!("refs/tags/{name}")),
                })
            })
            .collect()
    }

    pub fn head_of(&self, url: &FetchUrl, spec: RefSpec) -> Result<Commit, GitError> {
        let (name, options, tag): (String, &[&str], bool) = match spec {
            RefSpec::DefaultBranch => ("HEAD".into(), &["--symref"], false),
            RefSpec::Branch(name) => {
                validate_ref(&name)?;
                (format!("refs/heads/{name}"), &["--heads"], false)
            }
            RefSpec::Tag(name) => {
                validate_ref(&name)?;
                (format!("refs/tags/{name}"), &["--tags"], true)
            }
            RefSpec::Rev(oid) => return oid.parse(),
        };
        // Git only matches the peeled tag line if it is also requested.
        let peeled_name = format!("{name}^{{}}");
        let mut patterns = vec![name.as_str()];
        if tag {
            patterns.push(&peeled_name);
        }
        let output = self.ls_remote(url, options, Some(&patterns))?;
        let refs = remote_refs(&output)?;
        let commit = refs
            .get(peeled_name.as_str())
            .or_else(|| refs.get(name.as_str()))
            .cloned()
            .ok_or_else(|| GitError::RefNotFound(name.clone()))?;
        Ok(commit.with_ref(name))
    }

    pub fn ensure_commit(&self, url: &FetchUrl, commit: &Commit) -> Result<(), GitError> {
        let _lock = self.lock()?;
        if !self.path.join("HEAD").is_file() {
            self.git.run(
                Some(&self.path),
                &["init", "--bare", "--object-format=sha1", "--template="],
                false,
            )?;
        }

        let oid = commit.as_str();
        let expression = format!("{oid}^{{commit}}");
        let pin = format!("refs/ks/{oid}");
        if command_exists(self.git.run(
            Some(&self.path),
            &["cat-file", "-e", "--", expression.as_str()],
            false,
        ))? {
            if self.matches_commit(&pin, oid)? {
                return Ok(());
            }
        } else {
            let by_sha = self.fetch(url, &["--depth=1"], &[oid])?;
            let force_ref = commit.fetch_ref.as_ref().map(|name| format!("+{name}"));
            let mut fetched = by_sha;
            if !fetched && let Some(reference) = &force_ref {
                fetched = self.fetch(url, &["--depth=1"], &[reference])?;
            }
            if !fetched || !self.matches_commit(&expression, oid)? {
                let mut options = Vec::new();
                if self.path.join("shallow").is_file() {
                    options.push("--unshallow");
                }
                let refspecs = [
                    "+refs/heads/*:refs/ks-fetch/heads/*",
                    "+refs/tags/*:refs/ks-fetch/tags/*",
                ];
                if !self.fetch(url, &options, &refspecs)? && !fetched {
                    return Err(Self::mismatch(commit, None));
                }
            }
        }
        if !self.matches_commit(&expression, oid)? {
            let actual = self.rev_parse("FETCH_HEAD^{commit}")?;
            return Err(Self::mismatch(commit, actual));
        }
        self.git.run(
            Some(&self.path),
            &["update-ref", "--no-deref", "--", &pin, oid],
            false,
        )?;
        Ok(())
    }

    /// Read a repository-relative blob from a cached commit, with a size limit.
    pub fn read_blob(
        &self,
        commit: &Commit,
        path: &str,
        max_bytes: u64,
    ) -> Result<Option<Vec<u8>>, GitError> {
        if path.is_empty()
            || path.starts_with(['/', '-'])
            || path.split('/').any(|segment| segment == "..")
            || path.chars().any(char::is_control)
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "expected a relative Git blob path without parent traversal or control characters",
            )
            .into());
        }

        let pathspec = format!(":(top,literal){path}");
        let entries = self.git.run(
            Some(&self.path),
            &[
                "ls-tree",
                "-z",
                "--full-tree",
                commit.as_str(),
                "--",
                &pathspec,
            ],
            false,
        )?;
        if entries.is_empty() {
            return Ok(None);
        }
        let (object, entry_path) = text(&entries)?
            .strip_suffix('\0')
            .and_then(|entry| entry.split_once('\t'))
            .ok_or(GitError::InvalidOutput("expected one Git tree entry"))?;
        if entry_path != path {
            return Err(GitError::InvalidOutput("expected an exact Git tree path"));
        }
        let oid = object
            .strip_prefix("100644 blob ")
            .or_else(|| object.strip_prefix("100755 blob "))
            .ok_or(GitError::InvalidOutput(
                "manifest path is not a regular file",
            ))?;
        let oid = parse_output_oid(oid)?;
        let size = self.git.run(
            Some(&self.path),
            &["cat-file", "-s", "--", oid.as_str()],
            false,
        )?;
        let size = text(&size)?
            .trim()
            .parse::<u64>()
            .map_err(|_| GitError::InvalidOutput("expected a Git object size"))?;
        if size > max_bytes {
            return Err(GitError::OutputLimit("blob"));
        }

        let blob = self.git.run(
            Some(&self.path),
            &["cat-file", "blob", "--", oid.as_str()],
            false,
        )?;
        if blob.len() as u64 != size {
            return Err(GitError::InvalidOutput(
                "Git blob did not match its reported size",
            ));
        }
        Ok(Some(blob))
    }

    fn mismatch(commit: &Commit, actual: Option<String>) -> GitError {
        GitError::CommitMismatch {
            expected: commit.to_string(),
            actual,
        }
    }

    fn matches_commit(&self, expression: &str, oid: &str) -> Result<bool, GitError> {
        Ok(self.rev_parse(expression)?.as_deref() == Some(oid))
    }

    fn rev_parse(&self, expression: &str) -> Result<Option<String>, GitError> {
        match self.git.run(
            Some(&self.path),
            &["rev-parse", "--verify", "--end-of-options", expression],
            false,
        ) {
            Ok(output) => Ok(Some(parse_output_oid(text(&output)?.trim())?.to_string())),
            Err(GitError::CommandFailed(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn fetch(&self, url: &FetchUrl, opts: &[&str], refspecs: &[&str]) -> Result<bool, GitError> {
        let mut args = vec![OsStr::new("fetch"), OsStr::new("--no-tags")];
        args.extend(opts.iter().map(OsStr::new));
        args.extend([OsStr::new("--"), url.as_arg()]);
        args.extend(refspecs.iter().map(OsStr::new));
        command_exists(self.git.run(Some(&self.path), &args, url.is_local()))
    }

    fn ls_remote(
        &self,
        url: &FetchUrl,
        options: &[&str],
        patterns: Option<&[&str]>,
    ) -> Result<Vec<u8>, GitError> {
        let mut args = vec![OsStr::new("ls-remote")];
        args.extend(options.iter().map(OsStr::new));
        args.extend([OsStr::new("--"), url.as_arg()]);
        if let Some(patterns) = patterns {
            args.extend(patterns.iter().map(OsStr::new));
        }
        self.git.run(None, &args, url.is_local())
    }

    fn lock(&self) -> Result<File, GitError> {
        fs::create_dir_all(&self.path)?;
        let path = self.path.join("ks.lock");
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&path)?;
        let start = Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(TryLockError::WouldBlock) => {}
                Err(TryLockError::Error(error)) => return Err(error.into()),
            }
            let remaining = self.lock_timeout.saturating_sub(start.elapsed());
            if remaining.is_zero() {
                return Err(GitError::LockTimeout { path });
            }
            thread::sleep(POLL.min(remaining));
        }
    }
}

fn validate_ref(name: &str) -> Result<(), GitError> {
    if name.is_empty()
        || name.starts_with('-')
        || name.contains("..")
        || name.contains("@{")
        || name.contains(['~', '^', ':', '?', '*', '[', '\\'])
        || name.chars().any(|c| c.is_whitespace() || c.is_control())
        || name.ends_with('.')
        || name
            .split('/')
            .any(|p| p.is_empty() || p.starts_with('.') || p.ends_with(".lock"))
    {
        return Err(GitError::InvalidRef(name.to_owned()));
    }
    Ok(())
}

fn command_exists(result: Result<Vec<u8>, GitError>) -> Result<bool, GitError> {
    match result {
        Ok(_) => Ok(true),
        Err(GitError::CommandFailed(_)) => Ok(false),
        Err(error) => Err(error),
    }
}

fn text(output: &[u8]) -> Result<&str, GitError> {
    std::str::from_utf8(output).map_err(|_| GitError::InvalidOutput("expected UTF-8"))
}

fn parse_output_oid(oid: &str) -> Result<Commit, GitError> {
    oid.parse()
        .map_err(|_| GitError::InvalidOutput("expected a SHA-1 object ID"))
}

fn remote_refs(output: &[u8]) -> Result<BTreeMap<&str, Commit>, GitError> {
    let mut refs = BTreeMap::new();
    for line in text(output)?.lines() {
        let (oid, name) = line
            .split_once('\t')
            .ok_or(GitError::InvalidOutput("expected a tab-separated ref"))?;
        if !oid.starts_with("ref: ") {
            refs.insert(name, parse_output_oid(oid)?);
        }
    }
    Ok(refs)
}

#[cfg(test)]
mod tests {
    use crate::git::{GitError, testutil::Fixture};

    #[test]
    fn reads_only_the_requested_commit_blob_within_the_limit() {
        let fixture = Fixture::new();
        let original = fixture.commit_files(&[("data/file", b"\0\xff\n", false)]);
        let tip = fixture.commit_files(&[("data/file", b"new contents", false)]);
        fixture.publish();
        let (cache, url) = fixture.cache();
        cache.ensure_commit(&url, &original).unwrap();
        cache.ensure_commit(&url, &tip).unwrap();

        assert_eq!(
            cache.read_blob(&original, "data/file", 3).unwrap(),
            Some(vec![0, 255, 10])
        );
        assert_eq!(cache.read_blob(&original, "missing", 3).unwrap(), None);
        assert!(matches!(
            cache.read_blob(&original, "data/file", 2),
            Err(GitError::OutputLimit(_))
        ));
        assert!(cache.read_blob(&original, "data", 1024).is_err());
        assert!(
            cache
                .read_blob(&"a".repeat(40).parse().unwrap(), "missing", 3)
                .is_err()
        );
        for path in ["", "/data/file", "data/../data/file", "-file", "data/\n"] {
            assert!(cache.read_blob(&original, path, 3).is_err(), "{path:?}");
        }
    }
}
