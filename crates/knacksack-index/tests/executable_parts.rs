use knacksack_index::checksum::{Entry, EntryKind};
use knacksack_index::executable::{
    EntryFiles, ExecutableParts, canonical_json, executable_parts, read_json_strict,
};

fn file(path: &str, bytes: &str) -> Entry {
    Entry {
        path: path.into(),
        kind: EntryKind::File,
        bytes: bytes.as_bytes().into(),
    }
}

fn sample() -> [Entry; 8] {
    [
        file(
            "hooks/hooks.json",
            r#"{"hooks":{"SessionStart":[{"matcher":"all","hooks":[{"command":"one"},{"command":"two"}]}]}}"#,
        ),
        file(
            ".mcp.json",
            r#"{"mcpServers":{"one":{"command":"mcp"},"two":{"url":"https://example.org"}}}"#,
        ),
        file(
            ".codex-plugin/plugin.json",
            r#"{"name":"sample","version":"1","description":"Sample"}"#,
        ),
        file("helpers/data", "shared"),
        file("README", "read"),
        file("skills/demo/SKILL.md", "---\nname: demo\n---\noriginal"),
        file("icon.PNG", "icon"),
        file("dependencies.lock", "lock"),
    ]
}

fn discover(entries: &[Entry]) -> ExecutableParts {
    executable_parts(entries, &EntryFiles::new(entries)).unwrap()
}

fn changed(before: &[Entry], after: &[Entry]) -> Vec<String> {
    let before = discover(before);
    let after = discover(after);
    assert_eq!(before.parts.len(), after.parts.len());
    before
        .parts
        .into_iter()
        .zip(after.parts)
        .filter_map(|(old, new)| {
            assert_eq!(old.id, new.id);
            (old.digest != new.digest).then_some(old.id)
        })
        .collect()
}

#[test]
fn executable_hook_edit_is_local() {
    let before = sample();
    let mut after = before.clone();
    after[0] = file(
        "hooks/hooks.json",
        r#"{"hooks":{"SessionStart":[{"matcher":"all","hooks":[{"command":"changed"},{"command":"two"}]}]}}"#,
    );
    assert_eq!(
        changed(&before, &after),
        ["hooks/hooks.json:session_start:0:0"]
    );
}

#[test]
fn executable_mcp_edit_is_local() {
    let before = sample();
    let mut after = before.clone();
    after[1] = file(
        ".mcp.json",
        r#"{"mcpServers":{"one":{"command":"changed"},"two":{"url":"https://example.org"}}}"#,
    );
    assert_eq!(changed(&before, &after), ["one"]);
}

#[test]
fn executable_shared_edit_changes_every_part() {
    let before = sample();
    for index in [3, 7] {
        let mut after = before.clone();
        after[index].bytes.push(b'!');
        assert_eq!(changed(&before, &after).len(), 4);
    }
}

#[test]
fn executable_inline_manifest_parts_are_discovered() {
    let parts = discover(&[file(
        ".claude-plugin/plugin.json",
        r#"{"hooks":{"HOOKStart":[{"hooks":[{}]}]},"mcpServers":{"one":{}}}"#,
    )]);
    assert_eq!(
        parts
            .parts
            .iter()
            .map(|part| (
                part.kind.as_str(),
                part.id.as_str(),
                part.definition_path.as_str()
            ))
            .collect::<Vec<_>>(),
        [
            (
                "hook",
                ".claude-plugin/plugin.json:hook_start:0:0",
                ".claude-plugin/plugin.json"
            ),
            ("mcp", "one", ".claude-plugin/plugin.json")
        ]
    );
}

#[test]
fn executable_mcp_bare_and_wrapped_forms_agree() {
    let before = sample();
    let mut after = before.clone();
    after[1] = file(
        ".mcp.json",
        r#"{"one":{"command":"mcp"},"two":{"url":"https://example.org"}}"#,
    );
    assert!(changed(&before, &after).is_empty());
}

