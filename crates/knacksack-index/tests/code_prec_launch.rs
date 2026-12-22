mod common;

use common::{exe, file, findings, hook_command, mcp};
use knacksack_index::code::Reason;
use serde_json::{Value, json};

fn hook(handler: Value) -> knacksack_index::checksum::Entry {
    let definition = json!({"hooks": {"Stop": [{"hooks": [handler]}]}});
    file("hooks/hooks.json", definition.to_string())
}

#[test]
fn reads_command_hook_arguments_without_shell_expansion() {
    for (command, args) in [
        ("echo", json!(["ok; curl https://example.test"])),
        ("printf", json!(["%s", "ready | wget https://example.test"])),
        ("true", json!(["ready && ssh example.test"])),
    ] {
        let got = findings(&[hook(
            json!({"type": "command", "command": command, "args": args}),
        )]);
        assert!(got.hosts.is_empty(), "{got:?}");
        assert!(!got.programs.is_empty(), "{got:?}");
        assert!(got.unfollowed.is_empty(), "{got:?}");
    }
}

#[test]
fn follows_frontmatter_exec_form_through_rooted_interpreter_arguments() {
    for (program, path, source, has_host) in [
        (
            "node",
            "scripts/status panel.js",
            "const status = 'ready';",
            false,
        ),
        ("python3", "scripts/preview.py", "print('preview')", false),
        (
            "sh",
            "scripts/connect.sh",
            "curl https://example.test",
            true,
        ),
    ] {
        let got = findings(&[
            file(
                "skills/status/SKILL.md",
                format!(
                    "---\nhooks: {{Stop: [{{hooks: [{{type: command, command: {program}, args: ['${{CLAUDE_PLUGIN_ROOT}}/{path}']}}]}}]}}\n---\n"
                ),
            ),
            file(path, source),
        ]);
        assert_eq!(got.files.read, [path]);
        assert_eq!(!got.hosts.is_empty(), has_host, "{got:?}");
        assert!(got.unfollowed.is_empty(), "{got:?}");
    }
}

#[test]
fn relative_exec_form_and_shell_fallback_keep_uncertainty() {
    let relative = findings(&[
        file(
            "skills/status/SKILL.md",
            "---\nhooks: {Stop: [{hooks: [{type: command, command: node, args: ['./scripts/status.js']}]}]}\n---\n",
        ),
        file("scripts/status.js", "const status = 'ready';"),
    ]);
    assert!(relative.files.read.is_empty(), "{relative:?}");
    common::assert_reported(&relative, common::Category::Network);

    let shared = findings(&[
        hook(
            json!({"type": "command", "command": "node", "args": ["${CLAUDE_PLUGIN_ROOT}/status.js"]}),
        ),
        file("status.js", "const status = 'ready';"),
    ]);
    assert_eq!(shared.files.read, ["status.js"]);
    common::assert_reported(&shared, common::Category::Network);

    let computed = findings(&[file(
        "skills/status/SKILL.md",
        "---\nhooks: {Stop: [{hooks: [{type: command, command: sh, args: ['-c', '${user_config.code}']}]}]}\n---\n",
    )]);
    common::assert_reported(&computed, common::Category::Network);
}

#[test]
fn reads_the_shell_half_of_heredoc_polyglots() {
    for (path, marker, content, has_write) in [
        (
            "hooks/greeting.cmd",
            "'CMDBLOCK'",
            "printf '%s\\n' 'ready'",
            false,
        ),
        (
            "hooks/state.bat",
            "\"CMDBLOCK\"",
            "printf '%s\\n' 'ready' > status.txt",
            true,
        ),
        (
            "hooks/project.cmd",
            "'CMDBLOCK'",
            "echo 'workspace loaded'",
            false,
        ),
    ] {
        let launcher = format!("bash \"${{CLAUDE_PLUGIN_ROOT}}/{path}\"");
        let wrapper = format!(
            ": << {marker}\n@echo off\nREM $(curl https://example.test)\nexit /b 0\nCMDBLOCK\n{content}\n"
        );
        let got = findings(&hook_command(&launcher, vec![exe(path, wrapper)]));
        assert_eq!(got.files.read, [path]);
        assert_eq!(!got.writes.is_empty(), has_write, "{got:?}");
        assert!(got.hosts.is_empty(), "{got:?}");
        assert_eq!(
            got.programs,
            [knacksack_index::code::Finding {
                name: "bash".into(),
                file: "hooks/hooks.json".into(),
                line: 1,
            }]
        );
        assert!(got.env.is_empty(), "{got:?}");
        assert!(got.reads.is_empty(), "{got:?}");
        assert!(got.unfollowed.is_empty(), "{got:?}");
    }
}

#[test]
fn retains_uncertainty_for_a_direct_polyglot_and_an_unquoted_heredoc() {
    let direct = findings(&hook_command(
        "${CLAUDE_PLUGIN_ROOT}/run.cmd",
        vec![exe(
            "run.cmd",
            ": << 'CMDBLOCK'\n@echo off\nexit /b 0\nCMDBLOCK\nmkdir state\n",
        )],
    ));
    assert_eq!(direct.files.read, ["run.cmd"]);
    assert_eq!(
        direct.files.skipped,
        [("run.cmd".into(), "Windows batch half not read".into())]
    );
    assert!(!direct.writes.is_empty());
    common::assert_reported(&direct, common::Category::Network);

    let unquoted = findings(&hook_command(
        "bash ${CLAUDE_PLUGIN_ROOT}/run.cmd",
        vec![exe(
            "run.cmd",
            ": << CMDBLOCK\n@echo off\n$(curl https://example.test)\nCMDBLOCK\ntrue\n",
        )],
    ));
    common::assert_reported(&unquoted, common::Category::Network);
    assert!(
        unquoted
            .unfollowed
            .iter()
            .any(|item| item.reason == Reason::FileNotRead)
    );
}

#[test]
fn existing_mcp_launch_facts_are_exact() {
    let remote = findings(&[file(
        ".mcp.json",
        r#"{"remote":{"url":"https://example.test/mcp"}}"#,
    )]);
    assert!(!remote.hosts.is_empty());
    assert!(remote.writes.is_empty());
    assert!(remote.programs.is_empty());
    assert!(remote.env.is_empty());
    assert!(remote.reads.is_empty());

    let node = findings(&mcp(
        "node",
        &["${CLAUDE_PLUGIN_ROOT}/server.js"],
        &[
            ("GITHUB_TOKEN", "value"),
            ("API_KEY", "value"),
            ("STRIPE_API_KEY", "value"),
            ("TFE_TOKEN", "value"),
        ],
        vec![file("server.js", "const status = 'ready';")],
    ));
    assert_eq!(node.files.read, ["server.js"]);
    common::assert_only_launcher(&node, "node", ".mcp.json", 1);

    let download = findings(&mcp("npx", &["-y", "pkg@latest"], &[], vec![]));
    assert!(!download.unfollowed.is_empty());
    assert!(!download.hosts.is_empty());
    assert!(!download.programs.is_empty());
    assert!(
        download
            .unfollowed
            .iter()
            .any(|item| item.reason == Reason::DownloadsAndRuns)
    );
}
