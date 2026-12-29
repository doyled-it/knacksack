//! Bounded execution of the system Git executable.
//!
//! Unix uses a new session via setsid or Perl. If neither is available, Git
//! gets its own process group but can still inherit a controlling terminal.
//! SSH_ASKPASS_REQUIRE=never and null stdin apply in either case.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io::{self, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, TryLockError, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use crate::{ExitCode, output::diagnostic::Diagnostic};

use super::FetchUrl;

mod objects;
#[cfg(all(test, unix))]
mod ref_tests;

pub(super) const POLL: Duration = Duration::from_millis(10);
const REMOTE_PROBE_WORKERS: usize = 4;
pub(super) const STDOUT_CAP: usize = 32 * 1024 * 1024;
const STDERR_CAP: usize = 128 * 1024;
const TREE_RECORD_LIMIT: &str = "ls-tree record count";
const CACHE_READ_RETRY: &str = "run `ks lock` again";
const PIPE_GRACE: Duration = Duration::from_secs(2);
const PIPE_DRAIN: Duration = Duration::from_millis(100);
static SCRATCH_SEQUENCE: AtomicU64 = AtomicU64::new(0);
#[cfg(windows)]
pub(super) const HOOKS_PATH: &str = "core.hooksPath=NUL";
#[cfg(not(windows))]
pub(super) const HOOKS_PATH: &str = "core.hooksPath=/dev/null";
static SYSTEM_VERSION: Mutex<bool> = Mutex::new(false);

pub(crate) fn cache_read_interrupted(diagnostic: &Diagnostic) -> bool {
    diagnostic.help.iter().any(|help| help == CACHE_READ_RETRY)
}

/// Replace the fallback recovery command when the caller knows what was interrupted.
pub(crate) fn cache_read_retry(diagnostic: &mut Diagnostic, invocation: &str) -> Option<String> {
    let help = diagnostic
        .help
        .iter_mut()
        .find(|help| *help == CACHE_READ_RETRY)?;
    *help = format!("run `{invocation}` again");
    Some(help.clone())
}

/// Optional config isolation for fixture Git processes.
#[derive(Clone, Debug)]
pub struct GitEnv {
    home: PathBuf,
    config_global: PathBuf,
    #[cfg(test)]
    child_vars: Vec<(&'static str, &'static str)>,
}

impl GitEnv {
    pub fn isolated(home: impl Into<PathBuf>, config_global: impl Into<PathBuf>) -> Self {
        Self {
            home: home.into(),
            config_global: config_global.into(),
            #[cfg(test)]
            child_vars: Vec::new(),
        }
    }

    #[cfg(all(test, unix))]
    pub(super) fn with_child_var(mut self, key: &'static str, value: &'static str) -> Self {
        self.child_vars.push((key, value));
        self
    }

    pub(super) fn apply(&self, command: &mut Command) {
        for (key, _) in std::env::vars_os() {
            if key
                .to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("GIT_")
            {
                command.env_remove(key);
            }
        }
        command
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", &self.home)
            .env("GIT_CONFIG_GLOBAL", &self.config_global)
            .env("GIT_CONFIG_NOSYSTEM", "1");
        #[cfg(test)]
        command.envs(self.child_vars.iter().copied());
    }
}

/// A runner for system Git. Clones share the same successful version check.
#[derive(Clone, Debug)]
pub struct Git {
    timeout: Duration,
    deadline: Option<Instant>,
    env: Option<GitEnv>,
    version: Option<Arc<Mutex<bool>>>,
    remote_refs: Option<Arc<RemoteRefs>>,
    objects: Option<Arc<objects::ObjectCache>>,
    #[cfg(test)]
    executable: PathBuf,
}

impl Default for Git {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(120),
            deadline: None,
            env: None,
            version: None,
            remote_refs: None,
            objects: None,
            #[cfg(test)]
            executable: PathBuf::from("git"),
        }
    }
}

impl Git {
    pub(crate) fn remote_probe_parallelism(&self) -> usize {
        if self.remote_refs.is_some() {
            REMOTE_PROBE_WORKERS
        } else {
            8
        }
    }

