use std::{fs, path::Path};

use knacksack::{
    author::{Generation, Kind, ListedPlugin, claude, codex, detect, read_skill, scan_components},
    manifest::parse,
};
use serde_json::json;
use tempfile::tempdir;

fn put(root: &Path, path: &str, value: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, value).unwrap();
}

#[test]
fn detects_kind_and_reports_conflicting_markers() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    assert!(
        detect(root)
            .unwrap_err()
            .to_string()
            .contains("nothing to check")
    );
    put(root, "SKILL.md", "");
    assert_eq!(detect(root).unwrap(), Kind::Skill);
    fs::create_dir(root.join("skills")).unwrap();
    assert_eq!(detect(root).unwrap(), Kind::Plugin);
    put(
        root,
        "ks.toml",
        "[marketplace]\nname = 'tools'\nowner = 'Example'\n",
    );
    let error = detect(root).unwrap_err().to_string();
    assert!(error.contains("marketplace") && error.contains("plugin"));

    let catalog = tempdir().unwrap();
    put(
        catalog.path(),
        "ks.toml",
        "[marketplace]\nname = 'tools'\nowner = 'Example'\n",
    );
    put(catalog.path(), ".claude-plugin/marketplace.json", "{}");
    assert_eq!(detect(catalog.path()).unwrap(), Kind::Marketplace);
    put(catalog.path(), ".claude-plugin/plugin.json", "{}");
    assert!(detect(catalog.path()).is_err());
}

#[test]
fn scans_only_component_files_and_sorts_component_names() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    for path in [
        "skills/zeta/SKILL.md",
        "skills/alpha/SKILL.md",
        "skills/ignored/README.md",
        "agents/reviewer.md",
        "agents/ignore.txt",
        "commands/search.md",
    ] {
        put(root, path, "");
    }
    put(
        root,
        "hooks/hooks.json",
        r#"{"hooks":{"SessionStart":[],"PreToolUse":[]}}"#,
    );
    put(
        root,
        ".mcp.json",
        r#"{"mcpServers":{"search":{"command":"search"}}}"#,
    );
    let components = scan_components(root).unwrap();
    assert_eq!(components.skills, ["alpha", "zeta"]);
    assert_eq!(components.agents, ["reviewer"]);
    assert_eq!(components.commands, ["search"]);
    assert_eq!(components.hooks, ["PreToolUse", "SessionStart"]);
    assert_eq!(components.mcp_servers, ["search"]);
}

#[test]
fn skill_metadata_is_required_and_single_line() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("SKILL.md");
    fs::write(
        &path,
        "---\r\nname: sample\r\ndescription: 'Find: examples'\r\n---\r\n# Sample",
    )
    .unwrap();
    let skill = read_skill(&path).unwrap();
    assert_eq!(skill.name, "sample");
    assert_eq!(skill.description, "Find: examples");
    for input in [
        "name: sample\ndescription: Missing delimiter",
        "---\nname: sample\n---",
        "---\nname: sample\ndescription: |-\n  Find examples\n---",
        "---\nname: sample\ndescription: Find\n  examples\n---",
        "---\nname: sample\ndescription: 'Find\n  examples'\n---",
        "---\nname: sample\ndescription: \"Find\\nexamples\"\n---",
    ] {
        fs::write(&path, input).unwrap();
        assert!(read_skill(&path).is_err(), "{input}");
    }
}

#[test]
fn prepares_deterministic_catalogs_and_preserves_existing_top_level_keys() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let marketplace = parse("[marketplace]\nname = 'tools'\nowner = 'Example'\n")
        .unwrap()
        .marketplace
        .unwrap();
    let plugin =
        parse("[package]\nname = 'sample'\nversion = '1.2.3'\ndescription = 'Find examples'\n")
            .unwrap()
            .package
            .unwrap();
    let plugins = [ListedPlugin::Local {
        package: &plugin,
        path: "plugins/sample",
    }];
    put(
        root,
        claude::MARKETPLACE_FILE,
        r#"{"description":"stale","homepage":"https://example.org","plugins":[]}"#,
    );
    let file = claude::marketplace(root, &marketplace, &plugins).unwrap();
    assert_eq!(file.generation(), Generation::Written);
    file.write().unwrap();
    let written = fs::read_to_string(root.join(claude::MARKETPLACE_FILE)).unwrap();
    assert_eq!(
        written,
        concat!(
            "{\n  \"homepage\": \"https://example.org\",\n  \"plugins\": [\n",
            "    {\n      \"description\": \"Find examples\",\n      \"name\": \"sample\",\n",
            "      \"source\": \"./plugins/sample\"\n    }\n  ],\n",
            "  \"name\": \"tools\",\n  \"owner\": {\n    \"name\": \"Example\"\n  }\n}\n",
        )
    );
    let file = claude::marketplace(root, &marketplace, &plugins).unwrap();
    assert_eq!(file.generation(), Generation::Unchanged);
    file.write().unwrap();

    codex::marketplace(root, &marketplace, &plugins)
        .unwrap()
        .write()
        .unwrap();
    let actual: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join(codex::MARKETPLACE_FILE)).unwrap()).unwrap();
    assert_eq!(
        actual,
        json!({"name": "tools", "plugins": [{
            "category": "Productivity", "name": "sample",
            "policy": {"installation": "AVAILABLE", "authentication": "ON_INSTALL"},
            "source": {"path": "./plugins/sample", "source": "local"}
        }]})
    );
}

