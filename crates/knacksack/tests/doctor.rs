use std::{fs, path::Path};

fn command(root: &Path) -> assert_cmd::Command {
    command_with(root, env!("CARGO_BIN_EXE_ks"))
}

fn command_with(root: &Path, binary: &str) -> assert_cmd::Command {
    fs::create_dir_all(root.join("home")).unwrap();
    let mut cmd = assert_cmd::Command::new(binary);
    cmd.env_clear()
        .current_dir(root)
        .env("HOME", root.join("home"))
        .env("USERPROFILE", root.join("home"))
        .env("KNACKSACK_CONFIG_DIR", root.join("config"))
        .env("KNACKSACK_CACHE_DIR", root.join("cache"))
        .env("KNACKSACK_STATE_DIR", root.join("state"))
        .env("PATH", root.join("bin"));
    #[cfg(windows)]
    if let Some(system_root) = std::env::var_os("SystemRoot") {
        cmd.env("SystemRoot", system_root);
    }
    cmd
}

#[test]
fn healthy_project_prints_one_line() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("ks.toml"), "[dependencies]\n").unwrap();
    command(dir.path())
        .arg("doctor")
        .assert()
        .success()
        .stdout("No problems found\n")
        .stderr("");
}

#[test]
fn healthy_doctor_json_is_one_document() {
    let dir = tempfile::tempdir().unwrap();
    let result = command(dir.path())
        .args(["doctor", "--offline", "--json"])
        .assert()
        .success();
    let value: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(value, serde_json::json!({"status":"ok","findings":[]}));
}

#[test]
fn doctor_ignores_a_missing_launcher_without_wrapped_packages() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("ks.toml"), "[dependencies]\n").unwrap();
    fs::create_dir_all(root.join("state/bin")).unwrap();
    let result = command(root)
        .args(["doctor", "--offline", "--json", "--fix"])
        .assert()
        .success();
    let value: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(value, serde_json::json!({"status":"ok","findings":[]}));
    assert!(!root.join("state/bin/ks").exists());
}

#[test]
fn doctor_json_reports_partial_temp_usage_and_recent_denials() {
    use std::time::{SystemTime, UNIX_EPOCH};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let sandbox = root.join("state/sandbox");
    let mut depth = sandbox.join("tmp/0123456789abcdef0123456789abcdef");
    for _ in 0..33 {
        depth.push("deep");
    }
    fs::create_dir_all(depth).unwrap();
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let log = sandbox.join("denials.jsonl");
    fs::write(&log, format!("{{\"ts\":{timestamp}}}\n")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&log, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let output = command(root)
        .args(["doctor", "--offline", "--json"])
        .assert()
        .success();
    let value: serde_json::Value = serde_json::from_slice(&output.get_output().stdout).unwrap();
    assert_eq!(value["status"], "ok");
    let findings = value["findings"].as_array().unwrap();
    let temporary = findings
        .iter()
        .find(|finding| finding["id"] == "sandbox_temporary_folders")
        .unwrap();
    assert_eq!(temporary["severity"], "warning");
    assert_eq!(
        temporary["headline"],
        "sandbox temporary folders use at least 0.0 MiB"
    );
    assert_eq!(temporary["agent"], serde_json::Value::Null);
    assert_eq!(temporary["scope"], serde_json::Value::Null);
    assert!(
        temporary["fix"]
            .as_array()
            .is_some_and(|fix| fix.len() == 1)
    );
    let denials = findings
        .iter()
        .find(|finding| finding["id"] == "sandbox_denials")
        .unwrap();
    assert_eq!(denials["severity"], "note");
    assert_eq!(
        denials["headline"],
        "sandbox proxy log records 1 blocked connections in the last 7 days"
    );
    assert_eq!(denials["causes"], serde_json::json!([]));
}

#[test]
fn doctor_rejects_unknown_flags() {
    let dir = tempfile::tempdir().unwrap();
    command(dir.path())
        .args(["doctor", "--unknown"])
        .assert()
        .code(2);
}

#[test]
fn doctor_offline_names_registry_packages_in_cli_output() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("ks.toml"), "[dependencies]\n").unwrap();
    fs::write(root.join("ks.lock"), format!(
        "version = 1\n[[package]]\nname = 'demo'\nversion = '1.0.0'\nsource = 'git+https://github.com/team/repo'\nvia = 'registry:team/demo'\ncommit = '{}'\nchecksum = 'sha256:{}'\n",
        "a".repeat(40), "0".repeat(64),
    )).unwrap();
    let result = command(root)
        .args(["doctor", "--offline", "--json"])
        .assert()
        .success();
    let json: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(
        json["findings"][0]["headline"],
        "not checked for yanks: demo"
    );
    assert_eq!(json["findings"][0]["severity"], "note");
}

#[cfg(target_os = "linux")]
#[test]
fn doctor_notes_missing_declared_paths_before_part_approval() {
    use predicates::{prelude::PredicateBooleanExt, str::contains};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("plugin/hooks")).unwrap();
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\ndemo = { path = 'plugin' }\n",
    )
    .unwrap();
    fs::write(
        root.join("plugin/ks.toml"),
        "[hooks.'hooks/hooks.json:session_start:0:0']\nfs.read = ['./missing-fixture']\n",
    )
    .unwrap();
    fs::write(
        root.join("plugin/hooks/hooks.json"),
        r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"/usr/bin/true"}]}]}}"#,
    )
    .unwrap();
    command(root).arg("lock").assert().success();
    command(root)
        .args(["doctor", "--offline"])
        .assert()
        .success()
        .stderr(contains("demo declares").and(contains("./missing-fixture").not()));
    command(root)
        .args(["doctor", "--offline", "-v"])
        .assert()
        .success()
        .stderr(contains("./missing-fixture"));
    let result = command(root)
        .args(["doctor", "--offline", "--json"])
        .assert()
        .success();
    let value: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(value["findings"][0]["id"], "sandbox_missing_paths");
    assert_eq!(value["findings"][0]["severity"], "note");
    assert_eq!(
        value["findings"][0]["causes"],
        serde_json::json!(["`./missing-fixture`"])
    );
}

#[cfg(unix)]
mod unix {
    use super::*;
    use knacksack::agents::{Agent, ScopeId, marker::Owner, state};
    use predicates::{prelude::PredicateBooleanExt, str::contains};

    fn agent(root: &Path, name: &str, script: &str) {
        fs::create_dir_all(root.join("bin")).unwrap();
        knacksack::exec_support::write_executable(&root.join("bin").join(name), script);
        fs::create_dir_all(root.join("home")).unwrap();
    }

    const CLAUDE: &str = r#"#!/bin/sh
case "$*" in
  --version) printf '2.1.347\n' ;;
  "plugin list --json") printf '[]\n' ;;
  "plugin marketplace list --json") printf '[]\n' ;;
  *) exit 2 ;;
