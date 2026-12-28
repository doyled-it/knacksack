use assert_cmd::{Command, cargo::cargo_bin_cmd};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use knacksack::powers::PowerTable;
use tempfile::TempDir;

const PART: &str = "hooks/hooks.json:session_start:0:0";

#[cfg(any(target_os = "linux", target_os = "macos"))]
const HERE_DOCUMENT_SCRIPT: &str = r#"set -e
cat <<'PLAIN'
plain here-document
PLAIN
cat <<OUTER
$(cat <<'INNER'
nested here-document
INNER
)
OUTER
"#;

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

#[cfg(target_os = "macos")]
#[test]
fn missing_program_diagnostic_uses_the_part_identifier() {
    if !std::path::Path::new("/usr/bin/sandbox-exec").is_file() {
        return;
    }
    let scratch = tempfile::tempdir().unwrap();
    isolated(cargo_bin_cmd!("ks"), &scratch)
        .args([
            "exec",
            "--powers",
            &powers(&PowerTable::default()),
            "--part",
            PART,
            "--",
            "/missing-location/part-command",
        ])
        .assert()
        .code(126)
        .stderr(failure("the part executable was not found"));
}

#[test]
fn powers_must_be_canonical() {
    let scratch = tempfile::tempdir().unwrap();
    let table = PowerTable {
        exec: vec!["sh".into(), "bash".into()],
        ..PowerTable::default()
    };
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
        .stderr(failure(
            "powers exec must be sorted by UTF-8 bytes without duplicates",
        ));
    assert!(!scratch.path().join("state").exists());
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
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

#[cfg(target_os = "linux")]
#[path = "sandbox_exec/linux.rs"]
mod linux;

#[cfg(target_os = "macos")]
mod macos {
    use super::*;
    use knacksack::exec_support::write_executable;
    use predicates::str::contains;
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
            Self::new_in(Path::new("/tmp"))
        }

        fn new_in(parent: &Path) -> Option<Self> {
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
            let scratch = tempfile::tempdir_in(parent).unwrap();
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
    fn system_shells_can_read_here_documents() {
        // The system temp directory may be outside /private/tmp on macOS.
        let Some(fixture) = Fixture::new_in(&std::env::temp_dir()) else {
            return;
        };
        let script = fixture.plugin.join("heredoc");
        fs::write(&script, HERE_DOCUMENT_SCRIPT).unwrap();
        let table = PowerTable {
            exec: vec!["cat".into()],
            ..PowerTable::default()
        };
        for shell in ["/bin/sh", "/bin/bash", "/bin/zsh"] {
            fixture
                .exec(&table)
                .args(["--", shell])
                .arg(&script)
                .assert()
                .success()
                .stdout("plain here-document\nnested here-document\n")
                .stderr("");
        }
    }

    #[test]
    fn zsh_uses_the_private_temp_prefix_for_process_substitution() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        let table = PowerTable {
            env: vec!["TMPPREFIX".into()],
            exec: vec!["cat".into()],
            ..PowerTable::default()
        };
        fixture
            .exec(&table)
            .env("TMPPREFIX", "/private/tmp/untrusted-prefix")
            .args([
                "--",
                "/bin/zsh",
                "-fc",
                r#"[[ "$TMPPREFIX" == "$TMPDIR/zsh" ]] && cat =(printf 'private temp\n')"#,
            ])
            .assert()
            .success()
            .stdout("private temp\n")
            .stderr("");
    }

    #[test]
    fn system_temp_directory_stays_private() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        let existing = tempfile::Builder::new()
            .prefix("ks-ungranted-")
            .tempfile_in("/private/tmp")
            .unwrap();
        fs::write(existing.path(), "original").unwrap();
        let source = fixture.data.join("source");
        let moved_out = fixture.data.join("moved");
        fs::write(&source, "source").unwrap();
        let mut table = PowerTable {
            exec: ["ln", "ls", "mkdir", "mv", "rm"].map(String::from).into(),
            ..PowerTable::default()
        };
        table.fs.read.push(existing.path().to_str().unwrap().into());
        table.fs.write.push(fixture.data.to_str().unwrap().into());
        let name = fixture
            .scratch
            .path()
            .file_name()
            .unwrap()
            .to_str()
            .unwrap();
        let other = format!("/private/tmp/{name}-other-file");
        let near_match = format!("/private/tmp/sh-thd-123-{name}");
        let denied = |script: &str, paths: &[&Path]| {
            fixture
                .exec(&table)
                .args(["--", "/bin/sh", "-c", script, "test"])
                .args(paths)
                .assert()
                .failure()
                .stdout("")
                .stderr(contains("Operation not permitted"));
        };
        denied(r#": > "$1""#, &[Path::new(&near_match)]);
        let target = Path::new(&other);
        denied(r#": > "$1""#, &[target]);
        denied(r#"printf changed >> "$1""#, &[existing.path()]);
        denied(r#"mkdir "$1""#, &[target]);
        denied(r#"ln -s "$1" "$2""#, &[&source, target]);
        denied(r#"ln "$1" "$2""#, &[&source, target]);
        denied(r#"mv "$1" "$2""#, &[&source, target]);
        denied(r#"mv "$1" "$2""#, &[existing.path(), &moved_out]);
        denied(r#"rm "$1""#, &[existing.path()]);
        denied("ls -a /private/tmp", &[]);
        assert_eq!(fs::read_to_string(existing.path()).unwrap(), "original");
        assert_eq!(fs::read_to_string(source).unwrap(), "source");
        for path in [target, Path::new(&near_match), &moved_out] {
            assert_eq!(
                path.symlink_metadata().unwrap_err().kind(),
                std::io::ErrorKind::NotFound
            );
        }
    }

    #[test]
    fn here_document_names_do_not_open_link_targets() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        let secret = fixture.scratch.path().join("secret");
        fs::write(&secret, "secret").unwrap();
        let link = format!("/private/tmp/sh-thd-9{}", std::process::id());
        let link = Path::new(&link);
        let _ = fs::remove_file(link);
        let table = PowerTable {
            exec: ["cat", "ln"].map(String::from).into(),
            ..PowerTable::default()
        };
        let run = |script: &str| {
            fixture
                .exec(&table)
                .args(["--", "/bin/sh", "-c", script, "test"])
                .args([&secret, link])
                .assert()
        };
        run(r#"ln -s "$1" "$2" && cat "$2""#)
            .failure()
            .stdout("")
            .stderr(contains("Operation not permitted"));
        run(r#"printf changed > "$2""#)
            .failure()
            .stderr(contains("Operation not permitted"));
        let _ = fs::remove_file(link);
        run(r#"ln "$1" "$2""#)
            .failure()
            .stderr(contains("Operation not permitted"));
        let _ = fs::remove_file(link);
        assert_eq!(fs::read_to_string(&secret).unwrap(), "secret");
    }

    #[test]
    fn unavailable_declared_programs_do_not_prevent_launch() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        let table = PowerTable {
            exec: vec![
                r"C:\Program Files\Git\bin\bash.exe".into(),
                "knacksack-test-missing-program".into(),
            ],
            ..PowerTable::default()
        };
        fixture
            .shell("printf ready", &table)
            .assert()
            .success()
            .stdout("ready")
            .stderr("");
    }

    #[test]
    fn working_directory_can_report_its_path_without_reading_files() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        let table = PowerTable::default();
        fixture
            .shell("printf '%s' ready", &table)
            .current_dir(&fixture.data)
            .assert()
            .success()
            .stdout("ready")
            .stderr("");
        fixture
            .exec(&table)
            .current_dir(&fixture.data)
            .args(["--", "/bin/pwd"])
            .assert()
            .success()
            .stdout(format!("{}\n", fixture.data.display()))
            .stderr("");
        fs::write(fixture.data.join("private"), "private\n").unwrap();
        fixture
            .shell("read -r line < private", &table)
            .current_dir(&fixture.data)
            .assert()
            .code(1)
            .stderr(contains("Operation not permitted"));
    }

    #[test]
    fn plugin_shebang_works_from_scratch_home_and_the_plugin_parent() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        let home = fixture.scratch.path().canonicalize().unwrap();
        let parent = home.join("Library/knx");
        let plugin = parent.join("plugin");
        fs::create_dir_all(&plugin).unwrap();
        let script = plugin.join("hook");
        write_executable(&script, "#!/bin/sh\nprintf '%s' hook-ran\n");
        for cwd in [&home, &parent] {
            fixture
                .exec(&PowerTable::default())
                .current_dir(cwd)
                .env("CLAUDE_PLUGIN_ROOT", &plugin)
                .args(["--blocking", "--"])
                .arg(&script)
                .assert()
                .success()
                .stdout("hook-ran")
                .stderr("");
        }
    }

    #[test]
    fn plugin_root_flag_and_environment_select_only_the_plugin_tree() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        let table = PowerTable::default();
        fs::write(fixture.plugin.join("allowed"), "plugin data").unwrap();
        for use_flag in [false, true] {
            let mut command = fixture.exec(&table);
            if use_flag {
                command
                    .arg("--plugin-dir")
                    .arg(&fixture.plugin)
                    .env("CLAUDE_PLUGIN_ROOT", &fixture.data);
            } else {
                command
                    .env_remove("CLAUDE_PLUGIN_ROOT")
                    .env("PLUGIN_ROOT", &fixture.plugin);
            }
            command
                .args(["--", "/bin/cat", "allowed"])
                .assert()
                .success()
                .stdout("plugin data")
                .stderr("");
        }
        fixture
            .exec(&table)
            .env_remove("CLAUDE_PLUGIN_ROOT")
            .args(["--", "/bin/cat", "allowed"])
            .assert()
            .code(1)
            .stdout("")
            .stderr(contains("Operation not permitted"));
    }

    #[test]
    fn encoded_shell_command_preserves_hostile_text() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        let literal = "quotes '\" dollars $ backslash \\ and line\ncafé ; | &";
        let quoted = literal.replace('\'', "'\\''");
        fixture
            .shell(&format!("printf '%s' '{quoted}'"), &PowerTable::default())
            .assert()
            .success()
            .stdout(literal)
            .stderr("");
    }

    #[test]
    fn identical_part_ids_use_distinct_temporary_directories() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        let table = PowerTable::default();
        let tmp = |root: &Path| {
            fixture
                .shell(r#"printf '%s' "$TMPDIR""#, &table)
                .env("CLAUDE_PLUGIN_ROOT", root)
                .assert()
                .success()
                .stderr("")
                .get_output()
                .stdout
                .clone()
        };
        let link = fixture.data.join("plugin-link");
        std::os::unix::fs::symlink(&fixture.plugin, &link).unwrap();
        assert_eq!(tmp(&fixture.plugin), tmp(&link));
        assert_ne!(tmp(&fixture.plugin), tmp(&fixture.data));
    }

    fn apple_shim_stderr() -> impl predicates::Predicate<str> {
        // Xcode can report unavailable background services during tool lookup.
        predicates::function::function(|stderr: &str| {
            stderr.lines().all(|line| {
                line.split_once(" xcodebuild[")
                    .and_then(|(_, rest)| rest.split_once("] "))
                    .is_some_and(|(_, message)| {
                        let message = message.trim_start();
                        message == "DVTFilePathFSEvents: Failed to start fs event stream."
                            || (message.starts_with("[MT] DVTDeveloperPaths: Failed to get length of DARWIN_USER_CACHE_DIR from confstr(3)")
                                && message.ends_with("Using NSCachesDirectory instead."))
                    })
            })
        })
    }

    const CLT: &str = "/Library/Developer/CommandLineTools";

    fn selected_developer_dir() -> PathBuf {
        fs::canonicalize("/var/db/xcode_select_link").unwrap_or_else(|_| CLT.into())
    }

    fn apple_tools_available(root: &Path, paths: &[&str], full_xcode: bool) -> bool {
        if (!full_xcode || root.ends_with("Contents/Developer"))
            && paths.iter().all(|path| root.join(path).is_file())
        {
            return true;
        }
        let required = std::env::var("KS_REQUIRE_SANDBOX").as_deref() == Ok("1")
            && (!full_xcode || std::env::var("KS_REQUIRE_XCODE").as_deref() == Ok("1"));
        let installation = if full_xcode {
            "a selected full Xcode installation"
        } else {
            "selected developer tools"
        };
        let selected = root.display();
        assert!(
            !required,
            "Apple shim test requires {installation} with {paths:?}. The selected path is {selected}."
        );
        eprintln!(
            "Skipping Apple shim test that requires {installation} with {paths:?}. The selected path is {selected}."
        );
        false
    }

    fn check_runtime(
        fixture: &Fixture,
        program: &Path,
        flag: &str,
        expected: &str,
        stderr: impl predicates::Predicate<str>,
    ) {
        fixture
            .exec(&PowerTable::default())
            .arg("--")
            .arg(program)
            .arg(flag)
            .assert()
            .success()
            .stdout(contains(expected))
            .stderr(stderr);
    }

    #[test]
    fn apple_git_shim_starts_the_real_git() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        if !apple_tools_available(&selected_developer_dir(), &["usr/bin/git"], false) {
            return;
        }
        check_runtime(
            &fixture,
            Path::new("/usr/bin/git"),
            "--version",
            "git version ",
            apple_shim_stderr(),
        );
        let table = PowerTable {
            exec: vec!["git".into()],
            ..PowerTable::default()
        };
        fixture
            .exec(&table)
            .env("DEVELOPER_DIR", fixture.data.join("missing-developer-dir"))
            .args(["--", "/bin/sh", "-c", "git --version"])
            .assert()
            .success()
            .stdout(contains("git version "))
            .stderr(apple_shim_stderr());
    }

    #[test]
    fn apple_python_shim_starts_the_framework_app() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        if !apple_tools_available(&selected_developer_dir(), &["usr/bin/python3"], false) {
            return;
        }
        check_runtime(
            &fixture,
            Path::new("/usr/bin/python3"),
            "--version",
            "Python 3.",
            apple_shim_stderr(),
        );
    }

    #[test]
    fn apple_shims_start_with_a_symlinked_developer_directory() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        let root = selected_developer_dir();
        let shims = [("git", "git version "), ("python3", "Python 3.")];
        if !apple_tools_available(&root, &["usr/bin/git", "usr/bin/python3"], false) {
            return;
        }

        let root_link = fixture.data.join("developer-link");
        let parent_link = fixture.data.join("developer-parent-link");
        std::os::unix::fs::symlink(&root, &root_link).unwrap();
        std::os::unix::fs::symlink(root.parent().unwrap(), &parent_link).unwrap();
        for developer_dir in [root_link, parent_link.join(root.file_name().unwrap())] {
            for (name, expected) in shims {
                fixture
                    .exec(&PowerTable::default())
                    .env("DEVELOPER_DIR", &developer_dir)
                    .args(["--", &format!("/usr/bin/{name}"), "--version"])
                    .assert()
                    .success()
                    .stdout(contains(expected))
                    .stderr(apple_shim_stderr());
            }
        }
    }

    #[test]
    fn apple_git_shim_ignores_a_writable_developer_directory() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        let selected = selected_developer_dir();
        if !apple_tools_available(&selected, &["usr/bin/git"], false) {
            return;
        }
        let root = fixture.data.join("Developer");
        let bin = root.join("usr/bin");
        fs::create_dir_all(&bin).unwrap();
        fs::copy("/usr/bin/true", bin.join("git")).unwrap();
        let table = PowerTable {
            fs: knacksack::powers::FsTable {
                write: vec!["~/data".into()],
                ..Default::default()
            },
            exec: vec!["git".into()],
            ..PowerTable::default()
        };

        fixture
            .exec(&table)
            .env("DEVELOPER_DIR", &root)
            .args([
                "--",
                "/bin/sh",
                "-c",
                "printf '%s\n' \"$DEVELOPER_DIR\"; git --version",
            ])
            .assert()
            .success()
            .stdout(contains(format!("{}\ngit version ", selected.display())))
            .stderr(apple_shim_stderr());
    }

    #[test]
    fn unlisted_system_utility_does_not_receive_developer_dir() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        fixture
            .exec(&PowerTable::default())
            .env("DEVELOPER_DIR", &fixture.data)
            .args(["--", "/usr/bin/printenv", "DEVELOPER_DIR"])
            .assert()
            .code(1)
            .stdout("")
            .stderr("");
    }

    #[test]
    fn apple_xcrun_shim_loads_libxcrun_from_an_xcode_bundle() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        let root = selected_developer_dir();
        if !apple_tools_available(&root, &["usr/bin/git", "usr/lib/libxcrun.dylib"], true) {
            return;
        }

        let table = PowerTable {
            exec: vec!["git".into(), "xcrun".into()],
            ..PowerTable::default()
        };
        fixture
            .exec(&table)
            .env("DEVELOPER_DIR", &root)
            .args([
                "--",
                "/bin/sh",
                "-c",
                "printf '%s\n' \"$DEVELOPER_DIR\"; /usr/bin/xcrun --version",
            ])
            .assert()
            .success()
            .stdout(contains(format!("{}\nxcrun version ", root.display())))
            .stderr(apple_shim_stderr());
    }

    #[test]
    fn homebrew_python_starts_the_framework_app() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        if let Some(program) = ["/opt/homebrew/bin/python3", "/usr/local/bin/python3"]
            .into_iter()
            .map(Path::new)
            .find(|path| path.is_file())
        {
            check_runtime(
                &fixture,
                program,
                "--version",
                "Python 3.",
                predicates::str::is_empty(),
            );
        } else {
            eprintln!("Skipping Homebrew python3 test because it is unavailable");
        }
    }

    #[test]
    fn homebrew_node_can_read_its_openssl_configuration() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        if let Some(program) = ["/opt/homebrew/bin/node", "/usr/local/bin/node"]
            .into_iter()
            .map(Path::new)
            .find(|path| path.is_file())
        {
            fixture
                .exec(&PowerTable::default())
                .arg("--")
                .arg(program)
                .args(["-e", "require('node:fs'); console.log('node ready')"])
                .assert()
                .success()
                .stdout("node ready\n")
                .stderr("");
        } else {
            eprintln!("Skipping Homebrew node test because it is unavailable");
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
            .code(1)
            .stderr(contains("Operation not permitted"))
            .stdout("");
        fixture
            .shell("printf no > ./forbidden", &table)
            .assert()
            .code(1)
            .stderr(contains("Operation not permitted"));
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
                "--max-time",
                "3",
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
    fn proxy_allows_the_declared_port_and_logs_the_other_port() {
        use std::{
            io::{BufRead, BufReader, Write},
            time::Duration,
        };
        let Some(fixture) = Fixture::new() else {
            return;
        };
        let allowed = TcpListener::bind("127.0.0.1:0").unwrap();
        let blocked = TcpListener::bind("127.0.0.1:0").unwrap();
        let allowed_addr = allowed.local_addr().unwrap();
        let blocked_addr = blocked.local_addr().unwrap();
        blocked.set_nonblocking(true).unwrap();
        let table = PowerTable {
            env: vec!["NO_PROXY".into(), "no_proxy".into()],
            net: vec![allowed_addr.to_string()],
            ..PowerTable::default()
        };
        let origin = allowed.try_clone().unwrap();
        let server = std::thread::spawn(move || {
            let (mut connection, _) = origin.accept().unwrap();
            connection
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = String::new();
            BufReader::new(&connection).read_line(&mut request).unwrap();
            assert_eq!(request, "GET / HTTP/1.1\r\n");
            connection
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\nhello\n")
                .unwrap();
        });
        let curl = |address| {
            let mut command = fixture.exec(&table);
            command
                .env("NO_PROXY", "*")
                .env("no_proxy", "*")
                .args(["--", "/usr/bin/curl", "--max-time", "5", "-sS"])
                .arg(format!("http://{address}/"));
            command
        };
        curl(allowed_addr)
            .assert()
            .success()
            .stdout("hello\n")
            .stderr("");
        curl(blocked_addr)
            .assert()
            .success()
            .stdout(format!("knacksack: blocked connection to {blocked_addr}. {PART} does not declare this host in net."))
            .stderr("");
        server.join().unwrap();
        curl(allowed_addr).args(["--noproxy", "*"]).assert().code(7);
        allowed.set_nonblocking(true).unwrap();
        for listener in [allowed, blocked] {
            assert_eq!(
                listener.accept().unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
        }
        let entries =
            fs::read_to_string(fixture.scratch.path().join("state/sandbox/denials.jsonl")).unwrap();
        assert_eq!(entries.lines().count(), 1);
        let denial: serde_json::Value = serde_json::from_str(&entries).unwrap();
        assert_eq!(denial["part"], PART);
        assert_eq!(denial["host"], "127.0.0.1");
        assert_eq!(denial["port"], blocked_addr.port());
    }

    #[test]
    fn curl_can_use_connect_through_the_supervisor() {
        use std::{io::Write, time::Duration};

        let Some(fixture) = Fixture::new() else {
            return;
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            use std::io::{BufRead, BufReader};
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut line = String::new();
            let mut reader = BufReader::new(&stream);
            reader.read_line(&mut line).unwrap();
            assert_eq!(line, "GET / HTTP/1.1\r\n");
            loop {
                line.clear();
                assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
            }
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\n\r\ntunneled")
                .unwrap();
        });
        let table = PowerTable {
            net: vec![address.to_string()],
            ..PowerTable::default()
        };
        fixture
            .exec(&table)
            .args([
                "--",
                "/usr/bin/curl",
                "--proxytunnel",
                "--max-time",
                "5",
                "-sS",
            ])
            .arg(format!("http://{address}/"))
            .assert()
            .success()
            .stdout("tunneled")
            .stderr("");
        server.join().unwrap();
    }

    #[test]
    fn a_non_unicode_upstream_does_not_fall_back_to_direct_routing() {
        use std::{ffi::OsString, os::unix::ffi::OsStringExt};
        let Some(fixture) = Fixture::new() else {
            return;
        };
        let origin = TcpListener::bind("127.0.0.1:0").unwrap();
        origin.set_nonblocking(true).unwrap();
        let address = origin.local_addr().unwrap();
        let table = PowerTable {
            net: vec![address.to_string()],
            ..PowerTable::default()
        };
        fixture
            .exec(&table)
            .env(
                "HTTP_PROXY",
                OsString::from_vec(b"http://proxy.\xff".to_vec()),
            )
            .args([
                "--",
                "/usr/bin/curl",
                "--max-time",
                "3",
                "-sS",
                "-w",
                "%{http_code}",
            ])
            .arg(format!("http://{address}/"))
            .assert()
            .success()
            .stdout("502")
            .stderr("");
        assert_eq!(
            origin.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }

    #[test]
    fn supervisor_passes_stdin_and_child_exit_code() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        let table = PowerTable {
            net: vec!["example.org".into()],
            ..PowerTable::default()
        };
        fixture
            .shell(r#"IFS= read -r line; printf '%s' "$line"; exit 7"#, &table)
            .write_stdin("text through the pipe\n")
            .assert()
            .code(7)
            .stdout("text through the pipe")
            .stderr("");
    }

    #[test]
    fn supervisor_authenticates_and_forwards_signals_to_the_child() {
        for (signal, code) in [("TERM", 143), ("INT", 130), ("HUP", 129)] {
            check_supervisor_signal(signal, code);
        }
    }

    fn check_supervisor_signal(signal: &str, code: i32) {
        use std::{
            io::{BufRead, BufReader, Write},
            net::TcpStream,
            process::{Command as ProcessCommand, Stdio},
            time::{Duration, Instant},
        };
        let Some(fixture) = Fixture::new() else {
            return;
        };
        let table = PowerTable {
            net: vec!["example.org".into()],
            ..PowerTable::default()
        };
        let mut child = ProcessCommand::new(env!("CARGO_BIN_EXE_ks"))
            .env_clear()
            .env("HOME", fixture.scratch.path())
            .env("KNACKSACK_STATE_DIR", fixture.scratch.path().join("state"))
            .env("KNACKSACK_CACHE_DIR", fixture.scratch.path().join("cache"))
            .current_dir(&fixture.plugin)
            .args([
                "exec",
                "--part",
                PART,
                "--powers",
                &powers(&table),
                "--",
                "/bin/sh",
                "-c",
                r#"printf '%s\n' "${HTTP_PROXY##*@}"; IFS= read -r line"#,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut address = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        assert!(!address.is_empty(), "sandboxed child did not start");
        let mut stream = TcpStream::connect(address.trim()).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        stream
            .write_all(b"CONNECT example.org:443 HTTP/1.1\r\n\r\n")
            .unwrap();
        let mut status = String::new();
        BufReader::new(stream).read_line(&mut status).unwrap();
        assert!(status.starts_with("HTTP/1.1 407 "), "{status}");
        assert!(
            ProcessCommand::new("/bin/kill")
                .env_clear()
                .args([&format!("-{signal}"), &child.id().to_string()])
                .status()
                .unwrap()
                .success()
        );
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                assert_eq!(status.code(), Some(code), "{signal}");
                break;
            }
            if Instant::now() >= until {
                drop(child.stdin.take());
                let _ = child.kill();
                let _ = child.wait();
                panic!("supervisor did not exit after SIG{signal}");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(TcpStream::connect(address.trim()).is_err());
    }

    #[test]
    fn part_without_net_keeps_the_original_pid_and_parent() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        let child = std::process::Command::new(env!("CARGO_BIN_EXE_ks"))
            .env_clear()
            .env("HOME", fixture.scratch.path())
            .env("KNACKSACK_STATE_DIR", fixture.scratch.path().join("state"))
            .env("KNACKSACK_CACHE_DIR", fixture.scratch.path().join("cache"))
            .current_dir(&fixture.plugin)
            .args([
                "exec",
                "--part",
                PART,
                "--powers",
                &powers(&PowerTable::default()),
                "--",
                "/bin/sh",
                "-c",
                r#"printf '%s %s' "$$" "$PPID""#,
            ])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let pid = child.id();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(
            output.stdout,
            format!("{pid} {}", std::process::id()).into_bytes()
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
            .code(126)
            .stderr(contains("Operation not permitted"));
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
        let tmp_root = fixture
            .scratch
            .path()
            .canonicalize()
            .unwrap()
            .join("state/sandbox/tmp");
        let output = std::str::from_utf8(&output).unwrap();
        let mut lines = output.lines();
        let variables = lines.next().unwrap();
        let created = Path::new(lines.next().unwrap());
        let tmp = created.parent().unwrap();
        assert_eq!(tmp.parent(), Some(tmp_root.as_path()));
        let hash = tmp.file_name().unwrap().to_str().unwrap();
        assert_eq!(hash.len(), 32);
        assert!(hash.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_eq!(
            variables,
            format!("keep me|{}|{}|||", fixture.plugin.display(), tmp.display())
        );
        assert!(created.is_file());
        assert_eq!(
            fs::metadata(tmp).unwrap().permissions().mode() & 0o777,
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
        let sh_script = fixture.plugin.join("sh-hook");
        write_executable(&sh_script, "#!/bin/sh\n/bin/bash -c 'printf sh-hook'\n");
        fixture
            .exec(&PowerTable::default())
            .arg("--")
            .arg(&sh_script)
            .assert()
            .success()
            .stdout("sh-hook")
            .stderr("");
        fixture
            .shell(
                r#"A=1 B='two words' "$CLAUDE_PLUGIN_ROOT/sh-hook""#,
                &PowerTable::default(),
            )
            .assert()
            .success()
            .stdout("sh-hook")
            .stderr("");
    }
}
