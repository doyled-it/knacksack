use super::*;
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
        kind: SourceKind::Plugin,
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
        fn rewrite(&self, dir: &Path, parts: &Parts) -> Result<(), BuildError> {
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
            Ok(())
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
    let finish = |root: &Path| {
        assert!(root.join("skills/example/SKILL.md").is_file());
        put(root, ".claude-plugin/plugin.json", r#"{"name":"example"}"#);
        Ok(())
    };
    let output = build_plugin(
        &BuildSpec {
            kind: SourceKind::BareSkill,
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
        fn rewrite(&self, dir: &Path, _: &Parts) -> Result<(), BuildError> {
            put(dir, "commands/new.md", "rewritten");
            Ok(())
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
    let finish = |root: &Path| {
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