esac
"#;

    const CLAUDE_COVERED: &str = concat!(
        "Machine-wide checks\n",
        "note: agent versions: Claude Code 2.1.347 (tested 2.1.345, 2.1.347)\n",
    );

    #[test]
    fn an_unused_native_marketplace_is_only_listed_with_verbose() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("ks.toml"), "[dependencies]\n").unwrap();
        agent(root, "claude", &CLAUDE.replace(
            "\"plugin marketplace list --json\") printf '[]\\n' ;;",
            "\"plugin marketplace list --json\") printf '[{\"name\":\"unused\",\"source\":\"directory\"},{\"name\":\"ks-global\",\"source\":\"directory\"}]\\n' ;;",
        ));
        command(root)
            .arg("doctor")
            .assert()
            .success()
            .stdout("No problems found\n")
            .stderr(CLAUDE_COVERED);
        command(root)
            .args(["doctor", "-v"])
            .assert()
            .success()
            .stdout("No problems found\n")
            .stderr(contains("plugin marketplace remove unused"));
    }

    #[test]
    fn prints_scope_headings_and_lists_a_machine_finding_once_even_with_fix() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::write(root.join("ks.toml"), "[dependencies]\n").unwrap();
        let scope = ScopeId::project(root).unwrap();
        fs::create_dir_all(root.join(".claude")).unwrap();
        fs::write(
            root.join(".claude/settings.local.json"),
            serde_json::json!({
                "enabledPlugins": { (format!("stray@{}", scope.marketplace_name())): true }
            })
            .to_string(),
        )
        .unwrap();
        agent(root, "claude", &CLAUDE.replace(
            r#""plugin marketplace list --json") printf '[]\n' ;;"#,
            r#""plugin marketplace list --json") printf '%s\n' '[{"name":"unused","source":"directory"},{"name":"unused","source":"directory"}]' ;;"#,
        ));
        for args in [vec!["doctor", "-v"], vec!["doctor", "-v", "--fix"]] {
            let result = command(root).args(args).assert().success();
            let err = String::from_utf8_lossy(&result.get_output().stderr);
            assert!(err.contains("This project\n"), "{err}");
            assert!(err.contains("Machine-wide checks\n"), "{err}");
            assert_eq!(
                err.matches("plugin marketplace remove unused").count(),
                1,
                "{err}"
            );
        }
    }

    #[test]
    fn repair_does_not_repeat_the_machine_version_note() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let generated = install(root);
        agent(root, "claude", &CLAUDE.replace("2.1.347", "9.0.0"));
        fs::remove_dir_all(generated).unwrap();
        let result = command(root)
            .args(["doctor", "--fix", "--offline", "-v"])
            .assert()
            .success();
        let output = String::from_utf8_lossy(&result.get_output().stderr);
        assert_eq!(
            output
                .matches("Claude Code 9.0.0 (tested 2.1.345, 2.1.347, not covered)")
                .count(),
            1,
            "{output}"
        );
        assert!(
            output.contains(
                "note: agent versions: Claude Code 9.0.0 (tested 2.1.345, 2.1.347, not covered)"
            ),
            "{output}"
        );
    }

    fn install(root: &Path) -> std::path::PathBuf {
        agent(root, "claude", CLAUDE);
        install_claude(root, "demo = { path = 'skill', agents = ['claude'] }")
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn wrapped_fixture(root: &Path) {
        agent(root, "claude", CLAUDE);
        fs::create_dir_all(root.join("plugin/hooks")).unwrap();
        fs::write(
            root.join("ks.toml"),
            "[dependencies]\ndemo = { path = 'plugin', agents = ['claude'] }\n",
        )
        .unwrap();
        fs::write(
            root.join("plugin/ks.toml"),
            "[hooks.'hooks/hooks.json:session_start:0:0']\n",
        )
        .unwrap();
        fs::write(root.join("plugin/hooks/hooks.json"), r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"/usr/bin/true"}]}]}}"#).unwrap();
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn sandbox_installed(root: &Path) -> Option<std::path::PathBuf> {
        wrapped_fixture(root);
        let result = command(root).args(["sync", "--trust"]).assert().success();
        if !root.join("state/bin/ks").is_symlink() {
            assert_ne!(
                std::env::var("KS_REQUIRE_SANDBOX").as_deref(),
                Ok("1"),
                "{:?}",
                result.get_output()
            );
            return None;
        }
        let scope = ScopeId::project(root).unwrap();
        Some(
            state::marketplace_dir(&root.join("state"), Agent::Claude, &scope, 1)
                .join("plugins/demo"),
        )
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn doctor_counts_shared_hooks_once_without_a_generic_partial_warning() {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path();
        wrapped_fixture(root);
        agent(root, "codex", CODEX);
        fs::write(
            root.join("ks.toml"),
            "[dependencies]\ndemo = { path = 'plugin' }\n",
        )
        .unwrap();
        command(root).args(["sync", "--trust"]).assert().success();
        if !root.join("state/bin/ks").is_symlink() {
            assert_ne!(std::env::var("KS_REQUIRE_SANDBOX").as_deref(), Ok("1"));
            return;
        }
        let report = command(root)
            .args(["doctor", "--json", "--offline"])
            .assert()
            .success();
        let report: serde_json::Value =
            serde_json::from_slice(&report.get_output().stdout).unwrap();
        let findings = report["findings"].as_array().unwrap();
        assert_eq!(
            report["executables"].as_array().unwrap().len(),
            2,
            "{report}"
        );
        assert!(
            findings.iter().any(|finding| {
                finding["id"] == "sandbox_active"
                    && finding["headline"]
                        .as_str()
                        .unwrap()
                        .starts_with("sandbox: 1 hook and")
            }),
            "{report}"
        );
        let expected_warning = report["executables"]
            .as_array()
            .unwrap()
            .iter()
            .any(|part| part["sandbox"]["reason"] == "linux_tcp_unavailable");
        assert_eq!(
            findings
                .iter()
                .any(|finding| finding["id"] == "sandbox_partial"),
            expected_warning,
            "{report}"
        );
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn doctor_notes_a_found_host_when_the_scope_turns_sandboxing_off() {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path();
        wrapped_fixture(root);
        fs::write(
            root.join("plugin/hooks/hooks.json"),
            r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"curl https://example.org"}]}]}}"#,
        ).unwrap();
        command(root)
            .args(["sync", "--trust", "--no-sandbox"])
            .assert()
            .success();
        let result = command(root)
            .args(["doctor", "--json", "--offline"])
            .assert()
            .success();
        let report: serde_json::Value =
            serde_json::from_slice(&result.get_output().stdout).unwrap();
        let findings = report["findings"].as_array().unwrap();
        assert!(
            findings
                .iter()
                .any(|finding| finding["id"] == "sandbox_off")
        );
        let observation = findings
            .iter()
            .find(|finding| finding["id"] == "sandbox_observation")
            .unwrap();
        assert_eq!(observation["severity"], "note");
        assert!(
            observation["causes"][0]
                .as_str()
                .unwrap()
                .contains("`example.org`")
        );
        assert_eq!(report["executables"][0]["sandbox"]["reason"], "disabled");
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn sandbox_launcher_accepts_both_binaries_from_one_install() {
        use std::os::unix::fs::MetadataExt;
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path();
        let Some(generated) = sandbox_installed(root) else {
            return;
        };
        let link = root.join("state/bin/ks");
        let before = (
            fs::read_link(&link).unwrap(),
            fs::symlink_metadata(&link).unwrap().ino(),
        );
        let via_long = |args: &[&str]| {
            command_with(root, env!("CARGO_BIN_EXE_knacksack"))
                .args(args)
                .assert()
                .success()
        };
        let doctor = via_long(&["doctor", "--offline", "--json"])
            .stdout(contains("sandbox_launcher").not())
            .stdout(contains("sandbox_wrapper_mismatch").not());
        let report: serde_json::Value =
            serde_json::from_slice(&doctor.get_output().stdout).unwrap();
        assert_eq!(
            report["executables"][0]["id"],
            "hooks/hooks.json:session_start:0:0"
        );
        assert_eq!(
            report["executables"][0]["sandbox"]["mode"],
            if cfg!(target_os = "macos") {
                "enforced"
            } else {
                "partial"
            }
        );
        via_long(&["sync", "--trust"]);
        assert!(generated.is_dir());
        assert!(
            !state::marketplace_dir(
                &root.join("state"),
                Agent::Claude,
                &ScopeId::project(root).unwrap(),
                2
            )
            .exists()
        );
        assert_eq!(
            (
                fs::read_link(&link).unwrap(),
                fs::symlink_metadata(&link).unwrap().ino()
            ),
            before
        );
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn declined_sync_preserves_the_existing_launcher_and_discards_probe_state() {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, symlink};
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path();
        wrapped_fixture(root);
        let link = root.join("state/bin/ks");
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(link.parent().unwrap())
            .unwrap();
        symlink("/usr/bin/true", &link).unwrap();
        let inode = fs::symlink_metadata(&link).unwrap().ino();
        command(root).args(["sync", "--json"]).assert().failure();
        assert_eq!(fs::read_link(&link).unwrap(), Path::new("/usr/bin/true"));
        assert_eq!(fs::symlink_metadata(&link).unwrap().ino(), inode);
        assert!(!root.join("state/sandbox/tmp").exists());
        if let Ok(entries) = fs::read_dir(root.join("state/sandbox")) {
            assert_eq!(entries.count(), 0);
        }
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn doctor_reports_broken_launchers_and_repairs_only_missing_or_dangling_links() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path();
        let Some(installed) = sandbox_installed(root) else {
            return;
        };
        let original = fs::read(installed.join("hooks/hooks.json")).unwrap();
        let link = root.join("state/bin/ks");
        let doctor = |fix, exit_code: i32| {
            let mut cmd = command(root);
            cmd.args(["doctor", "--offline", "--json"]);
            if fix {
                cmd.arg("--fix");
            }
            let result = cmd.assert().code(exit_code);
            serde_json::from_slice::<serde_json::Value>(&result.get_output().stdout).unwrap()
        };
        fs::remove_file(&link).unwrap();
        let report = doctor(false, 1);
        let finding = &report["findings"][0];
        assert_eq!(report["status"], "problems");
        assert_eq!(finding["id"], "sandbox_launcher");
        assert_eq!(finding["severity"], "problem");
        assert_eq!(finding["agent"], serde_json::Value::Null);
        assert_eq!(finding["fix"], serde_json::json!(["run `ks sync`"]));
        doctor(true, 0);
        assert!(link.is_file());
        command(root)
            .arg("sync")
            .assert()
            .success()
            .stderr(predicates::str::contains("Audited 1 package"));
        assert_eq!(
            fs::read(installed.join("hooks/hooks.json")).unwrap(),
            original
        );

        fs::remove_file(&link).unwrap();
        symlink(root.join("gone"), &link).unwrap();
        let dangling = doctor(false, 1);
        assert_eq!(dangling["findings"][0]["id"], "sandbox_launcher");
        assert_eq!(dangling["findings"][0]["severity"], "problem");
        assert_eq!(
            dangling["findings"][0]["fix"],
            serde_json::json!(["run `ks sync`"])
        );
        doctor(true, 0);
        assert!(link.is_file());

        fs::remove_file(&link).unwrap();
        symlink("/usr/bin/true", &link).unwrap();
        let inode = fs::symlink_metadata(&link).unwrap().ino();
        let report = doctor(true, 0);
        assert_eq!(report["findings"][0]["id"], "sandbox_launcher");
        assert_eq!(report["findings"][0]["severity"], "warning");
        assert_eq!(fs::read_link(&link).unwrap(), Path::new("/usr/bin/true"));
        assert_eq!(fs::symlink_metadata(&link).unwrap().ino(), inode);

        fs::remove_file(&link).unwrap();
        fs::set_permissions(link.parent().unwrap(), fs::Permissions::from_mode(0o755)).unwrap();
        let failure = doctor(true, 1);
        let findings = failure["findings"].as_array().unwrap();
        let repair = findings
            .iter()
            .find(|finding| finding["id"] == "sandbox_launcher_repair_failed")
            .unwrap();
        assert_eq!(repair["severity"], "problem");
        assert_eq!(repair["agent"], serde_json::Value::Null);
        assert!(!link.exists());
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn doctor_compares_generated_wrappers_with_the_locked_tree() {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path();
        let Some(generated) = sandbox_installed(root) else {
            return;
        };
        let path = "hooks/hooks.json";
        let wrapped = fs::read(generated.join(path)).unwrap();
        let original = fs::read(root.join("plugin").join(path)).unwrap();
        let mismatch = |cause| {
            let result = command(root)
                .args(["doctor", "--offline", "--json"])
                .assert()
                .code(1);
            let report: serde_json::Value =
                serde_json::from_slice(&result.get_output().stdout).unwrap();
            let finding = report["findings"]
                .as_array()
                .unwrap()
                .iter()
                .find(|finding| finding["id"] == "sandbox_wrapper_mismatch")
                .unwrap();
            assert_eq!(finding["agent"], "claude");
            assert_eq!(finding["severity"], "problem");
            assert_eq!(finding["fix"], serde_json::json!(["run `ks sync`"]));
            assert_eq!(finding["causes"], serde_json::json!([cause]));
        };
        fs::write(generated.join(path), original).unwrap();
        mismatch("`hooks/hooks.json:session_start:0:0` is missing its expected sandbox command");

        fs::write(root.join("plugin/ks.toml"), "").unwrap();
        command(root).args(["sync", "--trust"]).assert().success();
        let scope = ScopeId::project(root).unwrap();
        let owner = Owner::read(
            &state::owner_path(&root.join("state"), Agent::Claude, &scope),
            &knacksack::agents::marker::OwnerIdentity::new(Agent::Claude, &scope),
        )
        .unwrap()
        .unwrap();
        let current =
            state::marketplace_dir(&root.join("state"), Agent::Claude, &scope, owner.generation)
                .join("plugins/demo");
        fs::write(current.join(path), wrapped).unwrap();
        mismatch("`hooks/hooks.json:session_start:0:0` still uses the sandbox launcher");
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn doctor_reports_stale_claude_hook_commands_in_the_native_copy() {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().canonicalize().unwrap();
        let Some(generated) = sandbox_installed(&root) else {
            return;
        };
        let scope = ScopeId::project(&root).unwrap();
        let native = root.join("home/.claude/plugins");
        let cache = native
            .join("cache")
            .join(scope.marketplace_name())
            .join("demo/1.0.0");
        fs::create_dir_all(cache.join(".claude-plugin")).unwrap();
        fs::create_dir_all(cache.join("hooks")).unwrap();
        fs::copy(
            generated.join(".claude-plugin/plugin.json"),
            cache.join(".claude-plugin/plugin.json"),
        )
        .unwrap();
        fs::copy(
            generated.join("hooks/hooks.json"),
            cache.join("hooks/hooks.json"),
        )
        .unwrap();
        let registry = native.join("installed_plugins.json");
        let data = serde_json::json!({"version": 2, "plugins": {
            (scope.plugin_key("demo").unwrap()): [{"scope":"local","projectPath":root,"installPath":cache}]
        }}).to_string();
        fs::write(&registry, &data).unwrap();
        command(&root)
            .args(["doctor", "--offline"])
            .assert()
            .success();
        fs::copy(
            root.join("plugin/hooks/hooks.json"),
            cache.join("hooks/hooks.json"),
        )
        .unwrap();
        let result = command(&root)
            .args(["doctor", "--offline", "--json"])
            .assert()
            .code(1);
        let report: serde_json::Value =
            serde_json::from_slice(&result.get_output().stdout).unwrap();
        assert!(
            report["findings"]
                .as_array()
                .unwrap()
                .iter()
                .all(|finding| finding["id"] != "sandbox_active")
        );
        let finding = report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|finding| finding["id"] == "claude_stale_sandbox_copy")
            .unwrap();
        assert_eq!(finding["severity"], "problem");
        assert!(finding.to_string().contains(cache.to_str().unwrap()));
        assert!(
            finding
                .to_string()
                .contains("hooks/hooks.json:session_start:0:0")
        );
        assert_eq!(fs::read_to_string(registry).unwrap(), data);

        let note = |reason: &str| {
            let result = command(&root)
                .args(["doctor", "--offline", "--json"])
                .assert()
                .success();
            let report: serde_json::Value =
                serde_json::from_slice(&result.get_output().stdout).unwrap();
            let finding = report["findings"]
                .as_array()
                .unwrap()
                .iter()
                .find(|finding| finding["id"] == "claude_sandbox_copy_unchecked")
                .unwrap();
            assert_eq!(finding["severity"], "note");
            assert!(finding.to_string().contains(cache.to_str().unwrap()));
            assert!(finding.to_string().contains(reason), "{finding}");
        };
        fs::write(cache.join("hooks/hooks.json"), "{malformed").unwrap();
        note("hooks/hooks.json");
        fs::copy(
            generated.join("hooks/hooks.json"),
            cache.join("hooks/hooks.json"),
        )
        .unwrap();
        fs::File::create(cache.join("too-large"))
            .unwrap()
            .set_len(128 * 1024 * 1024)
            .unwrap();
        note("exceeds the size limit");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn launch_probe_reports_the_nested_seatbelt_failure_in_text_and_json() {
        let normal = tempfile::tempdir().unwrap();
        if sandbox_installed(normal.path()).is_none() {
            return;
        }
        let headline = "sandboxing is off for new or changed commands in this run";
        let cause = "the launch probe exited with code 71: sandbox-exec: sandbox_apply: Operation not permitted";
        let help = "run `ks sync` from an environment that can start the sandbox. Existing wrapped commands may fail to start in this environment";
        for json in [false, true] {
            let scratch = tempfile::tempdir().unwrap();
            let root = scratch.path();
            wrapped_fixture(root);
            let mut nested = command_with(root, "/usr/bin/sandbox-exec");
            nested.args([
                "-p",
                "(version 1) (allow default)",
                env!("CARGO_BIN_EXE_ks"),
                "sync",
                "--trust",
            ]);
            if json {
                nested.arg("--json");
            }
            let output = nested.assert().success();
            if json {
                let result: serde_json::Value =
                    serde_json::from_slice(&output.get_output().stdout).unwrap();
                let warnings: Vec<_> = result["warnings"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|warning| warning["headline"] == headline)
                    .cloned()
                    .collect();
                assert_eq!(
                    warnings,
                    [serde_json::json!({
                        "headline": headline,
                        "cause": [cause],
                        "help": [help],
                    })]
                );
            } else {
                let stderr = String::from_utf8_lossy(&output.get_output().stderr);
                let summary = stderr.split_whitespace().collect::<Vec<_>>().join(" ");
                assert!(
                    summary.contains(&format!("Problem {headline} cause: {cause} help: {help}")),
                    "{stderr}"
                );
            }
            assert!(!root.join("state/bin/ks").exists());
            assert_eq!(fs::read_dir(root.join("state/sandbox")).unwrap().count(), 0);
        }
    }

    fn install_claude(root: &Path, dependency: &str) -> std::path::PathBuf {
        fs::create_dir_all(root.join("skill")).unwrap();
        fs::write(root.join("skill/SKILL.md"), "---\nname: demo\n---\n").unwrap();
        fs::write(
            root.join("ks.toml"),
            format!("[dependencies]\n{dependency}\n"),
        )
        .unwrap();
        command(root)
            .arg("sync")
            .assert()
            .success()
            .stderr(contains("skipping").not());
        let scope = ScopeId::project(root).unwrap();
        let generated = state::marketplace_dir(&root.join("state"), Agent::Claude, &scope, 1)
            .join("plugins/demo");
        assert!(
            generated.is_dir(),
            "missing generated plugin at {}",
            generated.display()
        );
        generated
    }

    #[test]
    fn implicit_missing_agent_leaves_a_healthy_project() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        agent(root, "claude", CLAUDE);
        install_claude(root, "demo = { path = 'skill' }");
        command(root)
            .arg("doctor")
            .assert()
            .success()
            .stdout("No problems found\n")
            .stderr(CLAUDE_COVERED);
        command(root)
            .args(["doctor", "-v"])
            .assert()
            .success()
            .stdout("No problems found\n")
            .stderr(contains("note: agents not found: codex"));
        let file = root.join("ks.toml");
        fs::write(
            file,
            "[dependencies]\ndemo = { path = 'skill', agents = ['claude', 'codex'] }\n",
        )
        .unwrap();
        command(root).arg("sync").assert().success();
        command(root)
            .arg("doctor")
            .assert()
            .code(1)
            .stderr(contains("Codex was not found"));
    }

    #[test]
    fn doctor_shows_coverage_for_both_present_agents_without_verbose() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("ks.toml"), "[dependencies]\n").unwrap();
        agent(root, "claude", &CLAUDE.replace("2.1.347", "2.1.348"));
        agent(root, "codex", CODEX);
        command(root)
            .arg("doctor")
            .assert()
            .success()
            .stdout("No problems found\n")
            .stderr(concat!(
                "Machine-wide checks\n",
                "note: agent versions: Claude Code 2.1.348 (tested 2.1.345, 2.1.347), Codex 0.170.0 (tested 0.170.0)\n",
            ));
        agent(root, "codex", &CODEX.replace("0.170.0", "0.171.0"));
        command(root)
            .env("COLUMNS", "100")
            .arg("doctor")
            .assert()
            .success()
            .stdout("No problems found\n")
            .stderr(concat!(
                "Machine-wide checks\n",
                "note: agent versions: Claude Code 2.1.348 (tested 2.1.345, 2.1.347), Codex 0.171.0 (tested 0.170.0, not covered)\n",
            ));
    }

    #[test]
    fn doctor_reports_failed_detection_once_and_uses_trimmed_unparsed_version_text() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("ks.toml"), "[dependencies]\n").unwrap();
        agent(
            root,
            "claude",
            &CLAUDE.replace("2.1.347", "  unreleased build  "),
        );
        agent(root, "codex", CODEX);
        knacksack::exec_support::write_executable(
            &root.join("bin/codex"),
            CODEX.replace(r#"printf 'codex-cli 0.170.0\n'"#, "exit 2"),
        );
        let result = command(root).args(["doctor", "--json"]).assert().success();
        let report: serde_json::Value =
            serde_json::from_slice(&result.get_output().stdout).unwrap();
        let findings = report["findings"].as_array().unwrap();
        assert_eq!(
            findings
                .iter()
                .filter(|f| f["id"] == "agent_version_unchecked")
                .count(),
            1
        );
        let note = findings
            .iter()
            .find(|f| f["id"] == "agent_versions")
            .unwrap();
        assert_eq!(
            note["headline"],
            "agent versions: Claude Code unreleased build (tested 2.1.345, 2.1.347, not covered)"
        );
        assert_eq!(note["causes"], serde_json::json!([]));
    }

    #[test]
    fn stale_claude_cleanup_removes_only_owned_settings() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let project = root.join("project");
        fs::create_dir_all(project.join("skill")).unwrap();
        fs::write(project.join("skill/SKILL.md"), "---\nname: demo\n---\n").unwrap();
        fs::write(
            project.join("ks.toml"),
            "[dependencies]\ndemo = { path = 'skill', agents = ['claude'] }\n",
        )
        .unwrap();
        agent(root, "claude", CLAUDE);
        command(root)
            .current_dir(&project)
            .arg("sync")
            .assert()
            .success();
        let scope = ScopeId::project(&project).unwrap();
        let scope_dir = state::scope_dir(&root.join("state"), Agent::Claude, &scope);
        let settings = root.join("home/.claude/settings.json");
        let mut json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
        json["unowned"] = serde_json::json!(true);
        fs::write(&settings, json.to_string()).unwrap();
        fs::rename(&project, root.join("moved")).unwrap();
        command(root)
            .args(["doctor", "--fix", "--yes"])
            .assert()
            .success();
        let json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
        assert!(json["extraKnownMarketplaces"][scope.marketplace_name()].is_null());
        assert_eq!(json["unowned"], true);
        assert!(!scope_dir.exists());
    }

    const CODEX: &str = r#"#!/bin/sh
