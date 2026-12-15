use std::fs;

use super::*;
use tempfile::tempdir;

fn write(dir: &Path, path: &str, content: impl AsRef<[u8]>) {
    let path = dir.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

#[test]
fn parses_the_proof_plugin_in_both_agent_layouts() {
    let dir = tempdir().unwrap();
    macro_rules! fixture {
        ($($path:literal),+) => {$(
            write(dir.path(), $path, include_bytes!(concat!("fixtures/proofkit/", $path)));
        )+};
    }
    fixture!(
        ".claude-plugin/plugin.json",
        ".codex-plugin/plugin.json",
        "skills/proof-skill/SKILL.md",
        "commands/proof-cmd.md",
        "agents/proof-agent.md",
        ".mcp.json",
        ".codex-mcp.json",
        "hooks/hooks.json",
        "bin/proof-hook.sh",
        "bin/proof-mcp.py"
    );
    let parts = parse(dir.path()).unwrap();
    assert_eq!(parts.skills, ["proof-skill"]);
    assert_eq!(parts.commands, ["proof-cmd"]);
    assert_eq!(parts.agents, ["proof-agent"]);
    assert_eq!(
        parts.mcp,
        [PartId {
            kind: ApprovalKind::Mcp,
            id: "proof-mcp".into()
        }]
    );
    let hooks = hook_commands(dir.path()).unwrap();
    assert_eq!(
        parts.hooks,
        hooks.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>()
    );
    assert_eq!(
        hooks
            .iter()
            .map(|(id, command)| (id.id.as_str(), command.as_str()))
            .collect::<Vec<_>>(),
        [
            (
                "hooks/hooks.json:pre_tool_use:0:0",
                "\"${CLAUDE_PLUGIN_ROOT:-${PLUGIN_ROOT}}/bin/proof-hook.sh\" PreToolUse"
            ),
            (
                "hooks/hooks.json:session_start:0:0",
                "\"${CLAUDE_PLUGIN_ROOT:-${PLUGIN_ROOT}}/bin/proof-hook.sh\" SessionStart"
            ),
        ]
    );
}

#[test]
fn empty_tree_has_no_parts() {
    let dir = tempdir().unwrap();
    assert_eq!(parse(dir.path()).unwrap(), Parts::default());
    assert!(hook_commands(dir.path()).unwrap().is_empty());
}

#[test]
fn event_ids_keep_group_and_hook_indices() {
    let dir = tempdir().unwrap();
    write(
        dir.path(),
        "hooks/hooks.json",
        r#"{"hooks":{
        "UserPromptSubmit":[{"hooks":[]},{"hooks":[{"command":"first"},{"type":"prompt"}]}],
        "MCPTool2Use":[{"hooks":[{"command":"last"}]}]
    }}"#,
    );
    assert_eq!(
        hook_commands(dir.path())
            .unwrap()
            .into_iter()
            .map(|(id, command)| (id.id, command))
            .collect::<Vec<_>>(),
        [
            ("hooks/hooks.json:mcp_tool2_use:0:0".into(), "last".into()),
            (
                "hooks/hooks.json:user_prompt_submit:1:0".into(),
                "first".into()
            ),
            (
                "hooks/hooks.json:user_prompt_submit:1:1".into(),
                String::new()
            ),
        ]
    );
}

#[test]
fn inline_and_referenced_components_keep_their_origin() {
    let dir = tempdir().unwrap();
    write(
        dir.path(),
        ".claude-plugin/plugin.json",
        r#"{"hooks":{"SessionStart":[{"hooks":[{}]}]},"mcpServers":{"inline":{}}}"#,
    );
    write(
        dir.path(),
        ".codex-plugin/plugin.json",
        r#"{"hooks":"./config/hooks.json","mcpServers":"./config/mcp.json"}"#,
    );
    write(
        dir.path(),
        "config/hooks.json",
        r#"{"hooks":{"PreToolUse":[{"hooks":[{}]}]}}"#,
    );
    write(
        dir.path(),
        "config/mcp.json",
        r#"{"referenced":{},"inline":{}}"#,
    );
    let parts = parse(dir.path()).unwrap();
    assert_eq!(
        parts
            .hooks
            .iter()
            .map(|hook| hook.id.as_str())
            .collect::<Vec<_>>(),
        [
            ".claude-plugin/plugin.json:session_start:0:0",
            "config/hooks.json:pre_tool_use:0:0"
        ]
    );
    assert_eq!(
        parts
            .mcp
            .iter()
            .map(|server| server.id.as_str())
            .collect::<Vec<_>>(),
        ["inline", "referenced"]
    );
}

