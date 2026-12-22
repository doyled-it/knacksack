//! Environment snapshots and bounded, argument-vector agent commands.
//!
//! Unix commands run in their own process group, which is killed on timeout or
//! early stop. On Windows only the direct child is killed.

use std::ffi::OsString;
use std::fmt;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use super::{
    AdapterError,
    state::{StateEnv, state_dir},
};

const STREAM_CAP: usize = 1024 * 1024;
const POLL: Duration = Duration::from_millis(10);
const PIPE_GRACE: Duration = Duration::from_secs(2);

/// Agent paths and process runner supplied by the caller.
#[derive(Clone)]
pub struct AgentEnv {
    /// Absolute home directory, or an empty path when no default needs it.
    pub home: PathBuf,
    /// Knacksack's persistent agent state.
    pub state_dir: PathBuf,
    /// Optional Claude Code configuration directory.
    pub claude_config_dir: Option<PathBuf>,
    /// Optional Codex configuration directory.
    pub codex_home: Option<PathBuf>,
    /// Executable search path.
    pub path: Option<OsString>,
    /// Captured values of the platform's minimal environment variables.
    pub baseline: Vec<(String, String)>,
    /// Runner used for agent invocations.
    pub runner: Arc<dyn CommandRunner>,
    /// Source snapshots for comparing installed trees, when available.
    pub store: Option<crate::store::Store>,
}

impl AgentEnv {
    /// Build an explicit environment for a caller-provided home and state directory.
    pub fn new(home: PathBuf, state_dir: PathBuf, runner: Arc<dyn CommandRunner>) -> Self {
        Self {
            home,
            state_dir,
            claude_config_dir: None,
            codex_home: None,
            path: None,
            baseline: Vec::new(),
            runner,
            store: None,
        }
    }

    /// Snapshot the process environment with a caller-supplied runner.
    pub fn from_process(runner: Arc<dyn CommandRunner>) -> Result<Self, AdapterError> {
        let read_path = |key| absolute_override(std::env::var_os(key));
        let home =
            read_path("HOME").or_else(|| cfg!(windows).then(|| read_path("USERPROFILE")).flatten());
        let claude_config_dir = read_path("CLAUDE_CONFIG_DIR");
        let codex_home = read_path("CODEX_HOME");
        let state_dir = state_dir(&StateEnv {
            knacksack_state_dir: std::env::var_os("KNACKSACK_STATE_DIR").map(PathBuf::from),
            home: home.clone(),
            local_app_data: read_path("LOCALAPPDATA"),
            is_windows: cfg!(windows),
            is_macos: cfg!(target_os = "macos"),
        })?;
        if home.is_none() && (claude_config_dir.is_none() || codex_home.is_none()) {
            return Err(AdapterError::io(
                Path::new("HOME"),
                "the home directory is unavailable",
            ));
        }
        let baseline = baseline_names(cfg!(windows))
            .iter()
            .filter_map(|&name| std::env::var(name).ok().map(|value| (name.into(), value)))
            .collect();
        Ok(Self {
            home: home.unwrap_or_default(),
            state_dir,
            claude_config_dir,
            codex_home,
            path: std::env::var_os("PATH"),
            baseline,
            runner,
            store: None,
        })
    }

    /// Snapshot the process environment for use with the real runner.
    pub fn from_process_with_real_runner() -> Result<Self, AdapterError> {
        Self::from_process(Arc::new(RealRunner))
    }

    /// Resolve the configuration directory used by Claude Code.
    pub fn claude_dir(&self) -> PathBuf {
        self.claude_config_dir
            .as_ref()
            .filter(|dir| dir.is_absolute())
            .cloned()
            .unwrap_or_else(|| self.home.join(".claude"))
    }

    /// Resolve the configuration directory used by Codex.
    pub fn codex_dir(&self) -> PathBuf {
        self.codex_home
            .as_ref()
            .filter(|dir| dir.is_absolute())
            .cloned()
            .unwrap_or_else(|| self.home.join(".codex"))
    }