set -eu
config="$HOME/.codex/config.toml"
case "$*" in
  --version) printf 'codex-cli 0.170.0\n' ;;
  "plugin list --json --marketplace="*)
    if [ -f "$HOME/key" ]; then
      IFS= read -r key < "$HOME/key"
    fi
    if [ "${key-}" != "" ] && [ "${key#*@}" = "${4#*=}" ]; then
      printf '{"installed":[{"pluginId":"%s","name":"demo","marketplaceName":"%s","enabled":false}]}\n' "$key" "${key#*@}"
    else printf '{"installed":[]}\n'; fi ;;
  "plugin marketplace list --json")
    if [ -f "$HOME/key" ]; then
      IFS= read -r key < "$HOME/key"
      printf '{"marketplaces":[{"name":"%s"}]}\n' "${key#*@}"
    else printf '{"marketplaces":[]}\n'; fi ;;
  "app-server --stdio") printf '{"id":2,"result":{"data":[]}}\n' ;;
  "plugin marketplace add "*)
    key=${4%/*}
    printf '\n[marketplaces."ks-%s"]\nsource = "%s"\nsource_type = "local"\n' "${key##*/}" "$4" >> "$config" ;;
  "plugin add "*)
    printf '%s\n' "$3" > "$HOME/key"
    printf '\n[plugins."%s"]\nenabled = true\n' "$3" >> "$config" ;;
  "plugin remove "*|"plugin marketplace remove "*)
    case "$2" in
      remove) section="[plugins.\"$3\"]" ;;
      marketplace) section="[marketplaces.\"$4\"]" ;;
    esac
    /usr/bin/awk -v section="$section" '/^\[/ { skip = ($0 == section) } !skip { print }' "$config" > "$config.next"
    /bin/mv "$config.next" "$config" ;;
  *) exit 2 ;;
