mod common;

use common::{exe, file, findings, hook_command, mcp};
use knacksack_index::code::{Finding, PRELOAD_ENV, Reason};

#[test]
fn each_preload_variable_in_an_mcp_or_hook_environment_is_reported() {
    for &name in PRELOAD_ENV {
        let hooks = serde_json::json!({"hooks":{"SessionStart":[{"hooks":[{
            "type": "command", "command": "echo ready", "env": {(name): "loader"}
        }]}]}});
        let hook = [file("hooks/hooks.json", hooks.to_string())];
        let mcp = mcp("echo", &["ready"], &[(name, "loader")], vec![]);
        for entries in [&hook[..], &mcp[..]] {
            let got = findings(entries);
            assert!(
                got.unfollowed
                    .iter()
                    .any(|item| item.reason == Reason::LoadsCodeAtRunTime
                        && item.file == entries[0].path
                        && item.line == 1),
                "{name} in {}: {got:?}",
                entries[0].path
            );
        }
    }
}

#[test]
fn launch_interpreters_are_listed_and_stay_launch_evidence() {
    for interpreter in [
        "sh",
        "bash",
        "dash",
        "zsh",
        "ksh",
        "python",
        "python3",
        "node",
        "nodejs",
        "bun",
        "ruby",
        "perl",
        "php",
        "lua",
        "pwsh",
        "powershell",
    ] {
        let got = findings(&mcp(
            interpreter,
            &["./run.sh"],
            &[],
            vec![exe("run.sh", "true")],
        ));
        assert_eq!(
            got.programs,
            [Finding {
                name: interpreter.into(),
                file: ".mcp.json".into(),
                line: 1,
            }]
        );
        assert_eq!(got.files.launch[0].name, interpreter);
    }
    for (program, args) in [
        ("npx", &["pkg"][..]),
        ("uvx", &["pkg"][..]),
        ("uv", &["tool", "run", "pkg"][..]),
    ] {
        let got = findings(&mcp(program, args, &[], vec![]));
        assert!(!got.programs.is_empty());
        assert_eq!(got.programs[0].name, program);
    }
}

#[test]
fn a_package_launch_lists_its_root_variables_only_as_metadata() {
    let got = findings(&hook_command(
        r#""${CLAUDE_PLUGIN_ROOT}/hooks/run.sh" "$PLUGIN_ROOT/input" "$CLAUDE_PLUGIN_DATA/output""#,
        vec![exe("hooks/run.sh", "true")],
    ));
    assert_eq!(got.programs.len(), 1);
    assert_eq!(got.programs[0].name, "hooks/run.sh");
    assert!(got.unfollowed.is_empty(), "{got:?}");
    assert_eq!(
        got.env
            .iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>(),
        ["CLAUDE_PLUGIN_DATA"]
    );
    for name in [
        "hooks/run.sh",
        "CLAUDE_PLUGIN_ROOT",
        "PLUGIN_ROOT",
        "CLAUDE_PLUGIN_DATA",
    ] {
        assert!(
            got.files.launch.iter().any(|fact| fact.name == name),
            "{name}: {got:?}"
        );
    }
}

#[test]
fn a_shell_launcher_is_listed_and_stays_launch_evidence() {
    let got = findings(&hook_command(
        r#"sh "${PLUGIN_ROOT}/hooks/run.sh""#,
        vec![exe("hooks/run.sh", "true")],
    ));
    common::assert_only_launcher(&got, "sh", "hooks/hooks.json", 1);
    assert_eq!(got.files.read, ["hooks/run.sh"]);
    assert!(got.files.launch.iter().any(|fact| fact.name == "sh"));
}

#[test]
fn code_inside_a_launcher_still_counts() {
    let got = findings(&hook_command(
        "sh -c 'printenv PLUGIN_ROOT CLAUDE_PLUGIN_DATA; ls'",
        vec![],
    ));
    assert_eq!(
        got.programs
            .iter()
            .map(|fact| fact.name.as_str())
            .collect::<Vec<_>>(),
        ["ls", "printenv", "sh"]
    );
    let launcher = &got.programs[2];
    assert_eq!(
        (launcher.file.as_str(), launcher.line),
        ("hooks/hooks.json", 1)
    );
    assert_eq!(
        got.env
            .iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>(),
        ["CLAUDE_PLUGIN_DATA"]
    );
}