#[test]
fn manifest_paths_cannot_escape() {
    let dir = tempdir().unwrap();
    for path in [
        "../hooks.json",
        "/hooks.json",
        r"C:\hooks.json",
        "C:/hooks.json",
        "inside/../hooks.json",
    ] {
        let manifest = serde_json::json!({"hooks": path, "mcpServers": path});
        write(
            dir.path(),
            ".codex-plugin/plugin.json",
            manifest.to_string(),
        );
        let err = parse(dir.path()).unwrap_err().to_string();
        assert!(err.contains(".codex-plugin"), "{err}");
        assert!(err.contains("path"), "{err}");
    }
}

#[test]
fn reports_the_file_with_invalid_json() {
    let dir = tempdir().unwrap();
    write(dir.path(), ".mcp.json", "{");
    assert!(
        parse(dir.path())
            .unwrap_err()
            .to_string()
            .contains(".mcp.json")
    );
}

#[test]
fn caps_json_size_and_depth() {
    let dir = tempdir().unwrap();
    write(dir.path(), ".mcp.json", vec![b' '; 1024 * 1024 + 1]);
    assert!(
        parse(dir.path())
            .unwrap_err()
            .to_string()
            .contains("1048576")
    );
    write(
        dir.path(),
        ".mcp.json",
        format!("{{\"server\":{}0{}}}", "[".repeat(150), "]".repeat(150)),
    );
    assert!(
        parse(dir.path())
            .unwrap_err()
            .to_string()
            .contains("recursion limit")
    );
}

#[test]
fn refuses_invalid_mcp_names() {
    let dir = tempdir().unwrap();
    for name in [
        String::new(),
        "not a name".into(),
        "x".repeat(129),
        "é".into(),
    ] {
        let servers = serde_json::json!({name: {}});
        write(dir.path(), ".codex-mcp.json", servers.to_string());
        let err = parse(dir.path()).unwrap_err().to_string();
        assert!(err.contains("server name"), "{err}");
    }
}

#[cfg(unix)]
#[test]
fn refuses_to_follow_a_manifest_path_through_a_symlink() {
    let dir = tempdir().unwrap();
    let other = tempdir().unwrap();
    write(other.path(), "mcp.json", r#"{"escaped":{}}"#);
    write(
        dir.path(),
        ".codex-plugin/plugin.json",
        r#"{"mcpServers":"config/mcp.json"}"#,
    );
    std::os::unix::fs::symlink(other.path(), dir.path().join("config")).unwrap();
    assert!(
        parse(dir.path())
            .unwrap_err()
            .to_string()
            .contains("symlink")
    );
}

#[test]
fn default_hooks_are_loaded_with_inline_hooks_in_numeric_order() {
    let tree = tempfile::tempdir().unwrap();
    let root = tree.path();
    fs::create_dir(root.join(".claude-plugin")).unwrap();
    fs::create_dir(root.join("hooks")).unwrap();
    fs::write(
        root.join(".claude-plugin").join("plugin.json"),
        r#"{"hooks":{"SessionStart":[{"hooks":[{}]}]}}"#,
    )
    .unwrap();
    let groups = vec![serde_json::json!({"hooks":[{}]}); 12];
    fs::write(
        root.join("hooks").join("hooks.json"),
        serde_json::json!({"hooks":{"SessionStart":groups}}).to_string(),
    )
    .unwrap();
    let ids: Vec<_> = parse(root)
        .unwrap()
        .hooks
        .into_iter()
        .map(|part| part.id)
        .collect();
    let expected = std::iter::once(".claude-plugin/plugin.json:session_start:0:0".into())
        .chain((0..12).map(|index| format!("hooks/hooks.json:session_start:{index}:0")))
        .collect::<Vec<_>>();
    assert_eq!(ids, expected);
}

#[test]
fn refuses_empty_and_colon_delimited_event_names() {
    let tree = tempfile::tempdir().unwrap();
    let root = tree.path();
    fs::create_dir(root.join("hooks")).unwrap();
    for event in ["", "session:start"] {
        fs::write(
            root.join("hooks").join("hooks.json"),
            serde_json::json!({"hooks":{(event):[{"hooks":[{}]}]}}).to_string(),
        )
        .unwrap();
        assert!(parse(root).unwrap_err().to_string().contains("event"));
    }
}

#[test]
fn executable_loader_results_agree_between_disk_and_entries() {
    use knacksack_index::checksum::entries_from_dir;
    use knacksack_index::executable::{EntryFiles, executable_parts};

    for loader in [
        r#"{"mcpServers":{"one":{}}}"#,
        r#"{"one":{}}"#,
        "\u{feff}{\"one\":{}}",
        r#"{"one":{"command":"a","command":"b"}}"#,
        r#"{"one":{"value":1.5}}"#,
    ] {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), ".mcp.json", loader);
        write(
            dir.path(),
            "Hooks/Hooks.JSON",
            r#"{"hooks":{"SessionStart":[{"hooks":[{}]}]}}"#,
        );
        write(
            dir.path(),
            ".claude-plugin/plugin.json",
            r#"{"mcpServers":{"inline":{}}}"#,
        );
        let entries = entries_from_dir(dir.path()).unwrap();
        let from_disk = executable_parts(&entries, &View::new(dir.path()));
        let from_entries = executable_parts(&entries, &EntryFiles::new(&entries));
        match (from_disk, from_entries) {
            (Ok(disk), Ok(listing)) => {
                let ids = |parts: executable::ExecutableParts| {
                    parts
                        .parts
                        .into_iter()
                        .map(|part| (part.id, part.digest))
                        .collect::<Vec<_>>()
                };
                assert_eq!(ids(disk), ids(listing));
            }
            (Err(disk), Err(listing)) => assert_eq!(disk.to_string(), listing.to_string()),
            other => panic!("loader readers disagree on {loader:?}: {other:?}"),
        }
    }
}

