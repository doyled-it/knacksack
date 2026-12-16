//! Writing a test executable and making sure it can be run.
//!
//! Test support, hidden from the documentation. Every test that writes a script or copies a
//! binary and then runs it, directly or through `ks`, goes through this module, so unit tests
//! and integration tests share one answer to the race below.
//!
//! Tests run in parallel threads. A thread that forks while another thread has a file open for
//! writing hands that write handle to its child until the child execs. Linux refuses to
//! execute a file that has an open write handle (ETXTBSY, "Text file busy"), so the first run
//! of a freshly written file can fail. The writer closed its own handle when the write
//! finished, so no later fork can inherit it. One successful exec therefore proves that every
//! stray handle to the file is gone, and every later run, including one made by `ks` or an
//! agent shim, is safe.

use std::path::Path;

/// Writes `contents`, makes the file executable and waits until it can be run.
pub fn write_executable(path: &Path, contents: impl AsRef<[u8]>) {
    std::fs::write(path, contents).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    wait_until_free(path, Probe::StopAtOnce);
}

/// Waits until a binary that was just copied can be executed, by running `--version` to the
/// end. For a real program such as `ks`, which must not be stopped half way through its start.
/// For a script, use [`write_executable`].
pub fn wait_until_executable(path: &Path) {
    wait_until_free(path, Probe::RunVersion);
}

#[derive(Clone, Copy)]
enum Probe {
    /// Start the file with no arguments and an empty environment, then stop it at once, so a
    /// script that runs for a long time or logs its calls is not disturbed.
    StopAtOnce,
    /// Run `--version` and wait for it to finish.
    RunVersion,
}

/// Only ETXTBSY is retried, for at most thirty seconds. Any other outcome means the file is not
/// held, so the test's own run reports whatever else is wrong with it.
fn wait_until_free(path: &Path, probe: Probe) {
    #[cfg(unix)]
    {
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};

        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let mut command = Command::new(path);
            command
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let started = match probe {
                Probe::StopAtOnce => command
                    .env_clear()
                    .env("HOME", "/nonexistent")
                    .current_dir("/")
                    .spawn()
                    .map(|mut child| {
                        let _ = child.kill();
                        let _ = child.wait();
                    }),
                Probe::RunVersion => command.arg("--version").status().map(|_| ()),
            };
            match started {
                Ok(()) => return,
                Err(err)
                    if err.kind() == std::io::ErrorKind::ExecutableFileBusy
                        && Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(err) if err.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                    panic!("{} stayed busy for thirty seconds: {err}", path.display())
                }
                Err(_) => return,
            }
        }
    }
    #[cfg(not(unix))]
    let _ = (path, probe);
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn a_long_running_script_is_started_and_stopped_not_waited_for() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("slow");
        let started = Instant::now();
        write_executable(&script, "#!/bin/sh\nsleep 30\n");
        assert!(started.elapsed() < Duration::from_secs(30));
    }

    #[test]
    fn a_file_that_cannot_be_run_for_another_reason_is_left_to_the_test() {
        let dir = tempfile::tempdir().unwrap();
        wait_until_executable(&dir.path().join("missing"));
        let plain = dir.path().join("plain");
        std::fs::write(&plain, "not a program").unwrap();
        wait_until_executable(&plain);
    }

    #[test]
    fn the_warm_up_does_not_run_the_script_with_the_callers_environment() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("ran");
        let script = dir.path().join("probe");
        write_executable(
            &script,
            format!(
                "#!/bin/sh\nprintf '%s' \"$HOME\" > '{}'\n",
                marker.display()
            ),
        );
        // The script may or may not get to run before it is stopped, and the shell creates the
        // marker before it writes into it. It never sees the real HOME.
        if let Ok(text) = std::fs::read_to_string(&marker) {
            assert!(text.is_empty() || text == "/nonexistent", "{text:?}");
        }
    }

    /// Linux refuses to execute a file with an open write handle, which is the race this
    /// module exists for. Other systems do not, so there is nothing to wait for there.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_file_held_open_for_writing_is_waited_for_until_it_is_released() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("held");
        write_executable(&script, "#!/bin/sh\nexit 0\n");
        let held = std::fs::OpenOptions::new()
            .append(true)
            .open(&script)
            .unwrap();
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(held);
        });
        let started = Instant::now();
        wait_until_executable(&script);
        assert!(
            started.elapsed() >= Duration::from_millis(250),
            "returned while the file was still held"
        );
        releaser.join().unwrap();
    }

    #[cfg(target_os = "linux")]
    /// Two threads keep forking while four others write a script and run it, the pattern that
    /// makes a fresh executable busy. Returns how many runs failed with "Text file busy".
    fn busy_runs(write: impl Fn(&Path) + Sync) -> usize {
        use std::process::Command;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

        let dir = tempfile::tempdir().unwrap();
        let stop = AtomicBool::new(false);
        let busy = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..2 {
                scope.spawn(|| {
                    while !stop.load(Ordering::Relaxed) {
                        let _ = Command::new("/bin/true").status();
                    }
                });
            }
            let writers: Vec<_> = (0..4)
                .map(|thread| {
                    let (dir, write, busy) = (dir.path(), &write, &busy);
                    scope.spawn(move || {
                        for round in 0..50 {
                            let path = dir.join(format!("script-{thread}-{round}"));
                            write(&path);
                            match Command::new(&path).output() {
                                Err(err)
                                    if err.kind() == std::io::ErrorKind::ExecutableFileBusy =>
                                {
                                    busy.fetch_add(1, Ordering::Relaxed);
                                }
                                other => {
                                    other.unwrap();
                                }
                            }
                        }
                    })
                })
                .collect();
            for writer in writers {
                writer.join().unwrap();
            }
            stop.store(true, Ordering::Relaxed);
        });
        busy.load(Ordering::Relaxed)
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_script_written_while_other_threads_fork_never_runs_busy() {
        assert_eq!(
            busy_runs(|path| write_executable(path, "#!/bin/sh\nexit 0\n")),
            0
        );
    }

    /// Evidence for the module, not a check: the same pattern without the wait.
    /// Run with `cargo test -p knacksack --lib exec_support -- --ignored --nocapture`.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "measures the race this module prevents; not deterministic"]
    fn without_the_wait_some_runs_are_busy() {
        use std::os::unix::fs::PermissionsExt;
        let busy = busy_runs(|path| {
            std::fs::write(path, "#!/bin/sh\nexit 0\n").unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        });
        println!("text file busy without the wait: {busy} of 200 runs");
    }
}