esac
"#;

    fn install_codex(root: &Path) -> (std::path::PathBuf, ScopeId) {
        let project = root.join("project");
        fs::create_dir_all(project.join("skill")).unwrap();
        fs::create_dir_all(root.join("home/.codex")).unwrap();
        let config = root.join("home/.codex/config.toml");
        if !config.exists() {
            fs::write(config, "model = 'fixture'\n").unwrap();
        }
        fs::write(project.join("skill/SKILL.md"), "---\nname: demo\n---\n").unwrap();
        fs::write(
            project.join("ks.toml"),
            "[dependencies]\ndemo = { path = 'skill', agents = ['codex'] }\n",
        )
        .unwrap();
        agent(root, "codex", CODEX);
        command(root)
            .current_dir(&project)
            .arg("sync")
            .assert()
            .success();
        let scope = ScopeId::project(&project).unwrap();
        assert!(state::owner_path(&root.join("state"), Agent::Codex, &scope).is_file());
        (project, scope)
    }

    #[test]
    fn sync_warns_once_per_new_version_series_and_always_for_older_versions() {
        for (name, script, tested, patch, minor, major, old, tested_list) in [
            (
                "claude",
                CLAUDE,
                "2.1.347",
                "2.1.348",
                "2.2.0",
                "3.0.0",
                "2.1.344",
                "2.1.345, 2.1.347",
            ),
            (
                "codex", CODEX, "0.170.0", "0.170.1", "0.171.0", "1.0.0", "0.169.0", "0.170.0",
            ),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let project = if name == "claude" {
                install(root);
                root.to_owned()
            } else {
                install_codex(root).0
            };
            let manifest = project.join("ks.toml");
            let text = fs::read_to_string(&manifest).unwrap();
            let headline = format!("Problem  untested {name} version");
            let tested_cause = format!("         cause: tested versions: {tested_list}\n");
            agent(root, name, &script.replace(tested, minor));
            fs::write(
                &manifest,
                format!("{text}# Dry run must not remember this warning\n"),
            )
            .unwrap();
            command(root)
                .current_dir(&project)
                .args(["sync", "--dry-run"])
                .assert()
                .success()
                .stderr(contains(&headline));
            assert!(!root.join("state/version-warnings").exists());

            for (count, (version, warns)) in [
                (patch, false),
                (minor, true),
                (minor, false),
                (major, true),
                (minor, false),
                (old, true),
                (old, true),
            ]
            .into_iter()
            .enumerate()
            {
                agent(root, name, &script.replace(tested, version));
                fs::write(&manifest, format!("{text}# Force a fresh sync {count}\n")).unwrap();
                let result = command(root)
                    .current_dir(&project)
                    .arg("sync")
                    .assert()
                    .success();
                let stderr = String::from_utf8_lossy(&result.get_output().stderr);
                assert_eq!(
                    stderr.matches(&headline).count(),
                    usize::from(warns),
                    "{name} {version}: {stderr}"
                );
                assert_eq!(
                    stderr.contains(&tested_cause),
                    warns,
                    "{name} {version}: {stderr}"
                );
            }
            let seen = root
                .join("state/version-warnings")
                .join(format!("{name}.json"));
            fs::write(&seen, "{broken json").unwrap();
            agent(root, name, &script.replace(tested, minor));
            fs::write(&manifest, format!("{text}# unreadable warning state\n")).unwrap();
            command(root)
                .current_dir(&project)
                .arg("sync")
                .assert()
                .success()
                .stderr(contains(headline))
                .stderr(contains(tested_cause));
        }
    }

    #[test]
    fn stale_codex_cleanup_removes_owned_user_entries() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (project, scope) = install_codex(root);
        fs::rename(&project, root.join("moved")).unwrap();
        command(root)
            .args(["doctor", "--fix", "--yes"])
            .assert()
            .success();
        let settings = fs::read_to_string(root.join("home/.codex/config.toml")).unwrap();
        assert!(!settings.contains(&scope.marketplace_name()));
        assert!(settings.contains("model = 'fixture'"));
        assert!(!state::scope_dir(&root.join("state"), Agent::Codex, &scope).exists());
        assert!(!root.join("state/commands").join(scope.key()).exists());
    }

    #[test]
    fn missing_codex_leaves_stale_settings_and_the_marker_with_manual_help() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (project, scope) = install_codex(root);
        fs::rename(&project, root.join("moved")).unwrap();
        fs::remove_file(root.join("bin/codex")).unwrap();
        let config_path = root.join("home/.codex/config.toml");
        let before = fs::read(&config_path).unwrap();
        for args in [
            &["doctor", "--json"][..],
            &["doctor", "--fix", "--yes", "--json"][..],
        ] {
            let result = command(root).args(args).assert().success();
            let json: serde_json::Value =
                serde_json::from_slice(&result.get_output().stdout).unwrap();
            let findings = json["findings"].as_array().unwrap();
            assert_eq!(findings.len(), 1);
            assert_eq!(findings[0]["severity"], "note");
            assert!(findings[0]["causes"].to_string().contains("config.toml"));
            assert!(
                findings[0]["causes"]
                    .to_string()
                    .contains(&scope.plugin_key("demo").unwrap())
            );
            assert!(
                findings[0]["causes"]
                    .to_string()
                    .contains(&scope.marketplace_name())
            );
            assert!(findings[0]["fix"].to_string().contains("by hand"));
        }
        assert!(state::owner_path(&root.join("state"), Agent::Codex, &scope).is_file());
        assert_eq!(fs::read(config_path).unwrap(), before);
    }

    #[test]
    fn failed_stale_cleanup_keeps_ownership_and_names_the_settings_keys() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (project, scope) = install_codex(root);
        let marker = state::owner_path(&root.join("state"), Agent::Codex, &scope);
        fs::rename(&project, root.join("moved")).unwrap();
        let script = CODEX.replace(
            "  \"plugin remove \"*|\"plugin marketplace remove \"*)",
            "  \"plugin remove \"*) printf 'fixture refused cleanup\\n' >&2; exit 2 ;;\n  \"plugin marketplace remove \"*)",
        );
        agent(root, "codex", &script);
        command(root)
            .args(["doctor", "--fix", "--yes", "--quiet"])
            .assert()
            .code(1)
            .stderr(contains(".codex/config.toml"))
            .stderr(contains(scope.plugin_key("demo").unwrap()))
            .stderr(contains("by hand"));
        assert!(marker.exists());
        agent(root, "codex", CODEX);
        command(root)
            .args(["doctor", "--fix", "--yes"])
            .assert()
            .success();
        assert!(!marker.exists());
    }

    #[test]
    fn doctor_renders_native_inventory_warnings() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        agent(root, "claude", &CLAUDE.replace(
            "\"plugin list --json\") printf '[]\\n' ;;",
            "\"plugin list --json\") printf '[{\"id\":\"demo@fixture\",\"scope\":\"fixture-scope\",\"enabled\":true}]\\n' ;;",
        ));
        command(root)
            .args(["doctor", "--quiet"])
            .assert()
            .success()
            .stderr(contains(
                "warning: skipping Claude Code native plugins with unrecognized scope",
            ))
            .stderr(contains("fixture-scope"));
    }

    #[test]
    fn repair_requires_local_approval_for_each_new_executable_kind() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        agent(root, "claude", CLAUDE);
        for (path, content) in [
            (".lsp.json", r#"{"py":{"command":"pyright"}}"#),
            (
                "monitors/monitors.json",
                r#"[{"name":"watch","command":"watch"}]"#,
            ),
            (
                "settings.json",
                r#"{"statusLine":{"command":"show-status"}}"#,
            ),
            ("hooks/hooks.json", r#"{"modules":["../code/mod.js"]}"#),
            ("code/mod.js", "export {};"),
            (
                "skills/demo/SKILL.md",
                "---\nname: demo\nhooks: {PreToolUse: [{hooks: [{command: skill-hook}]}]}\n---\n",
            ),
        ] {
            let path = root.join("plugin").join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }
        fs::write(
            root.join("ks.toml"),
            "[dependencies]\ndemo = { path = 'plugin', agents = ['claude'] }\n",
        )
        .unwrap();
        command(root).args(["sync", "--trust"]).assert().success();
        let scope = ScopeId::project(root).unwrap();
        let state = root.join("state");
        let generated =
            state::marketplace_dir(&state, Agent::Claude, &scope, 1).join("plugins/demo");
        fs::remove_dir_all(&generated).unwrap();
        let approval_path = state.join("trust/local-approvals.json");
        let approvals = fs::read(&approval_path).unwrap();
        fs::remove_file(&approval_path).unwrap();
        let result = command(root)
            .args(["doctor", "--fix", "--offline"])
            .env("COLUMNS", "100")
            .assert()
            .code(1);
        let output = String::from_utf8_lossy(&result.get_output().stderr);
        for label in [
            "language server: py",
            "monitor: watch",
            "module: code/mod.js",
            "status line: statusLine",
            "hook: pre_tool_use in skill demo",
        ] {
            assert!(output.contains(label), "{output}");
        }
        assert!(!approval_path.exists() && !generated.exists());
        let repaired =
            state::marketplace_dir(&state, Agent::Claude, &scope, 2).join("plugins/demo");
        assert!(!repaired.exists());
        fs::write(approval_path, approvals).unwrap();
        command(root)
            .args(["doctor", "--fix", "--offline"])
            .assert()
            .success();
        assert!(repaired.join(".lsp.json").is_file());
        assert!(repaired.join("skills/demo/SKILL.md").is_file());
    }

    #[test]
    fn repair_that_requires_approval_leaves_the_installation_alone() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        agent(root, "claude", CLAUDE);
        fs::create_dir(root.join("plugin")).unwrap();
        fs::write(
            root.join("plugin/.mcp.json"),
            r#"{"mcpServers":{"fixture":{"command":"fixture-server"}}}"#,
        )
        .unwrap();
        fs::write(
            root.join("ks.toml"),
            "[dependencies]\ndemo = { path = 'plugin', agents = ['claude'] }\n",
        )
        .unwrap();
        command(root)
            .args(["sync", "--trust"])
            .assert()
            .success()
            .stderr(contains("skipping").not());
        let scope = ScopeId::project(root).unwrap();
        let state = root.join("state");
        let generated =
            state::marketplace_dir(&state, Agent::Claude, &scope, 1).join("plugins/demo");
        fs::remove_dir_all(&generated).unwrap();
        let approvals = state.join("trust/local-approvals.json");
        fs::remove_file(&approvals).unwrap();
        command(root)
            .args(["doctor", "--fix", "--offline"])
            .env("COLUMNS", "100")
            .write_stdin("yes\n")
            .assert()
            .code(1)
            .stderr(contains("the lock approves this"))
            .stderr(contains("ks sync --trust"));
        assert!(!approvals.exists() && !generated.exists());
        assert!(!state::marketplace_dir(&state, Agent::Claude, &scope, 2).exists());

        use knacksack::{
            checksum::{Checksum, entries_from_dir},
            executable::{EntryFiles, executable_parts},
            lock::Lock,
        };
        let lock_path = root.join("ks.lock");
        let mut lock = Lock::parse(&fs::read_to_string(&lock_path).unwrap()).unwrap();
        let package = &mut lock.packages[0];
        let entries = entries_from_dir(&root.join("plugin")).unwrap();
        let selected = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
        assert_eq!(package.approvals.len(), 1);
        assert_eq!(
            package.approvals[0].digest,
            Checksum::from_digest(selected.parts[0].digest)
        );
        package.approvals[0].digest = package.checksum.clone();
        let stale = lock.write().unwrap();
        fs::write(&lock_path, &stale).unwrap();
        command(root)
            .args(["doctor", "--fix", "--offline"])
            .env("COLUMNS", "100")
            .write_stdin("yes\n")
            .assert()
            .code(1)
            .stderr(contains("MCP server: fixture runs `fixture-server`"))
            .stderr(contains("approved under an older digest format"))
            .stderr(contains("ks sync --trust"));
        assert_eq!(fs::read_to_string(&lock_path).unwrap(), stale);
        assert!(!approvals.exists() && !generated.exists());
        assert!(!state::marketplace_dir(&state, Agent::Claude, &scope, 2).exists());
    }

    #[test]
    fn project_global_duplicate_exempts_an_explicit_codex_only_global_copy() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let global = root.join("config");
        fs::create_dir_all(root.join("home/.codex")).unwrap();
        fs::create_dir_all(global.join("skill")).unwrap();
        fs::write(global.join("skill/SKILL.md"), "---\nname: demo\n---\n").unwrap();
        fs::write(
            global.join("ks.toml"),
            "[dependencies]\ndemo = { path = 'skill' }\n",
        )
        .unwrap();
        agent(root, "codex", CODEX);
        command(root).args(["sync", "-g"]).assert().success();
        let (project, _) = install_codex(root);
        let doctor = || {
            let result = command(root)
                .current_dir(&project)
                .args(["doctor", "--json"])
                .assert()
                .success();
            serde_json::from_slice::<serde_json::Value>(&result.get_output().stdout).unwrap()
        };
        assert!(
            doctor()["findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|finding| finding["id"] == "duplicate_plugin"
                    && finding["headline"]
                        .to_string()
                        .contains("project and global scope"))
        );
        let file = global.join("ks.lock");
        let mut lock = knacksack::lock::Lock::parse(&fs::read_to_string(&file).unwrap()).unwrap();
        lock.packages[0].agents = vec![Agent::Codex];
        fs::write(file, lock.write().unwrap()).unwrap();
        assert!(
            doctor()["findings"]
                .as_array()
                .unwrap()
                .iter()
                .all(|finding| finding["id"] != "duplicate_plugin")
        );
    }

    #[test]
    fn doctor_reports_untrusted_codex_projects_and_keeps_project_disablement_on_repair() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (project, scope) = install_codex(root);
        command(root)
            .current_dir(&project)
            .arg("doctor")
            .assert()
            .success()
            .stderr(contains("Codex has yet to trust this project"))
            .stderr(contains("trust_level = \"trusted\""));
        let settings = project.join(".codex/config.toml");
        let original = fs::read_to_string(&settings).unwrap();
        fs::write(&settings, original.replace("true", "false")).unwrap();
        let state = root.join("state");
        fs::remove_dir_all(
            state::marketplace_dir(&state, Agent::Codex, &scope, 1).join("plugins/demo"),
        )
        .unwrap();
        command(root)
            .current_dir(&project)
            .args(["doctor", "--fix"])
            .assert()
            .success();
        assert!(
            fs::read_to_string(&settings)
                .unwrap()
                .contains("enabled = false")
        );
        assert!(
            state::marketplace_dir(&state, Agent::Codex, &scope, 2)
                .join("plugins/demo")
                .is_dir()
        );
    }

    #[test]
    fn quiet_repair_suppresses_announcements_and_sync_notices() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::remove_dir_all(install(root)).unwrap();
        command(root)
            .args(["doctor", "--fix", "--quiet"])
            .assert()
            .success()
            .stderr("");
    }

    #[test]
    fn repair_rebuilds_generated_files_and_then_has_nothing_to_fix() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        agent(root, "claude", CLAUDE);
        fs::create_dir(root.join("other-skill")).unwrap();
        fs::write(root.join("other-skill/SKILL.md"), "---\nname: other\n---\n").unwrap();
        let generated = install_claude(
            root,
            "demo = { path = 'skill' }\nother = { path = 'other-skill' }",
        );
        assert!(generated.with_file_name("other").is_dir());
        fs::remove_dir_all(&generated).unwrap();
        command(root)
            .arg("doctor")
            .assert()
            .code(1)
            .stderr(contains("ks doctor --fix"));
        command(root)
            .args(["doctor", "--fix"])
            .assert()
            .success()
            .stderr(contains(
                "Rebuilt the managed installation for Claude Code from the lock\n",
            ));
        assert!(
            generated
                .ancestors()
                .nth(2)
                .unwrap()
                .with_file_name("marketplace-2")
                .join("plugins/demo")
                .is_dir()
        );
        command(root)
            .args(["doctor", "--fix"])
            .assert()
            .success()
            .stdout("No problems found\n")
            .stderr(CLAUDE_COVERED);
    }

    #[test]
    fn doctor_reports_a_missing_generated_plugin_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::remove_dir_all(install(root)).unwrap();
        command(root)
            .arg("doctor")
            .assert()
            .code(1)
            .stderr(contains(
                "  cause: the generated plugin folder for demo is missing\n",
            ))
            .stderr(contains("No such file or directory").not())
            .stderr(contains("ks doctor --fix"));
        command(root)
            .args(["doctor", "-v"])
            .assert()
            .code(1)
            .stderr(contains("No such file or directory (os error 2)"));
    }

    #[test]
    fn doctor_reports_runtime_bytecode_only_in_verbose_text_and_json() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let shipped = "shipped/__pycache__/source.pyc";
        fs::create_dir_all(root.join("skill/shipped/__pycache__")).unwrap();
        fs::write(root.join("skill").join(shipped), "shipped").unwrap();
        let plugin = install(root);
        let relative = "skills/demo/__pycache__";
        fs::create_dir(plugin.join(relative)).unwrap();
        fs::write(plugin.join(relative).join("sample.pyc"), "runtime").unwrap();

        for (args, expected) in [(&["doctor", "-v"][..], true), (&["doctor"][..], false)] {
            let result = command(root).args(args).assert().success();
            let stderr = String::from_utf8_lossy(&result.get_output().stderr);
            assert_eq!(stderr.contains(relative), expected, "{stderr}");
            assert!(
                !stderr.contains("managed files or settings have changed"),
                "{stderr}"
            );
        }
        let result = command(root).args(["doctor", "--json"]).assert().success();
        let value: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
        assert_eq!(value["status"], "ok");
        assert!(value["findings"].as_array().unwrap().iter().any(|finding| {
            finding["severity"] == "note"
                && finding["package"] == "demo"
                && finding["folder"] == relative
        }));
        assert!(!value.to_string().contains(shipped));

        let shipped = plugin.join("skills/demo").join(shipped);
        fs::write(&shipped, "changed").unwrap();
        command(root)
            .arg("doctor")
            .assert()
            .code(1)
            .stderr(contains("generated plugin").and(contains("has changed")));
        fs::write(&shipped, "shipped").unwrap();

        let empty = "empty/__pycache__";
        fs::create_dir_all(plugin.join(empty)).unwrap();
        command(root)
            .args(["doctor", "-v"])
            .assert()
            .success()
            .stderr(contains(empty).not());
        fs::write(plugin.join(empty).join("unexpected.txt"), "unexpected").unwrap();
        command(root)
            .args(["doctor", "-v"])
            .assert()
            .code(1)
            .stderr(contains(relative).not());
        fs::remove_file(plugin.join(empty).join("unexpected.txt")).unwrap();

        for name in ["sample.pyc", "unrelated.txt"] {
            let added = plugin.join(name);
            fs::write(&added, "unexpected").unwrap();
            command(root)
                .arg("doctor")
                .assert()
                .code(1)
                .stderr(contains("generated plugin").and(contains("has changed")));
            fs::remove_file(added).unwrap();
        }
        fs::remove_dir_all(root.join("cache/store")).unwrap();
        command(root)
            .arg("doctor")
            .assert()
            .code(1)
            .stderr(contains("generated plugin").and(contains("has changed")));
    }

    #[test]
    fn doctor_checks_original_cache_paths_for_plugins_with_exclusions() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        agent(root, "claude", CLAUDE);
        let source = root.join("plugin");
        fs::create_dir_all(source.join(".claude-plugin")).unwrap();
        fs::write(
            source.join(".claude-plugin/plugin.json"),
            r#"{"name":"demo"}"#,
        )
        .unwrap();
        fs::create_dir_all(source.join("skills/excluded/__pycache__")).unwrap();
        fs::write(
            source.join("skills/excluded/SKILL.md"),
            "---\nname: excluded\n---\n",
        )
        .unwrap();
        fs::write(
            source.join("skills/excluded/__pycache__/shipped.pyc"),
            "shipped",
        )
        .unwrap();
        fs::create_dir_all(source.join("scripts/__pycache__")).unwrap();
        fs::write(source.join("scripts/__pycache__/shipped.pyc"), "shipped").unwrap();
        fs::write(root.join("ks.toml"), "[dependencies]\ndemo = { path = 'plugin', agents = ['claude'], without = ['skills/excluded'] }\n").unwrap();
        command(root).arg("sync").assert().success();
        let scope = ScopeId::project(root).unwrap();
        let installed = state::marketplace_dir(&root.join("state"), Agent::Claude, &scope, 1)
            .join("plugins/demo");
        let excluded = installed.join("skills/excluded/__pycache__");
        assert!(!excluded.exists());
        let unshipped = installed.join("other/__pycache__");
        fs::create_dir_all(&unshipped).unwrap();
        fs::write(unshipped.join("runtime.pyc"), "runtime").unwrap();
        command(root)
            .args(["doctor", "-v"])
            .assert()
            .success()
            .stderr(contains("other/__pycache__"));
        fs::create_dir_all(&excluded).unwrap();
        fs::write(excluded.join("shipped.pyc"), "reintroduced").unwrap();
        command(root).arg("doctor").assert().code(1);
        fs::remove_dir_all(excluded.parent().unwrap()).unwrap();
        fs::write(installed.join("scripts/__pycache__/shipped.pyc"), "changed").unwrap();
        command(root).arg("doctor").assert().code(1);
    }

    #[test]
    fn doctor_reports_a_missing_generated_file_relative_to_state() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let generated = install(root);
        let manifest = generated
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join(".claude-plugin/marketplace.json");
        fs::remove_file(&manifest).unwrap();
        let relative = manifest.strip_prefix(root.join("state")).unwrap();
        let result = command(root).arg("doctor").assert().code(1);
        let output = String::from_utf8_lossy(&result.get_output().stderr);
        assert!(
            output.contains("  cause: a generated file is missing:\n"),
            "{output}"
        );
        assert!(
            output
                .lines()
                .any(|line| line.trim() == relative.to_string_lossy()),
            "{output}"
        );
        assert!(!output.contains("No such file or directory"), "{output}");
    }

    #[test]
    fn offline_repair_refuses_to_fetch_a_missing_tree() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let generated = install(root);
        fs::remove_dir_all(&generated).unwrap();
        fs::remove_dir_all(root.join("cache/store")).unwrap();
        command(root)
            .args(["doctor", "--fix", "--offline"])
            .assert()
            .code(1)
            .stderr(contains("cannot repair offline"));
        assert!(!generated.exists());
    }

    #[test]
    fn project_state_requires_a_parent_and_confirmation() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let parent = root.join("volume");
        let project = parent.join("project");
        fs::create_dir_all(&project).unwrap();
        let scope = ScopeId::project(&project).unwrap();
        let marker = state::owner_path(&root.join("state"), Agent::Claude, &scope);
        fs::create_dir_all(marker.parent().unwrap()).unwrap();
        Owner::new(Agent::Claude, &scope).write(&marker).unwrap();
        let stamp = root
            .join("state/commands")
            .join(scope.key())
            .join("synced.json");
        fs::create_dir_all(stamp.parent().unwrap()).unwrap();
        fs::write(&stamp, "fixture stamp").unwrap();
        fs::remove_dir(&project).unwrap();
        fs::remove_dir(&parent).unwrap();
        command(root)
            .args(["doctor", "--fix", "--yes"])
            .assert()
            .success();
        assert!(marker.exists());
        fs::create_dir(&parent).unwrap();
        command(root).args(["doctor", "--fix"]).assert().success();
        assert!(marker.exists());
        command(root)
            .args(["doctor", "--fix", "--yes"])
            .assert()
            .success()
            .stderr(contains(project.to_str().unwrap()));
        assert!(!marker.exists());
        assert!(!stamp.exists());
    }

    #[test]
    fn doctor_lists_packages_skipped_by_codex() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        agent(
            root,
            "codex",
            r#"#!/bin/sh
case "$*" in
  --version) printf 'codex-cli 0.170.0\n' ;;
  "plugin marketplace list --json") printf '{"marketplaces":[]}\n' ;;
  *) exit 2 ;;
