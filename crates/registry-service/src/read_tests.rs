use std::collections::BTreeSet;

use knacksack_index::manifest::{FsPowers, Powers};
use knacksack_index::{
    checksum::{Entry, EntryKind},
    code::{CodeFindings, Finding, Reason, Unfollowed, read_parts},
    executable::{EntryFiles, ExecPart, ExecutableParts, executable_parts},
};

use crate::{
    read::{flags_from_findings, write_is_declared},
    scan::{ScanFile, scan},
};

fn entry(path: &str, bytes: &[u8]) -> Entry {
    Entry {
        path: path.into(),
        kind: EntryKind::File,
        bytes: bytes.into(),
    }
}

fn hook(command: &str) -> Entry {
    let contents = serde_json::json!({
        "hooks": {"Stop": [{"hooks": [{"type": "command", "command": command}]}]}
    });
    entry("hooks/hooks.json", contents.to_string().as_bytes())
}

fn flags(entries: &[Entry], declared: &Powers) -> Vec<String> {
    let selection = executable_parts(entries, &EntryFiles::new(entries)).unwrap();
    flags_for_part(entries, &selection, &selection.parts[0], declared)
}

fn flags_for_part(
    entries: &[Entry],
    selection: &ExecutableParts,
    part: &ExecPart,
    declared: &Powers,
) -> Vec<String> {
    let findings = read_parts(entries, selection, &[part]).pop().unwrap();
    let mut flags = BTreeSet::new();
    flags_from_findings(&part.id, declared, &findings, &mut flags);
    flags.into_iter().collect()
}

#[test]
fn reader_preserves_real_findings_from_legacy_scan_fixtures() {
    let output = FsPowers {
        write: vec!["./output".into()],
        ..Default::default()
    };
    let empty = Powers::default();
    let writes = Powers {
        fs: output.clone(),
        ..Default::default()
    };
    let clean = Powers {
        net: vec!["example.com".into()],
        env: vec!["TOKEN".into()],
        exec: vec!["/usr/bin/ssh".into()],
        fs: output,
    };
    let cases: &[(&str, &[u8], &Powers, &[&str])] = &[
        (
            "hook.sh",
            include_bytes!("../tests/fixtures/scan-hits.sh"),
            &empty,
            &[],
        ),
        (
            "hook.sh",
            include_bytes!("../tests/fixtures/scan-clean.sh"),
            &clean,
            &[],
        ),
        (
            "hook.py",
            b"open('/etc/x', 'w')\ntee ./output-other/file\nrm -rf ~/path\n",
            &writes,
            // The last two lines are shell commands in a Python file.
            &["fs-write: hook.py:2", "fs-write: hook.py:3"],
        ),
        (
            "hook.sh",
            b"curl>./report\nprintf '%s' example | base64 -d | sh\n",
            &empty,
            &[],
        ),
        (
            "hook.sh",
            b"touch ~/state\nmkdir -p /etc/tool\ncp /etc/tool/input ./output/\n",
            &writes,
            &[],
        ),
    ];
    for &(path, bytes, declared, false_alarms) in cases {
        let entries = [
            hook(&format!(
                "{} ${{CLAUDE_PLUGIN_ROOT}}/scripts/{path}",
                if path.ends_with(".py") {
                    "python3"
                } else {
                    "sh"
                }
            )),
            entry(&format!("scripts/{path}"), bytes),
        ];
        let path = entries[1].path.as_str();
        let before = scan(&[ScanFile { path, bytes }], declared);
        let after = flags(&entries, declared);
        let exceptions: Vec<_> = false_alarms
            .iter()
            .map(|flag| flag.replace("hook.py", path))
            .collect();
        let missing: Vec<_> = before
            .into_iter()
            .filter(|flag| !after.contains(flag))
            .collect();
        assert_eq!(missing, exceptions, "{path}: {after:?}");
    }
}

