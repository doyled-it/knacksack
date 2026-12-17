//! Ref discovery and a locked bare Git cache per source identity.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fmt;
use std::fs::{self, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::thread;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use super::process::{POLL, STDOUT_CAP};
use super::reader::read_batch_blob;
use super::{FetchUrl, Git, GitError};
use crate::{fs_lock::FileLock, source::SourceId};

pub(crate) const DEFAULT_LOCK_TIMEOUT: Duration = Duration::from_secs(600);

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

    /// Attach a branch or tag to try when the remote declines a fetch by SHA.
    pub fn with_ref_hint(self, reference: &str) -> Result<Self, GitError> {
        validate_ref_hint(reference)?;
        Ok(self.with_ref(reference.to_owned()))
    }

    pub(crate) fn has_ref_hint(&self) -> bool {
        self.fetch_ref.is_some()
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
    pub annotated: bool,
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
            lock_timeout: DEFAULT_LOCK_TIMEOUT,
            git,
            path: cache.join("git").join(&digest[..16]),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn with_lock_timeout(mut self, timeout: Duration) -> Self {
        self.lock_timeout = timeout;
        self
    }

    /// List the object IDs advertised for remote tags, peeling annotated tags.
    /// The listing does not report object types. Call ensure_commit to verify
    /// that the advertised object is a commit before using it.
    pub fn list_tags(&self, url: &FetchUrl) -> Result<Vec<TagRef>, GitError> {
        let output = self.ls_remote(url, &["--tags"], None)?;
        let mut tags = BTreeMap::new();
        for (reference, oid) in ref_rows(&output).flatten().flatten() {
            let Some(name) = reference.strip_prefix("refs/tags/") else {
                continue;
            };
            let (name, peeled) = match name.strip_suffix("^{}") {
                Some(name) => (name, true),
                None => (name, false),
            };
            if validate_ref(name).is_err() {
                continue;
            }
            let pair: &mut (Option<Commit>, Option<Commit>) = tags.entry(name).or_default();
            if peeled {
                pair.1 = Some(oid);
            } else {
                pair.0 = Some(oid);
            }
        }
        Ok(tags
            .into_iter()
            .filter_map(|(name, (direct, peeled))| {
                let annotated = peeled.is_some();
                let commit = peeled.or(direct)?.with_ref(format!("refs/tags/{name}"));
                Some(TagRef {
                    name: name.to_owned(),
                    commit,
                    annotated,
                })
            })
            .collect())
    }

    pub fn head_of(&self, url: &FetchUrl, spec: RefSpec) -> Result<Commit, GitError> {
        let (name, options, tag): (String, &[&str], bool) = match spec {
            RefSpec::DefaultBranch => ("HEAD".into(), &["--symref"], false),
            RefSpec::Branch(name) => {
                if name.starts_with('-') {
                    return Err(GitError::InvalidRef(name));
                }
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
        let refs = ref_rows(&output)
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .flatten()
            .collect::<BTreeMap<_, _>>();
        let commit = refs
            .get(peeled_name.as_str())
            .or_else(|| refs.get(name.as_str()))
            .cloned()
            .ok_or_else(|| GitError::RefNotFound(name.clone()))?;
        Ok(commit.with_ref(name))
    }

    pub fn ensure_commit(&self, url: &FetchUrl, commit: &Commit) -> Result<(), GitError> {
        self.ensure_commit_with_fetch(url, commit, true)
    }

    pub(crate) fn ensure_shallow_commit(
        &self,
        url: &FetchUrl,
        commit: &Commit,
    ) -> Result<(), GitError> {
        self.ensure_commit_with_fetch(url, commit, false)
    }

    fn ensure_commit_with_fetch(
        &self,
        url: &FetchUrl,
        commit: &Commit,
        allow_full_fetch: bool,
    ) -> Result<(), GitError> {
        let _lock = self.lock()?;
        if !self.path.join("HEAD").is_file() {
            self.git.run(
                &self.path,
                &["init", "--bare", "--object-format=sha1", "--template="],
                false,
            )?;
        }

        // A previous process may have exited before cleaning up its temporary refs.
        self.clear_fetch_refs()?;
        let pin = format!("refs/ks/{commit}");
        if self.has_commit(commit)? {
            if self.rev_parse(&pin)?.as_deref() == Some(commit.as_str()) {
                return Ok(());
            }
            return self.pin(commit, &pin);
        }

        let result = self
            .fetch_commit(url, commit, allow_full_fetch)
            .and_then(|()| self.pin(commit, &pin));
        let cleanup = self.clear_fetch_refs();
        result.and(cleanup)
    }

    /// List at most 200 earlier revisions that changed the package tree.
    pub(crate) fn package_history(
        &self,
        url: &FetchUrl,
        head: &Commit,
        subdir: Option<&str>,
    ) -> Result<Vec<Commit>, GitError> {
        let _lock = self.lock()?;
        self.deepen_history(url, std::slice::from_ref(head))?;
        let mut args = vec!["rev-list", "--max-count=201", head.as_str(), "--"];
        let path = subdir.map(|dir| format!(":(literal){dir}"));
        args.extend(path.as_deref());
        let output = self.git.run(&self.path, &args, false)?;
        text(&output)?
            .lines()
            .map(parse_output_oid)
            .filter(|result| !matches!(result, Ok(commit) if commit == head))
            .take(200)
            .collect()
    }

    /// Prefer a descendant. Compare committer dates when branches diverge.
    /// The deadline covers the whole comparison, including cache lock waits.
    pub(crate) fn newest_commit(
        &self,
        url: &FetchUrl,
        commits: &[Commit],
        deadline: Instant,
    ) -> Result<Commit, GitError> {
        let mut repo = self.clone();
        repo.git = repo.git.with_deadline(deadline);
        for commit in commits {
            repo.ensure_shallow_commit(url, commit)?;
        }
        let _lock = repo.lock()?;
        repo.deepen_history(url, commits)?;
        let mut args = vec!["rev-list", "--date-order", "--max-count=1"];
        args.extend(commits.iter().map(Commit::as_str));
        args.push("--");
        let output = repo.git.run(&repo.path, &args, false)?;
        parse_output_oid(text(&output)?.trim())
    }

    fn deepen_history(&self, url: &FetchUrl, commits: &[Commit]) -> Result<(), GitError> {
        if self.path.join("shallow").is_file() {
            let refs: Vec<_> = commits
                .iter()
                .map(|commit| format!("+{commit}:refs/ks/{commit}"))
                .collect();
            let refs: Vec<_> = refs.iter().map(String::as_str).collect();
            self.fetch(url, &["--deepen=200"], &refs)?;
        }
        Ok(())
    }

    fn fetch_commit(
        &self,
        url: &FetchUrl,
        commit: &Commit,
        allow_full_fetch: bool,
    ) -> Result<(), GitError> {
        const SHA_REF: &str = "refs/ks-fetch/0";
        const NAMED_REF: &str = "refs/ks-fetch/1";

        let sha_refspec = format!("+{commit}:{SHA_REF}");
        let mut errors = Vec::new();
        match self.fetch(url, &["--depth=1"], &[&sha_refspec]) {
            Ok(()) => {
                let actual = self.fetched_object(SHA_REF, commit)?;
                return self.verify_fetched_commit(commit, actual);
            }
            Err(error @ GitError::CommandFailed { .. }) => errors.push(error),
            Err(error) => return Err(error),
        }

        let mut actual = None;
        let mut fetched = false;
        if let Some(reference) = &commit.fetch_ref {
            let refspec = format!("+{reference}:{NAMED_REF}");
            match self.fetch(url, &["--depth=1"], &[&refspec]) {
                Ok(()) => {
                    fetched = true;
                    actual = self.fetched_object(NAMED_REF, commit)?;
                    if actual.as_deref() == Some(commit.as_str()) {
                        return self.verify_fetched_commit(commit, actual);
                    }
                }
                Err(error @ GitError::CommandFailed { .. }) => errors.push(error),
                Err(error) => return Err(error),
            }
        }

        if !allow_full_fetch {
            return Err(errors
                .into_iter()
                .next()
                .unwrap_or_else(|| Self::mismatch(commit, actual)));
        }

        // The wildcard branch destination can include names such as 0 or 1.
        self.clear_fetch_refs()?;
        let options = if self.path.join("shallow").is_file() {
            &["--unshallow"][..]
        } else {
            &[]
        };
        let refspecs = [
            "+refs/heads/*:refs/ks-fetch/*",
            "+refs/tags/*:refs/ks-fetch-tags/*",
        ];
        match self.fetch(url, options, &refspecs) {
            Ok(()) => {
                if self.has_commit(commit)? {
                    return Ok(());
                }
                if actual.is_none()
                    && let Some(reference) = &commit.fetch_ref
                    && let Some(fetched_ref) = wildcard_ref(reference)
                {
                    actual = self.fetched_object(&fetched_ref, commit)?;
                }
                Err(Self::mismatch(commit, actual))
            }
            Err(error @ GitError::CommandFailed { .. }) if !fetched => {
                errors.push(error);
                let real_failure = errors.iter().position(|error| !missing_ref_failure(error));
                Err(errors.swap_remove(real_failure.unwrap_or(0)))
            }
            Err(GitError::CommandFailed { .. }) => Err(Self::mismatch(commit, actual)),
            Err(error) => Err(error),
        }
    }

    fn fetched_object(&self, local: &str, commit: &Commit) -> Result<Option<String>, GitError> {
        // ^{} dereferences an annotated tag even when it points at a blob or tree.
        let expression = if commit
            .fetch_ref
            .as_deref()
            .is_some_and(|name| name.starts_with("refs/tags/"))
        {
            format!("{local}^{{}}")
        } else {
            local.to_owned()
        };
        self.rev_parse(&expression)
    }

    fn verify_fetched_commit(
        &self,
        commit: &Commit,
        actual: Option<String>,
    ) -> Result<(), GitError> {
        if actual.as_deref() != Some(commit.as_str()) || !self.has_commit(commit)? {
            return Err(Self::mismatch(commit, actual));
        }
        Ok(())
    }

    fn has_commit(&self, commit: &Commit) -> Result<bool, GitError> {
        match self.git.run(
            &self.path,
            &["cat-file", "-t", "--", commit.as_str()],
            false,
        ) {
            Ok(output) => {
                let kind = text(&output)?.trim();
                if kind == "commit" {
                    return Ok(true);
                }
                if let Some(name) = commit
                    .fetch_ref
                    .as_deref()
                    .and_then(|name| name.strip_prefix("refs/tags/"))
                {
                    return Err(GitError::TagNotCommit {
                        name: name.to_owned(),
                        kind: kind.to_owned(),
                    });
                }
                Err(GitError::InvalidRef(commit.to_string()))
            }
            Err(GitError::CommandFailed { .. }) => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn pin(&self, commit: &Commit, pin: &str) -> Result<(), GitError> {
        self.git.run(
            &self.path,
            &["update-ref", "--no-deref", "--", pin, commit.as_str()],
            false,
        )?;
        Ok(())
    }

    fn clear_fetch_refs(&self) -> Result<(), GitError> {
        let refs = self.git.run(
            &self.path,
            &[
                "for-each-ref",
                "--format=%(refname)",
                "refs/ks-fetch",
                "refs/ks-fetch-tags",
            ],
            false,
        )?;
        if !refs.is_empty() {
            let mut commands = Vec::new();
            for name in refs
                .split(|&byte| byte == b'\n')
                .filter(|name| !name.is_empty())
            {
                commands.extend_from_slice(b"delete ");
                commands.extend_from_slice(name);
                commands.extend_from_slice(b"\0\0");
            }
            self.git.delete_refs(&self.path, commands)?;
        }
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
        let entries = self
            .git
            .run_tree(
                &self.path,
                &[
                    "ls-tree",
                    "-l",
                    "-z",
                    "--full-tree",
                    commit.as_str(),
                    "--",
                    &pathspec,
                ],
                STDOUT_CAP,
                1,
            )
            .map_err(|error| self.classify_read_error(error, true))?;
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
        let metadata = object
            .strip_prefix("100644 blob ")
            .or_else(|| object.strip_prefix("100755 blob "))
            .ok_or(GitError::InvalidOutput(
                "manifest path is not a regular file",
            ))?;
        let (oid, size) = metadata
            .split_once(' ')
            .ok_or(GitError::InvalidOutput("expected a Git object size"))?;
        let oid = parse_output_oid(oid)?;
        let size = size.trim();
        if matches!(size, "-" | "BAD") {
            return Err(
                self.classify_read_error(GitError::InvalidOutput("missing cached blob"), true)
            );
        }
        let size = size
            .parse::<u64>()
            .map_err(|_| GitError::InvalidOutput("expected a Git object size"))?;
        if size > max_bytes {
            return Err(GitError::OutputLimit("blob"));
        }
        if size > STDOUT_CAP as u64 {
            return Err(GitError::OutputLimit("stdout"));
        }

        let size = usize::try_from(size).map_err(|_| GitError::OutputLimit("blob"))?;
        let request = format!("{oid}\n").into_bytes();
        self.git
            .batch(&self.path, request, move |stream| {
                read_batch_blob(stream, &oid, size, &mut Vec::with_capacity(80))
            })
            .map(Some)
            .map_err(|error| self.classify_read_error(error, true))
    }

    pub(super) fn classify_read_error(&self, error: GitError, expects_object: bool) -> GitError {
        let missing_repository = ["HEAD", "objects"].iter().any(|name| {
            self.path.join(name).symlink_metadata().is_err_and(|error| {
                matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                )
            })
        });
        // A treeish with a subdirectory can legitimately be absent. Only
        // interpret Git's object errors when the object itself was expected.
        let missing_object = expects_object
            && match &error {
                GitError::CommandFailed { stderr, .. } => stderr.lines().any(|line| {
                    [
                        "fatal: Not a valid object name ",
                        "fatal: not a tree object",
                        "fatal: bad object ",
                        "fatal: unable to read tree ",
                        "fatal: git cat-file: could not get object info",
                        "fatal: git cat-file: could not find object ",
                    ]
                    .iter()
                    .any(|prefix| line.starts_with(prefix))
                }),
                GitError::InvalidOutput("missing cached blob") => true,
                _ => false,
            };
        if missing_repository || missing_object {
            GitError::CacheChanged {
                path: self.path.clone(),
            }
        } else {
            error
        }
    }

    fn mismatch(commit: &Commit, actual: Option<String>) -> GitError {
        GitError::CommitMismatch {
            expected: commit.to_string(),
            actual,
            reference: commit
                .fetch_ref
                .clone()
                .unwrap_or_else(|| "the remote refs".to_owned()),
        }
    }

    fn rev_parse(&self, expression: &str) -> Result<Option<String>, GitError> {
        match self.git.run(
            &self.path,
            &["rev-parse", "--verify", "--end-of-options", expression],
            false,
        ) {
            Ok(output) => Ok(Some(parse_output_oid(text(&output)?.trim())?.to_string())),
            Err(GitError::CommandFailed { .. }) => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn fetch(&self, url: &FetchUrl, opts: &[&str], refspecs: &[&str]) -> Result<(), GitError> {
        let mut args = vec![OsStr::new("fetch"), OsStr::new("--no-tags")];
        args.extend(opts.iter().map(OsStr::new));
        args.extend([OsStr::new("--"), url.as_arg()]);
        args.extend(refspecs.iter().map(OsStr::new));
        self.git.run(&self.path, &args, url.is_local()).map(|_| ())
    }

    fn ls_remote(
        &self,
        url: &FetchUrl,
        options: &[&str],
        patterns: Option<&[&str]>,
    ) -> Result<Vec<u8>, GitError> {
        if let Some(snapshot) = self.git.advertised_refs(url)? {
            let mut selected = Vec::new();
            for row in snapshot.split_inclusive(|&byte| byte == b'\n') {
                let Some(name) = row
                    .strip_suffix(b"\n")
                    .unwrap_or(row)
                    .splitn(2, |&byte| byte == b'\t')
                    .nth(1)
                else {
                    continue;
                };
                let matches = match patterns {
                    Some(patterns) => patterns.iter().any(|pattern| pattern.as_bytes() == name),
                    None => name.starts_with(b"refs/tags/"),
                };
                if matches {
                    selected.extend_from_slice(row);
                }
            }
            return Ok(selected);
        }
        let mut args = vec![OsStr::new("ls-remote")];
        args.extend(options.iter().map(OsStr::new));
        args.extend([OsStr::new("--"), url.as_arg()]);
        if let Some(patterns) = patterns {
            args.extend(patterns.iter().map(OsStr::new));
        }
        self.git.run_outside(&args, url.is_local())
    }

    fn lock(&self) -> Result<FileLock, GitError> {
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
                Ok(()) => return Ok(FileLock::from_locked(file)),
                Err(TryLockError::WouldBlock) => {}
                Err(TryLockError::Error(error)) => return Err(error.into()),
            }
            let remaining = self
                .lock_timeout
                .saturating_sub(start.elapsed())
                .min(self.git.deadline_remaining().unwrap_or(Duration::MAX));
            if remaining.is_zero() {
                return Err(GitError::LockTimeout { path });
            }
            thread::sleep(POLL.min(remaining));
        }
    }
}

fn validate_ref(name: &str) -> Result<(), GitError> {
    if name.is_empty()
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

pub(crate) fn validate_ref_hint(reference: &str) -> Result<(), GitError> {
    let name = reference
        .strip_prefix("refs/heads/")
        .or_else(|| reference.strip_prefix("refs/tags/"))
        .unwrap_or(reference);
    if name == "@" || name.starts_with('-') {
        return Err(GitError::InvalidRef(reference.to_owned()));
    }
    validate_ref(name)
}

fn wildcard_ref(reference: &str) -> Option<String> {
    if let Some(name) = reference.strip_prefix("refs/heads/") {
        Some(format!("refs/ks-fetch/{name}"))
    } else {
        reference
            .strip_prefix("refs/tags/")
            .map(|name| format!("refs/ks-fetch-tags/{name}"))
    }
}

fn missing_ref_failure(error: &GitError) -> bool {
    matches!(error, GitError::CommandFailed { stderr, .. } if
        stderr.contains("not our ref") ||
        stderr.contains("couldn't find remote ref") ||
        stderr.contains("does not allow request for unadvertised object"))
}

fn text(output: &[u8]) -> Result<&str, GitError> {
    std::str::from_utf8(output).map_err(|_| GitError::InvalidOutput("expected UTF-8"))
}

fn parse_output_oid(oid: &str) -> Result<Commit, GitError> {
    oid.parse()
        .map_err(|_| GitError::InvalidOutput("expected a SHA-1 object ID"))
}

fn ref_rows(output: &[u8]) -> impl Iterator<Item = Result<Option<(&str, Commit)>, GitError>> {
    output
        .split(|&byte| byte == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| {
            let line = text(line)?;
            let (oid, name) = line
                .split_once('\t')
                .ok_or(GitError::InvalidOutput("expected a tab-separated ref"))?;
            if oid.starts_with("ref: ") {
                return Ok(None);
            }
            Ok(Some((name, parse_output_oid(oid)?)))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::testutil::Fixture;

    #[cfg(unix)]
    #[test]
    fn dropping_repository_lock_releases_it_while_a_child_holds_the_descriptor() {
        let root = tempfile::tempdir().unwrap();
        let identity = SourceId::parse_git("https://example.org/repo", None).unwrap();
        let repo = CacheRepo::new(root.path(), &identity, Git::default())
            .with_lock_timeout(Duration::ZERO);
        let lock = repo.lock().unwrap();
        let mut child = crate::fs_lock::spawn_lock_holder(lock.file());
        drop(lock);
        let reacquired = repo.lock();
        assert!(child.wait().unwrap().success());
        assert!(reacquired.is_ok(), "{reacquired:?}");
    }

    #[test]
    fn reports_a_missing_blob_with_its_tree_still_cached() {
        use crate::git::reader::{Limits, ReadError, read_entries};

        let fixture = Fixture::new();
        let commit = fixture.commit_files(&[("ks.toml", b"data", false)]);
        let oid = fixture.run_at(fixture.work(), ["rev-parse", "HEAD:ks.toml"]);
        let mut cache = fixture.cache().0;
        cache.path = fixture.work().join(".git");
        let (shard, rest) = oid.trim().split_at(2);
        fs::rename(
            cache.path.join("objects").join(shard).join(rest),
            fixture.work().join("moved-blob"),
        )
        .unwrap();

        let blob = cache.read_blob(&commit, "ks.toml", 10);
        assert!(
            matches!(blob, Err(GitError::CacheChanged { .. })),
            "{blob:?}"
        );
        let tree = read_entries(&cache, &commit, None, &Limits::default());
        assert!(
            matches!(tree, Err(ReadError::Git(GitError::CacheChanged { .. }))),
            "{tree:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn reports_a_repository_deleted_during_blob_and_tree_reads() {
        use crate::git::reader::{Limits, read_entries};
        use crate::output::diagnostic::Diagnostic;

        for read_tree in [false, true] {
            let fixture = Fixture::new();
            let commit = fixture.commit_files(&[("ks.toml", b"data", false)]);
            fixture.publish();
            let (mut cache, url) = fixture.cache();
            cache.ensure_commit(&url, &commit).unwrap();
            let dir = tempfile::tempdir().unwrap();
            let shim = dir.path().join("git");
            crate::exec_support::write_executable(
                &shim,
                "#!/bin/sh\nset -eu\n[ \"$#\" -gt 0 ] || exit 0\ncase \" $* \" in *' --version '*) echo 'git version 2.40.0'; exit 0;; esac\nrepo=$PWD\ncd /\n/bin/rm -r -- \"$repo\"\nexit 1\n",
            );
            cache.git = cache.git.with_executable(shim);
            let error = if read_tree {
                Diagnostic::from(
                    read_entries(&cache, &commit, None, &Limits::default()).unwrap_err(),
                )
            } else {
                Diagnostic::from(cache.read_blob(&commit, "ks.toml", 10).unwrap_err())
            };
            assert_eq!(
                error.headline,
                "the package cache changed while ks was reading it"
            );
            assert_eq!(
                error.causes,
                [format!(
                    "another ks command (for example ks cache clean) changed {}",
                    cache.path().display()
                )]
            );
            assert_eq!(error.help, ["run `ks lock` again"]);
        }
    }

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
    #[test]
    fn default_repository_lock_timeout_is_independent_of_git_commands() {
        let root = tempfile::tempdir().unwrap();
        let identity = SourceId::parse_git("https://example.org/repo", None).unwrap();
        let git = Git::default().with_timeout(Duration::from_secs(1));
        let repo = CacheRepo::new(root.path(), &identity, git);
        assert_eq!(repo.lock_timeout, Duration::from_secs(600));
        assert_eq!(
            repo.lock_timeout,
            crate::fetch::FetchOptions::default().lock_timeout
        );
    }
}
