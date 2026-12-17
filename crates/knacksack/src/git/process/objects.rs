//! Share immutable tree listings and object readers within one command.

use std::process::ChildStdin;

use super::*;

const MAX_OPEN_READERS: usize = 16;
const MAX_TREE_CACHE_BYTES: usize = 8 * 1024 * 1024;
const BATCH_ARGS: &[&str] = &["cat-file", "--batch"];

type TreeKey = (PathBuf, Vec<String>, usize, usize);
type Session = Arc<Mutex<Option<BatchProcess>>>;

#[derive(Default)]
pub(super) struct ObjectCache {
    batches: Mutex<BTreeMap<PathBuf, Session>>,
    trees: Mutex<TreeListings>,
}

impl fmt::Debug for ObjectCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ObjectCache").finish_non_exhaustive()
    }
}

#[derive(Default)]
struct TreeListings {
    bytes: usize,
    values: BTreeMap<TreeKey, Vec<u8>>,
}

impl ObjectCache {
    pub(super) fn session(&self, cwd: &Path) -> Option<Session> {
        let mut batches = self.batches.lock().expect("object readers");
        if batches.len() == MAX_OPEN_READERS && !batches.contains_key(cwd) {
            return None;
        }
        Some(Arc::clone(batches.entry(cwd.to_owned()).or_default()))
    }

    pub(super) fn tree(
        &self,
        cwd: &Path,
        args: &[&str],
        cap: usize,
        max_entries: usize,
        read: impl FnOnce() -> Result<Vec<u8>, GitError>,
    ) -> Result<Vec<u8>, GitError> {
        let key = (
            cwd.to_owned(),
            args.iter().map(|s| (*s).to_owned()).collect(),
            cap,
            max_entries,
        );
        if let Some(bytes) = self.trees.lock().expect("tree listings").values.get(&key) {
            return Ok(bytes.clone());
        }
        let bytes = read()?;
        let mut trees = self.trees.lock().expect("tree listings");
        let cost = bytes.len() + args.iter().map(|arg| arg.len()).sum::<usize>() + 256;
        if trees.bytes + cost <= MAX_TREE_CACHE_BYTES && !trees.values.contains_key(&key) {
            trees.bytes += cost;
            trees.values.insert(key, bytes.clone());
        }
        Ok(bytes)
    }
}

pub(super) fn request<T: Send + 'static>(
    git: &Git,
    cwd: &Path,
    slot: &Session,
    input: Vec<u8>,
    read: impl FnOnce(&mut BufReader<ChildStdout>) -> Result<T, GitError> + Send + 'static,
) -> Result<T, GitError> {
    let until = Instant::now()
        + git
            .timeout
            .min(git.deadline_remaining().unwrap_or(git.timeout));
    let mut slot = loop {
        let remaining = remaining(until, git.timeout)?;
        match slot.try_lock() {
            Ok(slot) => break slot,
            Err(TryLockError::WouldBlock) => thread::sleep(POLL.min(remaining)),
            Err(TryLockError::Poisoned(_)) => {
                return Err(GitError::InvalidOutput("Git object reader was interrupted"));
            }
        }
    };
    if let Some(process) = slot.as_mut()
        && process.child.child.try_wait()?.is_some()
    {
        *slot = None;
    }
    remaining(until, git.timeout)?;
    if slot.is_none() {
        *slot = Some(BatchProcess::start(git, cwd)?);
    }
    let process = slot.as_mut().expect("object reader");
    let result = process.transact(input, read, until, git.timeout);
    if result.is_err() {
        // A failed request can leave the protocol out of sync.
        let cleanup = process.child.terminate();
        *slot = None;
        cleanup?;
    }
    result
}

pub(super) struct BatchProcess {
    child: Running,
    stdin: Option<Arc<Mutex<ChildStdin>>>,
    stdout: Arc<Mutex<BufReader<ChildStdout>>>,
    stderr: mpsc::Receiver<Result<(), GitError>>,
    stderr_capture: Capture,
}