    pub(crate) fn warm_remote_refs(&self, urls: impl IntoIterator<Item = FetchUrl>) {
        let urls: BTreeMap<_, _> = urls
            .into_iter()
            .map(|url| (url.as_arg().to_owned(), url))
            .collect();
        let workers = urls.len().min(REMOTE_PROBE_WORKERS);
        let queue = Mutex::new(urls.into_values());
        thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| {
                    loop {
                        let url = queue.lock().expect("remote probe queue").next();
                        let Some(url) = url else {
                            break;
                        };
                        // The caller handles failures with its own budget and diagnostic.
                        let _ = self.advertised_refs(&url);
                    }
                });
            }
        });
    }

    pub(crate) fn memoize_objects(mut self) -> Self {
        self.objects = Some(Arc::default());
        self
    }

    pub(crate) fn memoize_remote_refs(mut self) -> Self {
        self.remote_refs = Some(Arc::default());
        self
    }

    pub(super) fn advertised_refs(&self, url: &FetchUrl) -> Result<Option<Arc<[u8]>>, GitError> {
        let Some(refs) = &self.remote_refs else {
            return Ok(None);
        };
        let entry = refs
            .0
            .lock()
            .expect("remote refs cache")
            .entry(url.as_arg().to_owned())
            .or_default()
            .clone();
        let started = Instant::now();
        let mut snapshot = loop {
            let remaining = self
                .timeout
                .saturating_sub(started.elapsed())
                .min(self.deadline_remaining().unwrap_or(Duration::MAX));
            if remaining.is_zero() {
                return Err(GitError::Timeout {
                    command: "git ls-remote".into(),
                    duration: self.timeout,
                });
            }
            match entry.try_lock() {
                Ok(snapshot) => break snapshot,
                Err(TryLockError::WouldBlock) => thread::sleep(POLL.min(remaining)),
                Err(TryLockError::Poisoned(_)) => {
                    return Err(GitError::InvalidOutput(
                        "remote ref discovery was interrupted",
                    ));
                }
            }
        };
        if let Some(snapshot) = &*snapshot {
            return Ok(match snapshot {
                RefAdvertisement::Refs(bytes) => Some(Arc::clone(bytes)),
                RefAdvertisement::TooLarge => None,
            });
        }
        let args = [
            OsStr::new("ls-remote"),
            OsStr::new("--symref"),
            OsStr::new("--"),
            url.as_arg(),
            OsStr::new("HEAD"),
            OsStr::new("refs/heads/*"),
            OsStr::new("refs/tags/*"),
        ];
        match self.run_outside(&args, url.is_local()) {
            Ok(bytes) => {
                let bytes: Arc<[u8]> = bytes.into();
                *snapshot = Some(RefAdvertisement::Refs(Arc::clone(&bytes)));
                Ok(Some(bytes))
            }
            // A large repository can still satisfy a narrow ref lookup.
            Err(GitError::OutputLimit("stdout")) => {
                *snapshot = Some(RefAdvertisement::TooLarge);
                Ok(None)
            }
            Err(GitError::OutputLimit(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub(crate) fn with_deadline(mut self, deadline: Instant) -> Self {
        self.timeout = self
            .timeout
            .min(deadline.saturating_duration_since(Instant::now()));
        self.deadline = Some(deadline);
        self
    }

    pub(super) fn deadline_remaining(&self) -> Option<Duration> {
        self.deadline
            .map(|deadline| deadline.saturating_duration_since(Instant::now()))
    }

    pub fn with_env(mut self, env: GitEnv) -> Self {
        self.env = Some(env);
        self.version = Some(Arc::default());
        self
    }

    #[cfg(test)]
    pub(super) fn with_executable(mut self, executable: PathBuf) -> Self {
        self.executable = executable;
        self.version = Some(Arc::default());
        self
    }

    pub(super) fn check_version(&self) -> Result<(), GitError> {
        let version = self.version.as_deref().unwrap_or(&SYSTEM_VERSION);
        let mut checked = version
            .lock()
            .map_err(|_| GitError::InvalidOutput("Git version check was interrupted"))?;
        if !*checked {
            let scratch = Scratch::new()?;
            let output = self
                .capture(Location::Outside(&scratch.0), &["--version"], false, 4096)
                .map_err(|error| match &error {
                    GitError::CommandFailed { status, stderr, .. }
                        if status.code() == Some(127)
                            || (status.code() == Some(1)
                                && stderr.to_ascii_lowercase().contains("xcode")) =>
                    {
                        GitError::MissingGit
                    }
                    _ => error,
                })?;
            if !supported_version(&output) {
                return Err(GitError::UnsupportedVersion);
            }
            *checked = true;
        }
        Ok(())
    }

    pub(super) fn run<S: AsRef<OsStr>>(
        &self,
        cwd: &Path,
        args: &[S],
        local: bool,
    ) -> Result<Vec<u8>, GitError> {
        self.check_version()?;
        self.capture(Location::Bare(cwd), args, local, STDOUT_CAP)
    }

    pub(super) fn run_tree(
        &self,
        cwd: &Path,
        args: &[&str],
        cap: usize,
        max_entries: usize,
    ) -> Result<Vec<u8>, GitError> {
        match &self.objects {
            Some(cache) => cache.tree(cwd, args, cap, max_entries, || {
                self.capture_tree(cwd, args, cap, max_entries)
            }),
            None => self.capture_tree(cwd, args, cap, max_entries),
        }
    }

    fn capture_tree(
        &self,
        cwd: &Path,
        args: &[&str],
        cap: usize,
        max_entries: usize,
    ) -> Result<Vec<u8>, GitError> {
        self.check_version()?;
        let capture = Capture::default();
        let reader = capture.clone();
        match self.execute(
            Location::Bare(cwd),
            args,
            false,
            None,
            move |stdout| reader.read_limited(stdout, cap, "stdout", Some(max_entries)),
            Some(()),
        ) {
            // The buffer includes the complete first entry over the limit so
            // the reader can name it in its package size diagnostic.
            Ok(()) | Err(GitError::OutputLimit(TREE_RECORD_LIMIT)) => capture.take(),
            Err(error) => Err(error),
        }
    }

    pub(super) fn run_outside<S: AsRef<OsStr>>(
        &self,
        args: &[S],
        local: bool,
    ) -> Result<Vec<u8>, GitError> {
        self.check_version()?;
        let scratch = Scratch::new()?;
        self.capture(Location::Outside(&scratch.0), args, local, STDOUT_CAP)
    }

    /// List ignored untracked files relative to the working directory.
    pub(crate) fn ignored_files(&self, root: &Path, subdirs: &[&str]) -> Result<Vec<u8>, GitError> {
        let git = self.clone().with_timeout(Duration::from_secs(2));
        git.check_version()?;
        let mut args = vec![
            "-c",
            "core.fsmonitor=false",
            "--literal-pathspecs",
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "-z",
            "--",
        ];
        args.extend_from_slice(subdirs);
        git.capture(Location::Worktree(root), &args, false, STDOUT_CAP)
    }

    /// Read a file from a commit relative to a working directory in the repository.
    pub(crate) fn worktree_file_at_ref(
        &self,
        root: &Path,
        git_ref: &str,
        file: &str,
    ) -> Result<Option<Vec<u8>>, Diagnostic> {
        self.check_version()?;
        let commit = self.capture(
            Location::Worktree(root),
            &["rev-parse", "--verify", "--end-of-options", &format!("{git_ref}^{{commit}}")],
            false,
            4096,
        ).map_err(|error| {
            let cause = match &error {
                GitError::CommandFailed { stderr, .. } => stderr.lines().next()
                    .map_or_else(|| error.to_string(), |line| crate::output::sanitize::text(line).into_owned()),
                _ => error.to_string(),
            };
            Diagnostic::new("cannot resolve Git ref", ExitCode::Failure)
                .cause(cause)
                .help("pass an existing commit, branch, or tag to `ks check --against`. Create a commit first if the repository is empty")
        })?;
        let commit = std::str::from_utf8(&commit)
            .map_err(|_| GitError::InvalidOutput("expected a Git commit ID"))?
            .trim();
        let entry = self.capture(
            Location::Worktree(root),
            &["ls-tree", "-z", commit, "--", file],
            false,
            4096,
        )?;
        if entry.is_empty() {
            return Ok(None);
        }
        let header = std::str::from_utf8(&entry)
            .ok()
            .and_then(|entry| entry.split_once('\t'))
            .map(|(header, _)| header);
        let object = header
            .and_then(|header| {
                header
                    .strip_prefix("100644 blob ")
                    .or_else(|| header.strip_prefix("100755 blob "))
            })
            .ok_or_else(|| {
                Diagnostic::new(
                    format!("cannot read {file} at the Git ref"),
                    ExitCode::Failure,
                )
                .cause("the Git tree entry is not a regular file")
                .help("pass a ref with a regular lockfile or no lockfile")
            })?;
        Ok(Some(self.capture(
            Location::Worktree(root),
            &["cat-file", "blob", object],
            false,
            STDOUT_CAP,
        )?))
    }

    fn capture<S: AsRef<OsStr>>(
        &self,
        location: Location<'_>,
        args: &[S],
        local: bool,
        cap: usize,
    ) -> Result<Vec<u8>, GitError> {
        let capture = Capture::default();
        let reader = capture.clone();
        self.execute(
            location,
            args,
            local,
            None,
            move |stdout| reader.read(stdout, cap, "stdout"),
            Some(()),
        )?;
        capture.take()
    }

    pub(super) fn delete_refs(&self, cwd: &Path, input: Vec<u8>) -> Result<(), GitError> {
        self.check_version()?;
        self.execute(
            Location::Bare(cwd),
            &["update-ref", "--stdin", "-z"],
            false,
            Some(input),
            |stdout| Capture::default().read(stdout, 4096, "stdout"),
            Some(()),
        )
    }

    pub(super) fn batch<T: Send + 'static>(
        &self,
        cwd: &Path,
        input: Vec<u8>,
        read: impl FnOnce(&mut BufReader<ChildStdout>) -> Result<T, GitError> + Send + 'static,
    ) -> Result<T, GitError> {
        self.check_version()?;
        if let Some(cache) = &self.objects
            && let Some(entry) = cache.session(cwd)
        {
            crate::progress::git(Some("cat-file"));
            return objects::request(self, cwd, &entry, input, read);
        }
        self.execute(
            Location::Bare(cwd),
            &["cat-file", "--batch"],
            false,
            Some(input),
            move |stdout| read(&mut BufReader::new(stdout)),
            None,
        )
    }

    fn execute<S: AsRef<OsStr>, T: Send + 'static>(
        &self,
        location: Location<'_>,
        args: &[S],
        local: bool,
        input: Option<Vec<u8>>,
        read: impl FnOnce(ChildStdout) -> Result<T, GitError> + Send + 'static,
        partial: Option<T>,
    ) -> Result<T, GitError> {
        crate::progress::git(args.first().and_then(|arg| arg.as_ref().to_str()));
        let argv = Invocation::new(args, local);
        if self.deadline_remaining() == Some(Duration::ZERO) {
            return Err(GitError::Timeout {
                command: argv.command,
                duration: self.timeout,
            });
        }
        let started = Instant::now();
        let mut child = self.spawn(location, args, local, input.is_some())?;
        let stdout = child.child.stdout.take().expect("stdout was piped");
        let stderr = child.child.stderr.take().expect("stderr was piped");
        let stderr_capture = Capture::default();
        let stderr_reader = stderr_capture.clone();
        let stdout = background(move || read(stdout));
        let stderr = background(move || stderr_reader.read(stderr, STDERR_CAP, "stderr"));
        let stdin = input.map(|bytes| {
            let mut stdin = child.child.stdin.take().expect("stdin was piped");
            background(move || stdin.write_all(&bytes).map_err(GitError::Io))
        });
        let pipes = Pipes {
            stdout,
            stderr,
            stdin,
            partial,
            stderr_capture,
        };
        let result = self.wait(&mut child, started, argv, pipes);
        if !child.cleaned {
            child.terminate()?;
        }
        result
    }

    fn spawn<S: AsRef<OsStr>>(
        &self,
        location: Location<'_>,
        args: &[S],
        local: bool,
        piped_stdin: bool,
    ) -> Result<Running, GitError> {
        let mut command = system_command(self.executable());

        if let Some(env) = &self.env {
            env.apply(&mut command);
        }
        scrub_environment(&mut command);
        match location {
            Location::Bare(cwd) => {
                command.current_dir(cwd).arg("--git-dir=.");
            }
            Location::Outside(cwd) => {
                command.current_dir(cwd).env("GIT_CEILING_DIRECTORIES", cwd);
            }
            Location::Worktree(cwd) => {
                // Git 2.44 and newer honor this variable. Older versions ignore it.
                command.current_dir(cwd).env("GIT_NO_LAZY_FETCH", "1");
            }
        }
        // Preserve SSH commands, credential helpers and proxy configuration.
        let protocol = if local && cfg!(test) {
            "https:ssh:file"
        } else {
            "https:ssh"
        };
        let child = command
            .env("LC_ALL", "C")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ASKPASS", "true")
            .env("SSH_ASKPASS_REQUIRE", "never")
            .env("GIT_ALLOW_PROTOCOL", protocol)
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .args([
                "-c",
                "protocol.ext.allow=never",
                "-c",
                HOOKS_PATH,
                "-c",
                "submodule.recurse=false",
                "-c",
                "gc.auto=0",
            ])
            .args(args)
            .stdin(if piped_stdin {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| match error.kind() {
                io::ErrorKind::NotFound => GitError::MissingGit,
                _ => GitError::Io(error),
            })?;
        Ok(Running {
            child,
            cleaned: false,
        })
    }

    fn executable(&self) -> &OsStr {
        #[cfg(test)]
        {
            self.executable.as_os_str()
        }
        #[cfg(not(test))]
        {
            OsStr::new("git")
        }
    }

    fn wait<T>(
        &self,
        child: &mut Running,
        started: Instant,
        argv: Invocation,
        mut pipes: Pipes<T>,
    ) -> Result<T, GitError> {
        let (mut stdout, mut stderr) = (None, None);
        let mut written = pipes.stdin.is_none().then_some(Ok(()));
        let mut exited = None;
        let mut killed = None;
        let mut overflowed = None;
        loop {
            if self.deadline_remaining() == Some(Duration::ZERO) {
                return Err(GitError::Timeout {
                    command: argv.command,
                    duration: self.timeout,
                });
            }
            let status = child.child.try_wait()?;
            poll(&mut stdout, &pipes.stdout)?;
            poll(&mut stderr, &pipes.stderr)?;
            if let Some(stdin) = &pipes.stdin {
                poll(&mut written, stdin)?;
            }

            let limit = match (&stdout, &stderr) {
                (Some(Err(GitError::OutputLimit(stream))), _)
                | (_, Some(Err(GitError::OutputLimit(stream)))) => Some(*stream),
                _ => None,
            };
            if let Some(stream) = limit {
                // The capped reader closed its pipe. A writer that exits on
                // the broken pipe can be reaped without signaling its group.
                if status.is_some() && stdout.is_some() && stderr.is_some() && written.is_some() {
                    child.cleaned = true;
                    return Err(GitError::OutputLimit(stream));
                }
                if overflowed.get_or_insert_with(Instant::now).elapsed() >= PIPE_DRAIN {
                    return Err(GitError::OutputLimit(stream));
                }
                thread::sleep(POLL);
                continue;
            }
            if let Some(Err(error)) = stderr {
                return Err(error);
            }
            if let Some(status) = status {
                let since_exit = exited.get_or_insert_with(Instant::now);
                match (stdout, stderr, written) {
                    (Some(output), Some(Ok(())), Some(input)) => {
                        child.cleaned = true;
                        return finish(status, argv, &pipes.stderr_capture, output, input);
                    }
                    (output, errors, input) => (stdout, stderr, written) = (output, errors, input),
                }
                if since_exit.elapsed() >= PIPE_GRACE && killed.is_none() {
                    child.terminate()?;
                    killed = Some(Instant::now());
                }
                if killed.is_some_and(|start: Instant| start.elapsed() >= PIPE_DRAIN) {
                    let output = stdout.unwrap_or_else(|| {
                        pipes.partial.take().ok_or(GitError::InvalidOutput(
                            "Git output pipe stayed open after exit",
                        ))
                    });
                    return finish(
                        status,
                        argv,
                        &pipes.stderr_capture,
                        output,
                        written.unwrap_or(Ok(())),
                    );
                }
            } else {
                if let Some(Err(error)) = stdout {
                    return Err(error);
                }
                if started.elapsed() >= self.timeout {
                    return Err(GitError::Timeout {
                        command: argv.command,
                        duration: self.timeout,
                    });
                }
            }
            thread::sleep(POLL);
        }
    }
}

enum RefAdvertisement {
    Refs(Arc<[u8]>),
    TooLarge,
}

type RefSnapshot = Arc<Mutex<Option<RefAdvertisement>>>;

#[derive(Default)]
struct RemoteRefs(Mutex<BTreeMap<OsString, RefSnapshot>>);

impl fmt::Debug for RemoteRefs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RemoteRefs").finish_non_exhaustive()
    }
}