#[test]
fn generates_plugin_files_and_translates_mcp_paths_without_changing_input() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let plugin = parse("[package]\nname = 'sample'\nversion = '1.2.3'\n")
        .unwrap()
        .package
        .unwrap();
    put(root, "skills/sample/SKILL.md", "");
    put(root, "hooks/hooks.json", r#"{"hooks":{}}"#);
    let mcp = r#"{"mcpServers":{"sample":{"command":"${CLAUDE_PLUGIN_ROOT}/bin/server","args":["${CLAUDE_PLUGIN_ROOT}/bin/sample","--flag"],"cwd":"old"}}}"#;
    put(root, ".mcp.json", mcp);
    put(
        root,
        codex::PLUGIN_FILE,
        r#"{"description":"old","interface":{"displayName":"Sample"}}"#,
    );

    claude::plugin(root, &plugin).unwrap().write().unwrap();
    codex::plugin(root, &plugin).unwrap().write().unwrap();
    codex::mcp(root).unwrap().unwrap().write().unwrap();
    let read = |path| {
        serde_json::from_slice::<serde_json::Value>(&fs::read(root.join(path)).unwrap()).unwrap()
    };
    assert_eq!(
        read(claude::PLUGIN_FILE),
        json!({"name":"sample","version":"1.2.3"})
    );
    assert_eq!(
        read(codex::PLUGIN_FILE),
        json!({
            "interface":{"displayName":"Sample"}, "name":"sample", "version":"1.2.3", "skills":"./skills/",
            "hooks":"./hooks/hooks.json", "mcpServers":"./.codex-mcp.json",
        })
    );
    assert_eq!(
        read(codex::MCP_FILE),
        json!({"mcpServers":{"sample":{
            "command":"./bin/server","args":["./bin/sample","--flag"],"cwd":".",
        }}})
    );
    assert_eq!(fs::read_to_string(root.join(".mcp.json")).unwrap(), mcp);

    fs::remove_file(root.join(".mcp.json")).unwrap();
    assert!(codex::mcp(root).unwrap().is_none());
    codex::plugin(root, &plugin).unwrap().write().unwrap();
    assert!(read(codex::PLUGIN_FILE).get("mcpServers").is_none());
}

#[test]
fn omitting_a_local_description_removes_only_its_generated_value() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let marketplace = parse("[marketplace]\nname = 'tools'\nowner = 'Example'\n")
        .unwrap()
        .marketplace
        .unwrap();
    let plugin = parse("[package]\nname = 'sample'\nversion = '1.2.3'\n")
        .unwrap()
        .package
        .unwrap();
    put(
        root,
        claude::MARKETPLACE_FILE,
        r#"{"plugins":[{"name":"sample","description":"stale","source":"./plugins/sample","category":"Tools"}]}"#,
    );
    claude::marketplace(
        root,
        &marketplace,
        &[ListedPlugin::Local {
            package: &plugin,
            path: "plugins/sample",
        }],
    )
    .unwrap()
    .write()
    .unwrap();
    let catalog: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join(claude::MARKETPLACE_FILE)).unwrap()).unwrap();
    assert_eq!(
        catalog["plugins"][0],
        json!({"name":"sample","source":"./plugins/sample","category":"Tools"})
    );
}

#[test]
fn a_non_object_manifest_is_not_overwritten() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let plugin = parse("[package]\nname = 'sample'\nversion = '1.2.3'\n")
        .unwrap()
        .package
        .unwrap();
    put(root, claude::PLUGIN_FILE, "[]");
    assert!(claude::plugin(root, &plugin).is_err());
    assert_eq!(
        fs::read_to_string(root.join(claude::PLUGIN_FILE)).unwrap(),
        "[]"
    );
}
