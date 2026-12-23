use super::*;

#[test]
fn executable_selectors_remove_only_the_named_definition() {
    let tree = tempfile::tempdir().unwrap();
    for (path, content, selector, expected) in [
        (
            ".lsp.json",
            r#"{"one":{"command":"fixture"},"two":{"command":"fixture"}}"#,
            "lsp:one",
            serde_json::json!({"two":{"command":"fixture"}}),
        ),
        (
            "monitors/monitors.json",
            r#"[{"name":"one","command":"fixture"},{"name":"two","command":"fixture"}]"#,
            "monitor:one",
            serde_json::json!([{"name":"two","command":"fixture"}]),
        ),
        (
            "hooks/hooks.json",
            r#"{"modules":["./one.js","two.js"],"hooks":{"Stop":[{"hooks":[{"command":"fixture"}]}]}}"#,
            "module:hooks/one.js",
            serde_json::json!({"modules":["two.js"],"hooks":{"Stop":[{"hooks":[{"command":"fixture"}]}]}}),
        ),
        (
            "settings.json",
            r#"{"statusLine":{"command":"fixture"},"theme":"dark"}"#,
            "setting:statusLine",
            serde_json::json!({"theme":"dark"}),
        ),
    ] {
        let file = tree.path().join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, content).unwrap();
        fs::write(tree.path().join("one.js"), "").unwrap();
        fs::create_dir_all(tree.path().join("hooks")).unwrap();
        fs::write(tree.path().join("hooks/one.js"), "").unwrap();
        fs::write(tree.path().join("hooks/two.js"), "").unwrap();
        let view = exclusions(tree.path(), &[selector.into()]).unwrap();
        assert_eq!(
            serde_json::to_value(&view.json[Path::new(path)]).unwrap(),
            expected,
            "{selector}"
        );
    }
}

#[test]
fn module_selector_resolves_from_a_referenced_hooks_file() {
    let scratch = tempfile::tempdir().unwrap();
    let tree = scratch.path();
    let loader = "config/nested/extra.json";
    for (path, content) in [
        (
            ".claude-plugin/plugin.json",
            r#"{"hooks":"./config/nested/extra.json"}"#,
        ),
        (loader, r#"{"modules":["../one.js","./two.js"]}"#),
        ("config/one.js", ""),
        ("config/nested/two.js", ""),
    ] {
        let file = tree.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, content).unwrap();
    }
    let view = exclusions(tree, &["module:config/one.js".into()]).unwrap();
    assert_eq!(
        view.json[Path::new(loader)]["modules"],
        serde_json::json!(["./two.js"])
    );
    let parts = view.parse().unwrap();
    assert_eq!(parts.modules.len(), 1);
    assert_eq!(parts.modules[0].id, "config/nested/two.js");
}

#[test]
fn hook_event_and_container_skips_are_independent() {
    let scratch = tempfile::tempdir().unwrap();
    let tree = scratch.path().join("source");
    for (path, content) in [
        (
            "hooks/hooks.json",
            r#"{"hooks":{"Stop":[{"hooks":[{"command":"fixture"}]}]}}"#,
        ),
        (
            "skills/fixture/SKILL.md",
            "---\nhooks: {Stop: [{hooks: [{command: fixture}]}]}\n---\n",
        ),
        (
            "commands/fixture.md",
            "---\nhooks: {Stop: [{hooks: [{command: fixture}]}]}\n---\n",
        ),
    ] {
        let file = tree.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, content).unwrap();
    }
    let cases = [
        (vec!["hook:stop"], [false, true, true]),
        (vec!["skills/fixture"], [true, false, true]),
        (vec!["commands/fixture", "hook:stop"], [false, true, false]),
        (
            vec!["skills/fixture", "commands/fixture", "hook:stop"],
            [false, false, false],
        ),
    ];
    for (number, (selectors, present)) in cases.into_iter().enumerate() {
        let without: Vec<_> = selectors.into_iter().map(String::from).collect();
        let dest = scratch.path().join(format!("copy-{number}"));
        let output = build_plugin(
            &BuildSpec {
                name: "fixture",
                version: None,
                agent: Agent::Claude,
                kind: PackageKind::Plugin,
                tree: &tree,
                without: &without,
                rewrite: &NoRewrite,
                finish: &|_| Ok(()),
            },
            &dest,
        )
        .unwrap();
        for (path, present) in [
            "hooks/hooks.json",
            "skills/fixture/SKILL.md",
            "commands/fixture.md",
        ]
        .into_iter()
        .zip(present)
        {
            let id = format!("{path}:stop:0:0");
            assert_eq!(
                output.parts.hooks.iter().any(|part| part.id == id),
                present,
                "{without:?}"
            );
            let contents = fs::read_to_string(dest.join(path)).unwrap_or_default();
            assert_eq!(contents.contains("Stop"), present, "{without:?}");
        }
    }
}
use tempfile::tempdir;