esac
"#,
        );
        fs::create_dir_all(root.join("plugin/agents")).unwrap();
        fs::write(root.join("plugin/agents/demo.md"), "---\nname: demo\n---\n").unwrap();
        fs::write(
            root.join("ks.toml"),
            "[dependencies]\ndemo = { path = 'plugin', agents = ['codex'] }\n",
        )
        .unwrap();
        command(root).arg("sync").assert().success();
        let result = command(root).args(["doctor", "--json"]).assert().success();
        let document: serde_json::Value =
            serde_json::from_slice(&result.get_output().stdout).unwrap();
        assert!(
            document["findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|finding| finding["id"] == "skipped"
                    && finding["agent"] == "codex"
                    && finding["severity"] == "note")
        );
    }

    #[test]
    fn unsupported_hook_events_are_one_note_in_sync_and_doctor() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let hooks = root.join("plugin/hooks");
        fs::create_dir_all(&hooks).unwrap();
        fs::write(
            hooks.join("hooks.json"),
            r#"{"hooks":{
                "PostToolUseFailure":[{"hooks":[{"type":"command","command":"true"}]}],
                "UserPromptExpansion":[
                    {"hooks":[{"type":"command","command":"true"}]},
                    {"hooks":[{"type":"command","command":"true"}]}
                ]
            }}"#,
        )
        .unwrap();
        fs::write(
            root.join("ks.toml"),
            "[dependencies]\ndemo = { path = 'plugin', agents = ['codex'] }\n",
        )
        .unwrap();
        let config = root.join("home/.codex/config.toml");
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        fs::write(
            &config,
            format!(
                "[projects.{:?}]\ntrust_level = 'trusted'\n",
                root.display().to_string()
            ),
        )
        .unwrap();
        agent(&root, "codex", CODEX);
        let note = concat!(
            "note: 3 hooks in demo do not run on Codex (-v lists them)\n",
            "  cause: Codex 0.170.0 has no post tool use failure hook (1 hook)\n",
            "  cause: Codex 0.170.0 has no user prompt expansion hook (2 hooks)\n",
        );
        let summary = "1 note (agent definitions and hooks Codex cannot use). -v shows them.\n";
        for (command_name, expected) in [("sync", summary), ("doctor", note)] {
            let result = command(&root)
                .arg(command_name)
                .env("COLUMNS", "100")
                .assert()
                .success();
            let output = result.get_output();
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(stderr.matches(expected).count(), 1, "{stderr}");
            assert!(!stderr.contains("is missing from Codex"), "{stderr}");
            if command_name == "doctor" {
                assert_eq!(output.stdout, b"No problems found\n");
            }
        }
        let lock = knacksack::lock::Lock::parse(&fs::read_to_string(root.join("ks.lock")).unwrap())
            .unwrap();
        assert!(lock.packages[0].approvals.is_empty());
        let result = command(&root).args(["doctor", "--json"]).assert().success();
        let document: serde_json::Value =
            serde_json::from_slice(&result.get_output().stdout).unwrap();
        let notes: Vec<_> = document["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|finding| finding["id"] == "hook_event_unsupported")
            .collect();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0]["severity"], "note");
        command(&root)
            .args(["doctor", "-v"])
            .env("COLUMNS", "100")
            .assert()
            .success()
            .stderr(contains(concat!(
                "  cause: hooks/hooks.json:post_tool_use_failure:0:0\n",
                "  cause: hooks/hooks.json:user_prompt_expansion:0:0\n",
                "  cause: hooks/hooks.json:user_prompt_expansion:1:0\n",
            )));
    }

    #[test]
    fn unsupported_hook_details_in_json_and_narrow_verbose_output() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let expression = "${CLAUDE_PLUGIN_ROOT:-/folder with spaces}";
        let id = "hooks/hooks.json:session_start:0:0";
        let hooks = root.join("plugin/hooks");
        fs::create_dir_all(&hooks).unwrap();
        fs::write(
            hooks.join("hooks.json"),
            serde_json::json!({"hooks": {"SessionStart": [{"hooks": [
                {"type": "command", "command": format!("{expression}/run")}
            ]}]}})
            .to_string(),
        )
        .unwrap();
        fs::write(
            root.join("ks.toml"),
            "[dependencies]\ndemo = { path = 'plugin', agents = ['codex'] }\n",
        )
        .unwrap();
        let config = root.join("home/.codex/config.toml");
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        fs::write(
            &config,
            format!(
                "[projects.{:?}]\ntrust_level = 'trusted'\n",
                root.display().to_string()
            ),
        )
        .unwrap();
        agent(&root, "codex", CODEX);
        command(&root)
            .args(["sync", "--trust"])
            .assert()
            .success()
            .stderr(contains("new hook in demo").not());

        let result = command(&root).args(["doctor", "--json"]).assert().success();
        let document: serde_json::Value =
            serde_json::from_slice(&result.get_output().stdout).unwrap();
        let note = document["findings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|finding| finding["id"] == "hook_command_unsupported")
            .unwrap();
        assert_eq!(note["severity"], "note");
        assert_eq!(
            note["fix"],
            serde_json::json!([
                "use ${PLUGIN_ROOT} or ${CLAUDE_PLUGIN_ROOT} for the plugin folder in the hook command, then run ks lock"
            ])
        );
        assert_eq!(
            note["causes"],
            serde_json::json!([format!("{id} uses `{expression}`")])
        );
        assert!(!note["headline"].as_str().unwrap().contains("-v"));

        command(&root)
            .args(["doctor", "-v"])
            .env("COLUMNS", "40")
            .assert()
            .success()
            .stderr(contains(format!(
                "  cause: {id}\n         uses\n         `{expression}`\n"
            )));
    }

    #[test]
    fn invalid_claude_settings_prevent_disabled_findings() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let settings = root.join("home/.claude/settings.json");
        fs::create_dir_all(settings.parent().unwrap()).unwrap();
        fs::write(settings, "{").unwrap();
        agent(root, "claude", &CLAUDE.replace("printf '[]\\n' ;;", "printf '[{\"id\":\"demo@fixture\",\"scope\":\"user\",\"enabled\":false}]\\n' ;;").replace(
            "\"plugin marketplace list --json\") printf '[{\"id\":\"demo@fixture\",\"scope\":\"user\",\"enabled\":false}]\\n' ;;",
            "\"plugin marketplace list --json\") printf '[]\\n' ;;"
        ));
        let result = command(root).args(["doctor", "--json"]).assert().code(1);
        let document: serde_json::Value =
            serde_json::from_slice(&result.get_output().stdout).unwrap();
        let findings = document["findings"].as_array().unwrap();
        assert!(
            findings
                .iter()
                .any(|finding| finding["id"] == "settings_unparsable")
        );
        assert!(findings.iter().all(|finding| finding["id"] != "disabled"));
    }

    #[test]
    fn rehearsal_doctor_names_the_native_marketplace_and_revision() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        agent(root, "claude", &CLAUDE.replace(
            "\"plugin list --json\") printf '[]\\n' ;;",
            "\"plugin list --json\") printf '[{\"id\":\"demo@fixture\",\"scope\":\"user\",\"enabled\":true,\"version\":\"03ee161f621d-c616a5e9\"}]\\n' ;;",
        ));
        command(root)
            .args(["doctor", "-v"])
            .env("COLUMNS", "100")
            .assert()
            .success()
            .stderr(concat!(
                "No project manifest found. Checked machine-wide state only.\n",
                "Machine-wide checks\n",
                "note: 1 Claude Code plugin installed outside ks\n",
                "  cause: demo@fixture (user scope), installed from marketplace fixture, installed revision 03ee161\n",
                "  help: `ks adopt --dry-run` or `ks adopt -g --dry-run` for user installations\n",
                "note: agent versions: Claude Code 2.1.347 (tested 2.1.345, 2.1.347)\n",
            ));
    }

    #[test]
    fn native_inventory_warns_when_a_plugin_is_disabled_and_lists_unused_marketplaces() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        agent(
            root,
            "claude",
            r#"#!/bin/sh
case "$*" in
  --version) printf '2.1.347\n' ;;
  "plugin list --json") printf '[{"id":"demo@fixture","scope":"user","enabled":false}]\n' ;;
  "plugin marketplace list --json") printf '[{"name":"fixture","source":"directory"},{"name":"unused","source":"directory"}]\n' ;;
  *) exit 2 ;;
