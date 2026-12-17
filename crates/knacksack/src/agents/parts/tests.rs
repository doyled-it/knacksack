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
            source: crate::executable::PartSource::Mcp,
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
fn hook_event_support_matches_exact_source_spelling() {
    let dir = tempdir().unwrap();
    let exact = [
        "PreModelRequest",
        "PostModelRequest",
        "PreToolUse",
        "PermissionRequest",
        "PostToolUse",
        "PreCompact",
        "PostCompact",
        "SessionStart",
        "SessionEnd",
        "UserPromptSubmit",
        "SubagentStart",
        "SubagentStop",
        "Stop",
        "Interrupt",
    ];
    assert_eq!(exact, crate::agents::types::CODEX_HOOK_EVENTS);
    let ignored = [
        "PostToolUseFailure",
        "UserPromptExpansion",
        "Notification",
        "postToolUse",
        "preToolUse",
        "posttooluse",
        "POSTTOOLUSE",
        "post_tool_use",
        "Pre_Tool_Use",
        "Post_Tool_Use",
        "post-tool-use",
        " PostToolUse",
        "PostToolUse ",
        "PostTооlUse",
        "stop",
        "STOP",
        "PreToolUSE",
        "SubagentStop2",
    ];
    assert_eq!(
        crate::agents::version::tested_versions(crate::agents::Agent::Codex),
        "0.170.0"
    );
    for (event, supported) in exact
        .into_iter()
        .map(|event| (event, true))
        .chain(ignored.into_iter().map(|event| (event, false)))
    {
        write(
            dir.path(),
            "hooks/hooks.json",
            serde_json::json!({
                "hooks": {(event): [{"hooks": [{"type": "command", "command": "true"}]}]}
            })
            .to_string(),
        );
        let parts = parse(dir.path()).unwrap();
        let claude: Vec<_> = parts.for_agent(crate::agents::Agent::Claude).collect();
        let codex: Vec<_> = parts.for_agent(crate::agents::Agent::Codex).collect();
        assert_eq!(claude.len(), 1, "{event}");
        assert_eq!(
            claude[0].id,
            format!("hooks/hooks.json:{}:0:0", executable::snake_case(event))
        );
        assert_eq!(codex.len(), usize::from(supported), "{event}");
    }
}

#[test]
fn empty_tree_has_no_parts() {
    let dir = tempdir().unwrap();
    assert_eq!(parse(dir.path()).unwrap(), Parts::default());
    assert!(hook_commands(dir.path()).unwrap().is_empty());
}

#[test]
fn disk_parts_include_frontmatter_hooks() {
    let dir = tempdir().unwrap();
    write(
        dir.path(),
        "skills/fixture/SKILL.md",
        "---\nhooks: {Stop: [{hooks: [{command: fixture}]}]}\n---\n",
    );
    let parsed = parse(dir.path()).unwrap();
    assert_eq!(parsed.hooks[0].id, "skills/fixture/SKILL.md:stop:0:0");
}

#[test]
fn frontmatter_approval_exclusions_use_the_generated_container_path() {
    let dir = tempdir().unwrap();
    for path in [
        "skills/demo/SKILL.md",
        "skills/demo/reference.md",
        "commands/demo.md",
    ] {
        write(
            dir.path(),
            path,
            "---\nhooks: {Stop: [{hooks: [{command: fixture}]}]}\n---\n",
        );
    }

    let original = parse(dir.path()).unwrap();
    let selectors = ["skills/DEMO".to_owned(), "commands/DEMO".to_owned()];
    let generated = crate::agents::build::parts_after_without(dir.path(), &selectors).unwrap();
    assert!(generated.hooks.is_empty());
    assert!(
        original
            .hooks
            .iter()
            .all(|hook| selectors.iter().any(|selector| hook.excluded_by(selector)))
    );
}

