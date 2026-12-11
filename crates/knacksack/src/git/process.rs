//! Bounded execution of the system Git executable.

use std::ffi::OsStr;
use std::fmt;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use crate::{ExitCode, output::diagnostic::Diagnostic};

pub(super) const POLL: Duration = Duration::from_millis(10);
const STDOUT_CAP: usize = 32 * 1024 * 1024;
const STDERR_CAP: usize = 128 * 1024;
static SYSTEM_VERSION: Mutex<bool> = Mutex::new(false);

/// Optional config isolation for fixture Git processes.
#[derive(Clone, Debug)]
pub struct GitEnv {
    home: PathBuf,
    config_global: PathBuf,
}

impl GitEnv {
    pub fn isolated(home: impl Into<PathBuf>, config_global: impl Into<PathBuf>) -> Self {
        Self {
            home: home.into(),
            config_global: config_global.into(),
        }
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
    }
}

/// A runner for system Git. Clones share the same successful version check.
#[derive(Clone, Debug)]
pub struct Git {
    timeout: Duration,
    env: Option<GitEnv>,
    version: Option<Arc<Mutex<bool>>>,
    #[cfg(test)]
    executable: PathBuf,
}

impl Default for Git {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(120),
            env: None,
            version: None,
            #[cfg(test)]
            executable: PathBuf::from("git"),
        }
    }
}

impl Git {
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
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
            let output = self
                .execute(None, &["--version"], false, None, |stdout| {
                    capture(stdout, 4096, "stdout")
                })
                .map_err(|error| match error {
                    // setsid reports a missing executable with the exec failure status.
                    GitError::CommandFailed(status) if status.code() == Some(127) => {
                        GitError::MissingGit
                    }
                    other => other,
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
        cwd: Option<&Path>,
        args: &[S],
        local: bool,
    ) -> Result<Vec<u8>, GitError> {
        self.check_version()?;
        self.execute(cwd, args, local, None, |stdout| {
            capture(stdout, STDOUT_CAP, "stdout")
        })
    }

    pub(super) fn batch<T: Send + 'static>(
        &self,
        cwd: &Path,
        input: Vec<u8>,
        read: impl FnOnce(ChildStdout) -> Result<T, GitError> + Send + 'static,
    ) -> Result<T, GitError> {
        self.check_version()?;
        self.execute(
            Some(cwd),
            &["cat-file", "--batch"],
            false,
            Some(input),
            read,
        )
    }

    fn execute<S: AsRef<OsStr>, T: Send + 'static>(
        &self,
        cwd: Option<&Path>,
        args: &[S],
        local: bool,
        input: Option<Vec<u8>>,
        read: impl FnOnce(ChildStdout) -> Result<T, GitError> + Send + 'static,
    ) -> Result<T, GitError> {
        let mut command = system_command(self.executable());

        if let Some(cwd) = cwd {
            command
                .current_dir(cwd)
                .arg("--git-dir=.")
                .env_remove("GIT_COMMON_DIR")
                .env_remove("GIT_OBJECT_DIRECTORY")
                .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
                .env_remove("GIT_NAMESPACE")
                .env_remove("GIT_SHALLOW_FILE");
        }
        if let Some(env) = &self.env {
            env.apply(&mut command);
        }
        // Keep the user's SSH command and variant, including settings from Git config.
        let protocol = if local && cfg!(test) {
            "https:ssh:file"
        } else {
            "https:ssh"
        };
        let hooks = if cfg!(windows) {
            "core.hooksPath=NUL"
        } else {
            "core.hooksPath=/dev/null"
        };
        let started = Instant::now();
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
                hooks,
                "-c",
                "submodule.recurse=false",
                "-c",
                "gc.auto=0",
            ])
            .args(args)
            .stdin(if input.is_some() {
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
        let mut child = Running(child);
        let stdout = child.0.stdout.take().expect("stdout was piped");
        let stderr = child.0.stderr.take().expect("stderr was piped");
        let output = background(move || read(stdout));
        let errors = background(move || capture(stderr, STDERR_CAP, "stderr"));
        let input = input.map(|bytes| {
            let mut stdin = child.0.stdin.take().expect("stdin was piped");
            background(move || stdin.write_all(&bytes).map_err(GitError::Io))
        });

        self.wait(&mut child, started, output, errors, input)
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
        output: mpsc::Receiver<Result<T, GitError>>,
        errors: mpsc::Receiver<Result<Vec<u8>, GitError>>,
        input: Option<mpsc::Receiver<Result<(), GitError>>>,
    ) -> Result<T, GitError> {
        let (mut stdout, mut stderr) = (None, None);
        let mut input_result = input.is_none().then_some(Ok(()));
        loop {
            let status = child.0.try_wait()?;
            poll(&mut stdout, &output)?;
            poll(&mut stderr, &errors)?;
            if let Some(input) = &input {
                poll(&mut input_result, input)?;
            }
            match (status, stdout, stderr, input_result) {
                (_, Some(Err(error)), _, _) | (_, _, Some(Err(error)), _) => return Err(error),
                (Some(status), _, Some(Ok(_)), _) if !status.success() => {
                    return Err(GitError::CommandFailed(status));
                }
                (Some(_), Some(Ok(output)), Some(Ok(_)), Some(written)) => {
                    return written.map(|()| output);
                }
                (_, output, errors, written) => {
                    (stdout, stderr, input_result) = (output, errors, written)
                }
            }
            let remaining = self.timeout.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                return Err(GitError::Timeout);
            }
            thread::sleep(POLL.min(remaining));
        }
    }
}