#[test]
fn disk_discovery_agrees_with_entry_discovery_on_part_ids() {
    use crate::checksum::{Entry, EntryKind};
    use executable::{EntryFiles, PartKind};

    let dir = tempdir().unwrap();
    let entries: Vec<_> = [
        (".claude-plugin/plugin.json", r#"{"hooks":"./support/Hooks.json","mcpServers":{"remote":{"url":"https://example.org"}}}"#),
        (".codex-plugin/plugin.json", r#"{"hooks":{"PreToolUse":[{"hooks":[{"command":"test"}]}]},"mcpServers":"servers.json"}"#),
        ("support/hooks.json", r#"{"hooks":{"SessionStart":[{"hooks":[{"command":"test"}]}]}}"#),
        ("Hooks/Hooks.json", r#"{"hooks":{"MCPTool2Use":[{"hooks":[{"type":"prompt"},{"command":"test"}]}]}}"#),
        (".mcp.json", r#"{"remote":{"command":"serve"}}"#),
        (".codex-mcp.json", r#"{"mcpServers":{"local":{"command":"serve"},"remote":{"command":"serve-codex"}}}"#),
        ("servers.json", r#"{"named":{"command":"test"}}"#),
    ].into_iter().map(|(path, json)| {
        write(dir.path(), path, json);
        Entry { path: path.into(), kind: EntryKind::File, bytes: json.as_bytes().to_vec() }
    }).collect();
    let disk = View::new(dir.path()).parse().unwrap();
    let listing = executable::executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
    assert_eq!(
        disk.mcp.iter().filter(|part| part.id == "remote").count(),
        1
    );
    assert_eq!(
        listing
            .parts
            .iter()
            .filter(|part| part.kind == PartKind::Mcp && part.id == "remote")
            .count(),
        1
    );
    assert_eq!(
        disk.hooks
            .into_iter()
            .chain(disk.mcp)
            .map(|part| (part.kind.as_str(), part.id))
            .collect::<BTreeSet<_>>(),
        listing
            .parts
            .into_iter()
            .map(|part| {
                let kind = match part.kind {
                    PartKind::Hook => "hook",
                    PartKind::Mcp => "mcp",
                };
                (kind, part.id)
            })
            .collect()
    );
}

#[test]
fn loader_discovery_uses_the_store_case_fold_and_actual_spelling() {
    let dir = tempdir().unwrap();
    write(
        dir.path(),
        "hookſ/hookſ.json",
        r#"{"hooks":{"Stop":[{"hooks":[{}]}]}}"#,
    );
    write(dir.path(), ".mcp.jſon", r#"{"sample":{}}"#);
    write(
        dir.path(),
        ".claude-plugin/plugin.jſon",
        r#"{"mcpServers":{"inline":{}}}"#,
    );
    let parts = parse(dir.path()).unwrap();
    assert_eq!(parts.hooks[0].id, "hookſ/hookſ.json:stop:0:0");
    assert_eq!(
        parts
            .mcp
            .iter()
            .map(|part| part.id.as_str())
            .collect::<Vec<_>>(),
        ["inline", "sample"]
    );
}