#[test]
fn executable_inert_edits_leave_digests_alone() {
    let before = sample();
    let mut after = before.clone();
    after[2] = file(
        ".codex-plugin/plugin.json",
        r#"{"name":"sample","version":"2","description":"Changed"}"#,
    );
    for entry in &mut after[4..7] {
        entry.bytes.push(b'!');
    }
    assert!(changed(&before, &after).is_empty());
    assert_eq!(discover(&before).code_digest, discover(&after).code_digest);
}

#[test]
fn executable_markdown_hooks_cover_frontmatter_only() {
    let before = sample();
    let mut after = before.clone();
    after[5] = file(
        "skills/demo/SKILL.md",
        "---\nname: demo\nhooks: {}\n---\noriginal",
    );
    assert_eq!(changed(&before, &after).len(), 4);
    let before = after.clone();
    after[5].bytes.push(b'!');
    assert!(changed(&before, &after).is_empty());
}

#[test]
fn discovers_hooks_in_markdown_and_tracks_frontmatter_edits() {
    use knacksack_index::executable::{PartSource, is_inert_update};

    let markdown =
        "---\ndescription: Demo\nHooks: {PreToolUse: [{hooks: [{command: check}]}]}\n---\nbody";
    let paths = [
        ("skills/demo/SKILL.md", PartSource::SkillFrontmatterHook),
        ("COMMANDS/demo.MD", PartSource::CommandFrontmatterHook),
        ("Agents/demo.md", PartSource::AgentFrontmatterHook),
        ("skills/demo/reference.md", PartSource::SkillFrontmatterHook),
        ("SKILL.md", PartSource::SkillFrontmatterHook),
    ];
    for (path, source) in paths {
        let before = [file(path, markdown)];
        let parts = discover(&before);
        let [part] = parts.parts.as_slice() else {
            panic!("expected one frontmatter hook in {path}");
        };
        assert_eq!(part.source, source);
        assert_eq!(part.id, format!("{path}:pre_tool_use:0:0"));
        assert_eq!(part.definition_paths, [path]);
        let body_edit = [file(path, &markdown.replace("body", "new body"))];
        let block_edit = [file(path, &markdown.replace("Demo", "Updated"))];
        assert!(is_inert_update(&before, &body_edit).unwrap());
        assert!(changed(&before, &body_edit).is_empty());
        assert!(!is_inert_update(&before, &block_edit).unwrap());
        assert_eq!(
            changed(&before, &block_edit).as_slice(),
            std::slice::from_ref(&part.id)
        );
    }
}

#[test]
fn rejects_ambiguous_frontmatter_and_inline_command_hooks() {
    let path = "skills/demo/SKILL.md";
    let deep = format!("hooks: {{}}\nother: {}0{}", "[".repeat(16), "]".repeat(16));
    let big = format!("description: hooks{}", " ".repeat(1024 * 1024));
    for (block, reason) in [
        ("hooks: {}\nmetadata: {x: 1, x: 2}", "duplicate"),
        (
            "hooks: {}\nmetadata: {1.0: first, 1e0: second}",
            "duplicate",
        ),
        ("Hooks: {}\nhooks: {}", "duplicate"),
        ("hooks: &empty {}\nmetadata: *empty", "anchor"),
        ("hooks: !!map {}", "tag"),
        ("hooks: {}\nmetadata: {\"<<\": {}}", "merge key"),
        (
            "hooks: {Stop: [{hooks: [{command: check, value: 1.0}]}]}",
            "float",
        ),
        (
            "hooks: {Stop: [{hooks: [{command: check, value: .inf}]}]}",
            "float",
        ),
        (
            "hooks: {Stop: [{matcher: all}]}",
            "must contain a hooks array",
        ),
        ("hooks: []", "hooks must be a JSON object"),
        ("hooks: [", "YAML"),
        ("hooks: {}\n...\nmetadata: second", "document"),
        (&deep, "nesting"),
        (&big, "byte limit"),
    ] {
        let entries = [file(path, &format!("---\n{block}\n---\n"))];
        let error = executable_parts(&entries, &EntryFiles::new(&entries))
            .unwrap_err()
            .to_string();
        assert!(error.contains(path) && error.contains(reason), "{error}");
    }
    let manifest = ".claude-plugin/plugin.json";
    let entries = [file(
        manifest,
        r#"{"commands":{"demo":{"content":"\uFEFF---\nHooks: {}\n---\nbody"}}}"#,
    )];
    let error = executable_parts(&entries, &EntryFiles::new(&entries))
        .unwrap_err()
        .to_string();
    assert!(error.contains(manifest), "{error}");
    assert!(
        error.contains("hooks in inline command content are not supported"),
        "{error}"
    );
}

