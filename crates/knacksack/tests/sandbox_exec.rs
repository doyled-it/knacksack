use assert_cmd::{Command, cargo::cargo_bin_cmd};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use knacksack::powers::PowerTable;
use tempfile::TempDir;

const PART: &str = "hooks/hooks.json:session_start:0:0";

fn isolated(mut command: Command, scratch: &TempDir) -> Command {
    command
        .env_clear()
        .env("HOME", scratch.path())
        .env("KNACKSACK_STATE_DIR", scratch.path().join("state"))
        .env("KNACKSACK_CACHE_DIR", scratch.path().join("cache"))
        .env("PATH", "/usr/bin:/bin")
        .current_dir(scratch.path());
    #[cfg(windows)]
    if let Some(root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", root);
    }
    command
}

fn powers(table: &PowerTable) -> String {
    URL_SAFE_NO_PAD.encode(serde_json::to_vec(table).unwrap())
}

fn failure(cause: &str) -> String {
    format!("ks exec: cannot start {PART} inside the sandbox: {cause}. The command was not run.\n")
}

#[test]
fn both_binaries_report_bad_powers_as_a_launch_failure() {
    let scratch = tempfile::tempdir().unwrap();
    for (binary, blocking, code) in [
        (cargo_bin_cmd!("ks"), false, 126),
        (cargo_bin_cmd!("knacksack"), true, 2),
    ] {
        let mut command = isolated(binary, &scratch);
        command.args(["exec", "--powers", "!", "--part", PART]);
        if blocking {
            command.arg("--blocking");
        }
        command
            .args(["--", "/usr/bin/true"])
            .assert()
            .code(code)
            .stdout("")
            .stderr(failure("invalid powers encoding"));
    }
    assert!(!scratch.path().join("state").exists());
}

#[test]
fn powers_must_be_canonical_and_net_requires_a_backend() {
    let scratch = tempfile::tempdir().unwrap();
    for (table, cause) in [
        (
            PowerTable {
                exec: vec!["sh".into(), "bash".into()],
                ..PowerTable::default()
            },
            "powers exec must be sorted by UTF-8 bytes without duplicates",
        ),
        (
            PowerTable {
                net: vec!["example.org".into()],
                ..PowerTable::default()
            },
            "net hosts are not supported by this build yet",
        ),
    ] {
        isolated(cargo_bin_cmd!("ks"), &scratch)
            .args([
                "exec",
                "--powers",
                &powers(&table),
                "--part",
                PART,
                "--",
                "sh",
            ])
            .assert()
            .code(126)
            .stdout("")
            .stderr(failure(cause));
    }
    assert!(!scratch.path().join("state").exists());
}

