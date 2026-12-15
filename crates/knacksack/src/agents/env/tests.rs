use super::*;

fn test_env() -> AgentEnv {
    AgentEnv::new(PathBuf::new(), PathBuf::new(), Arc::new(FakeRunner::new()))
}

#[test]
fn explicit_overrides_must_be_nonempty_and_absolute() {
    let root = tempfile::tempdir().unwrap();
    for value in ["", ".", "relative/path"] {
        assert_eq!(absolute_override(Some(value.into())), None);
    }
    assert_eq!(
        absolute_override(Some(root.path().into())),
        Some(root.path().to_owned())
    );
    fn send_sync<T: Send + Sync>() {}
    send_sync::<AgentEnv>();
}

#[test]
fn resolution_and_environment_baselines_cover_both_platforms() {
    assert_eq!(
        baseline_names(true),
        [
            "SystemRoot",
            "TEMP",
            "TMP",
            "APPDATA",
            "LOCALAPPDATA",
            "PATHEXT"
        ]
    );
    assert_eq!(baseline_names(false), ["TMPDIR", "LANG", "LC_ALL"]);
    assert_eq!(
        program_candidates(PathBuf::from("agent"), Some(".EXE;.CMD;invalid;.x/y"), true),
        [PathBuf::from("agent.EXE"), PathBuf::from("agent.CMD")]
    );
    assert_eq!(
        program_candidates(PathBuf::from("agent"), None, false),
        [PathBuf::from("agent")]
    );
    assert!(validate_batch_arguments(Path::new("agent.cmd"), &["%home%".into()], true).is_err());
    assert!(validate_batch_arguments(Path::new("agent.BAT"), &["%".into()], true).is_err());
    assert!(validate_batch_arguments(Path::new("agent.cmd"), &["%".into()], false).is_ok());
    assert!(validate_batch_arguments(Path::new("agent.exe"), &["%".into()], true).is_ok());
}

#[test]
fn ignores_empty_dot_and_relative_path_entries() {
    let root = tempfile::tempdir().unwrap();
    let mut spec = test_env().spec("ks-fake-agent", Vec::new());
    spec.cwd = Some(root.path().to_owned());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let file = root.path().join("ks-fake-agent");
        std::fs::write(&file, "#!/bin/sh\nexit 7\n").unwrap();
        std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    #[cfg(windows)]
    std::fs::write(root.path().join("ks-fake-agent.cmd"), "@exit /b 7\r\n").unwrap();
    let path = std::env::join_paths(["", ".", "relative", "relative/.."]).unwrap();
    spec.env.retain(|(key, _)| key != "PATH");
    spec.env.push(("PATH".into(), path.into_string().unwrap()));
    assert_eq!(RealRunner.run(&spec), Err(RunError::NotFound));
}

#[cfg(unix)]
#[test]
fn uses_the_spec_environment_and_passes_only_explicit_stdin() {
    let scratch = tempfile::tempdir().unwrap();
    let mut env = test_env();
    env.home = scratch.path().to_owned();
    env.path = Some("/bin:/usr/bin".into());
    let mut spec = env.spec(
        "/bin/sh",
        vec![
            "-c".into(),
            r#"printf "%s|%s|%s" "${CANARY-unset}" "${HOME-unset}" "${PATH-unset}""#.into(),
        ],
    );
    spec.env.push(("CANARY".into(), "explicit".into()));
    let wanted = format!("explicit|{}|/bin:/usr/bin", scratch.path().display());
    assert_eq!(RealRunner.run(&spec).unwrap().stdout, wanted);
    spec.env.retain(|(key, _)| key != "CANARY");
    let wanted = format!("unset|{}|/bin:/usr/bin", scratch.path().display());
    assert_eq!(RealRunner.run(&spec).unwrap().stdout, wanted);
    let mut spec = env.spec("/bin/sh", vec!["-c".into(), "exec /bin/cat".into()]);
    assert!(RealRunner.run(&spec).unwrap().stdout.is_empty());
    spec.stdin = Some(b"{\"jsonrpc\":\"2.0\"}\n".to_vec());
    assert_eq!(
        RealRunner.run(&spec).unwrap().stdout,
        "{\"jsonrpc\":\"2.0\"}\n"
    );
}

#[cfg(unix)]
#[test]
fn empty_spec_environment_does_not_inherit_parent_variables() {
    let mut spec = test_env().spec("/usr/bin/env", vec![]);
    assert!(spec.env.is_empty());
    assert_eq!(RealRunner.run(&spec).unwrap().stdout, "");
    spec.env.push(("CANARY".into(), "present".into()));
    assert_eq!(RealRunner.run(&spec).unwrap().stdout, "CANARY=present\n");
}