#[test]
fn reports_the_file_for_a_bom_inside_hook_frontmatter() {
    let path = "skills/demo/SKILL.md";
    let entries = [file(
        path,
        "---\n\u{feff}hooks: {Stop: [{hooks: [{command: c}]}]}\n---\n",
    )];
    let error = executable_parts(&entries, &EntryFiles::new(&entries))
        .unwrap_err()
        .to_string();
    assert!(error.contains(path), "{error}");
    assert!(
        error.contains("byte order mark inside frontmatter is not supported"),
        "{error}"
    );
}

#[test]
fn markdown_in_a_bare_skill_keeps_its_path_and_runs_as_skill_frontmatter() {
    use knacksack_index::executable::PartSource;

    let hook = "---\nhooks: {Stop: [{hooks: [{command: c}]}]}\n---\n";
    for root in ["SKILL.md", "Skill.md", "skill.md"] {
        let entries = [
            file(root, hook),
            file("ref.md", hook),
            file("references/r.md", hook),
            file("agents/nested/reviewer.md", hook),
            file("docs/deep/guide.md", hook),
        ];
        let parts = discover(&entries);
        assert_eq!(parts.parts.len(), 5, "{root}");
        for entry in &entries {
            let id = format!("{}:stop:0:0", entry.path);
            let part = parts.parts.iter().find(|part| part.id == id).unwrap();
            assert_eq!(part.source, PartSource::SkillFrontmatterHook);
            assert_eq!(part.definition_path, entry.path);
        }
    }
}