#[cfg(not(target_os = "macos"))]
#[test]
fn unsupported_platform_refuses_to_start_the_program() {
    let scratch = tempfile::tempdir().unwrap();
    isolated(cargo_bin_cmd!("ks"), &scratch)
        .args([
            "exec",
            "--powers",
            &powers(&PowerTable::default()),
            "--part",
            PART,
            "--",
            "sh",
        ])
        .assert()
        .code(126)
        .stderr(failure("no sandbox backend on this system yet"));
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;
    use knacksack::exec_support::write_executable;
    use sha2::{Digest, Sha256};
    use std::{
        fs,
        net::TcpListener,
        os::unix::{fs::PermissionsExt, process::ExitStatusExt},
        path::{Path, PathBuf},
    };

    struct Fixture {
        scratch: TempDir,
        plugin: PathBuf,
        data: PathBuf,
    }

    impl Fixture {
        fn new() -> Option<Self> {
            if !Path::new("/usr/bin/sandbox-exec").is_file() {
                assert_ne!(
                    std::env::var("KS_REQUIRE_SANDBOX").as_deref(),
                    Ok("1"),
                    "/usr/bin/sandbox-exec is required"
                );
                eprintln!(
                    "Skipping Seatbelt contract test because /usr/bin/sandbox-exec is missing"
                );
                return None;
            }
            let scratch = tempfile::tempdir_in("/tmp").unwrap();
            let root = scratch.path().canonicalize().unwrap();
            let plugin = root.join("plugin");
            let data = root.join("data");
            fs::create_dir(&plugin).unwrap();
            fs::create_dir(&data).unwrap();
            Some(Self {
                scratch,
                plugin,
                data,
            })
        }

        fn exec(&self, table: &PowerTable) -> Command {
            let mut command = isolated(cargo_bin_cmd!("ks"), &self.scratch);
            command
                .current_dir(&self.plugin)
                .env("CLAUDE_PLUGIN_ROOT", &self.plugin)
                .args(["exec", "--part", PART, "--powers", &powers(table)]);
            command
        }

        fn shell(&self, script: &str, table: &PowerTable) -> Command {
            let mut command = self.exec(table);
            command.args(["--command-b64", &URL_SAFE_NO_PAD.encode(script)]);
            command
        }
    }

    #[test]
    fn stdin_stdout_stderr_and_exit_status_pass_through() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        let table = PowerTable::default();
        fixture
            .exec(&table)
            .args(["--", "wc", "-c"])
            .write_stdin(b"abc\0\xff\n".as_slice())
            .assert()
            .success()
            .stdout(predicates::str::is_match(r"^\s*6\n$").unwrap())
            .stderr("");
        fixture
            .shell(
                "printf 'out\\000\\377'; printf 'err\\000\\377' >&2; exit 7",
                &table,
            )
            .assert()
            .code(7)
            .stdout(b"out\0\xff".as_slice())
            .stderr(b"err\0\xff".as_slice());
    }

    #[test]
    fn signal_status_passes_through() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        let output = fixture
            .shell("kill -TERM $$", &PowerTable::default())
            .output()
            .unwrap();
        assert_eq!(output.status.signal(), Some(15), "{output:?}");
        assert!(output.stderr.is_empty(), "{output:?}");
    }

    #[test]
    fn only_declared_file_reads_and_writes_succeed() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        fs::write(fixture.data.join("read.txt"), "allowed\n").unwrap();
        fs::write(fixture.scratch.path().join("private.txt"), "private\n").unwrap();
        let table = PowerTable {
            fs: knacksack::powers::FsTable {
                read: vec!["~/data/read.txt".into()],
                write: vec!["~/data/write.txt".into()],
            },
            ..PowerTable::default()
        };
        fixture.shell(r#"IFS= read -r line < "$HOME/data/read.txt" && printf '%s' "$line" > "$HOME/data/write.txt""#, &table)
            .assert().success().stdout("").stderr("");
        assert_eq!(
            fs::read(fixture.data.join("write.txt")).unwrap(),
            b"allowed"
        );
        fixture
            .shell(r#"IFS= read -r line < "$HOME/private.txt""#, &table)
            .assert()
            .failure()
            .stdout("");
        fixture
            .shell("printf no > ./forbidden", &table)
            .assert()
            .failure();
        assert!(!fixture.plugin.join("forbidden").exists());
    }

    #[test]
    fn outbound_tcp_is_denied_with_an_empty_net_list() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        fixture
            .exec(&PowerTable::default())
            .args([
                "--",
                "/usr/bin/curl",
                "--connect-timeout",
                "2",
                &format!("http://{address}/"),
            ])
            .assert()
            .code(7);
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }

    #[test]
    fn shell_syntax_and_declared_programs_work() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        fixture
            .shell("printf x && /usr/bin/true", &PowerTable::default())
            .assert()
            .failure();
        let table = PowerTable {
            exec: vec!["cat".into(), "true".into()],
            ..PowerTable::default()
        };
        fixture
            .shell("printf x | cat && /bin/bash -c 'printf y' && true", &table)
            .assert()
            .success()
            .stdout("xy")
            .stderr("");
    }

    #[test]
    fn filters_environment_and_supplies_private_tmpdir() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        let table = PowerTable {
            env: vec!["DECLARED".into()],
            exec: vec!["mktemp".into()],
            ..PowerTable::default()
        };
        let output = fixture.shell(r#"printf '%s\n' "$DECLARED|$CLAUDE_PLUGIN_ROOT|$TMPDIR|$SENTINEL_TOKEN|$AWS_SECRET_ACCESS_KEY|$CLAUDE_CODE_MESSAGING_TOKEN"; mktemp "$TMPDIR/test.XXXXXX""#, &table)
            .env("SENTINEL_TOKEN", "secret")
            .env("AWS_SECRET_ACCESS_KEY", "secret")
            .env("CLAUDE_CODE_MESSAGING_TOKEN", "secret")
            .env("DECLARED", "keep me")
            .env("TMPDIR", &fixture.data)
            .assert().success().stderr("").get_output().stdout.clone();
        let hash = format!("{:x}", Sha256::digest(PART));
        let tmp = fixture
            .scratch
            .path()
            .canonicalize()
            .unwrap()
            .join("state/sandbox/tmp")
            .join(&hash[..32]);
        let output = std::str::from_utf8(&output).unwrap();
        let mut lines = output.lines();
        assert_eq!(
            lines.next().unwrap(),
            format!("keep me|{}|{}|||", fixture.plugin.display(), tmp.display())
        );
        let created = Path::new(lines.next().unwrap());
        assert_eq!(created.parent(), Some(tmp.as_path()));
        assert!(created.is_file());
        assert_eq!(
            fs::metadata(&tmp).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }

    #[test]
    fn follows_direct_and_env_shebangs() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        let script = fixture.plugin.join("hook with spaces");
        write_executable(&script, "#!/usr/bin/env bash\nprintf '%s' \"$1\"\n");
        fixture
            .exec(&PowerTable::default())
            .arg("--")
            .arg(&script)
            .arg("argument with spaces")
            .assert()
            .success()
            .stdout("argument with spaces")
            .stderr("");
        fixture
            .shell(
                r#""$CLAUDE_PLUGIN_ROOT/hook with spaces" 'quoted argument'"#,
                &PowerTable::default(),
            )
            .assert()
            .success()
            .stdout("quoted argument")
            .stderr("");
    }
}