    /// Check whether the captured PATH resolves an executable without starting it.
    pub fn has_executable(&self, program: &str) -> bool {
        resolve_program(&self.spec(program, Vec::new())).is_ok()
    }

    /// Prepare an invocation with only the captured agent environment.
    pub fn spec(&self, program: impl Into<String>, args: Vec<String>) -> CommandSpec {
        let mut env: Vec<_> = self
            .baseline
            .iter()
            .filter(|(key, _)| baseline_names(cfg!(windows)).contains(&key.as_str()))
            .cloned()
            .collect();
        if self.home.is_absolute() {
            let home = self.home.to_string_lossy().into_owned();
            if cfg!(windows) {
                env.push(("USERPROFILE".into(), home.clone()));
            }
            env.push(("HOME".into(), home));
        }
        if let Some(path) = &self.path {
            env.push(("PATH".into(), path.to_string_lossy().into_owned()));
        }
        for (key, path) in [
            ("CLAUDE_CONFIG_DIR", self.claude_config_dir.as_ref()),
            ("CODEX_HOME", self.codex_home.as_ref()),
        ] {
            if let Some(path) = path.filter(|path| path.is_absolute()) {
                env.push((key.into(), path.to_string_lossy().into_owned()));
            }
        }
        CommandSpec {
            program: program.into(),
            args,
            cwd: None,
            timeout: Duration::from_secs(30),
            stdin: None,
            env,
            stop_when: None,
        }
    }
}

fn absolute_override(value: Option<OsString>) -> Option<PathBuf> {
    value.map(PathBuf::from).filter(|path| path.is_absolute())
}

fn baseline_names(is_windows: bool) -> &'static [&'static str] {
    if is_windows {
        &[
            "SystemRoot",
            "TEMP",
            "TMP",
            "APPDATA",
            "LOCALAPPDATA",
            "PATHEXT",
        ]
    } else {
        &["TMPDIR", "LANG", "LC_ALL"]
    }
}

/// Runs one command using the supplied argv and deadline.
pub trait CommandRunner: Send + Sync {
    /// Capture the program's output and exit status.
    fn run(&self, spec: &CommandSpec) -> Result<CommandOutput, RunError>;
}

/// Predicate checked against stdout after each received chunk.
pub type StopWhen = Arc<dyn Fn(&str) -> bool + Send + Sync>;

/// One agent invocation.
#[derive(Clone)]
pub struct CommandSpec {
    /// Executable name or path. A relative path requires an explicit directory component.
    pub program: String,
    /// Arguments in order, one string per argument.
    pub args: Vec<String>,
    /// Optional working directory.
    pub cwd: Option<PathBuf>,
    /// Maximum time for the direct child to finish.
    pub timeout: Duration,
    /// Bytes delivered to stdin. With `stop_when`, keep the pipe open until
    /// the child exits or is stopped. Otherwise follow the bytes with EOF.
    /// None connects stdin to null.
    pub stdin: Option<Vec<u8>>,
    /// The complete environment passed to the child, with no inherited values.
    pub env: Vec<(String, String)>,
    /// When true, kill the child and return captured output with its termination status.
    pub stop_when: Option<StopWhen>,
}

impl fmt::Debug for CommandSpec {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output
            .debug_struct("CommandSpec")
            .field("program", &self.program)
            .field("args", &self.args)
            .field("cwd", &self.cwd)
            .field("timeout", &self.timeout)
            .field("stdin_bytes", &self.stdin.as_ref().map(Vec::len))
            .field(
                "env_keys",
                &self.env.iter().map(|(name, _)| name).collect::<Vec<_>>(),
            )
            .field("stop_when", &self.stop_when.is_some())
            .finish()
    }
}

/// Captured output, including nonzero exit status.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandOutput {
    /// Exit status code, or -1 for termination without a code.
    pub status: i32,
    /// Standard output decoded as UTF-8, with replacement for malformed bytes.
    pub stdout: String,
    /// Standard error decoded as UTF-8, with replacement for malformed bytes.
    pub stderr: String,
}

