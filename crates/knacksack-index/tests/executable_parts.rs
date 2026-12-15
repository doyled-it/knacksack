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
            let digests = VectorDigests {
                shared: actual.shared.into_iter().map(|entry| entry.path).collect(),
                code: Checksum::from_digest(actual.code_digest).to_string(),
                parts: actual
                    .parts
                    .into_iter()
                    .map(|part| {
                        (
                            format!("{}:{}", part.kind.as_str(), part.id),
                            VectorPart {
                                path: part.definition_path,
                                digest: Checksum::from_digest(part.digest).to_string(),
                            },
                        )
                    })
                    .collect(),
            };
            assert_eq!(digests, vector.expected.unwrap(), "{}", vector.name);
        }
        previous.insert(vector.name, entries);
    }
    assert_eq!(previous.len(), 100);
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
        after[5].bytes = format!("{opener}\nhooks: x\n---\nbody").into_bytes();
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
