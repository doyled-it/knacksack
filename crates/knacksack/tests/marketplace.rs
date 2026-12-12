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
        .env("HOME", dir)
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
    build(root)
        .arg("--check")
        .assert()
        .success()
        .stdout("")
        .stderr("Checked 4 files, all current\n");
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
fn build_preserves_custom_key_order_and_sorts_generated_fields() {
    let dir = fixture();
    let root = dir.path();
    put(
        root,
        FILES[1],
        r#"{"z-custom":{"last":1,"first":2},"owner":{"name":"Old","extra":true},"a-custom":true,"plugins":[{"extra":true}]}"#,
    );
    build(root).assert().success();
    let catalog = read(root, FILES[1]);
    assert_eq!(
        catalog.as_object().unwrap().keys().collect::<Vec<_>>(),
        [
            "z-custom",
            "a-custom",
            "description",
            "name",
            "owner",
            "plugins"
        ]
    );
    assert_eq!(
        catalog["z-custom"]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>(),
        ["last", "first"]
    );
    assert_eq!(catalog["owner"], json!({"name":"Example"}));
    let plugin = catalog["plugins"][0].as_object().unwrap();
    assert_eq!(
        plugin.keys().collect::<Vec<_>>(),
        ["description", "name", "source"]
    );
    build(root).arg("--check").assert().success();
}

#[test]
fn adds_cwd_only_for_mcp_servers_with_a_command() {
    let dir = fixture();
    let root = dir.path();
    put(
        root,
        "plugins/search/.mcp.json",
        r#"{"z-extra":{"second":2,"first":1},"mcpServers":{"remote":{"url":"https://example.org/mcp","headers":{"Z-Test":"a","A-Test":"b"}},"local":{"command":"sample"}},"a-extra":true}"#,
    );
    build(root).assert().success();
    let output = read(root, "plugins/search/.codex-mcp.json");
    assert_eq!(output["mcpServers"]["local"]["cwd"], ".");
    assert_eq!(
        output["mcpServers"]["remote"],
        json!({"url":"https://example.org/mcp","headers":{"Z-Test":"a","A-Test":"b"}})
    );
    assert_eq!(
        output.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["z-extra", "mcpServers", "a-extra"]
    );
    assert_eq!(
        output["mcpServers"]["remote"]["headers"]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>(),
        ["Z-Test", "A-Test"]
    );
}

#[test]
fn wraps_a_bare_mcp_server_map() {
    let dir = fixture();
    let root = dir.path();
    let input = r#"{"search":{"command":"sample","args":["${CLAUDE_PLUGIN_ROOT}/bin/server"]}}"#;
    put(root, "plugins/search/.mcp.json", input);
    build(root).assert().success();
    assert_eq!(
        read(root, "plugins/search/.codex-mcp.json"),
        json!({"mcpServers":{"search":{"command":"sample","args":["./bin/server"],"cwd":"."}}})
    );
    assert_eq!(
        fs::read_to_string(root.join("plugins/search/.mcp.json")).unwrap(),
        input
    );
}

#[test]
fn malformed_mcp_configuration_identifies_the_input_before_writing() {
    let dir = fixture();
    let root = dir.path();
    put(
        root,
        "plugins/search/.mcp.json",
        r#"{"mcpServers":"invalid"}"#,
    );
    build(root)
        .assert()
        .code(1)
        .stderr(contains(".mcp.json"))
        .stderr(contains("expected an object at mcpServers"));
    put(root, "plugins/search/.mcp.json", "{");
    build(root)
        .assert()
        .code(1)
        .stderr(contains(".mcp.json"))
        .stderr(contains("line 1"));
    assert!(FILES.iter().all(|path| !root.join(path).exists()));
    assert!(!root.join("plugins/search/.codex-mcp.json").exists());
}

#[test]
fn codex_plugin_omits_skills_and_hooks_in_an_empty_plugin() {
    let dir = fixture();
    let root = dir.path();
    put(
        root,
        FILES[3],
        r#"{"skills":"./skills/","hooks":"./hooks/hooks.json"}"#,
    );
    build(root).assert().success();
    let plugin = read(root, FILES[3]);
    assert!(plugin.get("skills").is_none());
    assert!(plugin.get("hooks").is_none());
    assert_eq!(plugin["name"], "search");
}

#[test]
fn rejects_parent_absolute_and_drive_prefixed_plugin_paths() {
    let dir = fixture();
    let root = dir.path();
    for path in ["../x", "/x", "C:/x"] {
        put(
            root,
            "ks.toml",
            &format!(
                "[marketplace]\nname = 'tools'\nowner = 'Example'\n[[marketplace.plugin]]\npath = '{path}'\n"
            ),
        );
        build(root)
            .assert()
            .code(1)
            .stderr(contains("invalid marketplace plugin path"))
            .stderr(contains(path));
    }
    assert!(FILES.iter().all(|path| !root.join(path).exists()));
}