impl CommandOutput {
    pub(super) fn stdout_excerpt(&self) -> String {
        let lines = self
            .stdout
            .trim()
            .lines()
            .take(3)
            .collect::<Vec<_>>()
            .join(" ");
        crate::git::process::redact_stderr(&crate::output::sanitize::text(&lines))
            .chars()
            .take(300)
            .collect()
    }

    pub(super) fn failure_detail(&self) -> String {
        let stderr = self.stderr.trim();
        if stderr.is_empty() {
            self.stdout_excerpt()
        } else {
            stderr.to_owned()
        }
    }
}

/// Failure to run a command or collect its output.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RunError {
    /// The executable or its interpreter could not be found.
    NotFound,
    /// The direct child did not exit before its deadline.
    TimedOut {
        /// Deadline in seconds, rounded up.
        secs: u64,
    },
    /// The operating system reported an I/O error.
    Io(String),
    /// Either output stream exceeded 1 MiB.
    TooMuchOutput,
}

impl fmt::Display for RunError {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => output.write_str("executable not found"),
            Self::TimedOut { secs } => write!(output, "command timed out after {secs} seconds"),
            Self::Io(message) => output.write_str(message),
            Self::TooMuchOutput => output.write_str("command exceeded the 1 MiB output limit"),
        }
    }
}

impl std::error::Error for RunError {}

impl From<io::Error> for RunError {
    fn from(error: io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

/// Launches a child using only the explicit command specification.
#[derive(Clone, Copy, Debug, Default)]
pub struct RealRunner;

const WINDOWS_EXTENSIONS: &str = ".COM;.EXE;.BAT;.CMD";

fn env_value<'a>(spec: &'a CommandSpec, name: &str) -> Option<&'a str> {
    spec.env.iter().rev().find_map(|(key, value)| {
        (key == name || (cfg!(windows) && key.eq_ignore_ascii_case(name))).then_some(value.as_str())
    })
}

fn resolve_program(spec: &CommandSpec) -> Result<PathBuf, RunError> {
    let program = Path::new(&spec.program);
    if program.as_os_str().is_empty() {
        return Err(RunError::NotFound);
    }
    let program_paths = if program.file_name() != Some(program.as_os_str()) {
        let cwd = spec.cwd.as_deref().unwrap_or_else(|| Path::new("."));
        vec![std::path::absolute(cwd.join(program))?]
    } else {
        env_value(spec, "PATH")
            .into_iter()
            .flat_map(std::env::split_paths)
            .filter(|directory| directory.is_absolute())
            .map(|directory| directory.join(program))
            .collect()
    };
    let mut found_inaccessible = false;
    for program in program_paths {
        for candidate in program_candidates(program, env_value(spec, "PATHEXT"), cfg!(windows)) {
            match candidate.metadata() {
                Ok(metadata) if metadata.is_file() => {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        if metadata.permissions().mode() & 0o111 == 0 {
                            found_inaccessible = true;
                            continue;
                        }
                    }
                    return Ok(candidate);
                }
                Ok(_) => (),
                Err(error) if error.kind() == io::ErrorKind::NotFound => (),
                Err(error) if error.kind() == io::ErrorKind::NotADirectory => (),
                Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                    found_inaccessible = true
                }
                Err(error) => return Err(error.into()),
            }
        }
    }
    if found_inaccessible {
        Err(RunError::Io(format!("cannot execute {}", spec.program)))
    } else {
        Err(RunError::NotFound)
    }
}

fn program_candidates(program: PathBuf, pathext: Option<&str>, is_windows: bool) -> Vec<PathBuf> {
    if !is_windows || program.extension().is_some() {
        return vec![program];
    }
    pathext
        .filter(|extensions| !extensions.is_empty())
        .unwrap_or(WINDOWS_EXTENSIONS)
        .split(';')
        .filter_map(|extension| extension.strip_prefix('.'))
        .filter(|extension| {
            !extension.is_empty() && extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
        })
        .map(|extension| program.with_extension(extension))
        .collect()
}

