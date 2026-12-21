use knacksack_index::{
    checksum::{Entry, EntryKind},
    code::{Budget, CodeFindings, Finding, Reason, read_part, read_shell},
    executable::{EntryFiles, executable_parts},
};

fn shell(script: &str) -> CodeFindings {
    read_shell(script, "script.sh", 1, &mut Budget::default()).findings
}

fn names(items: &[Finding]) -> Vec<&str> {
    items.iter().map(|item| item.name.as_str()).collect()
}

fn hook(command: &str, files: &[(&str, &str)]) -> CodeFindings {
    let definition = serde_json::json!({
        "hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": command}]}]}
    });
    let mut entries = vec![Entry {
        path: "hooks/hooks.json".into(),
        kind: EntryKind::File,
        bytes: definition.to_string().into_bytes(),
    }];
    entries.extend(files.iter().map(|(path, text)| Entry {
        path: (*path).into(),
        kind: EntryKind::File,
        bytes: text.as_bytes().to_vec(),
    }));
    let parts = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
    read_part(&entries, &parts, &parts.parts[0])
}

#[test]
fn script_directory_sources_bind_functions_and_variables() {
    for (assignment, operand) in [
        (r#"_HOOK_DIR="${BASH_SOURCE[0]%/*}""#, "$_HOOK_DIR/lib.sh"),
        (r#"SCRIPT_DIR="$(dirname "$0")""#, "$SCRIPT_DIR/lib.sh"),
        (
            r#"BASE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"; SCRIPT_DIR=$BASE"#,
            "${SCRIPT_DIR}/lib.sh",
        ),
        (r#"SCRIPT_DIR="${BASH_SOURCE%/*}""#, "$SCRIPT_DIR/lib.sh"),
        ("", "$(dirname \"$0\")/lib.sh"),
        ("", "$CLAUDE_PLUGIN_ROOT/scripts/lib.sh"),
        ("", "${CLAUDE_PLUGIN_ROOT}/scripts/lib.sh"),
    ] {
        let got = hook(
            r#"bash "${CLAUDE_PLUGIN_ROOT}/scripts/entry.sh""#,
            &[
                (
                    "scripts/entry.sh",
                    &format!("{assignment}\nsource \"{operand}\"\nhelper\necho \"$FROMLIB\""),
                ),
                (
                    "scripts/lib.sh",
                    "FROMLIB=value\nhelper() { touch result; }",
                ),
            ],
        );
        assert!(
            got.files.read.iter().any(|path| path == "scripts/lib.sh"),
            "{operand}: {got:?}"
        );
        assert!(!names(&got.programs).contains(&"helper"), "{got:?}");
        assert!(got.env.is_empty(), "{got:?}");
        assert_eq!(names(&got.writes), ["result"]);
    }
}

#[test]
fn opaque_source_or_eval_keeps_unknown_programs_unfollowed() {
    // Review inputs s2-63 and s2-64 also require evidence of the opaque load.
    for (source, variable) in [
        (r#"eval "$(cat vars.sh)""#, "FROMEVAL"),
        (r#"source "$LIB""#, "FROMLIB"),
        ("source ./lib.sh", "FROMLIB"),
    ] {
        let got = hook(
            r#"bash "${CLAUDE_PLUGIN_ROOT}/scripts/entry.sh""#,
            &[(
                "scripts/entry.sh",
                &format!(
                    "{source}\nmaybe_function\necho \"${variable}\"\ncurl https://example.test"
                ),
            )],
        );
        assert!(!names(&got.programs).contains(&"maybe_function"), "{got:?}");
        assert!(names(&got.programs).contains(&"curl"));
        assert!(names(&got.env).contains(&variable));
        assert!(
            got.unfollowed
                .iter()
                .any(|item| item.line == 2 && item.reason == Reason::UnknownProgram)
        );
    }
}

#[test]
fn literal_alias_body_is_read_at_use() {
    // Review input s2-75.
    let got = shell("alias gs='git status'\ngs");
    assert_eq!(names(&got.programs), ["git"]);
    assert_eq!(got.programs[0].line, 2);
    let opaque = shell("alias gs=\"$BODY\"\ngs");
    assert!(opaque.programs.is_empty(), "{opaque:?}");
    assert!(!opaque.unfollowed.is_empty());
}