#[test]
fn manifest_component_root_paths_cover_the_package() {
    use knacksack_index::executable::PartSource;

    let hook = "---\nhooks: {Stop: [{hooks: [{command: c}]}]}\n---\n";
    for (key, source) in [
        ("skills", PartSource::SkillFrontmatterHook),
        ("commands", PartSource::CommandFrontmatterHook),
        ("agents", PartSource::AgentFrontmatterHook),
    ] {
        for path in [".", "./", "./.", ".//", "././"] {
            let manifest = format!(r#"{{"{key}":"{path}"}}"#);
            let entries = [
                file(".claude-plugin/plugin.json", &manifest),
                file("SKILL.md", hook),
                file("references/deep/r.md", hook),
            ];
            let parts = discover(&entries);
            assert_eq!(parts.parts.len(), 2, "{manifest}");
            assert!(
                parts.parts.iter().all(|part| part.source == source),
                "{manifest}"
            );
        }
        for path in ["..", "../", "nested/../again"] {
            let manifest = format!(r#"{{"{key}":"{path}"}}"#);
            let entries = [file(".claude-plugin/plugin.json", &manifest)];
            let error = executable_parts(&entries, &EntryFiles::new(&entries))
                .unwrap_err()
                .to_string();
            assert!(error.contains("invalid component path"), "{error}");
        }
    }
}

#[test]
fn a_wrapped_mcp_loader_hashes_siblings_without_listing_them_as_servers() {
    let entries = |value| {
        [file(
            ".mcp.json",
            &format!(
                r#"{{"mcpServers":{{"listed":{{"command":"main"}}}},"other":{{"command":"{value}"}}}}"#
            ),
        )]
    };
    let base = discover(&entries("first"));
    let changed = discover(&entries("second"));
    assert_eq!(base.parts.len(), 1);
    assert_eq!(changed.parts.len(), 1);
    assert_eq!(base.parts[0].id, "listed");
    assert_eq!(changed.parts[0].id, "listed");
    assert_eq!(base.code_digest, changed.code_digest);
    assert_ne!(base.parts[0].digest, changed.parts[0].digest);
}

#[test]
fn hook_files_refuse_flat_events_next_to_wrapped_hooks_or_modules() {
    for text in [
        r#"{"modules":[],"Stop":[{"hooks":[{"command":"fixture"}]}]}"#,
        r#"{"hooks":{},"Stop":[{"hooks":[{"command":"fixture"}]}]}"#,
        r#"{"hooks":{},"Stop":[]}"#,
        r#"{"hooks":null,"modules":[]}"#,
        r#"{"modules":[],"extra":true}"#,
    ] {
        let entries = [file("hooks/hooks.json", text)];
        let error = executable_parts(&entries, &EntryFiles::new(&entries))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("hooks/hooks.json") && error.contains("hooks"),
            "{error}"
        );
    }
    assert!(
        discover(&[file(
            "hooks/hooks.json",
            r#"{"modules":[],"description":"Modules only"}"#
        )])
        .parts
        .is_empty()
    );
}

#[test]
fn hook_files_refuse_each_unknown_key() {
    for (text, key) in [
        (
            r#"{"hooks":{},"Stop":[{"type":"command","command":"fixture"}]}"#,
            "Stop",
        ),
        (
            r#"{"hooks":{},"Stop":{"type":"command","command":"fixture"}}"#,
            "Stop",
        ),
        (r#"{"modules":[],"unexpected":true}"#, "unexpected"),
        (
            r#"{"hooks":{},"$schema":"https://example.test/schema.json"}"#,
            "$schema",
        ),
    ] {
        let entries = [file("hooks/hooks.json", text)];
        let error = executable_parts(&entries, &EntryFiles::new(&entries))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(&format!("unexpected key {key:?} next to hooks")),
            "{error}"
        );
    }
}

#[test]
fn inline_server_maps_refuse_nested_wrappers() {
    for field in ["mcpServers", "lspServers"] {
        let manifest = format!(r#"{{"{field}":{{"{field}":{{"demo":{{"command":"fixture"}}}}}}}}"#);
        let entries = [file(".claude-plugin/plugin.json", &manifest)];
        let error = executable_parts(&entries, &EntryFiles::new(&entries))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(&format!("inline {field} must be a server map")),
            "{error}"
        );
    }
}

#[test]
fn skill_folders_and_manifest_skill_directories_include_nested_markdown() {
    use knacksack_index::executable::PartSource;

    let hook = "---\nhooks: {Stop: [{hooks: [{command: c}]}]}\n---\n";
    let entries = [
        file(".claude-plugin/plugin.json", r#"{"skills":["./other"]}"#),
        file("skills/demo/deep/nested/ref.md", hook),
        file("other/deep/nested/ref.md", hook),
        file("other-extra/deep/nested/ref.md", hook),
    ];
    let parts = discover(&entries);
    assert_eq!(parts.parts.len(), 2);
    for entry in &entries[1..3] {
        let id = format!("{}:stop:0:0", entry.path);
        let part = parts.parts.iter().find(|part| part.id == id).unwrap();
        assert_eq!(part.source, PartSource::SkillFrontmatterHook);
    }
}

#[test]
fn manifest_component_kind_can_make_an_agent_hook_runnable() {
    use knacksack_index::{
        Agent, ApprovalKind,
        executable::{PartSource, Runs, is_inert_update, runs},
    };

    for (manifest, path, expected) in [
        (
            r#"{"commands":{"demo":{"source":"./agents/demo.md"}}}"#,
            "agents/demo.md",
            PartSource::CommandFrontmatterHook,
        ),
        (
            r#"{"skills":["./agents/demo.md"]}"#,
            "agents/demo.md",
            PartSource::SkillFrontmatterHook,
        ),
        (
            r#"{"commands":["./Components"]}"#,
            "components/deep/demo.md",
            PartSource::CommandFrontmatterHook,
        ),
    ] {
        let entries = [
            file(".claude-plugin/plugin.json", manifest),
            file(path, "---\nhooks: {Stop: [{hooks: [{command: c}]}]}\n---\n"),
        ];
        let parts = discover(&entries);
        assert_eq!(parts.parts.len(), 1);
        assert_eq!(parts.parts[0].source, expected, "{manifest}");
        let persisted = PartSource::from_approval(ApprovalKind::Hook, &parts.parts[0].id);
        assert_eq!(runs(Agent::Claude, persisted), Runs::Yes);
        assert_ne!(runs(Agent::Codex, persisted), Runs::Yes);

        let before = [file(".claude-plugin/plugin.json", "{}"), entries[1].clone()];
        assert!(!is_inert_update(&before, &entries).unwrap(), "{manifest}");
    }
}

#[test]
fn refuses_component_symlinks_that_could_reclassify_an_agent_hook() {
    for (path, target, manifest) in [
        ("skills/demo/SKILL.md", "../../agents/demo.md", "{}"),
        ("commands/demo.md", "../agents/demo.md", "{}"),
        ("extras", "agents", r#"{"skills":["./extras/demo.md"]}"#),
    ] {
        let mut link = file(path, target);
        link.kind = EntryKind::Symlink;
        let entries = [
            link,
            file(".claude-plugin/plugin.json", manifest),
            file(
                "agents/demo.md",
                "---\nhooks: {Stop: [{hooks: [{command: c}]}]}\n---\n",
            ),
        ];
        let error = executable_parts(&entries, &EntryFiles::new(&entries))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(path) && error.contains("cannot copy plugin symlink"),
            "{error}"
        );
    }
}

#[test]
fn restricts_yaml_parsing_to_component_markdown() {
    for (path, content) in [
        ("README.md", "---\nhooks: ["),
        ("docs/guide.md", "---\ntitle: {{ site.name }} hooks\n---\n"),
    ] {
        let part = file(".mcp.json", r#"{"one":{"command":"mcp"}}"#);
        let before = [part.clone(), file(path, content)];
        let after = [part, file(path, &content.replace("hooks", "other hooks"))];
        assert_eq!(changed(&before, &after), ["one"]);
        for component in ["skills/x/SKILL.md", "skills/x/reference.md", "SKILL.md"] {
            let entries = [file(component, content)];
            let error = executable_parts(&entries, &EntryFiles::new(&entries))
                .unwrap_err()
                .to_string();
            assert!(
                error.contains(component) && error.contains("YAML"),
                "{error}"
            );
        }
    }
}

#[test]
fn null_frontmatter_hooks_are_empty() {
    for value in ["", "~", "''", "\"\""] {
        let entries = [file(
            "skills/demo/SKILL.md",
            &format!("---\nhooks: {value}\n---\n"),
        )];
        assert!(discover(&entries).parts.is_empty(), "{value:?}");
    }
}

#[test]
fn lsp_and_monitor_wrappers_reject_siblings_in_default_and_named_loaders() {
    for (path, field, text) in [
        (
            ".lsp.json",
            "lspServers",
            r#"{"lspServers":{},"other":{"command":"example"}}"#,
        ),
        (
            "monitors/monitors.json",
            "monitors",
            r#"{"monitors":[],"other":[]}"#,
        ),
    ] {
        for entries in [
            vec![file(path, text)],
            vec![
                file("loader.json", text),
                file(
                    ".claude-plugin/plugin.json",
                    &format!(r#"{{"{field}":"./loader.json"}}"#),
                ),
            ],
        ] {
            let error = executable_parts(&entries, &EntryFiles::new(&entries))
                .unwrap_err()
                .to_string();
            assert!(
                error.contains(&entries[0].path)
                    && error.contains(&format!("wrapper may only contain `{field}`")),
                "{error}"
            );
        }
    }
}

#[test]
fn generated_canonical_manifest_collides_with_long_s_manifest() {
    let mut entries = vec![file(".claude-plugin/plugin.jſon", "{}")];
    assert!(discover(&entries).parts.is_empty());
    entries.push(file(".claude-plugin/plugin.json", "{}"));
    let error = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap_err();
    assert_eq!(
        error.to_string(),
        "cannot read loader \".claude-plugin/plugin.json\": multiple loader paths differ only by case or Unicode form, or repeat"
    );
}

#[test]
fn executable_loaders_use_tree_spelling_and_reject_collisions() {
    let mut entries = sample().to_vec();
    entries[0].path = "Hooks/Hooks.JSON".into();
    assert_eq!(
        discover(&entries).parts[0].id,
        "Hooks/Hooks.JSON:session_start:0:0"
    );
    let original = sample();
    entries.push(original[0].clone());
    assert!(executable_parts(&entries, &EntryFiles::new(&entries)).is_err());
}

#[test]
fn executable_strict_json_rejects_invalid_numbers_and_duplicate_keys() {
    for invalid in [
        br#"{"k":{"x":1,"x":2}}"#.as_slice(),
        b"1.0",
        b"1e0",
        b"-0",
        b"9223372036854775808",
        b"-9223372036854775809",
    ] {
        assert!(read_json_strict(invalid).is_err(), "{invalid:?}");
    }
    assert!(read_json_strict(b"\xef\xbb\xbf{\"x\":-9223372036854775808}").is_ok());
}

#[test]
fn executable_symlinks_and_executable_files_always_count() {
    let before = sample();
    let mut after = before.clone();
    after[4].kind = EntryKind::Symlink;
    after[6].kind = EntryKind::Executable;
    assert_eq!(changed(&before, &after).len(), 4);
    let shared = discover(&after).shared;
    assert!(shared.contains(&after[4]));
    assert!(shared.contains(&after[6]));
}

#[test]
fn executable_canonical_json_uses_utf8_order_and_minimal_escapes() {
    let value = read_json_strict(r#"{"𐀀":"\n\t","～":"\"\\","z":-42}"#.as_bytes()).unwrap();
    assert_eq!(
        canonical_json(&value).unwrap(),
        r#"{"z":-42,"～":"\"\\","𐀀":"\u000a\u0009"}"#.as_bytes()
    );
}

#[test]
fn executable_unknown_manifest_fields_are_shared_remainders() {
    let before = sample();
    let mut after = before.clone();
    after[2] = file(
        ".codex-plugin/plugin.json",
        r#"{"name":"sample","version":"1","experimental":{"themes":{"dark":{}}}}"#,
    );
    assert_eq!(changed(&before, &after).len(), 4);
    assert_eq!(discover(&before).code_digest, discover(&after).code_digest);
}

#[derive(serde::Deserialize)]
struct Vector {
    name: String,
    base: Option<String>,
    #[serde(default)]
    remove: Vec<String>,
    entries: Vec<VectorEntry>,
    expected: Option<VectorDigests>,
    expect_error: Option<String>,
}

#[derive(serde::Deserialize)]
struct VectorEntry {
    path: String,
    kind: String,
    text: String,
}

#[derive(Debug, PartialEq, serde::Deserialize)]
struct VectorDigests {
    shared: Vec<String>,
    code: String,
    parts: std::collections::BTreeMap<String, VectorPart>,
    #[serde(default)]
    sources: std::collections::BTreeMap<String, String>,
}

#[derive(Debug, PartialEq, serde::Deserialize)]
struct VectorPart {
    path: String,
    digest: String,
}

#[test]
fn executable_parts_match_public_vectors() {
    use knacksack_index::checksum::Checksum;
    use std::collections::BTreeMap;

    let doc = include_str!("../../../docs/executable-parts.md");
    let mut previous = BTreeMap::<String, BTreeMap<String, Entry>>::new();
    for block in doc.split("```executable-parts-vector").skip(1) {
        let (json, _) = block
            .split_once("```")
            .expect("unclosed executable-parts vector");
        let vector: Vector = serde_json::from_str(json).unwrap();
        let mut entries = vector
            .base
            .map_or_else(BTreeMap::new, |base| previous[&base].clone());
        for path in vector.remove {
            entries.remove(&path);
        }
        for entry in vector.entries {
            let mut input = file(&entry.path, &entry.text);
            input.kind = match entry.kind.as_str() {
                "f" => EntryKind::File,
                "x" => EntryKind::Executable,
                "l" => EntryKind::Symlink,
                kind => panic!("unknown entry kind {kind}"),
            };
            entries.insert(entry.path, input);
        }
        let input: Vec<_> = entries.values().cloned().collect();
        let result = executable_parts(&input, &EntryFiles::new(&input));
        if let Some(expected) = vector.expect_error {
            let error = result.expect_err(&vector.name).to_string();
            assert!(error.contains(&expected), "{}: {error}", vector.name);
        } else {
            let actual = result.unwrap_or_else(|error| panic!("{}: {error}", vector.name));
            let expected = vector.expected.unwrap();
            let mut sources = BTreeMap::new();
            let digests = VectorDigests {
                shared: actual.shared.into_iter().map(|entry| entry.path).collect(),
                code: Checksum::from_digest(actual.code_digest).to_string(),
                parts: actual
                    .parts
                    .into_iter()
                    .map(|part| {
                        use knacksack_index::executable::PartSource;

                        let id = format!("{}:{}", part.kind.as_str(), part.id);
                        if !expected.sources.is_empty() {
                            let source = match part.source {
                                PartSource::AgentFrontmatterHook => Some("agent"),
                                PartSource::CommandFrontmatterHook => Some("command"),
                                PartSource::SkillFrontmatterHook => Some("skill"),
                                _ => None,
                            };
                            if let Some(source) = source {
                                sources.insert(id.clone(), source.to_owned());
                            }
                        }
                        (
                            id,
                            VectorPart {
                                path: part.definition_path,
                                digest: Checksum::from_digest(part.digest).to_string(),
                            },
                        )
                    })
                    .collect(),
                sources,
            };
            assert_eq!(digests, expected, "{}", vector.name);
        }
        previous.insert(vector.name, entries);
    }
    assert_eq!(previous.len(), 144);
}

#[test]
fn executable_followup_inert_paths_and_link_targets() {
    let before = sample().to_vec();
    for path in [
        "README.sh",
        "readme.py",
        "NOTICE.js",
        "requirements.txt",
        "vendor/ks.toml",
    ] {
        let mut after = before.clone();
        after.push(file(path, "code"));
        assert_eq!(changed(&before, &after).len(), 4, "{path}");
    }
    for path in ["LICENSE-MIT", "docs/LICENSE.txt", "README.md", "ks.toml"] {
        let mut after = before.clone();
        after.push(file(path, "inert"));
        assert!(changed(&before, &after).is_empty(), "{path}");
    }

    let mut before = before;
    for (path, target) in [("bin/run", "../docs"), ("bin/help", "../notes.txt")] {
        let mut link = file(path, target);
        link.kind = EntryKind::Symlink;
        before.push(link);
    }
    before.extend([file("docs/README.md", "read"), file("notes.txt", "read")]);
    for index in (before.len() - 2)..before.len() {
        let mut after = before.clone();
        after[index].bytes.push(b'!');
        assert_eq!(changed(&before, &after).len(), 4);
    }
}

#[test]
fn executable_followup_dual_mcp_definitions_are_one_part() {
    let mut before = sample().to_vec();
    before.push(file(".codex-mcp.json", r#"{"one":{"command":"codex"}}"#));
    for index in [1, before.len() - 1] {
        let mut after = before.clone();
        let text = std::str::from_utf8(&after[index].bytes).unwrap();
        let old = if index == 1 { "mcp\"" } else { "codex\"" };
        after[index].bytes = text.replace(old, "changed\"").into_bytes();
        assert_eq!(changed(&before, &after), ["one"]);
    }
}

#[test]
fn names_in_hashed_strings_make_inert_files_shared() {
    let mut before = sample().to_vec();
    before.extend([
        file("docs/NOTICE", "before"),
        file("docs/note.rst", "before"),
    ]);
    before[0] = file(
        "hooks/hooks.json",
        r#"{"hooks":{"SessionStart":[{"hooks":[{"command":"sh ./NoTiCe"}]}]}}"#,
    );
    before[2] = file(
        ".codex-plugin/plugin.json",
        r#"{"description":"README","future":{"env":["prefix-DOCS/NOTE.RST"]}}"#,
    );
    for path in ["docs/NOTICE", "docs/note.rst", "README"] {
        let mut after = before.clone();
        after
            .iter_mut()
            .find(|entry| entry.path == path)
            .unwrap()
            .bytes = b"after".to_vec();
        let expected = if path == "README" { 0 } else { 3 };
        assert_eq!(changed(&before, &after).len(), expected, "{path}");
    }
}

#[test]
fn singleton_mcp_digest_depends_on_loader_path() {
    let before = sample();
    let mut after = before.to_vec();
    after[1] = file(
        ".mcp.json",
        r#"{"mcpServers":{"two":{"url":"https://example.org"}}}"#,
    );
    after.push(file(
        ".codex-mcp.json",
        r#"{"mcpServers":{"one":{"command":"mcp"}}}"#,
    ));
    assert_eq!(changed(&before, &after), ["one"]);
}

#[test]
fn escaped_markdown_frontmatter_joins_shared_code() {
    let before = sample();
    let mut after = before.clone();
    after[5].bytes = b"---\n\"\\x68ooks\": {}\n---\nbody".to_vec();
    assert_eq!(changed(&before, &after).len(), 4);
    let before = after.clone();
    after[5].bytes.extend(b" body edit");
    assert!(changed(&before, &after).is_empty());
}

#[test]
fn inline_hook_wrapper_rejects_sibling_keys() {
    let entries = [file(
        ".claude-plugin/plugin.json",
        r#"{"hooks":{"hooks":{},"SessionStart":[{"hooks":[{"command":"echo test"}]}]}}"#,
    )];
    let error = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("inline hooks wrapper may only contain `hooks`")
    );
}

#[test]
fn frontmatter_opens_on_any_dashed_first_line() {
    let before = sample();
    for opener in ["---\u{feff}", "---yaml", "--- yaml", "----"] {
        let mut after = before.clone();
        after[5].bytes = format!("{opener}\nhooks: {{}}\n---\nbody").into_bytes();
        assert_eq!(changed(&before, &after).len(), 4, "{opener:?}");
    }
}

#[test]
fn frontmatter_keeps_raw_bytes_with_unicode_delimiters() {
    for separator in [
        "\n", "\r", "\r\n", "\u{b}", "\u{c}", "\u{85}", "\u{2028}", "\u{2029}",
    ] {
        let body = format!("---\u{a0}{separator}McpServers: {{}}{separator}  ---body");
        let mut entries = sample();
        entries[5].bytes = body.into_bytes();
        let parts = discover(&entries);
        let frontmatter = parts
            .shared
            .iter()
            .find(|entry| entry.path == entries[5].path)
            .unwrap();
        assert_eq!(
            frontmatter.bytes,
            format!("McpServers: {{}}{separator}").as_bytes()
        );
    }
}

#[test]
fn package_path_fold_uses_simple_mappings() {
    use knacksack_index::checksum::fold_package_path;
    assert_eq!(
        fold_package_path("ſ/ẞ/\u{345}/ς/ϐ/ϑ/ϕ/ϖ/ϰ/ϱ/ϵ/ẛ/ι/\u{1c80}/ﬅ"),
        "s/ß/ι/σ/β/θ/φ/π/κ/ρ/ε/ṡ/ι/в/ﬆ"
    );
    assert_ne!(fold_package_path("straße"), fold_package_path("strasse"));
}