fn validate_batch_arguments(
    program: &Path,
    args: &[String],
    is_windows: bool,
) -> Result<(), RunError> {
    let is_batch = program
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"));
    // cmd.exe expands percent expressions even inside quoted batch arguments.
    if is_windows && is_batch && args.iter().any(|arg| arg.contains('%')) {
        return Err(RunError::Io(
            "Windows batch file arguments cannot contain percent signs".into(),
        ));
    }
    Ok(())
}

impl CommandRunner for RealRunner {
    fn run(&self, spec: &CommandSpec) -> Result<CommandOutput, RunError> {
        crate::progress::agent(&spec.program, &spec.args);
        let program = resolve_program(spec)?;
        validate_batch_arguments(&program, &spec.args, cfg!(windows))?;
        let mut command = Command::new(program);
        command
            .args(&spec.args)
            .env_clear()
            .envs(spec.env.iter().cloned());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        if let Some(cwd) = &spec.cwd {
            command.current_dir(cwd);
        }
        let mut streams = platform::Streams::attach(&mut command, spec)?;
        let start = Instant::now();
        let mut child = command.spawn().map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                RunError::NotFound
            } else {
                error.into()
            }
        })?;
        // Close the parent's copies of the child stream handles.
        drop(command);
        let result = capture(&mut child, start, spec, &mut streams);
        if result.is_err() {
            terminate(&mut child);
            let _ = child.wait();
        }
        result
    }
}

fn capture(
    child: &mut Child,
    start: Instant,
    spec: &CommandSpec,
    streams: &mut platform::Streams<'_>,
) -> Result<CommandOutput, RunError> {
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let mut exited = None;
    loop {
        if exited.is_none() {
            if let Some(status) = child.try_wait()? {
                exited = Some((status, Instant::now()));
                streams.close_input();
            } else if start.elapsed() >= spec.timeout {
                return Err(RunError::TimedOut {
                    secs: spec
                        .timeout
                        .as_secs()
                        .saturating_add(u64::from(spec.timeout.subsec_nanos() != 0)),
                });
            }
        }
        streams.feed_input(spec.stop_when.is_some())?;
        let stdout_read = read_stream(&mut streams.stdout, &mut stdout)?;
        let stderr_read = read_stream(&mut streams.stderr, &mut stderr)?;
        if stdout_read == StreamRead::Chunk
            && spec
                .stop_when
                .as_ref()
                .is_some_and(|stop| stop(&String::from_utf8_lossy(&stdout)))
        {
            terminate(child);
            return Ok(output(child.wait()?, stdout, stderr));
        }
        if let Some((status, when)) = exited
            && ((stdout_read == StreamRead::Eof && stderr_read == StreamRead::Eof)
                || when.elapsed() >= PIPE_GRACE
                || start.elapsed() >= spec.timeout)
        {
            return Ok(output(status, stdout, stderr));
        }
        if stdout_read != StreamRead::Chunk && stderr_read != StreamRead::Chunk {
            thread::sleep(POLL);
        }
    }
}

