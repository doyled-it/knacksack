//! Environment snapshots and bounded, argument-vector agent commands.

use std::ffi::OsString;
use std::fmt;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use super::{
    AdapterError,
    state::{StateEnv, state_dir},
};

const STREAM_CAP: u64 = 1024 * 1024;
const POLL: Duration = Duration::from_millis(10);

/// Agent paths and process runner supplied by the caller.
pub struct AgentEnv {
    /// Home directory passed to each agent.
    pub home: PathBuf,
    /// Knacksack's persistent agent state.
    pub state_dir: PathBuf,
    /// Optional Claude Code configuration directory.
    pub claude_config_dir: Option<PathBuf>,
    /// Optional Codex configuration directory.
    pub codex_home: Option<PathBuf>,
    /// Executable search path.
    pub path: Option<OsString>,
    /// Runner used for agent invocations.
    pub runner: Arc<dyn CommandRunner>,
}

impl AgentEnv {
    /// Snapshot the process environment with a caller-supplied runner.
    pub fn from_process(runner: Arc<dyn CommandRunner>) -> Result<Self, AdapterError> {
        Self::snapshot(Some(runner))
    }

    /// Snapshot the process environment and create a real runner from the same values.
    pub fn from_process_with_real_runner() -> Result<Self, AdapterError> {
        Self::snapshot(None)
    }

    fn snapshot(runner: Option<Arc<dyn CommandRunner>>) -> Result<Self, AdapterError> {
        let home = std::env::home_dir();
        let state_dir = state_dir(&StateEnv {
            knacksack_state_dir: std::env::var_os("KNACKSACK_STATE_DIR").map(PathBuf::from),
            home: home.clone(),
            local_app_data: std::env::var_os("LOCALAPPDATA").map(PathBuf::from),
            is_windows: cfg!(windows),
            is_macos: cfg!(target_os = "macos"),
        })?;
        let home = home.ok_or_else(|| {
            AdapterError::io(Path::new("HOME"), "the home directory is unavailable")
        })?;
        let claude_config_dir = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from);
        let codex_home = std::env::var_os("CODEX_HOME").map(PathBuf::from);
        let path = std::env::var_os("PATH");
        let runner = runner.unwrap_or_else(|| {
            let real = RealRunner {
                home: home.clone(),
                claude_config_dir: claude_config_dir.clone(),
                codex_home: codex_home.clone(),
                path: path.clone(),
                #[cfg(windows)]
                pathext: std::env::var_os("PATHEXT").unwrap_or_else(|| WINDOWS_EXTENSIONS.into()),
            };
            Arc::new(real)
        });
        Ok(Self {
            home,
            state_dir,
            claude_config_dir,
            codex_home,
            path,
            runner,
        })
    }

    /// Resolve the configuration directory used by Claude Code.
    pub fn claude_dir(&self) -> PathBuf {
        self.claude_config_dir
            .clone()
            .unwrap_or_else(|| self.home.join(".claude"))
    }

    /// Resolve the configuration directory used by Codex.
    pub fn codex_dir(&self) -> PathBuf {
        self.codex_home
            .clone()
            .unwrap_or_else(|| self.home.join(".codex"))
    }
}

/// Runs one command using the supplied argv and deadline.
pub trait CommandRunner {
    /// Capture the program's output and exit status.
    fn run(&self, spec: &CommandSpec) -> Result<CommandOutput, RunError>;
}

/// One agent invocation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandSpec {
    /// Executable name or path.
    pub program: String,
    /// Arguments in order, one string per argument.
    pub args: Vec<String>,
    /// Optional working directory.
    pub cwd: Option<PathBuf>,
    /// Maximum duration for the command and output collection.
    pub timeout: Duration,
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

/// Failure to run a command or collect its output.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RunError {
    /// The executable could not be found.
    NotFound,
    /// The deadline elapsed before the command and output collection finished.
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

/// Launches a child with only the agent-specific environment and null stdin.
///
/// On Windows the executable is resolved before spawning. The standard library
/// dispatches a resolved batch shim using Windows' batch-file argument quoting.
#[derive(Clone, Debug)]
pub struct RealRunner {
    home: PathBuf,
    claude_config_dir: Option<PathBuf>,
    codex_home: Option<PathBuf>,
    path: Option<OsString>,
    #[cfg(windows)]
    pathext: OsString,
}

#[cfg(windows)]
const WINDOWS_EXTENSIONS: &str = ".COM;.EXE;.BAT;.CMD";