#[cfg(unix)]
#[test]
fn stops_on_incremental_stdout_and_returns_the_kill_status() {
    let mut spec = test_env().spec(
        "/bin/sh",
        vec!["-c".into(), "printf ready; exec /bin/sleep 20".into()],
    );
    spec.timeout = Duration::from_secs(3);
    spec.stop_when = Some(Arc::new(|stdout| stdout.contains("ready")));
    let output = RealRunner.run(&spec).unwrap();
    assert_eq!(output.stdout, "ready");
    assert_eq!(output.status, -1);
}

#[cfg(unix)]
#[test]
fn line_protocol_can_reply_while_stdin_remains_open() {
    let scratch = tempfile::tempdir().unwrap();
    let mut spec = shell(
        scratch.path(),
        "IFS= read -r request || exit 2; exec 3<&0; (read -r extra <&3; : > eof) & \
         /bin/sleep 0.2; test ! -f eof && printf '%s\n' \"$request\"; wait",
    );
    spec.cwd = Some(scratch.path().to_owned());
    spec.stdin = Some(b"reply\n".to_vec());
    spec.timeout = Duration::from_secs(2);
    spec.stop_when = Some(Arc::new(|output| output == "reply\n"));
    let output = RealRunner.run(&spec).unwrap();
    assert_eq!(output.stdout, "reply\n");
    assert_eq!(output.status, -1);
}

#[cfg(unix)]
#[test]
fn line_protocol_timeout_reaps_child_waiting_for_more_input() {
    let scratch = tempfile::tempdir().unwrap();
    let mut spec = shell(
        scratch.path(),
        "read -r request || exit 2; printf '%s\n' \"$$\" > pid; read -r more",
    );
    spec.cwd = Some(scratch.path().to_owned());
    spec.stdin = Some(b"request\n".to_vec());
    spec.timeout = Duration::from_secs(1);
    spec.stop_when = Some(Arc::new(|output| output == "reply\n"));
    assert_eq!(RealRunner.run(&spec), Err(RunError::TimedOut { secs: 1 }));
    let pid = std::fs::read_to_string(scratch.path().join("pid")).unwrap();
    assert!(
        !Command::new("/bin/kill")
            .args(["-0", pid.trim()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success()
    );
}

#[cfg(unix)]
#[test]
fn a_grandchild_holding_pipes_does_not_turn_success_into_timeout() {
    let mut spec = test_env().spec(
        "/bin/sh",
        vec!["-c".into(), "/bin/sleep 3 & printf done".into()],
    );
    spec.timeout = Duration::from_millis(500);
    let start = Instant::now();
    let output = RealRunner.run(&spec).unwrap();
    assert_eq!(output.stdout, "done");
    assert_eq!(output.status, 0);
    assert!(start.elapsed() < Duration::from_millis(2900));
}

#[test]
fn fake_matches_argv_and_records_the_complete_spec() {
    let scratch = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeRunner::new());
    let env = AgentEnv::new(
        scratch.path().to_owned(),
        scratch.path().join("state"),
        fake.clone(),
    );
    let mut spec = env.spec("codex", vec!["--version".into()]);
    spec.stdin = Some(b"request\n".to_vec());
    let output = CommandOutput {
        status: 0,
        stdout: "codex-cli 0.170.0".into(),
        stderr: String::new(),
    };
    fake.push("codex", &["--version"], Ok(output.clone()));
    assert_eq!(env.runner.run(&spec), Ok(output));
    let calls = fake.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].args, spec.args);
    assert_eq!(calls[0].env, spec.env);
    assert_eq!(calls[0].stdin, spec.stdin);
}

fn shell(scratch: &Path, script: &str) -> CommandSpec {
    let mut env = AgentEnv::new(
        scratch.to_owned(),
        scratch.join("state"),
        Arc::new(RealRunner),
    );
    #[cfg(unix)]
    {
        env.path = Some("/bin:/usr/bin".into());
        env.spec("/bin/sh", vec!["-c".into(), script.into()])
    }
    #[cfg(windows)]
    {
        let root = std::env::var("SystemRoot").unwrap();
        let system = Path::new(&root).join("System32");
        env.path = Some(system.clone().into_os_string());
        env.baseline = vec![
            ("SystemRoot".into(), root),
            ("TEMP".into(), scratch.to_string_lossy().into_owned()),
        ];
        env.spec(
            system.join("cmd.exe").to_string_lossy(),
            vec!["/D".into(), "/C".into(), script.into()],
        )
    }
}