fn output(status: std::process::ExitStatus, stdout: Vec<u8>, stderr: Vec<u8>) -> CommandOutput {
    CommandOutput {
        status: status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum StreamRead {
    Chunk,
    Pending,
    Eof,
}

fn read_stream(reader: &mut impl Read, stream: &mut Vec<u8>) -> Result<StreamRead, RunError> {
    let mut buffer = [0; 8192];
    match reader.read(&mut buffer) {
        Ok(0) => Ok(StreamRead::Eof),
        Ok(count) => {
            if stream.len() + count > STREAM_CAP {
                return Err(RunError::TooMuchOutput);
            }
            stream.extend_from_slice(&buffer[..count]);
            Ok(StreamRead::Chunk)
        }
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
            ) =>
        {
            Ok(StreamRead::Pending)
        }
        Err(error) => Err(error.into()),
    }
}

fn terminate(child: &mut Child) {
    #[cfg(unix)]
    {
        // Use the system kill utility to signal the process group without FFI.
        let _ = Command::new("/bin/kill")
            .args(["-KILL", "--", &format!("-{}", child.id())])
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
}

#[cfg(unix)]
mod platform {
    use std::io::Write;
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixStream;

    use super::*;

    pub(super) struct Streams<'a> {
        pub(super) stdout: UnixStream,
        pub(super) stderr: UnixStream,
        stdin: Option<(UnixStream, &'a [u8])>,
    }

    impl<'a> Streams<'a> {
        pub(super) fn attach(command: &mut Command, spec: &'a CommandSpec) -> io::Result<Self> {
            let (stdout, child_stdout) = channel()?;
            let (stderr, child_stderr) = channel()?;
            command.stdout(child_stdout).stderr(child_stderr);
            let stdin = if let Some(bytes) = &spec.stdin {
                let (writer, child_stdin) = channel()?;
                command.stdin(child_stdin);
                Some((writer, bytes.as_slice()))
            } else {
                command.stdin(Stdio::null());
                None
            };
            Ok(Self {
                stdout,
                stderr,
                stdin,
            })
        }

        pub(super) fn feed_input(&mut self, keep_open: bool) -> io::Result<()> {
            if let Some((writer, remaining)) = &mut self.stdin {
                if !remaining.is_empty() {
                    match writer.write(remaining) {
                        Ok(count) => *remaining = &remaining[count..],
                        Err(error)
                            if matches!(
                                error.kind(),
                                io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset
                            ) =>
                        {
                            self.stdin = None;
                            return Ok(());
                        }
                        Err(error)
                            if matches!(
                                error.kind(),
                                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                            ) => {}
                        Err(error) => return Err(error),
                    }
                }
                if remaining.is_empty() && !keep_open {
                    self.close_input();
                }
            }
            Ok(())
        }

        pub(super) fn close_input(&mut self) {
            self.stdin = None;
        }
    }

    // Use nonblocking parent endpoints so neither a stuck descendant nor a full
    // stdin buffer can leave a reader or writer blocked after the deadline.
    fn channel() -> io::Result<(UnixStream, Stdio)> {
        let (parent, child) = UnixStream::pair()?;
        parent.set_nonblocking(true)?;
        Ok((parent, Stdio::from(OwnedFd::from(child))))
    }
}

#[cfg(windows)]
mod platform {
    use std::fs::{self, File};
    use std::io::{PipeWriter, Write};
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    pub(super) struct Streams<'a> {
        pub(super) stdout: File,
        pub(super) stderr: File,
        _scratch: Scratch,
        stdin: Option<(PipeWriter, &'a [u8])>,
        writer: Option<thread::JoinHandle<io::Result<()>>>,
        close_input: Option<std::sync::mpsc::Sender<()>>,
    }

    impl<'a> Streams<'a> {
        pub(super) fn attach(command: &mut Command, spec: &'a CommandSpec) -> io::Result<Self> {
            // Poll regular files on Windows, where a descendant may otherwise
            // hold an inherited anonymous pipe open after the child is killed.
            let scratch = Scratch::create(spec)?;
            let mut redirect = |name, is_stdout| -> io::Result<File> {
                let path = scratch.0.join(name);
                let writer = File::create_new(&path)?;
                if is_stdout {
                    command.stdout(writer);
                } else {
                    command.stderr(writer);
                }
                File::open(path)
            };
            let stdout = redirect("stdout", true)?;
            let stderr = redirect("stderr", false)?;
            let stdin = if let Some(bytes) = &spec.stdin
                && spec.stop_when.is_some()
            {
                let (reader, writer) = io::pipe()?;
                command.stdin(reader);
                Some((writer, bytes.as_slice()))
            } else if let Some(bytes) = &spec.stdin {
                let path = scratch.0.join("stdin");
                fs::write(&path, bytes)?;
                command.stdin(File::open(path)?);
                None
            } else {
                command.stdin(Stdio::null());
                None
            };
            Ok(Self {
                stdout,
                stderr,
                _scratch: scratch,
                stdin,
                writer: None,
                close_input: None,
            })
        }

        pub(super) fn feed_input(&mut self, _keep_open: bool) -> io::Result<()> {
            if let Some((mut writer, bytes)) = self.stdin.take() {
                let bytes = bytes.to_vec();
                let (close_input, closed) = std::sync::mpsc::channel();
                self.close_input = Some(close_input);
                self.writer =
                    Some(
                        thread::Builder::new().spawn(move || match writer.write_all(&bytes) {
                            Ok(()) => {
                                let _ = closed.recv();
                                Ok(())
                            }
                            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
                            Err(error) => Err(error),
                        })?,
                    );
            }
            if self
                .writer
                .as_ref()
                .is_some_and(thread::JoinHandle::is_finished)
            {
                self.writer
                    .take()
                    .expect("finished writer exists")
                    .join()
                    .map_err(|_| io::Error::other("agent stdin writer panicked"))??;
            }
            Ok(())
        }

        pub(super) fn close_input(&mut self) {
            self.stdin = None;
            self.close_input = None;
        }
    }

    struct Scratch(PathBuf);

    impl Scratch {
        fn create(spec: &CommandSpec) -> io::Result<Self> {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let base = ["TEMP", "TMP"]
                .into_iter()
                .filter_map(|key| env_value(spec, key))
                .map(PathBuf::from)
                .find(|path| path.is_absolute())
                .unwrap_or_else(std::env::temp_dir);
            loop {
                let nonce = NEXT.fetch_add(1, Ordering::Relaxed);
                let path = base.join(format!(".ks-agent-{}-{nonce}", std::process::id()));
                match fs::create_dir(&path) {
                    Ok(()) => return Ok(Self(path)),
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
                    Err(error) => return Err(error),
                }
            }
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

#[cfg(test)]
pub(crate) use fake::FakeRunner;

#[cfg(test)]
mod fake {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use super::*;

    type Reply = Result<CommandOutput, RunError>;
    type Handler = Box<dyn Fn(&CommandSpec) -> Reply + Send + Sync>;

    #[derive(Default)]
    struct State {
        calls: Vec<CommandSpec>,
        replies: VecDeque<(String, Vec<String>, Reply)>,
    }

    pub(crate) struct FakeRunner {
        state: Mutex<State>,
        handler: Option<Handler>,
    }

    impl FakeRunner {
        /// Set up a runner with no canned outputs.
        pub(crate) fn new() -> Self {
            Self {
                state: Mutex::default(),
                handler: None,
            }
        }

        /// Compute the result of each call from its full command spec.
        pub(crate) fn with_handler(
            handler: impl Fn(&CommandSpec) -> Reply + Send + Sync + 'static,
        ) -> Self {
            Self {
                handler: Some(Box::new(handler)),
                ..Self::new()
            }
        }

        /// Queue one response for an exact program and argument vector.
        pub(crate) fn push(&self, program: &str, args: &[&str], reply: Reply) {
            self.state.lock().unwrap().replies.push_back((
                program.into(),
                args.iter().map(|arg| (*arg).into()).collect(),
                reply,
            ));
        }

        /// Return every command invocation in the order received.
        pub(crate) fn calls(&self) -> Vec<CommandSpec> {
            self.state.lock().unwrap().calls.clone()
        }
    }

    impl CommandRunner for FakeRunner {
        fn run(&self, spec: &CommandSpec) -> Reply {
            if spec.program == "codex"
                && spec
                    .args
                    .get(..2)
                    .is_some_and(|args| args == ["plugin", "list"])
            {
                assert!(
                    spec.args.iter().any(|arg| arg
                        .strip_prefix("--marketplace=")
                        .is_some_and(|name| !name.is_empty())),
                    "unscoped plugin list: {:?}",
                    spec.args
                );
            }
            let mut state = self.state.lock().unwrap();
            state.calls.push(spec.clone());
            if let Some(index) = state
                .replies
                .iter()
                .position(|(program, args, _)| *program == spec.program && *args == spec.args)
            {
                return state
                    .replies
                    .remove(index)
                    .expect("matching response exists")
                    .2;
            }
            drop(state);
            if let Some(handler) = &self.handler {
                return handler(spec);
            }
            Err(RunError::Io(format!(
                "no canned response for {} {:?}",
                spec.program, spec.args
            )))
        }
    }
}

#[cfg(test)]
mod tests;
