use std::{fs, path::Path};

use assert_cmd::{Command, assert::Assert, cargo::cargo_bin_cmd};
use predicates::str::contains;
use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

fn ks(root: &Path, args: &[&str]) -> Command {
    let mut command = cargo_bin_cmd!("ks");
    command.env_clear().current_dir(root).args(args);
    #[cfg(windows)]
    if let Some(system_root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", system_root);
    }
    command
}

fn put(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn scaffold(kind: &str) -> (TempDir, std::path::PathBuf) {
    let dir = tempdir().unwrap();
    ks(dir.path(), &["new", kind, "sample"]).assert().success();
    let root = dir.path().join("sample");
    (dir, root)
}

fn document(output: &Assert) -> Value {
    serde_json::from_slice(&output.get_output().stdout).unwrap()
}

fn assert_clean(kind: &str, label: &str) {
    let (_dir, root) = scaffold(kind);
    ks(&root, &["check"])
        .assert()
        .success()
        .stdout("")
        .stderr(contains(format!("Checked 1 {label} in ")));
    let output = ks(&root, &["check", "--json"])
        .assert()
        .success()
        .stderr("");
    assert_eq!(
        document(&output),
        json!({"status":"ok","problems":[],"warnings":[]})
    );
}

#[test]
fn checks_a_new_skill_without_errors() {
    assert_clean("--skill", "skill");
}

#[test]
fn checks_a_new_plugin_without_errors() {
    assert_clean("--plugin", "plugin");
}

#[test]
fn checks_a_new_marketplace_without_errors() {
    assert_clean("--marketplace", "marketplace");
}

#[test]
fn differentiates_an_empty_folder_from_a_skill_missing_its_manifest() {
    let dir = tempdir().unwrap();
    ks(dir.path(), &["check", "--json"])
        .assert()
        .code(1)
        .stderr(contains("nothing to check"));
    put(
        dir.path(),
        "SKILL.md",
        "---\nname: sample\ndescription: Example\n---\n",
    );
    ks(dir.path(), &["check", "--json"])
        .assert()
        .code(1)
        .stderr(contains("cannot read ks.toml"));
}

#[test]
fn detects_missing_and_stale_marketplace_files_without_writing() {
    let (_dir, root) = scaffold("--marketplace");
    put(
        &root,
        "ks.toml",
        "[marketplace]\nname = 'sample'\nowner = 'Example'\n[[marketplace.plugin]]\npath = 'plugins/tools'\n",
    );
    let plugin = root.join("plugins/tools");
    ks(&root, &["check"])
        .assert()
        .code(1)
        .stderr(contains("plugins/tools"));
    ks(&root.join("plugins"), &["new", "--plugin", "tools"])
        .assert()
        .success();
    ks(&root, &["marketplace", "build"]).assert().success();
    ks(&root, &["check"]).assert().success();

    let missing = ".claude-plugin/marketplace.json";
    let stale = "plugins/tools/.codex-plugin/plugin.json";
    fs::remove_file(root.join(missing)).unwrap();
    put(&root, stale, r#"{"name":"outdated","version":"0.1.0"}"#);
    let output = ks(&root, &["check", "--json"])
        .assert()
        .code(1)
        .stderr(contains(missing))
        .stderr(contains(stale))
        .stderr(contains("help: run ks marketplace build"));
    assert_eq!(document(&output)["status"], "error");
    assert_eq!(
        document(&output)["problems"][0]["cause"],
        json!([missing, stale])
    );
    assert!(!root.join(missing).exists());
    assert!(
        fs::read_to_string(plugin.join(".codex-plugin/plugin.json"))
            .unwrap()
            .contains("outdated")
    );
    put(&root, missing, "not json");
    ks(&root, &["check"])
        .assert()
        .code(1)
        .stderr(contains(missing))
        .stderr(contains("help: run ks marketplace build"));
}

#[test]
fn reports_incorrect_skill_name_and_invalid_plugin_metadata() {
    let (_dir, root) = scaffold("--plugin");
    put(
        &root,
        "skills/sample/SKILL.md",
        "---\nname: other\ndescription: Example\n---\n",
    );
    put(&root, ".claude-plugin/plugin.json", r#"{"name":"sample"}"#);
    put(&root, ".codex-plugin/plugin.json", "not json");
    let output = ks(&root, &["check", "--json"])
        .assert()
        .code(1)
        .stderr(contains("version"))
        .stderr(contains("skills/sample/SKILL.md"))
        .stderr(contains(".codex-plugin/plugin.json"));
    assert_eq!(document(&output)["problems"].as_array().unwrap().len(), 3);
    assert_eq!(document(&output)["warnings"], json!([]));
}

#[test]
fn rejects_invalid_manifest_and_incomplete_skill_frontmatter() {
    let (_dir, root) = scaffold("--skill");
    put(&root, "SKILL.md", "---\nname: sample\n---\n");
    ks(&root, &["check"])
        .assert()
        .code(1)
        .stderr(contains("missing description"));
    put(
        &root,
        "ks.toml",
        "[package]\nname = 'Invalid'\nversion = '0.1.0'\n",
    );
    let output = ks(&root, &["check", "--json"])
        .assert()
        .code(1)
        .stderr(contains("invalid package name"));
    assert!(!document(&output)["problems"].as_array().unwrap().is_empty());
}

#[test]
fn warns_when_agents_are_ignored_and_honors_narrowed_targets() {
    let (_dir, root) = scaffold("--plugin");
    fs::create_dir(root.join("agents")).unwrap();
    let output = ks(&root, &["check", "--json"])
        .assert()
        .success()
        .stderr(contains("warning: agents are ignored on Codex"))
        .stderr(contains("help: set `[package].agents`"));
    let value = document(&output);
    assert_eq!(
        value["warnings"][0]["headline"],
        "agents are ignored on Codex"
    );
    assert_eq!(value["problems"], json!([]));
    ks(&root, &["check"])
        .assert()
        .success()
        .stderr(contains("1 warning"));
    put(
        &root,
        "ks.toml",
        "[package]\nname = 'sample'\nversion = '0.1.0'\nagents = ['claude']\n",
    );
    let output = ks(&root, &["check", "--json"])
        .assert()
        .success()
        .stderr("");
    assert_eq!(document(&output)["warnings"], json!([]));
}

#[test]
fn compares_declared_powers_with_detected_hooks_and_servers() {
    let (_dir, root) = scaffold("--plugin");
    put(
        &root,
        "hooks/hooks.json",
        r#"{"hooks":{"SessionStart":[]}}"#,
    );
    put(
        &root,
        ".mcp.json",
        r#"{"mcpServers":{"sample":{"command":"sample"}}}"#,
    );
    let output = ks(&root, &["check", "--json"])
        .assert()
        .success()
        .stderr(contains(
            "undeclared, summarised as can read and write anything",
        ));
    assert_eq!(document(&output)["warnings"].as_array().unwrap().len(), 2);

    put(
        &root,
        "ks.toml",
        "[package]\nname = 'sample'\nversion = '0.1.0'\n[hooks.SessionStart]\n[mcp.sample]\n[hooks.Other]\n[mcp.missing]\n",
    );
    let output = ks(&root, &["check", "--json"])
        .assert()
        .code(1)
        .stderr(contains("[hooks.Other]"))
        .stderr(contains("[mcp.missing]"));
    assert_eq!(document(&output)["problems"].as_array().unwrap().len(), 2);
    assert_eq!(document(&output)["warnings"], json!([]));
}