impl RealRunner {
    /// Copy the explicit environment. Windows uses the default executable extensions
    /// here. Use the process constructor to honor the process's PATHEXT.
    pub fn new(env: &AgentEnv) -> Self {
        Self {
            home: env.home.clone(),
            claude_config_dir: env.claude_config_dir.clone(),
            codex_home: env.codex_home.clone(),
            path: env.path.clone(),
            #[cfg(windows)]
            pathext: WINDOWS_EXTENSIONS.into(),
        }
    }

    fn program(&self, spec: &CommandSpec) -> Result<PathBuf, RunError> {
        let program = Path::new(&spec.program);
        if program.as_os_str().is_empty() {
            return Err(RunError::NotFound);
        }
        let cwd = spec.cwd.as_deref().unwrap_or_else(|| Path::new("."));
        let program_paths = if program.file_name() != Some(program.as_os_str()) {
            vec![cwd.join(program)]
        } else {
            self.path
                .as_deref()
                .into_iter()
                .flat_map(std::env::split_paths)
                .map(|directory| cwd.join(directory).join(program))
                .collect()
        };
        let mut found_inaccessible = false;
        for program in program_paths {
            let program = std::path::absolute(program)?;
            #[cfg(windows)]
            let candidates = windows_candidates(program, &self.pathext);
            #[cfg(not(windows))]
            let candidates = [program];
            for candidate in candidates {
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
}

#[cfg(windows)]
fn windows_candidates(program: PathBuf, pathext: &std::ffi::OsStr) -> Vec<PathBuf> {
    if program.extension().is_some() {
        vec![program]
    } else {
        pathext
            .to_string_lossy()
            .split(';')
            .filter_map(|extension| extension.strip_prefix('.'))
            .filter(|extension| {
                !extension.is_empty() && extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
            })
            .map(|extension| program.with_extension(extension))
            .collect()
    }
}

impl CommandRunner for RealRunner {
    fn run(&self, spec: &CommandSpec) -> Result<CommandOutput, RunError> {
        let mut command = Command::new(self.program(spec)?);
        command
            .args(&spec.args)
            .env_clear()
            .env("HOME", &self.home)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command
                .env("USERPROFILE", &self.home)
                .creation_flags(CREATE_NO_WINDOW);
        }
        if let Some(path) = &self.path {
            command.env("PATH", path);
        }
        if let Some(dir) = &self.claude_config_dir {
            command.env("CLAUDE_CONFIG_DIR", dir);
        }
        if let Some(dir) = &self.codex_home {
            command.env("CODEX_HOME", dir);
        }
        if let Some(cwd) = &spec.cwd {
            command.current_dir(cwd);
        }
        let start = Instant::now();
        let mut child = command.spawn().map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                RunError::NotFound
            } else {
                error.into()
            }
        })?;
        let result = capture(&mut child, start, spec.timeout);
        if result.is_err() {
            let _ = child.kill();
            child.wait()?;
        }
        result
    }
}

#[derive(Clone, Copy)]
enum Stream {
    Stdout,
    Stderr,
}

fn capture(
    child: &mut Child,
    start: Instant,
    timeout: Duration,
) -> Result<CommandOutput, RunError> {
    let (sender, receiver) = mpsc::channel();
    let stdout = child.stdout.take().expect("stdout is piped");
    let stderr = child.stderr.take().expect("stderr is piped");
    spawn_reader(stdout, Stream::Stdout, sender.clone())?;
    spawn_reader(stderr, Stream::Stderr, sender)?;
    let (mut stdout, mut stderr, mut status) = (None, None, None);
    let mut finished = 0;
    loop {
        let remaining = timeout.saturating_sub(start.elapsed());
        if remaining.is_zero() {
            return Err(RunError::TimedOut {
                secs: timeout
                    .as_secs()
                    .saturating_add(u64::from(timeout.subsec_nanos() != 0)),
            });
        }
        if status.is_none() {
            status = child.try_wait()?;
        }
        if finished == 2 {
            if let Some(status) = status {
                return Ok(CommandOutput {
                    status: status.code().unwrap_or(-1),
                    stdout: stdout.unwrap_or_default(),
                    stderr: stderr.unwrap_or_default(),
                });
            }
            thread::sleep(remaining.min(POLL));
            continue;
        }
        match receiver.recv_timeout(remaining.min(POLL)) {
            Ok((stream, data)) => {
                let slot = match stream {
                    Stream::Stdout => &mut stdout,
                    Stream::Stderr => &mut stderr,
                };
                *slot = Some(data?);
                finished += 1;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => (),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(RunError::Io(
                    "output reader stopped before collecting the agent's output".into(),
                ));
            }
        }
    }
}

