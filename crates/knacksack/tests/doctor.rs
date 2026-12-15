use assert_cmd::cargo::cargo_bin_cmd;
use std::{fs, path::Path};

fn command(root: &Path) -> assert_cmd::Command {
    fs::create_dir_all(root.join("home")).unwrap();
    let mut cmd = cargo_bin_cmd!("ks");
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
fn doctor_rejects_unknown_flags() {
    let dir = tempfile::tempdir().unwrap();
    command(dir.path())
        .args(["doctor", "--unknown"])
        .assert()
        .code(2);
}

#[cfg(unix)]
mod unix {
    use super::*;
    use knacksack::agents::{Agent, ScopeId, marker::Owner, state};
    use predicates::str::contains;
    use std::os::unix::fs::PermissionsExt;

    fn agent(root: &Path, name: &str, script: &str) {
        fs::create_dir_all(root.join("bin")).unwrap();
        let path = root.join("bin").join(name);
        fs::write(&path, script).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    const CLAUDE: &str = r#"#!/bin/sh
case "$*" in
  --version) printf '2.1.347\n' ;;
  "plugin list --json") printf '[]\n' ;;
  "plugin marketplace list --json") printf '[]\n' ;;
  *) exit 2 ;;
esac
"#;

    fn install(root: &Path) -> std::path::PathBuf {
        agent(root, "claude", CLAUDE);
        fs::create_dir(root.join("skill")).unwrap();
        fs::write(root.join("skill/SKILL.md"), "---\nname: demo\n---\n").unwrap();
        fs::write(
            root.join("ks.toml"),
            "[dependencies]\ndemo = { path = 'skill', agents = ['claude'] }\n",
        )
        .unwrap();
        command(root).arg("sync").assert().success();
        let scope = ScopeId::project(root).unwrap();
        state::marketplace_dir(&root.join("state"), Agent::Claude, &scope, 1).join("plugins/demo")
    }

    #[test]
    fn repair_rebuilds_generated_files_and_then_has_nothing_to_fix() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let generated = install(root);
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
            .stderr(contains("Repairing"));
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
            .stderr("");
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
  "plugin list --json") printf '{"installed":[]}\n' ;;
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
        fs::remove_dir_all(generated).unwrap();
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
    }

    #[test]
    fn different_native_source_with_the_same_name_offers_removal() {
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
    fn a_native_project_plugin_can_duplicate_a_global_managed_plugin() {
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
            .stderr(contains("a native copy of a ks-managed plugin"))
            .stderr(contains("`ks adopt demo@fixture`"));
    }
}