esac
"#,
        );
        let result = command(root)
            .args(["doctor", "-v", "--json"])
            .assert()
            .success();
        let document: serde_json::Value =
            serde_json::from_slice(&result.get_output().stdout).unwrap();
        let findings = document["findings"].as_array().unwrap();
        assert!(
            findings
                .iter()
                .any(|finding| finding["id"] == "native_plugins")
        );
        assert!(findings.iter().any(|finding| finding["id"] == "disabled"));
        assert!(findings.iter().any(|finding| {
            finding["id"] == "stale_marketplaces"
                && finding["fix"]
                    .to_string()
                    .contains("claude plugin marketplace remove unused")
        }));
    }

    #[test]
    fn a_verify_failure_is_reported_with_its_cause() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        install(root);
        agent(
            root,
            "claude",
            &CLAUDE.replace(
                "printf '[]\\n' ;;",
                "printf 'fixture failure\\n' >&2; exit 1 ;;",
            ),
        );
        let result = command(root).args(["doctor", "--json"]).assert().code(1);
        let document: serde_json::Value =
            serde_json::from_slice(&result.get_output().stdout).unwrap();
        let findings = document["findings"].as_array().unwrap();
        assert!(
            findings
                .iter()
                .any(|finding| finding["id"] == "could_not_check"
                    && finding["causes"].to_string().contains("fixture failure"))
        );
    }

    #[test]
    fn repair_keeps_a_managed_claude_plugin_disabled() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let generated = install(root);
        let path = root.join(".claude/settings.local.json");
        let settings = fs::read_to_string(&path)
            .unwrap()
            .replace(": true", ": false");
        fs::write(&path, &settings).unwrap();
        fs::remove_dir_all(&generated).unwrap();
        let result = command(root)
            .args(["doctor", "--fix", "--json"])
            .assert()
            .success();
        let document: serde_json::Value =
            serde_json::from_slice(&result.get_output().stdout).unwrap();
        assert!(
            document["findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|finding| finding["id"] == "disabled" && finding["severity"] == "warning")
        );
        assert_eq!(fs::read_to_string(path).unwrap(), settings);
        assert!(
            generated
                .ancestors()
                .nth(2)
                .unwrap()
                .with_file_name("marketplace-2")
                .join("plugins/demo")
                .is_dir()
        );
    }

    #[test]
    fn a_marketplace_address_alone_cannot_identify_the_native_plugin() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        install(root);
        agent(
            root,
            "claude",
            r#"#!/bin/sh
case "$*" in
  --version) printf '2.1.347\n' ;;
  "plugin list --json") printf '[{"id":"demo@fixture","scope":"user","enabled":true}]\n' ;;
  "plugin marketplace list --json") printf '[{"name":"fixture","source":"git","url":"https://example.org/team/other"}]\n' ;;
  *) exit 2 ;;