fn put(root: &Path, file: &str, bytes: &str) {
    let file = root.join(file);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, bytes).unwrap();
}

fn spec(tree: &Path) -> BuildSpec<'_> {
    BuildSpec {
        name: "example",
        version: None,
        agent: knacksack_index::Agent::Claude,
        kind: PackageKind::Plugin,
        tree,
        without: &[],
        rewrite: &NoRewrite,
        finish: &|_| Ok(()),
    }
}

#[cfg(unix)]
#[test]
fn preserves_file_modes() {
    use std::os::unix::fs::PermissionsExt;
    let tree = tempdir().unwrap();
    let parent = tempdir().unwrap();
    put(tree.path(), "bin/run", "echo test\n");
    fs::set_permissions(
        tree.path().join("bin/run"),
        fs::Permissions::from_mode(0o751),
    )
    .unwrap();
    let dest = parent.path().join("plugin");
    build_plugin(&spec(tree.path()), &dest).unwrap();
    assert_eq!(
        fs::metadata(dest.join("bin/run"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o751
    );
    assert_eq!(
        fs::read_to_string(dest.join("bin/run")).unwrap(),
        "echo test\n"
    );
}

#[cfg(unix)]
#[test]
fn refuses_internal_symlinks() {
    let tree = tempdir().unwrap();
    let parent = tempdir().unwrap();
    put(tree.path(), "file", "data");
    std::os::unix::fs::symlink("file", tree.path().join("link")).unwrap();
    let err = build_plugin(&spec(tree.path()), &parent.path().join("plugin")).unwrap_err();
    assert!(matches!(err, BuildError::Symlink { path } if path.ends_with("link")));
    assert_eq!(fs::read_dir(parent.path()).unwrap().count(), 0);
}

#[test]
fn applies_without_before_rewrite() {
    let tree = tempdir().unwrap();
    let parent = tempdir().unwrap();
    for path in [
        "skills/omit/SKILL.md",
        "skills/keep/SKILL.md",
        "commands/omit.md",
        "agents/omit.md",
    ] {
        put(tree.path(), path, "content");
    }
    put(
        tree.path(),
        "hooks/hooks.json",
        r#"{"hooks":{"PreToolUse":[{"hooks":[{}]}]}}"#,
    );
    put(
        tree.path(),
        ".codex-plugin/plugin.json",
        r#"{"name":"example","hooks":"./hooks/hooks.json","mcpServers":"./.codex-mcp.json"}"#,
    );
    put(
        tree.path(),
        ".mcp.json",
        r#"{"extra":"preserved","mcpServers":{"gone":{},"keep":{}}}"#,
    );
    put(tree.path(), ".codex-mcp.json", r#"{"gone":{}}"#);
    struct CheckParts;
    impl CommandRewrite for CheckParts {
        fn rewrite(&self, dir: &Path, parts: &Parts) -> Result<RewriteResult, BuildError> {
            assert_eq!(parts.skills, ["keep"]);
            assert!(parts.agents.is_empty() && parts.commands.is_empty() && parts.hooks.is_empty());
            assert_eq!(
                parts
                    .mcp
                    .iter()
                    .map(|part| part.id.as_str())
                    .collect::<Vec<_>>(),
                ["keep"]
            );
            assert!(!dir.join("hooks").exists());
            Ok(RewriteResult::default())
        }
    }
    let without = [
        "hooks",
        "skills/omit",
        "commands/omit",
        "agents/omit",
        "mcp:gone",
    ]
    .map(str::to_owned);
    let dest = parent.path().join("plugin");
    let output = build_plugin(
        &BuildSpec {
            without: &without,
            rewrite: &CheckParts,
            ..spec(tree.path())
        },
        &dest,
    )
    .unwrap();
    assert_eq!(output.parts.skills, ["keep"]);
    assert!(!dest.join(".codex-mcp.json").exists());
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(dest.join(".codex-plugin/plugin.json")).unwrap()).unwrap();
    assert_eq!(manifest, serde_json::json!({"name":"example"}));
    let mcp: serde_json::Value =
        serde_json::from_slice(&fs::read(dest.join(".mcp.json")).unwrap()).unwrap();
    assert_eq!(
        mcp,
        serde_json::json!({"extra":"preserved","mcpServers":{"keep":{}}})
    );
}

#[test]
fn excludes_a_hook_event_from_every_loader() {
    let tree = tempdir().unwrap();
    let parent = tempdir().unwrap();
    let event = r#"{"SessionStart":[{"hooks":[{},{}]}],"PreToolUse":[{"hooks":[{}]}]}"#;
    for path in ["hooks/hooks.json", "custom.json"] {
        put(tree.path(), path, &format!(r#"{{"hooks":{event}}}"#));
    }
    put(
        tree.path(),
        ".claude-plugin/plugin.json",
        r#"{"name":"example","hooks":"./custom.json"}"#,
    );
    put(
        tree.path(),
        ".codex-plugin/plugin.json",
        &format!(r#"{{"name":"example","hooks":{{"hooks":{event}}}}}"#),
    );
    let dest = parent.path().join("plugin");
    let without = ["hook:session_start".into(), "hook:unknown".into()];
    let result = build_plugin(
        &BuildSpec {
            without: &without,
            ..spec(tree.path())
        },
        &dest,
    )
    .unwrap();
    assert_eq!(result.parts.hooks.len(), 3);
    for path in [
        "hooks/hooks.json",
        "custom.json",
        ".codex-plugin/plugin.json",
    ] {
        let generated = fs::read_to_string(dest.join(path)).unwrap();
        assert!(!generated.contains("SessionStart"), "{path}");
        assert!(generated.contains("PreToolUse"), "{path}");
        assert!(
            fs::read_to_string(tree.path().join(path))
                .unwrap()
                .contains("SessionStart")
        );
    }
}

#[test]
fn reports_unknown_or_missing_components_without_leaving_a_stage() {
    let tree = tempdir().unwrap();
    let parent = tempdir().unwrap();
    for name in [
        "bad",
        "skills/../outside",
        "skills/missing",
        "commands/missing",
        "agents/missing",
        "mcp:missing",
        "lsp:missing",
        "monitor:missing",
        "module:code/missing.js",
        "setting:statusLine",
        "hooks",
    ] {
        let without = [name.to_owned()];
        let dest = parent.path().join("plugin");
        let err = build_plugin(
            &BuildSpec {
                without: &without,
                ..spec(tree.path())
            },
            &dest,
        )
        .unwrap_err();
        assert!(matches!(err, BuildError::UnknownComponent { name: actual } if actual == name));
        assert_eq!(fs::read_dir(parent.path()).unwrap().count(), 0);
    }
}

#[test]
fn wraps_a_bare_skill_and_includes_the_finished_manifest_in_its_checksum() {
    let tree = tempdir().unwrap();
    let parent = tempdir().unwrap();
    let dest = parent.path().join("plugin");
    put(tree.path(), "SKILL.md", "skill");
    put(tree.path(), "references/notes.md", "notes");
    let finish = |ctx: FinishCtx<'_>| {
        let root = ctx.dir;
        assert!(root.join("skills/example/SKILL.md").is_file());
        assert_eq!(ctx.kind, PackageKind::BareSkill);
        assert_eq!(ctx.name, "example");
        assert_eq!(ctx.parts.skills, ["example"]);
        assert!(root.join(".claude-plugin").join("plugin.json").is_file());
        Ok(())
    };
    let output = build_plugin(
        &BuildSpec {
            kind: PackageKind::BareSkill,
            finish: &finish,
            ..spec(tree.path())
        },
        &dest,
    )
    .unwrap();
    assert_eq!(output.parts.skills, ["example"]);
    assert!(!dest.join("SKILL.md").exists());
    assert_eq!(
        fs::read_to_string(dest.join("skills/example/references/notes.md")).unwrap(),
        "notes"
    );
    assert_eq!(
        output.generated_checksum,
        checksum(Domain::Tree, &entries_from_dir(&dest).unwrap()).unwrap()
    );
}

#[test]
fn rewrite_changes_the_checksum_and_repeated_builds_match() {
    struct Rewrite;
    impl CommandRewrite for Rewrite {
        fn rewrite(&self, dir: &Path, _: &Parts) -> Result<RewriteResult, BuildError> {
            put(dir, "commands/new.md", "rewritten");
            Ok(RewriteResult::default())
        }
    }
    let tree = tempdir().unwrap();
    let parent = tempdir().unwrap();
    put(tree.path(), "commands/a.md", "original");
    let without_rewrite =
        build_plugin(&spec(tree.path()), &parent.path().join("original")).unwrap();
    let with_rewrite = BuildSpec {
        rewrite: &Rewrite,
        ..spec(tree.path())
    };
    let a = parent.path().join("a");
    let b = parent.path().join("b");
    let first = build_plugin(&with_rewrite, &a).unwrap();
    let second = build_plugin(&with_rewrite, &b).unwrap();
    assert_ne!(without_rewrite.generated_checksum, first.generated_checksum);
    assert_eq!(first.generated_checksum, second.generated_checksum);
    assert_eq!(first.parts.commands, ["a", "new"]);
    assert_eq!(
        fs::read(a.join("commands/new.md")).unwrap(),
        fs::read(b.join("commands/new.md")).unwrap()
    );
}

#[test]
fn removes_the_stage_when_finish_fails() {
    let tree = tempdir().unwrap();
    let parent = tempdir().unwrap();
    let dest = parent.path().join("plugin");
    let finish = |ctx: FinishCtx<'_>| {
        let root = ctx.dir;
        put(root, "partly-finished", "failed");
        Err(BuildError::UnknownComponent {
            name: "finish".into(),
        })
    };
    assert!(
        build_plugin(
            &BuildSpec {
                finish: &finish,
                ..spec(tree.path())
            },
            &dest
        )
        .is_err()
    );
    assert_eq!(fs::read_dir(parent.path()).unwrap().count(), 0);
}

#[test]
fn refuses_existing_destinations() {
    let tree = tempdir().unwrap();
    let dest = tempdir().unwrap();
    put(tree.path(), "new", "content");
    assert!(matches!(
        build_plugin(&spec(tree.path()), dest.path()),
        Err(BuildError::DestinationExists { .. })
    ));
    assert_eq!(fs::read_dir(dest.path()).unwrap().count(), 0);
}

#[test]
fn refuses_git_entries_even_in_empty_directories() {
    let tree = tempdir().unwrap();
    let parent = tempdir().unwrap();
    fs::create_dir(tree.path().join(".Git")).unwrap();
    assert!(
        build_plugin(&spec(tree.path()), &parent.path().join("plugin"))
            .unwrap_err()
            .to_string()
            .contains(".Git")
    );
    assert_eq!(fs::read_dir(parent.path()).unwrap().count(), 0);
}

#[test]
fn refuses_an_oversized_tree_before_copying() {
    let tree = tempdir().unwrap();
    let parent = tempdir().unwrap();
    fs::File::create(tree.path().join("large"))
        .unwrap()
        .set_len(512 * 1024 * 1024 + 1)
        .unwrap();
    assert!(
        build_plugin(&spec(tree.path()), &parent.path().join("plugin"))
            .unwrap_err()
            .to_string()
            .contains("512 MiB")
    );
    assert_eq!(fs::read_dir(parent.path()).unwrap().count(), 0);
}

#[test]
fn preview_matches_every_exclusion_and_deduplicates_repeated_entries() {
    let tree = tempdir().unwrap();
    let parent = tempdir().unwrap();
    for path in ["skills/omit/SKILL.md", "commands/omit.md", "agents/omit.md"] {
        put(tree.path(), path, "content");
    }
    put(
        tree.path(),
        ".claude-plugin/plugin.json",
        r#"{"name":"example","hooks":{"SessionStart":[{"hooks":[{}]}]}}"#,
    );
    put(
        tree.path(),
        "hooks/hooks.json",
        r#"{"hooks":{"PreToolUse":[{"hooks":[{}]}]}}"#,
    );
    put(
        tree.path(),
        ".mcp.json",
        r#"{"mcpServers":{"omit":{},"keep":{}}}"#,
    );
    for (i, omitted) in [
        "skills/omit",
        "commands/omit",
        "agents/omit",
        "hooks",
        "mcp:omit",
    ]
    .into_iter()
    .enumerate()
    {
        let without = [omitted.to_owned(), omitted.to_owned()];
        let preview = parts_after_without(tree.path(), &without).unwrap();
        let dest = parent.path().join("nested").join(i.to_string());
        let output = build_plugin(
            &BuildSpec {
                without: &without,
                ..spec(tree.path())
            },
            &dest,
        )
        .unwrap();
        assert_eq!(preview, output.parts, "{omitted}");
    }
}

#[test]
fn generates_target_manifest_but_keeps_existing_bytes() {
    let tree = tempdir().unwrap();
    let parent = tempdir().unwrap();
    let existing = "{ \"name\": \"example\", \"description\": \"The plugin\" }\n";
    put(tree.path(), ".claude-plugin/plugin.json", existing);
    let claude = parent.path().join("claude");
    build_plugin(&spec(tree.path()), &claude).unwrap();
    assert_eq!(
        fs::read_to_string(claude.join(".claude-plugin").join("plugin.json")).unwrap(),
        existing
    );
    let codex = parent.path().join("codex");
    let version = "1.2.3".parse().unwrap();
    build_plugin(
        &BuildSpec {
            agent: Agent::Codex,
            version: Some(&version),
            ..spec(tree.path())
        },
        &codex,
    )
    .unwrap();
    let generated: Value =
        serde_json::from_slice(&fs::read(codex.join(".codex-plugin").join("plugin.json")).unwrap())
            .unwrap();
    assert_eq!(
        generated,
        serde_json::json!({"name":"example","version":"1.2.3","description":"The plugin"})
    );
}

#[test]
fn sweeps_old_stages_and_leaves_recent_stages_alone() {
    let tree = tempdir().unwrap();
    let parent = tempdir().unwrap();
    let old = parent.path().join(".ks-plugin-old");
    let fresh = parent.path().join(".ks-plugin-fresh");
    fs::create_dir(&old).unwrap();
    fs::create_dir(&fresh).unwrap();
    #[cfg(unix)]
    let old_stage = File::open(&old).unwrap();
    #[cfg(windows)]
    let old_stage = {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        OpenOptions::new()
            .access_mode(FILE_WRITE_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(&old)
            .unwrap()
    };
    old_stage
        .set_modified(SystemTime::now() - Duration::from_secs(3605))
        .unwrap();
    drop(old_stage);
    build_plugin(&spec(tree.path()), &parent.path().join("plugin")).unwrap();
    assert!(!old.exists());
    assert!(fresh.exists());
}

#[test]
fn marketplaces_follow_the_proof_schema_with_stable_key_order() {
    let parent = tempdir().unwrap();
    put(
        parent.path(),
        "plugins/proofkit/.claude-plugin/plugin.json",
        r#"{"name":"proofkit","description":"Proof fixture"}"#,
    );
    for (agent, path, proof) in [
        (
            Agent::Claude,
            ".claude-plugin/marketplace.json",
            include_str!("fixtures/claude-marketplace.json"),
        ),
        (
            Agent::Codex,
            ".agents/plugins/marketplace.json",
            include_str!("fixtures/codex-marketplace.json"),
        ),
    ] {
        let entries = [MarketplaceEntry {
            name: "proofkit".into(),
            version: None,
            relative_dir: PathBuf::from("plugins").join("proofkit"),
        }];
        write_marketplace(agent, "ks-proof", parent.path(), &entries).unwrap();
        let path = parent.path().join(path);
        let actual = fs::read_to_string(&path).unwrap();
        let mut expected: Value = serde_json::from_str(proof).unwrap();
        if agent == Agent::Claude {
            expected["owner"]["name"] = "knacksack".into();
        }
        assert_eq!(
            actual,
            format!("{}\n", serde_json::to_string_pretty(&expected).unwrap())
        );
        write_marketplace(agent, "ks-proof", parent.path(), &entries).unwrap();
        assert_eq!(fs::read_to_string(path).unwrap(), actual);
    }
}

#[test]
fn removes_filtered_mcp_loader_reference_with_a_folded_spelling() {
    let tree = tempdir().unwrap();
    let parent = tempdir().unwrap();
    put(
        tree.path(),
        ".claude-plugin/plugin.json",
        r#"{"name":"example","mcpServers":"./.mcp.jſon"}"#,
    );
    put(tree.path(), ".mcp.json", r#"{"gone":{}}"#);
    let without = ["mcp:gone".to_owned()];
    let dest = parent.path().join("plugin");
    let output = build_plugin(
        &BuildSpec {
            without: &without,
            ..spec(tree.path())
        },
        &dest,
    )
    .unwrap();

    assert!(output.parts.mcp.is_empty());
    assert!(!dest.join(".mcp.json").exists());
    let manifest: Value =
        serde_json::from_slice(&fs::read(dest.join(".claude-plugin/plugin.json")).unwrap())
            .unwrap();
    assert_eq!(manifest, json!({"name":"example"}));
}