#[test]
fn rejects_duplicate_plugin_names_at_different_paths() {
    let dir = fixture();
    let root = dir.path();
    put(
        root,
        "ks.toml",
        &format!("{MARKETPLACE}\n[[marketplace.plugin]]\npath = 'plugins/another'\n"),
    );
    put(root, "plugins/another/ks.toml", PACKAGE);
    build(root)
        .assert()
        .code(1)
        .stderr(contains("duplicate marketplace plugin name"))
        .stderr(contains("search"))
        .stderr(contains("another"));
    assert!(FILES.iter().all(|path| !root.join(path).exists()));
    assert!(!root.join("plugins/another/.claude-plugin").exists());
}

#[cfg(unix)]
#[test]
fn rejects_a_symlinked_plugin_directory() {
    let dir = fixture();
    let root = dir.path();
    let outside = tempdir().unwrap();
    put(outside.path(), "ks.toml", PACKAGE);
    std::os::unix::fs::symlink(outside.path(), root.join("plugins/linked")).unwrap();
    put(
        root,
        "ks.toml",
        &format!("{MARKETPLACE}\n[[marketplace.plugin]]\npath = 'plugins/linked'\n"),
    );
    build(root)
        .assert()
        .code(1)
        .stderr(contains("marketplace path is not a regular directory"))
        .stderr(contains("plugins/linked"));
    assert!(FILES.iter().all(|path| !root.join(path).exists()));
    assert!(!outside.path().join(".claude-plugin").exists());
    assert!(!outside.path().join(".codex-plugin").exists());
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

#[test]
fn builds_remote_catalog_entries_in_listed_order() {
    let dir = fixture();
    let root = dir.path();
    let rev = "0123456789abcdef0123456789abcdef01234567";
    put(
        root,
        "ks.toml",
        &format!(
            r#"
[marketplace]
name = 'tools'
owner = 'Example'

[[marketplace.plugin]]
name = 'subdir'
git = 'ssh://git@Example.org/Group/Widgets.git'
subdir = './plugins//widgets/'
tag = 'release/v1'
rev = '{rev}'
description = 'Widgets from Git'

[[marketplace.plugin]]
path = 'plugins/search'

[[marketplace.plugin]]
name = 'root'
git = 'https://example.org/root.git'
rev = '{rev}'
"#
        ),
    );
    build(root)
        .assert()
        .success()
        .stderr("Wrote 4 files, 0 unchanged\n");
    let subdir = json!({
        "source": "git-subdir", "url": "ssh://git@Example.org/Group/Widgets.git",
        "path": "plugins/widgets", "ref": "release/v1", "sha": rev
    });
    let at_root = json!({"source": "url", "url": "https://example.org/root.git", "sha": rev});
    let claude = json!({
        "name": "tools",
        "owner": {"name": "Example"},
        "plugins": [
            {"name":"subdir", "source":subdir, "description":"Widgets from Git"},
            {"name":"search", "source":"./plugins/search", "description":"Find examples"},
            {"name":"root", "source":at_root}
        ]
    });
    let codex_entry = |name: &str, source: Value| {
        json!({
            "name":name, "source":source, "category":"Productivity",
            "policy":{"installation":"AVAILABLE", "authentication":"ON_INSTALL"}
        })
    };
    let codex = json!({
        "name": "tools",
        "plugins": [
            codex_entry("subdir", subdir),
            codex_entry("search", json!({"source":"local","path":"./plugins/search"})),
            codex_entry("root", at_root)
        ]
    });
    for (file, mut expected) in [(FILES[0], codex), (FILES[1], claude)] {
        expected.sort_all_objects();
        let exact = serde_json::to_string_pretty(&expected).unwrap() + "\n";
        assert_eq!(
            fs::read_to_string(root.join(file)).unwrap(),
            exact,
            "{file}"
        );
    }
    build(root)
        .assert()
        .success()
        .stderr("Wrote 0 files, 4 unchanged\n");
}

#[test]
fn rejects_duplicate_local_and_remote_names_in_either_order() {
    let dir = fixture();
    let root = dir.path();
    let (header, local) = MARKETPLACE.split_once("[[marketplace.plugin]]").unwrap();
    let local = format!("[[marketplace.plugin]]{local}");
    let remote = "[[marketplace.plugin]]\nname = 'search'\ngit = 'https://example.org/tools'\nunpinned = true\n";
    for entries in [format!("{local}{remote}"), format!("{remote}{local}")] {
        put(root, "ks.toml", &format!("{header}{entries}"));
        build(root)
            .assert()
            .code(1)
            .stderr(contains("duplicate marketplace plugin name"));
        assert!(FILES.iter().all(|path| !root.join(path).exists()));
    }
}
