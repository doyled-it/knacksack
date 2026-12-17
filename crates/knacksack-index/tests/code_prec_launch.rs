mod common;

use common::{effective_answer, exe, file, findings, hook_command, mcp};
use knacksack_index::code::{Answer, Question, Reason};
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
        assert_eq!(
            effective_answer(&got, Question::Network),
            Answer::NoSign,
            "{got:?}"
        );
        assert_eq!(
            effective_answer(&got, Question::Programs),
            Answer::Yes,
            "{got:?}"
        );
        assert!(got.unfollowed.is_empty(), "{got:?}");
    }
}

#[test]
fn follows_frontmatter_exec_form_through_rooted_interpreter_arguments() {
    for (program, path, source, expected) in [
        (
            "node",
            "scripts/status panel.js",
            "const status = 'ready';",
            Answer::NoSign,
        ),
        (
            "python3",
            "scripts/preview.py",
            "print('preview')",
            Answer::NoSign,
        ),
        (
            "sh",
            "scripts/connect.sh",
            "curl https://example.test",
            Answer::Yes,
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
        assert_eq!(
            effective_answer(&got, Question::Network),
            expected,
            "{got:?}"
        );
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
    assert_eq!(
        effective_answer(&relative, Question::Network),
        Answer::CannotTell
    );

    let shared = findings(&[
        hook(
            json!({"type": "command", "command": "node", "args": ["${CLAUDE_PLUGIN_ROOT}/status.js"]}),
        ),
        file("status.js", "const status = 'ready';"),
    ]);
    assert_eq!(shared.files.read, ["status.js"]);
    assert_eq!(
        effective_answer(&shared, Question::Network),
        Answer::CannotTell
    );

    let computed = findings(&[file(
        "skills/status/SKILL.md",
        "---\nhooks: {Stop: [{hooks: [{type: command, command: sh, args: ['-c', '${user_config.code}']}]}]}\n---\n",
    )]);
    assert_eq!(
        effective_answer(&computed, Question::Network),
        Answer::CannotTell
    );
}

#[test]
fn reads_the_shell_half_of_heredoc_polyglots() {
    for (path, marker, content, expected) in [
        (
            "hooks/greeting.cmd",
            "'CMDBLOCK'",
            "printf '%s\\n' 'ready'",
            [Answer::NoSign; 5],
        ),
        (
            "hooks/state.bat",
            "\"CMDBLOCK\"",
            "printf '%s\\n' 'ready' > status.txt",
            [
                Answer::NoSign,
                Answer::Yes,
                Answer::NoSign,
                Answer::NoSign,
                Answer::NoSign,
            ],
        ),
        (
            "hooks/project.cmd",
            "'CMDBLOCK'",
            "echo 'workspace loaded'",
            [Answer::NoSign; 5],
        ),
    ] {
        let launcher = format!("bash \"${{CLAUDE_PLUGIN_ROOT}}/{path}\"");
        let wrapper = format!(
            ": << {marker}\n@echo off\nREM $(curl https://example.test)\nexit /b 0\nCMDBLOCK\n{content}\n"
        );
        let got = findings(&hook_command(&launcher, vec![exe(path, wrapper)]));
        assert_eq!(got.files.read, [path]);
        assert_eq!(got.answers, expected, "{got:?}");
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
    assert_eq!(effective_answer(&direct, Question::Writes), Answer::Yes);
    assert_eq!(
        effective_answer(&direct, Question::Network),
        Answer::CannotTell
    );

    let unquoted = findings(&hook_command(
        "bash ${CLAUDE_PLUGIN_ROOT}/run.cmd",
        vec![exe(
            "run.cmd",
            ": << CMDBLOCK\n@echo off\n$(curl https://example.test)\nCMDBLOCK\ntrue\n",
        )],
    ));
    assert_eq!(
        effective_answer(&unquoted, Question::Network),
        Answer::CannotTell
    );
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
    assert_eq!(
        remote.answers,
        [
            Answer::Yes,
            Answer::NoSign,
            Answer::NoSign,
            Answer::NoSign,
            Answer::NoSign
        ]
    );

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
    assert_eq!(node.answers, [Answer::NoSign; 5]);

    let download = findings(&mcp("npx", &["-y", "pkg@latest"], &[], vec![]));
    assert_eq!(
        download.answers,
        [
            Answer::Yes,
            Answer::CannotTell,
            Answer::Yes,
            Answer::CannotTell,
            Answer::CannotTell
        ]
    );
    assert!(
        download
            .unfollowed
            .iter()
            .any(|item| item.reason == Reason::DownloadsAndRuns)
    );
    assert!(
        Question::ALL
            .into_iter()
            .all(|q| Reason::DownloadsAndRuns.affects(q))
    );
}
