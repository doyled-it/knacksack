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

    fn check_runtime(fixture: &Fixture, program: &Path, flag: &str, expected: &str) {
        fixture
            .exec(&PowerTable::default())
            .arg("--")
            .arg(program)
            .arg(flag)
            .assert()
            .success()
            .stdout(contains(expected))
            .stderr("");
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

    fn check_apple_shim(fixture: &Fixture, mut command: Command, expected: &str) {
        command.env("KS_CI_APPLE_SHIM_DIAGNOSTICS", "1");
        let result = command.output().unwrap();
        let stderr = String::from_utf8_lossy(&result.stderr);
        let child_stderr = stderr
            .split_once("APPLE_SHIM_PARAMETERS ")
            .and_then(|(_, tail)| tail.split_once('\n'))
            .map_or(stderr.as_ref(), |(_, stderr)| stderr);
        let stdout = String::from_utf8_lossy(&result.stdout);
        if result.status.success()
            && stdout.contains(expected)
            && predicates::Predicate::eval(&apple_shim_stderr(), child_stderr)
        {
            return;
        }

        eprintln!(
            "Apple shim status: {}\nstdout: {stdout}\nstderr:\n{stderr}",
            result.status
        );
        let probe = |binary: &str, args: &[&std::ffi::OsStr], filter: fn(&str) -> bool, limit| {
            let output = match std::process::Command::new(binary).args(args).output() {
                Ok(output) => output,
                Err(error) => {
                    eprintln!("{binary} {args:?}: {error}");
                    return;
                }
            };
            eprintln!("{binary} {args:?}: {}", output.status);
            for line in String::from_utf8_lossy(&output.stdout)
                .lines()
                .filter(|line| filter(line))
                .take(limit)
            {
                eprintln!("{line}");
            }
            eprint!("{}", String::from_utf8_lossy(&output.stderr));
        };
        let os = std::ffi::OsStr::new;
        if let Some(root) = stderr
            .lines()
            .find_map(|line| line.strip_prefix("APPLE_SHIM_DEVELOPER_DIR="))
            .filter(|path| !path.is_empty())
        {
            let root = Path::new(root);
            for ancestor in root.ancestors() {
                probe("/bin/ls", &[os("-ldO"), ancestor.as_os_str()], |_| true, 1);
                probe("/usr/bin/readlink", &[ancestor.as_os_str()], |_| true, 1);
            }
            let bin = root.join("usr/bin");
            let xcrun = bin.join("xcrun");
            let libxcrun = root.join("usr/lib/libxcrun.dylib");
            let xcodebuild = bin.join("xcodebuild");
            probe("/bin/ls", &[os("-ldO"), libxcrun.as_os_str()], |_| true, 1);
            probe(
                "/usr/bin/otool",
                &[os("-L"), xcodebuild.as_os_str()],
                |_| true,
                100,
            );
            let name = if expected.starts_with("Python") {
                "python3"
            } else {
                "git"
            };
            let sdk = root.join("Platforms/MacOSX.platform/Developer/SDKs/MacOSX.sdk");
            probe(
                "/bin/ls",
                &[os("-ldO"), os("/Applications/Xcode.app")],
                |_| true,
                1,
            );
            probe(
                "/usr/bin/readlink",
                &[os("/Applications/Xcode.app")],
                |_| true,
                1,
            );
            let build = fixture
                .exec(&PowerTable {
                    exec: vec![name.into()],
                    ..PowerTable::default()
                })
                .env("DEVELOPER_DIR", root)
                .arg("--")
                .arg(&xcodebuild)
                .arg("-sdk")
                .arg(&sdk)
                .args(["-find", name])
                .output();
            eprintln!("Sandboxed xcodebuild -find {name}: {build:?}");
            for script in [
                "exec \"$0\" -sdk \"$1\" -find \"$2\"",
                "exec \"$0\" -sdk \"$1\" -find \"$2\" 2>/dev/null",
            ] {
                let build = fixture
                    .exec(&PowerTable {
                        exec: vec![name.into()],
                        ..PowerTable::default()
                    })
                    .env("DEVELOPER_DIR", root)
                    .args(["--", "/bin/sh", "-c", script])
                    .arg(&xcodebuild)
                    .arg(&sdk)
                    .arg(name)
                    .output();
                eprintln!("Sandboxed shell {script}: {build:?}");
            }
            probe(
                "/usr/bin/stat",
                &[os("-f"), os("%N %Sp %Su %f"), xcrun.as_os_str()],
                |_| true,
                1,
            );
            probe("/usr/bin/readlink", &[xcrun.as_os_str()], |_| true, 1);
            probe("/bin/ls", &[os("-la"), bin.as_os_str()], |_| true, 50);
        }
        let selection = Path::new("/var/db/xcode_select_link");
        eprintln!(
            "{} symlink: {:?}",
            selection.display(),
            fs::read_link(selection)
        );
        probe("/usr/bin/xcode-select", &[os("-p")], |_| true, 1);
        let log_args = [
            os("show"),
            os("--last"),
            os("2m"),
            os("--style"),
            os("compact"),
            os("--predicate"),
            os("sender == \"Sandbox\" OR eventMessage CONTAINS \"deny\""),
        ];
        let relevant = |line: &str| {
            [
                "xcrun",
                "Xcode",
                "DEVELOPER",
                "Sandbox: git(",
                "Sandbox: python3(",
            ]
            .iter()
            .any(|term| line.contains(term))
        };
        probe("/usr/bin/log", &log_args, relevant, 150);
        let mut sudo_args = vec![os("-n"), os("/usr/bin/log")];
        sudo_args.extend(log_args);
        probe("/usr/bin/sudo", &sudo_args, relevant, 150);

        if let Some(root) = stderr
            .lines()
            .find_map(|line| line.strip_prefix("APPLE_SHIM_DEVELOPER_DIR="))
            .filter(|path| path.starts_with("/Applications/"))
        {
            let shim = if expected.starts_with("Python") {
                "/usr/bin/python3"
            } else {
                "/usr/bin/git"
            };
            let sample = std::process::Command::new("/usr/bin/sudo")
                .args([
                    "-n",
                    "/usr/bin/fs_usage",
                    "-w",
                    "-f",
                    "filesys",
                    "-t",
                    "5",
                    "xcodebuild",
                    "git",
                    "python3",
                ])
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn();
            match sample {
                Ok(sample) => {
                    std::thread::sleep(std::time::Duration::from_millis(600));
                    let direct = std::process::Command::new(shim)
                        .env_clear()
                        .env("HOME", fixture.scratch.path())
                        .env("TMPDIR", &fixture.data)
                        .env("PATH", "/usr/bin:/bin")
                        .env("DEVELOPER_DIR", root)
                        .env("xcrun_nocache", "1")
                        .current_dir(&fixture.plugin)
                        .arg("--version")
                        .output();
                    eprintln!("Unsandboxed reference {shim}: {direct:?}");
                    let trace = sample.wait_with_output().unwrap();
                    eprintln!(
                        "Filesystem trace status: {}\n{}",
                        trace.status,
                        String::from_utf8_lossy(&trace.stderr)
                    );
                    let trace = String::from_utf8_lossy(&trace.stdout);
                    let mut paths = std::collections::BTreeSet::new();
                    for line in trace.lines().filter(|line| {
                        line.contains("/Applications/")
                            || line.contains("/Library/Developer/")
                            || line.contains("/Library/Preferences/")
                    }) {
                        if let Some((_, path)) = line.split_once('/') {
                            let path = path.split_whitespace().next().unwrap_or_default();
                            paths.insert(path);
                        }
                    }
                    for path in paths.into_iter().take(800) {
                        eprintln!("Xcode filesystem trace /{path}");
                    }
                }
                Err(error) => eprintln!("Cannot start filesystem trace: {error}"),
            }
        }

        for variant in ["developer-usr", "selected-alias", "simulator", "verbose"] {
            let replay = command
                .env("KS_CI_APPLE_SHIM_PROBE", variant)
                .output()
                .unwrap();
            eprintln!(
                "Variant {variant}: status {}, stdout {:?}",
                replay.status,
                String::from_utf8_lossy(&replay.stdout)
            );
            for line in String::from_utf8_lossy(&replay.stderr).lines() {
                if (variant == "verbose"
                    && !line.starts_with("APPLE_SHIM")
                    && !line.starts_with('('))
                    || line.contains("error:")
                    || line.contains("Library not loaded:")
                    || line.contains("Reason: tried:")
                {
                    eprintln!("Variant {variant}: {line}");
                }
            }
        }
        command.env_remove("KS_CI_APPLE_SHIM_PROBE");

        let trace = fixture.data.join("apple-shim.trace");
        let replay = command
            .env("KS_CI_APPLE_SHIM_TRACE", &trace)
            .output()
            .unwrap();
        eprintln!(
            "Trace replay status: {}\n{}",
            replay.status,
            String::from_utf8_lossy(&replay.stderr)
        );
        match fs::read(&trace) {
            Ok(bytes) => eprintln!(
                "Trace file ({} bytes):\n{}",
                bytes.len(),
                String::from_utf8_lossy(&bytes)
                    .lines()
                    .filter(|line| relevant(line) || line.contains("deny"))
                    .take(250)
                    .collect::<Vec<_>>()
                    .join("\n")
            ),
            Err(error) => eprintln!("Trace file {}: {error}", trace.display()),
        }
        panic!("Apple shim did not produce {expected:?} with success and expected stderr");
    }

    #[test]
    fn apple_git_shim_starts_the_real_git() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        let clt_git = Path::new("/Library/Developer/CommandLineTools/usr/bin/git");
        if !clt_git.is_file() {
            eprintln!("Skipping Apple git shim test because Command Line Tools git is unavailable");
            return;
        }
        let mut direct = fixture.exec(&PowerTable::default());
        direct.args(["--", "/usr/bin/git", "--version"]);
        check_apple_shim(&fixture, direct, "git version ");
        let table = PowerTable {
            exec: vec!["git".into()],
            ..PowerTable::default()
        };
        let mut fallback = fixture.exec(&table);
        fallback
            .env("DEVELOPER_DIR", fixture.data.join("missing-developer-dir"))
            .args(["--", "/bin/sh", "-c", "git --version"]);
        check_apple_shim(&fixture, fallback, "git version ");
    }

    #[test]
    fn apple_python_shim_starts_the_framework_app() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        if !Path::new("/Library/Developer/CommandLineTools/usr/bin/python3").is_file() {
            eprintln!(
                "Skipping Apple python3 shim test because Command Line Tools python3 is unavailable"
            );
            return;
        }
        let mut command = fixture.exec(&PowerTable::default());
        command.args(["--", "/usr/bin/python3", "--version"]);
        check_apple_shim(&fixture, command, "Python 3.");
    }

    #[test]
    fn apple_shims_start_with_a_symlinked_developer_directory() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        let clt = Path::new("/Library/Developer/CommandLineTools");
        let shims = [("git", "git version "), ("python3", "Python 3.")];
        if !shims
            .iter()
            .all(|(name, _)| clt.join("usr/bin").join(name).is_file())
        {
            eprintln!("Skipping Apple shim alias tests because Command Line Tools are unavailable");
            return;
        }

        let root_link = fixture.data.join("developer-link");
        let parent_link = fixture.data.join("developer-parent-link");
        std::os::unix::fs::symlink(clt, &root_link).unwrap();
        std::os::unix::fs::symlink(clt.parent().unwrap(), &parent_link).unwrap();
        for developer_dir in [root_link, parent_link.join("CommandLineTools")] {
            for (name, expected) in shims {
                fixture
                    .exec(&PowerTable::default())
                    .env("DEVELOPER_DIR", &developer_dir)
                    .args(["--", &format!("/usr/bin/{name}"), "--version"])
                    .assert()
                    .success()
                    .stdout(contains(expected))
                    .stderr("");
            }
        }
    }

    #[test]
    fn apple_git_shim_runs_xcrun_through_developer_tool_symlinks() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        let root = fixture.data.join("Developer");
        let bin = root.join("Tools/bin");
        let libexec = root.join("Tools/libexec");
        fs::create_dir_all(root.join("usr")).unwrap();
        fs::create_dir_all(&bin).unwrap();
        fs::create_dir_all(&libexec).unwrap();
        fs::copy("/usr/bin/true", libexec.join("xcrun")).unwrap();
        std::os::unix::fs::symlink(libexec.join("xcrun"), bin.join("xcrun")).unwrap();
        std::os::unix::fs::symlink(&bin, root.join("usr/bin")).unwrap();

        fixture
            .exec(&PowerTable::default())
            .env("DEVELOPER_DIR", &root)
            .args(["--", "/usr/bin/git", "--version"])
            .assert()
            .success()
            .stdout("")
            .stderr("");
    }

    #[test]
    fn apple_xcrun_shim_loads_libxcrun_from_an_xcode_bundle() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        let clt = Path::new("/Library/Developer/CommandLineTools");
        let files = ["usr/bin/git", "usr/lib/libxcrun.dylib"];
        if !files.iter().all(|file| clt.join(file).is_file()) {
            eprintln!(
                "Skipping libxcrun test because Command Line Tools git or libxcrun is unavailable"
            );
            return;
        }

        let app = fixture.data.join("Xcode.app");
        let root = app.join("Contents/Developer");
        for file in files {
            let dest = root.join(file);
            fs::create_dir_all(dest.parent().unwrap()).unwrap();
            fs::copy(clt.join(file), dest).unwrap();
        }
        let alias = fixture.data.join("Xcode-alias.app");
        std::os::unix::fs::symlink(&app, &alias).unwrap();

        let table = PowerTable {
            exec: vec!["git".into()],
            ..PowerTable::default()
        };
        fixture
            .exec(&table)
            .env("DEVELOPER_DIR", &alias)
            .args(["--", "/usr/bin/xcrun", "--version"])
            .assert()
            .success()
            .stdout(contains("xcrun version "))
            .stderr("");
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
            check_runtime(&fixture, program, "--version", "Python 3.");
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