#[test]
fn disk_and_index_agree_on_documented_parts_and_exclusions() {
    use crate::{
        agents::{
            Agent, PackageKind,
            build::{BuildSpec, NoRewrite, build_plugin, package_kind, part_survives_wrapping},
        },
        checksum::{Entry, EntryKind, entries_from_dir},
        executable::{EntryFiles, executable_parts},
    };

    #[derive(serde::Deserialize)]
    struct Vector {
        name: String,
        base: Option<String>,
        #[serde(default)]
        remove: Vec<String>,
        entries: Vec<VectorEntry>,
    }

    #[derive(serde::Deserialize)]
    struct VectorEntry {
        path: String,
        kind: String,
        text: String,
    }

    let disk_ids = |parts: &Parts| parts.executable().cloned().collect::<BTreeSet<_>>();
    let index_ids = |parts: &ExecutableParts| {
        parts
            .parts
            .iter()
            .map(PartId::from)
            .collect::<BTreeSet<_>>()
    };
    let mut vectors = BTreeMap::<String, BTreeMap<String, Entry>>::new();
    let document = include_str!("../../../../../docs/executable-parts.md");
    let mut checked_bulk = BTreeSet::new();
    let mut checked_combination = false;
    for block in document.split("```executable-parts-vector").skip(1) {
        let vector: Vector = serde_json::from_str(block.split_once("```").unwrap().0).unwrap();
        let mut files = vector
            .base
            .map_or_else(BTreeMap::new, |base| vectors[&base].clone());
        for path in vector.remove {
            files.remove(&path);
        }
        for entry in vector.entries {
            files.insert(
                entry.path.clone(),
                Entry {
                    path: entry.path,
                    kind: match entry.kind.as_str() {
                        "f" => EntryKind::File,
                        "x" => EntryKind::Executable,
                        "l" => EntryKind::Symlink,
                        other => panic!("unknown entry type {other}"),
                    },
                    bytes: entry.text.into_bytes(),
                },
            );
        }
        vectors.insert(vector.name.clone(), files.clone());
        let entries: Vec<_> = files.into_values().collect();
        if cfg!(windows) && entries.iter().any(|entry| entry.kind == EntryKind::Symlink) {
            continue;
        }
        let scratch = tempdir().unwrap();
        let tree = scratch.path().join("source");
        fs::create_dir(&tree).unwrap();
        for entry in &entries {
            if entry.kind == EntryKind::Symlink {
                #[cfg(unix)]
                {
                    let path = tree.join(&entry.path);
                    fs::create_dir_all(path.parent().unwrap()).unwrap();
                    std::os::unix::fs::symlink(std::str::from_utf8(&entry.bytes).unwrap(), path)
                        .unwrap();
                }
            } else {
                write(&tree, &entry.path, &entry.bytes);
                #[cfg(unix)]
                if entry.kind == EntryKind::Executable {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(tree.join(&entry.path), fs::Permissions::from_mode(0o700))
                        .unwrap();
                }
            }
        }
        // The index tests cover collisions and spellings the host cannot represent.
        let mut installed = entries_from_dir(&tree).unwrap();
        installed.sort_by(|a, b| a.path.cmp(&b.path));
        if installed
            .iter()
            .map(|entry| &entry.path)
            .ne(entries.iter().map(|entry| &entry.path))
        {
            continue;
        }
        let indexed = executable_parts(&entries, &EntryFiles::new(&entries));
        let disk = parse(&tree);
        let original = match (indexed, disk) {
            (Ok(index), Ok(disk)) => {
                assert_eq!(disk_ids(&disk), index_ids(&index), "{}", vector.name);
                disk_ids(&disk)
            }
            (Err(index), Err(disk)) => {
                assert_eq!(index.to_string(), disk.cause, "{}", vector.name);
                continue;
            }
            other => panic!("{}: discovery differs: {other:?}", vector.name),
        };
        // The actual build refuses all symlinks, even when the index accepts the tree.
        if entries.iter().any(|entry| entry.kind == EntryKind::Symlink) {
            continue;
        }
        let kind = package_kind(|path| tree.join(path).is_file());
        let selectors: BTreeSet<_> = original
            .iter()
            .filter_map(PartId::selector)
            .filter(|selector| crate::manifest::valid_without(selector))
            .filter(|selector| {
                !selector.starts_with("skills/")
                    && !selector.starts_with("agents/")
                    && !selector.starts_with("commands/")
                    || crate::agents::build::inspect_exclusions(
                        &tree,
                        std::slice::from_ref(selector),
                    )
                    .unwrap()
                    .0
                    .is_empty()
            })
            .collect();
        let bulk: Vec<_> = ["hooks", "commands", "agents"]
            .into_iter()
            .filter(|selector| {
                crate::agents::build::inspect_exclusions(&tree, &[(*selector).into()])
                    .unwrap()
                    .0
                    .is_empty()
            })
            .collect();
        checked_bulk.extend(bulk.iter().copied());
        let mut cases: Vec<_> = selectors
            .into_iter()
            .chain(bulk.iter().map(|selector| (*selector).to_owned()))
            .map(|selector| vec![selector])
            .collect();
        if !checked_combination && let [first, second, ..] = bulk.as_slice() {
            cases.push(vec![(*first).into(), (*second).into()]);
            checked_combination = true;
        }
        if kind == PackageKind::BareSkill {
            cases.push(Vec::new());
        }
        for (number, without) in cases.into_iter().enumerate() {
            let context = format!("{} with {without:?}", vector.name);
            let spec = BuildSpec {
                name: "fixture",
                version: None,
                agent: Agent::Claude,
                kind,
                tree: &tree,
                without: &without,
                rewrite: &NoRewrite,
                finish: &|_| Ok(()),
            };
            let preview = spec.expected_parts().expect(&context);
            let expected: BTreeSet<_> = original
                .iter()
                .filter(|part| part_survives_wrapping(kind, part.source))
                .filter(|part| !without.iter().any(|selector| part.excluded_by(selector)))
                .cloned()
                .collect();
            assert_eq!(
                disk_ids(&preview),
                expected,
                "{} with {without:?}",
                vector.name
            );
            let dest = scratch.path().join(format!("generated-{number}"));
            let build = build_plugin(&spec, &dest);
            // A host that distinguishes the two spellings needs a generated
            // canonical manifest. The staged tree must fail before publication.
            if vector.name == "long s in plugin manifest filename"
                && !tree.join(MANIFESTS[0]).exists()
            {
                let error = build.expect_err(&context);
                assert!(
                    matches!(error, super::super::build::BuildError::Parts(error)
                        if error.cause == "cannot read loader \".claude-plugin/plugin.json\": multiple loader paths differ only by case or Unicode form, or repeat"),
                    "{context}"
                );
                assert!(!dest.exists(), "{context}");
                continue;
            }
            let build = build.expect(&context);
            let installed = entries_from_dir(&dest).expect(&context);
            let mut index =
                executable_parts(&installed, &EntryFiles::new(&installed)).expect(&context);
            if kind == PackageKind::BareSkill {
                for part in &mut index.parts {
                    part.id = part
                        .id
                        .strip_prefix("skills/fixture/")
                        .expect(&context)
                        .to_owned();
                }
            }
            assert_eq!(
                disk_ids(&build.parts),
                index_ids(&index),
                "{} with {without:?}",
                vector.name
            );
            assert_eq!(
                disk_ids(&build.parts),
                expected,
                "{} with {without:?}",
                vector.name
            );
        }
    }
    assert_eq!(vectors.len(), 149);
    assert_eq!(
        checked_bulk,
        BTreeSet::from(["agents", "commands", "hooks"])
    );
    assert!(checked_combination);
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
                let kind = part.kind.as_str();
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