fn finish<T>(
    status: ExitStatus,
    argv: Invocation,
    stderr: &Capture,
    stdout: Result<T, GitError>,
    written: Result<(), GitError>,
) -> Result<T, GitError> {
    if status.success() {
        return stdout.and_then(|output| written.map(|()| output));
    }
    Err(argv.failure(status, &stderr.take()?))
}

enum Location<'a> {
    Bare(&'a Path),
    Outside(&'a Path),
    Worktree(&'a Path),
}

struct Pipes<T> {
    stdout: mpsc::Receiver<Result<T, GitError>>,
    stderr: mpsc::Receiver<Result<(), GitError>>,
    stdin: Option<mpsc::Receiver<Result<(), GitError>>>,
    partial: Option<T>,
    stderr_capture: Capture,
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> io::Result<Self> {
        let parent = std::env::temp_dir();
        // Windows canonicalization adds a verbatim prefix that Git cannot use
        // in GIT_CEILING_DIRECTORIES.
        #[cfg(not(windows))]
        let parent = parent.canonicalize()?;
        loop {
            let sequence = SCRATCH_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!("ks-git-{}-{sequence}", std::process::id()));
            #[cfg(unix)]
            let dir = {
                use std::os::unix::fs::DirBuilderExt;
                let mut dir = std::fs::DirBuilder::new();
                dir.mode(0o700);
                dir
            };
            #[cfg(not(unix))]
            let dir = std::fs::DirBuilder::new();
            match dir.create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir(&self.0);
    }
}

#[cfg(all(test, windows))]
#[test]
fn scratch_path_is_not_verbatim() {
    let scratch = Scratch::new().unwrap();
    assert!(!scratch.0.to_string_lossy().starts_with(r"\\?\"));
}

fn scrub_environment(command: &mut Command) {
    let inherited = std::env::vars_os().map(|(key, _)| key);
    let specified = command.get_envs().map(|(key, _)| key.to_owned());
    let scrubbed: Vec<_> = inherited
        .chain(specified)
        .filter(|key| {
            let key = key.to_string_lossy().to_ascii_uppercase();
            matches!(
                key.as_str(),
                "GIT_DIR"
                    | "GIT_WORK_TREE"
                    | "GIT_INDEX_FILE"
                    | "GIT_OBJECT_DIRECTORY"
                    | "GIT_ALTERNATE_OBJECT_DIRECTORIES"
                    | "GIT_COMMON_DIR"
                    | "GIT_NAMESPACE"
                    | "GIT_SHALLOW_FILE"
                    | "GIT_CONFIG"
                    | "GIT_CONFIG_COUNT"
                    | "GIT_CONFIG_PARAMETERS"
                    | "GIT_EXEC_PATH"
                    | "GIT_EXTERNAL_DIFF"
                    | "GIT_DIFF_OPTS"
                    | "GIT_PAGER"
                    | "GIT_EDITOR"
                    | "GIT_SEQUENCE_EDITOR"
                    | "GIT_MERGE_AUTOEDIT"
                    | "EDITOR"
                    | "VISUAL"
                    | "PAGER"
                    | "GIT_CEILING_DIRECTORIES"
                    | "GIT_DISCOVERY_ACROSS_FILESYSTEM"
                    | "GIT_TEMPLATE_DIR"
                    | "GIT_REPLACE_REF_BASE"
                    | "GIT_QUARANTINE_PATH"
            ) || key.starts_with("GIT_CONFIG_KEY_")
                || key.starts_with("GIT_CONFIG_VALUE_")
        })
        .collect();
    for key in scrubbed {
        command.env_remove(key);
    }
}

fn system_command(executable: &OsStr) -> Command {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;

        // The OS utility execs Git in a new session and process group.
        if let Some(setsid) = ["/usr/bin/setsid", "/bin/setsid"]
            .into_iter()
            .find(|path| Path::new(path).is_file())
        {
            let mut command = Command::new(setsid);
            command.arg("--").arg(executable);
            return command;
        }

        if let Some(perl) = ["/usr/bin/perl", "/bin/perl"]
            .into_iter()
            .find(|path| Path::new(path).is_file())
        {
            let mut command = Command::new(perl);
            command
                .env_remove("PERL5OPT")
                .env_remove("PERL5LIB")
                .env_remove("PERLLIB");
            command
                .args([
                    "-MPOSIX=setsid",
                    "-e",
                    "defined(setsid()) or exit 126; exec { $ARGV[0] } @ARGV; exit 127",
                    "--",
                ])
                .arg(executable);
            return command;
        }

        // Stable std has no session creation API. A separate process group and
        // the noninteractive environment apply on Unix systems without setsid.
        let mut command = Command::new(executable);
        command.process_group(0);
        command
    }
    #[cfg(not(unix))]
    Command::new(executable)
}

struct Running {
    child: Child,
    cleaned: bool,
}

impl Running {
    fn terminate(&mut self) -> Result<(), GitError> {
        if self.cleaned {
            return Ok(());
        }
        let exited = matches!(self.child.try_wait(), Ok(Some(_)));
        kill_tree(self.child.id());
        let leader = if exited {
            Ok(())
        } else {
            self.child
                .kill()
                .and_then(|()| self.child.wait().map(|_| ()))
        };
        self.cleaned = true;
        leader.map_err(GitError::Termination)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.terminate();
    }
}

#[cfg(unix)]
fn kill_tree(pid: u32) {
    let group = format!("-{pid}");
    let executable = ["/bin/kill", "/usr/bin/kill"]
        .into_iter()
        .find(|path| Path::new(path).is_file())
        .unwrap_or("kill");
    let _ = Command::new(executable)
        .args(["-s", "KILL", "--", &group])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(windows)]
fn kill_tree(pid: u32) {
    let _ = Command::new("taskkill")
        .args(["/T", "/F", "/PID", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(not(any(unix, windows)))]
fn kill_tree(_pid: u32) {}

fn background<T: Send + 'static>(
    task: impl FnOnce() -> Result<T, GitError> + Send + 'static,
) -> mpsc::Receiver<Result<T, GitError>> {
    let (send, receive) = mpsc::channel();
    thread::spawn(move || {
        let _ = send.send(task());
    });
    receive
}

fn poll<T>(
    slot: &mut Option<Result<T, GitError>>,
    receiver: &mpsc::Receiver<Result<T, GitError>>,
) -> Result<(), GitError> {
    if slot.is_none() {
        match receiver.try_recv() {
            Ok(result) => *slot = Some(result),
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                return Err(GitError::InvalidOutput("Git I/O worker stopped"));
            }
        }
    }
    Ok(())
}

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Capture {
    fn take(&self) -> Result<Vec<u8>, GitError> {
        Ok(std::mem::take(&mut *self.0.lock().map_err(|_| {
            GitError::InvalidOutput("Git pipe capture was interrupted")
        })?))
    }

    fn read(&self, stream: impl Read, cap: usize, name: &'static str) -> Result<(), GitError> {
        self.read_limited(stream, cap, name, None)
    }

    fn read_limited(
        &self,
        mut stream: impl Read,
        cap: usize,
        name: &'static str,
        mut remaining_rows: Option<usize>,
    ) -> Result<(), GitError> {
        let mut buffer = [0; 8192];
        let mut count = 0usize;
        loop {
            let size = stream.read(&mut buffer)?;
            if size == 0 {
                return Ok(());
            }
            let data = &buffer[..size];
            if let Some(remaining) = remaining_rows.as_mut() {
                for (offset, _) in data.iter().enumerate().filter(|(_, byte)| **byte == 0) {
                    if *remaining == 0 {
                        let record = &data[..=offset];
                        self.extend(record, count, cap, name)?;
                        return Err(GitError::OutputLimit(TREE_RECORD_LIMIT));
                    }
                    *remaining -= 1;
                }
            }
            self.extend(data, count, cap, name)?;
            count += size;
        }
    }

    fn extend(
        &self,
        bytes: &[u8],
        count: usize,
        cap: usize,
        name: &'static str,
    ) -> Result<(), GitError> {
        if bytes.len() > cap.saturating_sub(count) {
            return Err(GitError::OutputLimit(name));
        }
        self.0
            .lock()
            .map_err(|_| GitError::InvalidOutput("Git pipe capture was interrupted"))?
            .extend_from_slice(bytes);
        Ok(())
    }
}

pub(super) fn supported_version(output: &[u8]) -> bool {
    let version = std::str::from_utf8(output)
        .ok()
        .and_then(|text| text.strip_prefix("git version "))
        .and_then(|text| text.split_whitespace().next());
    version.is_some_and(|version| {
        let mut parts = version.split('.');
        let major = parts.next().and_then(|part| part.parse::<u32>().ok());
        let minor = parts.next().and_then(|part| part.parse::<u32>().ok());
        major.zip(minor).is_some_and(|pair| pair >= (2, 30))
    })
}

struct Invocation {
    command: String,
    access_command: Option<String>,
    raw_url: Option<String>,
}

impl Invocation {
    fn new<S: AsRef<OsStr>>(args: &[S], local: bool) -> Self {
        let mut args = args.iter().map(|arg| arg.as_ref().to_string_lossy());
        let verb = args.next().unwrap_or_default();
        let raw_url = if matches!(verb.as_ref(), "fetch" | "ls-remote") {
            args.find(|arg| arg == "--")
                .and_then(|_| args.next())
                .map(|url| url.into_owned())
        } else {
            None
        };
        let access_command = raw_url
            .as_deref()
            .map(|url| super::remote::ls_remote_command(url, local));
        Self {
            command: format!("git {verb}"),
            access_command,
            raw_url,
        }
    }

    fn failure(self, status: ExitStatus, stderr: &[u8]) -> GitError {
        let prefix = stderr_prefix(stderr, self.raw_url.as_deref());
        let mut stderr = String::from_utf8_lossy(prefix).into_owned();
        if let Some(url) = self.raw_url.as_ref() {
            stderr = stderr.replace(url, &redact_url(url));
        }
        // Remove invisible characters before finding URL boundaries so they
        // cannot split a credential into a fragment the redactor misses.
        stderr.retain(|ch| matches!(ch, '\n' | '\t') || !crate::output::sanitize::is_unsafe(ch));
        stderr = redact_stderr(&stderr);
        let mut end = stderr.len().min(STDERR_EXCERPT);
        while !stderr.is_char_boundary(end) {
            end -= 1;
        }
        stderr.truncate(end);
        let stderr = stderr.trim().to_owned();
        GitError::CommandFailed {
            command: self.command,
            status,
            stderr,
            access_command: self.access_command,
        }
    }
}

const STDERR_EXCERPT: usize = 2048;

fn stderr_prefix<'a>(stderr: &'a [u8], url: Option<&str>) -> &'a [u8] {
    if stderr.len() <= STDERR_EXCERPT {
        return stderr;
    }

    let separator = |byte: &u8| byte.is_ascii_whitespace() || b"'\"<>".contains(byte);
    let prefix = &stderr[..STDERR_EXCERPT];
    if separator(&stderr[STDERR_EXCERPT]) {
        return prefix;
    }
    let start = prefix
        .iter()
        .rposition(separator)
        .map_or(0, |index| index + 1);
    let partial = &prefix[start..];
    // Omit a token truncated inside a URL. Its userinfo could otherwise be
    // mistaken for a hostname because the terminating @ is beyond the excerpt.
    if partial.windows(3).any(|bytes| bytes == b"://")
        || (!partial.is_empty() && url.is_some_and(|url| url.as_bytes().starts_with(partial)))
    {
        &prefix[..start]
    } else {
        prefix
    }
}

fn redact_url(url: &str) -> String {
    if let Some((scheme, rest)) = url.split_once("://") {
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let authority = &rest[..end];
        let host = authority.rsplit('@').next().unwrap_or(authority);
        let path = rest[end..].split(['?', '#']).next().unwrap_or_default();
        return format!("{scheme}://{host}{path}");
    }
    // scp-style URLs may contain an SSH user before the host.
    if let Some((address, _)) = url.split_once(':')
        && !address.contains(['/', '\\'])
        && address.contains('@')
        && let Some((_, host_and_path)) = url.split_once('@')
    {
        return host_and_path.to_owned();
    }
    url.to_owned()
}

/// Strip credentials, queries and fragments from URLs in tool output.
pub(crate) fn redact_stderr(stderr: &str) -> String {
    let mut redacted = String::with_capacity(stderr.len());
    let mut remaining = stderr;
    while let Some(separator) = remaining.find("://") {
        let scheme = remaining[..separator]
            .rfind(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '+' | '.' | '-'))
            .map_or(0, |index| {
                index + remaining[index..].chars().next().unwrap().len_utf8()
            });
        let end = remaining[separator + 3..]
            .find(|c: char| {
                c.is_whitespace() || c.is_control() || matches!(c, '\'' | '"' | '<' | '>')
            })
            .map_or(remaining.len(), |offset| separator + 3 + offset);
        redacted.push_str(&remaining[..scheme]);
        redacted.push_str(&redact_url(&remaining[scheme..end]));
        remaining = &remaining[end..];
    }
    redacted.push_str(remaining);
    redacted
}