#[test]
fn caps_each_output_stream() {
    let scratch = tempfile::tempdir().unwrap();
    for stderr in [false, true] {
        let mut script = if cfg!(windows) {
            format!("for /L %i in (1,1,1400) do @echo {}", "x".repeat(800))
        } else {
            "/usr/bin/head -c 1048577 /dev/zero".into()
        };
        if stderr {
            if cfg!(windows) {
                script = format!("({script})");
            }
            script.push_str(" >&2");
        }
        assert_eq!(
            RealRunner.run(&shell(scratch.path(), &script)),
            Err(RunError::TooMuchOutput)
        );
    }
}

#[cfg(unix)]
#[test]
fn timeout_reaps_the_child_and_stops_its_grandchild() {
    let scratch = tempfile::tempdir().unwrap();
    let mut spec = shell(
        scratch.path(),
        "sleep 20 & printf '%s %s' \"$$\" \"$!\" > pids; wait",
    );
    spec.cwd = Some(scratch.path().to_owned());
    spec.timeout = Duration::from_secs(1);
    assert_eq!(RealRunner.run(&spec), Err(RunError::TimedOut { secs: 1 }));
    let pids = std::fs::read_to_string(scratch.path().join("pids")).unwrap();
    assert_eq!(pids.split_whitespace().count(), 2);
    for pid in pids.split_whitespace() {
        let start = Instant::now();
        while Command::new("/bin/kill")
            .args(["-0", pid])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success()
        {
            // Linux containers may have a PID 1 that leaves dead orphans as zombies.
            #[cfg(target_os = "linux")]
            if std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
                stat.rsplit_once(") ")
                    .is_some_and(|(_, fields)| fields.starts_with("Z "))
            }) {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(2),
                "process {pid} still exists"
            );
            thread::sleep(POLL);
        }
    }
}

#[cfg(unix)]
#[test]
fn missing_interpreter_is_not_found() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = tempfile::tempdir().unwrap();
    let program = scratch.path().join("missing-interpreter");
    std::fs::write(&program, "#!/no-such-ks-test-interpreter\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
    let env = AgentEnv::new(
        scratch.path().to_owned(),
        scratch.path().join("state"),
        Arc::new(RealRunner),
    );
    assert_eq!(
        RealRunner.run(&env.spec(program.to_string_lossy(), vec![])),
        Err(RunError::NotFound)
    );
}

#[cfg(windows)]
#[test]
fn windows_child_gets_only_explicit_environment_and_input() {
    let scratch = tempfile::tempdir().unwrap();
    let mut spec = shell(
        scratch.path(),
        "if defined CANARY (echo present) else (echo unset) & echo %HOME% & echo %PATH%",
    );
    let path = env_value(&spec, "PATH").unwrap();
    let output = RealRunner.run(&spec).unwrap();
    assert_eq!(
        output.stdout.lines().map(str::trim_end).collect::<Vec<_>>(),
        ["unset", scratch.path().to_str().unwrap(), path]
    );
    spec = shell(
        scratch.path(),
        "set /p input= & if defined input echo received",
    );
    assert!(RealRunner.run(&spec).unwrap().stdout.is_empty());
    spec.stdin = Some(b"request\r\n".to_vec());
    assert_eq!(RealRunner.run(&spec).unwrap().stdout.trim(), "received");
}

#[cfg(windows)]
#[test]
fn windows_line_protocol_keeps_stdin_open_after_the_request() {
    let scratch = tempfile::tempdir().unwrap();
    let mut spec = shell(scratch.path(), "set /p first= & set /p second= & echo eof");
    spec.stdin = Some(b"request\r\n".to_vec());
    spec.timeout = Duration::from_secs(2);
    spec.stop_when = Some(Arc::new(|stdout| stdout.contains("eof")));
    assert_eq!(RealRunner.run(&spec), Err(RunError::TimedOut { secs: 2 }));

    let mut spec = shell(
        scratch.path(),
        "set /p first= & echo reply & set /p second=",
    );
    spec.stdin = Some(b"request\r\n".to_vec());
    spec.timeout = Duration::from_secs(5);
    spec.stop_when = Some(Arc::new(|stdout| stdout.contains("reply")));
    assert_eq!(RealRunner.run(&spec).unwrap().stdout.trim(), "reply");
}
