use std::{fs, path::Path};

use assert_cmd::{Command, cargo::cargo_bin_cmd};
use predicates::str::contains;
use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

const MARKETPLACE: &str = "[marketplace]\nname = 'tools'\nowner = 'Example'\ndescription = 'Local tools'\n\
    [[marketplace.plugin]]\npath = './plugins//search/'\n";
const PACKAGE: &str =
    "[package]\nname = 'search'\nversion = '1.2.3'\ndescription = 'Find examples'\n";
const FILES: &[&str] = &[
    ".agents/plugins/marketplace.json",
    ".claude-plugin/marketplace.json",
    "plugins/search/.claude-plugin/plugin.json",
    "plugins/search/.codex-plugin/plugin.json",
];

fn put(root: &Path, path: &str, value: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, value).unwrap();
}

fn fixture() -> TempDir {
    let dir = tempdir().unwrap();
    put(dir.path(), "ks.toml", MARKETPLACE);
    put(dir.path(), "plugins/search/ks.toml", PACKAGE);
    dir
}

fn build(dir: &Path) -> Command {
    let mut command = cargo_bin_cmd!("ks");
    command
        .env_clear()
        .current_dir(dir)
        .args(["marketplace", "build"]);
    #[cfg(windows)]
    if let Some(system_root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", system_root);
    }
    command
}

fn read(root: &Path, path: &str) -> Value {
    serde_json::from_slice(&fs::read(root.join(path)).unwrap()).unwrap()
}

#[test]
fn build_preserves_custom_keys_and_is_idempotent() {
    let dir = fixture();
    let root = dir.path();
    for path in FILES {
        put(
            root,
            path,
            r#"{"name":"old","homepage":"https://example.org"}"#,
        );
    }
    build(root)
        .assert()
        .success()
        .stdout("")
        .stderr("Wrote 4 files, 0 unchanged\n");
    let before: Vec<_> = FILES
        .iter()
        .map(|path| fs::read(root.join(path)).unwrap())
        .collect();
    for path in FILES {
        assert_eq!(
            read(root, path)["homepage"],
            "https://example.org",
            "{path}"
        );
    }
    assert_eq!(
        read(root, FILES[0])["plugins"][0]["source"]["path"],
        "./plugins/search"
    );
    assert_eq!(
        read(root, FILES[1])["plugins"][0]["source"],
        "./plugins/search"
    );
    assert_eq!(read(root, FILES[1])["description"], "Local tools");
    assert_eq!(read(root, FILES[2])["version"], "1.2.3");
    assert_eq!(read(root, FILES[3])["description"], "Find examples");

    build(root)
        .assert()
        .success()
        .stdout("")
        .stderr("Wrote 0 files, 4 unchanged\n");
    for (path, original) in FILES.iter().zip(before) {
        assert_eq!(fs::read(root.join(path)).unwrap(), original);
    }
    build(root)
        .arg("--quiet")
        .assert()
        .success()
        .stdout("")
        .stderr("");
}

#[test]
fn check_reports_only_stale_files_and_never_writes() {
    let dir = fixture();
    let root = dir.path();
    build(root)
        .arg("--check")
        .assert()
        .code(1)
        .stdout("")
        .stderr(contains(FILES[0]))
        .stderr(contains(FILES[1]))
        .stderr(contains(FILES[2]))
        .stderr(contains(FILES[3]))
        .stderr(contains("help: run ks marketplace build"));
    assert!(!root.join(".agents").exists());
    assert!(!root.join(".claude-plugin").exists());
    assert!(!root.join("plugins/search/.claude-plugin").exists());
    assert!(!root.join("plugins/search/.codex-plugin").exists());
    build(root).assert().success();
    build(root).arg("--check").assert().success();
    put(root, FILES[3], "{}");
    let check = build(root).args(["--check", "--json"]).assert().code(1);
    let stdout: Value = serde_json::from_slice(&check.get_output().stdout).unwrap();
    assert_eq!(stdout["status"], "error");
    assert_eq!(
        stdout["files"],
        json!([{"path": FILES[3], "status": "stale"}])
    );
    assert_eq!(fs::read_to_string(root.join(FILES[3])).unwrap(), "{}");
}

#[test]
fn build_json_lists_generated_files_including_mcp() {
    let dir = fixture();
    let root = dir.path();
    put(
        root,
        "plugins/search/.mcp.json",
        r#"{"mcpServers":{"search":{"command":"sample","args":["${CLAUDE_PLUGIN_ROOT}/bin/server"]}}}"#,
    );
    let generated = "plugins/search/.codex-mcp.json";
    let output = build(root).arg("--json").assert().success().stderr("");
    let document: Value = serde_json::from_slice(&output.get_output().stdout).unwrap();
    assert_eq!(document["status"], "ok");
    let files = document["files"].as_array().unwrap();
    assert_eq!(files.len(), 5);
    for path in FILES.iter().copied().chain([generated]) {
        assert!(files.contains(&json!({"path": path, "status": "written"})));
    }
    assert_eq!(
        read(root, generated)["mcpServers"]["search"]["args"],
        json!(["./bin/server"])
    );
    build(root).arg("--check").assert().success();
}

#[test]
fn rejects_missing_manifest_sections_and_malformed_catalogs_before_writing() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    put(root, "ks.toml", "[dependencies]");
    build(root)
        .assert()
        .code(1)
        .stderr(contains("[marketplace]"));
    put(root, "ks.toml", MARKETPLACE);
    build(root)
        .assert()
        .code(1)
        .stderr(contains("plugins/search"));
    put(root, "plugins/search/ks.toml", "[dependencies]");
    build(root).assert().code(1).stderr(contains("[package]"));
    put(root, "plugins/search/ks.toml", PACKAGE);
    put(root, FILES[3], "[]");
    build(root).assert().code(1).stderr(contains("plugin.json"));
    assert!(!root.join(FILES[0]).exists());
    assert!(!root.join(FILES[2]).exists());
    assert_eq!(fs::read_to_string(root.join(FILES[3])).unwrap(), "[]");
}

#[cfg(unix)]
#[test]
fn rejects_output_directories_linked_outside_the_marketplace() {
    let dir = fixture();
    let root = dir.path();
    let outside = tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path(), root.join(".agents")).unwrap();
    build(root).assert().code(1).stderr(contains(".agents"));
    assert!(!outside.path().join("plugins").exists());
    assert!(!root.join(FILES[1]).exists());
}