fn system_command(executable: &OsStr) -> Command {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;

        // The OS utility execs Git in a new session and process group.
        let setsid = Path::new("/usr/bin/setsid");
        if setsid.is_file() {
            let mut command = Command::new(setsid);
            command.arg("--").arg(executable);
            return command;
        }

        #[cfg(target_os = "macos")]
        {
            let perl = Path::new("/usr/bin/perl");
            if perl.is_file() {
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

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            #[cfg(unix)]
            let _ = Command::new("/bin/kill")
                .args(["-s", "KILL", "--", &format!("-{}", self.0.id())])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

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

fn capture(stream: impl Read, cap: usize, name: &'static str) -> Result<Vec<u8>, GitError> {
    let mut bytes = Vec::new();
    stream.take(cap as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > cap {
        return Err(GitError::OutputLimit(name));
    }
    Ok(bytes)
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

#[derive(Debug)]
pub enum GitError {
    MissingGit,
    UnsupportedVersion,
    Timeout,
    LockTimeout {
        path: PathBuf,
    },
    OutputLimit(&'static str),
    Io(io::Error),
    CommandFailed(std::process::ExitStatus),
    InvalidOutput(&'static str),
    InvalidRef(String),
    RefNotFound(String),
    CommitMismatch {
        expected: String,
        actual: Option<String>,
    },
}

impl fmt::Display for GitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingGit => f.write_str("Git was not found on PATH"),
            Self::UnsupportedVersion => f.write_str("Git 2.30 or newer is required"),
            Self::Timeout => f.write_str("Git command timed out"),
            Self::LockTimeout { path } => write!(
                f,
                "timed out waiting for Git cache lock at {}",
                path.display()
            ),
            Self::OutputLimit(stream) => write!(f, "Git {stream} exceeded the output limit"),
            Self::Io(error) => write!(f, "{error}"),
            Self::CommandFailed(status) => write!(f, "Git command failed ({status})"),
            Self::InvalidOutput(detail) => write!(f, "invalid Git output: {detail}"),
            Self::InvalidRef(name) => write!(f, "invalid Git ref {name:?}"),
            Self::RefNotFound(name) => write!(f, "Git ref {name:?} was not found"),
            Self::CommitMismatch {
                expected,
                actual: Some(actual),
            } => {
                write!(f, "expected Git commit {expected}, fetched {actual}")
            }
            Self::CommitMismatch {
                expected,
                actual: None,
            } => {
                write!(f, "expected Git commit {expected}, but it is unavailable")
            }
        }
    }
}

impl std::error::Error for GitError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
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
        match error {
            GitError::MissingGit | GitError::UnsupportedVersion => {
                diagnostic.help("install or upgrade Git to version 2.30 or newer")
            }
            GitError::CommandFailed(_) => {
                diagnostic.help("run git ls-remote -- <url> to check access to the repository")
            }
            GitError::CommitMismatch { .. } => diagnostic
                .cause("the tag may have moved or the branch may have been force pushed")
                .help("restore the requested commit on the remote or run ks lock to resolve again"),
            _ => diagnostic,
        }
    }
}