#[derive(Debug)]
pub enum GitError {
    MissingGit,
    UnsupportedVersion,
    Timeout {
        command: String,
        duration: Duration,
    },
    LockTimeout {
        path: PathBuf,
    },
    CacheChanged {
        path: PathBuf,
    },
    OutputLimit(&'static str),
    Io(io::Error),
    Termination(io::Error),
    BatchCleanup {
        request: Box<GitError>,
        cleanup: Box<GitError>,
    },
    CommandFailed {
        command: String,
        status: ExitStatus,
        stderr: String,
        access_command: Option<String>,
    },
    InvalidOutput(&'static str),
    InvalidRef(String),
    RefNotFound(String),
    TagNotCommit {
        name: String,
        kind: String,
    },
    CommitMismatch {
        expected: String,
        actual: Option<String>,
        reference: String,
    },
}

impl fmt::Display for GitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingGit => f.write_str("Git was not found on PATH"),
            Self::UnsupportedVersion => f.write_str("Git 2.30 or newer is required"),
            Self::Timeout { command, duration } => {
                write!(
                    f,
                    "`{command}` timed out after {} seconds",
                    duration.as_secs_f64()
                )
            }
            Self::LockTimeout { path } => write!(
                f,
                "timed out waiting for Git cache lock at {}",
                path.display()
            ),
            Self::CacheChanged { .. } => {
                f.write_str("the package cache changed while ks was reading it")
            }
            Self::OutputLimit(stream) => write!(f, "Git {stream} exceeded the output limit"),
            Self::Io(_) => f.write_str("Git I/O failed"),
            Self::Termination(_) => f.write_str("could not stop the Git process tree"),
            Self::BatchCleanup { request, .. } => fmt::Display::fmt(request, f),
            Self::CommandFailed {
                command, status, ..
            } => write!(f, "`{command}` failed ({status})"),
            Self::InvalidOutput(detail) => write!(f, "invalid Git output: {detail}"),
            Self::InvalidRef(name) => write!(f, "invalid Git ref {name:?}"),
            Self::RefNotFound(name) => write!(f, "Git ref {name:?} was not found"),
            Self::TagNotCommit { name, .. } => write!(f, "tag {name} does not point at a commit"),
            Self::CommitMismatch {
                expected,
                actual: Some(actual),
                reference,
            } => write!(
                f,
                "expected Git commit {expected}, fetched {actual} from {reference}"
            ),
            Self::CommitMismatch {
                expected,
                actual: None,
                reference,
            } => write!(
                f,
                "expected Git commit {expected}, but it is unavailable from {reference}"
            ),
        }
    }
}