esac
"#,
        );
        command(root)
            .args(["doctor", "--quiet"])
            .assert()
            .success()
            .stderr(contains(
                "in Claude Code, 1 plugin is installed both outside ks and by ks",
            ))
            .stderr(contains("help: `ks adopt -g --dry-run`"))
            .stderr(contains("demo@fixture").not());
        let inventory = root.join("home/.claude/plugins/installed_plugins.json");
        fs::create_dir_all(inventory.parent().unwrap()).unwrap();
        fs::write(inventory, r#"{"version":2,"plugins":{"demo@fixture":[{"scope":"user","entryDeclarations":{"relativeSource":"./plugins/demo"}}]}}"#).unwrap();
        command(root)
            .args(["doctor", "--quiet"])
            .assert()
            .success()
            .stderr(contains("a different plugin with the same name"))
            .stderr(contains("help: `ks remove demo`"));
    }

    #[test]
    fn orphaned_ks_key_reports_the_file_and_a_manual_fix() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        agent(root, "claude", CLAUDE);
        fs::write(root.join("ks.toml"), "[dependencies]\n").unwrap();
        fs::create_dir(root.join(".claude")).unwrap();
        let scope = ScopeId::project(root).unwrap();
        let name = scope.plugin_key("orphan").unwrap();
        let path = root.join(".claude/settings.local.json");
        fs::write(
            &path,
            serde_json::json!({"enabledPlugins": {(name.clone()): true}}).to_string(),
        )
        .unwrap();
        command(root)
            .args(["doctor", "--fix", "--quiet"])
            .assert()
            .success()
            .stderr(contains(".claude/settings.local.json"))
            .stderr(contains(&name))
            .stderr(contains("remove the key by hand"));
        assert!(fs::read_to_string(&path).unwrap().contains(&name));
    }

    #[test]
    fn a_native_project_duplicate_is_only_reported_in_that_project() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        agent(root, "claude", CLAUDE);
        fs::create_dir_all(root.join("config/skill")).unwrap();
        fs::create_dir(root.join("project")).unwrap();
        fs::write(root.join("config/skill/SKILL.md"), "---\nname: demo\n---\n").unwrap();
        fs::write(
            root.join("config/ks.toml"),
            "[dependencies]\ndemo = { path = 'skill', agents = ['claude'] }\n",
        )
        .unwrap();
        command(root).args(["sync", "-g"]).assert().success();
        agent(
            root,
            "claude",
            r#"#!/bin/sh
case "$*" in
  --version) printf '2.1.347\n' ;;
  "plugin list --json") printf '[{"id":"demo@fixture","scope":"local","enabled":true,"projectPath":"%s/../project"}]\n' "$HOME" ;;
  "plugin marketplace list --json") printf '[]\n' ;;
  *) exit 2 ;;
esac
"#,
        );
        command(root)
            .args(["doctor", "-g", "--quiet"])
            .assert()
            .success()
            .stderr(
                contains("duplicate")
                    .not()
                    .and(contains("demo@fixture").not()),
            );
        fs::write(root.join("project/ks.toml"), "[dependencies]\n").unwrap();
        command(root)
            .current_dir(root.join("project"))
            .args(["doctor", "--quiet"])
            .assert()
            .success()
            .stderr(contains(
                "in Claude Code, 1 plugin is installed both outside ks and by ks",
            ));
    }
}