impl BatchProcess {
    fn start(git: &Git, cwd: &Path) -> Result<Self, GitError> {
        let mut child = git.spawn(Location::Bare(cwd), BATCH_ARGS, false, true)?;
        let stdin = child.child.stdin.take().expect("stdin was piped");
        let stdout = child.child.stdout.take().expect("stdout was piped");
        let stderr = child.child.stderr.take().expect("stderr was piped");
        let stderr_capture = Capture::default();
        let capture = stderr_capture.clone();
        let stderr = background(move || capture.read(stderr, STDERR_CAP, "stderr"));
        Ok(Self {
            child,
            stdin: Some(Arc::new(Mutex::new(stdin))),
            stdout: Arc::new(Mutex::new(BufReader::new(stdout))),
            stderr,
            stderr_capture,
        })
    }

    fn transact<T: Send + 'static>(
        &mut self,
        input: Vec<u8>,
        read: impl FnOnce(&mut BufReader<ChildStdout>) -> Result<T, GitError> + Send + 'static,
        until: Instant,
        timeout: Duration,
    ) -> Result<T, GitError> {
        let stdin = Arc::clone(self.stdin.as_ref().expect("object reader stdin"));
        let written = background(move || {
            stdin.lock().expect("batch stdin").write_all(&input)?;
            Ok(())
        });
        let stdout = Arc::clone(&self.stdout);
        let output = background(move || read(&mut stdout.lock().expect("batch stdout")));
        let result = self
            .receive(output, until, timeout)
            .and_then(|output| self.receive(written, until, timeout).map(|()| output));
        if matches!(result, Err(GitError::OutputLimit(_))) {
            return result;
        }
        if let Ok(Err(error)) = self.stderr.try_recv() {
            return Err(error);
        }
        if let Some(status) = self.child.child.try_wait()?
            && !status.success()
        {
            let argv = Invocation::new(BATCH_ARGS, false);
            return Err(argv.failure(status, &self.stderr_capture.take()?));
        }
        result
    }

    fn receive<T>(
        &self,
        receiver: mpsc::Receiver<Result<T, GitError>>,
        until: Instant,
        timeout: Duration,
    ) -> Result<T, GitError> {
        loop {
            if let Ok(Err(error)) = self.stderr.try_recv() {
                return Err(error);
            }
            match receiver.recv_timeout(remaining(until, timeout)?.min(POLL)) {
                Ok(result) => return result,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(GitError::InvalidOutput("Git object reader was interrupted"));
                }
            }
        }
    }
}

impl Drop for BatchProcess {
    fn drop(&mut self) {
        self.stdin = None;
        let start = Instant::now();
        while start.elapsed() < PIPE_DRAIN {
            if matches!(self.child.child.try_wait(), Ok(Some(_))) {
                self.child.cleaned = true;
                return;
            }
            thread::sleep(POLL);
        }
    }
}

fn remaining(until: Instant, timeout: Duration) -> Result<Duration, GitError> {
    let remaining = until.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        Err(GitError::Timeout {
            command: "git cat-file".into(),
            duration: timeout,
        })
    } else {
        Ok(remaining)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn stderr_overflow_stops_an_idle_object_reader() {
        let temp = tempfile::tempdir().unwrap();
        let executable = temp.path().join("git");
        crate::exec_support::write_executable(
            &executable,
            r#"#!/bin/sh
case " $* " in
  *" --version "*) printf 'git version 2.40.0\n' ;;
  *" cat-file --batch "*)
    head -c 140000 /dev/zero >&2
    sleep 2
    printf 'survived\n' > "$HOME/survived"
    ;;
esac
"#,
        );
        let git = Git::default()
            .with_env(GitEnv::isolated(temp.path(), temp.path().join("gitconfig")))
            .with_executable(executable)
            .memoize_objects();
        let result = git.batch(temp.path(), b"oid\n".to_vec(), |reader| {
            let mut byte = [0];
            reader.read_exact(&mut byte)?;
            Ok(())
        });
        assert!(matches!(result, Err(GitError::OutputLimit("stderr"))));
        assert!(!temp.path().join("survived").exists());
    }
}