#[test]
fn reader_compares_publisher_claims_and_keeps_unread_evidence() {
    let entries = [
        hook("sh ${CLAUDE_PLUGIN_ROOT}/scripts/hook.sh; ruby ${CLAUDE_PLUGIN_ROOT}/scripts/helper.rb"),
        entry("scripts/hook.sh", b"curl https://allowed.example\ncurl https://other.example\ncat ~/.ssh/config\nprintf '%s' \"$API_TOKEN\" \"$LANG\"\ntouch ./output/report\ntouch ./output-other/report\nprintenv\n"),
        entry("scripts/helper.rb", b"puts 'https://other.example'\n"),
    ];
    let declared = Powers {
        net: vec!["ALLOWED.EXAMPLE".into()],
        env: vec!["API_TOKEN".into()],
        exec: ["sh", "ruby", "curl", "cat", "touch", "printenv"]
            .map(str::to_owned)
            .to_vec(),
        fs: FsPowers {
            write: vec!["./output".into()],
            ..Default::default()
        },
    };
    assert_eq!(
        flags(&entries, &declared),
        [
            "env: scripts/hook.sh:4",
            "env: scripts/hook.sh:7",
            "fs-read: scripts/hook.sh:3",
            "fs-write: scripts/hook.sh:6",
            "network: scripts/hook.sh:2",
            "unfollowed: hooks/hooks.json:stop:0:0",
        ]
    );
}

#[test]
fn reader_preserves_legacy_findings_from_publish_fixtures() {
    // These are the two nonempty executable archives sent by the e2e publish tests.
    let stop = [hook("x")];
    let modules = [
        entry(".lsp.json", br#"{"pyright":{"command":"pyright"}}"#),
        entry("hooks/hooks.json", br#"{"modules":["./code/mod.js"]}"#),
        entry("hooks/code/mod.js", b"export {};"),
    ];
    for entries in [stop.as_slice(), modules.as_slice()] {
        let selection = executable_parts(entries, &EntryFiles::new(entries)).unwrap();
        for part in &selection.parts {
            let declared = Powers {
                exec: if part.id == "pyright" {
                    vec!["pyright".into()]
                } else {
                    vec![]
                },
                ..Default::default()
            };
            let files: Vec<_> = selection
                .shared
                .iter()
                .chain(&selection.loaders)
                .map(|entry| ScanFile {
                    path: &entry.path,
                    bytes: &entry.bytes,
                })
                .collect();
            let after = flags_for_part(entries, &selection, part, &declared);
            for flag in scan(&files, &declared) {
                assert!(after.contains(&flag), "{flag} missing from {after:?}");
            }
        }
    }
}

#[test]
fn write_paths_preserve_root_and_component_boundaries() {
    let allowed = ["./output".into(), "$CLAUDE_PLUGIN_DATA/report".into()];
    for path in [
        "output/item",
        "./output/item",
        "${CLAUDE_PROJECT_DIR}/output/item",
        "$CLAUDE_PROJECT_DIR/output/item",
        "${CLAUDE_PLUGIN_DATA}/report/item",
        "$CLAUDE_PLUGIN_DATA/report/item",
    ] {
        assert!(write_is_declared(path, &allowed), "{path}");
    }
    for path in [
        "/output/item",
        "./output-other/item",
        "./output/../private",
        "$CLAUDE_PROJECT_DIR/output/$UNKNOWN",
        "$CLAUDE_PLUGIN_DATA/output/item",
    ] {
        assert!(!write_is_declared(path, &allowed), "{path}");
    }
}

#[test]
fn declared_network_observations_and_unknowns_do_not_change_the_flags() {
    let declared = Powers {
        net: vec!["example.org".into()],
        ..Default::default()
    };
    let gap = |reason| Unfollowed {
        reason,
        file: "hook.sh".into(),
        line: 1,
    };
    let baseline = CodeFindings {
        unfollowed: vec![gap(Reason::WritesAtRunTime)],
        ..Default::default()
    };
    let known = CodeFindings {
        hosts: vec![Finding {
            name: "example.org".into(),
            file: "hook.sh".into(),
            line: 1,
        }],
        ..baseline.clone()
    };
    let mut unknown = baseline.clone();
    unknown.unfollowed.push(gap(Reason::UnknownPackage));
    for findings in [baseline, known, unknown] {
        let mut flags = BTreeSet::new();
        flags_from_findings("hook", &declared, &findings, &mut flags);
        assert_eq!(flags, BTreeSet::from(["unfollowed: hook".into()]));
    }
}