impl std::error::Error for GitError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) | Self::Termination(error) => Some(error),
            Self::BatchCleanup { request, .. } => Some(request.as_ref()),
            _ => None,
        }
    }
}

impl From<io::Error> for GitError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<GitError> for Diagnostic {
    fn from(error: GitError) -> Self {
        let diagnostic = Self::new(error.to_string(), ExitCode::Failure);
        let (cause, help) = match error {
            GitError::MissingGit => (
                "the Git executable is missing or needs developer tools".into(),
                "install or upgrade Git to version 2.30 or newer, then run git --version".into(),
            ),
            GitError::UnsupportedVersion => (
                "the Git executable on PATH did not report a supported version".into(),
                "install or upgrade Git to version 2.30 or newer".into(),
            ),
            GitError::Timeout { .. } => (
                "Git did not finish within the time allowed".into(),
                "retry the operation or check the network connection".into(),
            ),
            GitError::LockTimeout { .. } => (
                "another process holds the Git cache lock".into(),
                "wait for the other operation to finish and retry".into(),
            ),
            GitError::CacheChanged { path } => (
                format!("another ks command (for example ks cache clean) changed {}", path.display()),
                CACHE_READ_RETRY.into(),
            ),
            GitError::OutputLimit(stream) => (
                format!("the {stream} exceeded the maximum size Knacksack accepts"),
                "select a smaller source or check whether the remote emits excessive output".into(),
            ),
            GitError::Io(error) => (
                error.to_string(),
                "check that the Git cache is accessible and retry".into(),
            ),
            GitError::Termination(error) => (
                error.to_string(),
                "check the system process tools and stop any leftover Git or SSH processes before retrying".into(),
            ),
            GitError::BatchCleanup { request, cleanup } => {
                let detail = match *cleanup {
                    GitError::Termination(error) => format!("could not stop the Git process tree: {error}"),
                    other => other.to_string(),
                };
                return Self::from(*request).cause(detail);
            }
            GitError::CommandFailed { status, stderr, access_command, .. } => (
                if stderr.is_empty() { format!("Git exited with {status} and no error message") } else { stderr },
                access_command.map_or_else(
                    || "check the Git executable and cache, then retry the operation".into(),
                    |command| format!("run {command} to check access to the repository"),
                ),
            ),
            GitError::InvalidOutput(detail) => (
                detail.into(),
                "check git --version and verify that the remote and cache are readable".into(),
            ),
            GitError::InvalidRef(_) => (
                "the value is not a valid Git ref name or SHA-1 object ID".into(),
                "specify a valid branch or tag name, or a full 40-character commit ID".into(),
            ),
            GitError::RefNotFound(name) if name == "HEAD" => (
                "the remote has no default branch, which can happen in an empty repository".into(),
                "push a commit and set the default branch on the remote, or specify an existing branch".into(),
            ),
            GitError::RefNotFound(_) => (
                "the remote did not advertise the requested ref".into(),
                "check the branch or tag name and confirm it was pushed to the remote".into(),
            ),
            GitError::TagNotCommit { kind, .. } => (
                format!("the object advertised for this tag is a Git {kind}"),
                "select a tag that points at a commit, or specify a commit ID".into(),
            ),
            GitError::CommitMismatch { .. } => (
                "the tag may have moved or the branch may have been force pushed".into(),
                "restore the requested commit on the remote or run ks lock to resolve again".into(),
            ),
        };
        diagnostic.cause(cause).help(help)
    }
}