fn spawn_reader(
    reader: impl Read + Send + 'static,
    stream: Stream,
    sender: mpsc::Sender<(Stream, Result<String, RunError>)>,
) -> io::Result<()> {
    thread::Builder::new().spawn(move || {
        let mut bytes = Vec::new();
        let output = match reader.take(STREAM_CAP + 1).read_to_end(&mut bytes) {
            Ok(count) if count as u64 > STREAM_CAP => Err(RunError::TooMuchOutput),
            Ok(_) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
            Err(error) => Err(error.into()),
        };
        let _ = sender.send((stream, output));
    })?;
    Ok(())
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
mod tests {
    use super::*;

    fn command(program: &str, args: &[&str]) -> CommandSpec {
        CommandSpec {
            program: program.into(),
            args: args.iter().map(|arg| (*arg).into()).collect(),
            cwd: None,
            timeout: Duration::from_secs(10),
        }
    }

    fn shell(script: &str) -> CommandSpec {
        if cfg!(windows) {
            command("cmd.exe", &["/D", "/C", script])
        } else {
            command("/bin/sh", &["-c", script])
        }
    }

    fn env(home: &Path) -> AgentEnv {
        AgentEnv {
            home: home.to_owned(),
            state_dir: home.join("state"),
            claude_config_dir: Some(home.join("custom-claude")),
            codex_home: None,
            path: Some(if cfg!(windows) {
                r"C:\Windows\System32".into()
            } else {
                "/bin:/usr/bin".into()
            }),
            runner: Arc::new(FakeRunner::new()),
        }
    }

    #[test]
    fn fake_matches_argv_and_records_each_call() {
        let fake = FakeRunner::new();
        let spec = command("codex", &["--version"]);
        let output = CommandOutput {
            status: 0,
            stdout: "codex-cli 0.170.0".into(),
            stderr: String::new(),
        };
        fake.push("codex", &["--version"], Ok(output.clone()));
        assert_eq!(fake.run(&spec), Ok(output));
        assert_eq!(fake.calls(), vec![spec.clone()]);
        assert_eq!(
            FakeRunner::with_handler(|_| Err(RunError::NotFound)).run(&spec),
            Err(RunError::NotFound)
        );
    }

    #[test]
    fn runner_returns_status_and_clears_parent_environment() {
        const CANARY: &str = "KNACKSACK_RUNNER_TEST_CANARY";
        if std::env::var_os(CANARY).is_none() {
            let output = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "agents::env::tests::runner_returns_status_and_clears_parent_environment",
                ])
                .env(CANARY, "present")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr),
            );
            return;
        }
        let scratch = tempfile::tempdir().unwrap();
        let env = env(scratch.path());
        assert_eq!(env.claude_dir(), scratch.path().join("custom-claude"));
        assert_eq!(env.codex_dir(), scratch.path().join(".codex"));
        let runner = RealRunner::new(&env);
        let script = if cfg!(windows) {
            "if defined KNACKSACK_RUNNER_TEST_CANARY exit /b 99 & echo hello & exit /b 7"
        } else {
            r#"test -z "$KNACKSACK_RUNNER_TEST_CANARY" || exit 99; printf hello; exit 7"#
        };
        let output = runner.run(&shell(script)).unwrap();
        assert_eq!(output.status, 7);
        assert_eq!(output.stdout.trim(), "hello");
        let success = if cfg!(windows) {
            "echo success"
        } else {
            "printf success"
        };
        let output = runner.run(&shell(success)).unwrap();
        assert_eq!(output.status, 0);
        assert_eq!(output.stdout.trim(), "success");
        assert_eq!(
            runner.run(&command("ks-missing-command", &[])),
            Err(RunError::NotFound)
        );
    }

    #[test]
    fn runner_reaps_a_timed_out_child() {
        let scratch = tempfile::tempdir().unwrap();
        let runner = RealRunner::new(&env(scratch.path()));
        let script = if cfg!(windows) {
            "ping -n 20 127.0.0.1 >nul"
        } else {
            "exec /bin/sleep 20"
        };
        let mut spec = shell(script);
        spec.timeout = Duration::from_millis(150);
        let start = Instant::now();
        assert!(matches!(runner.run(&spec), Err(RunError::TimedOut { .. })));
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn runner_caps_both_streams() {
        let scratch = tempfile::tempdir().unwrap();
        let runner = RealRunner::new(&env(scratch.path()));
        for stderr in [false, true] {
            let mut script = if cfg!(windows) {
                format!("for /L %i in (1,1,1400) do @echo {}", "x".repeat(800))
            } else {
                "head -c 1048577 /dev/zero".into()
            };
            if stderr {
                if cfg!(windows) {
                    script = format!("({script})");
                }
                script.push_str(" >&2");
            }
            assert_eq!(runner.run(&shell(&script)), Err(RunError::TooMuchOutput));
        }
    }
}
