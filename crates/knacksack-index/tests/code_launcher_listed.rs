mod common;

use common::{exe, findings, hook_command, mcp};

fn program_names(got: &knacksack_index::code::CodeFindings) -> Vec<&str> {
    got.programs.iter().map(|fact| fact.name.as_str()).collect()
}

#[test]
fn a_hook_that_runs_a_package_script_through_an_interpreter_lists_the_interpreter() {
    for (interpreter, script) in [
        ("python3", "hooks/ready.py"),
        ("python", "hooks/ready.py"),
        ("node", "hooks/refresh.js"),
        ("bash", "hooks/run.sh"),
        ("sh", "hooks/run.sh"),
        ("ruby", "hooks/run.rb"),
    ] {
        let got = findings(&hook_command(
            &format!(r#"{interpreter} "${{CLAUDE_PLUGIN_ROOT}}/{script}""#),
            vec![exe(script, "true")],
        ));
        assert_eq!(program_names(&got), [interpreter], "{interpreter}: {got:?}");
        assert_eq!(got.programs[0].file, "hooks/hooks.json");
        assert!(
            got.files.launch.iter().any(|fact| fact.name == interpreter),
            "{interpreter} stays launch evidence: {got:?}"
        );
    }
}

#[test]
fn an_mcp_server_started_through_an_interpreter_lists_the_interpreter() {
    for interpreter in ["python3", "node", "bash", "bun"] {
        let got = findings(&mcp(
            interpreter,
            &["./run.sh"],
            &[],
            vec![exe("run.sh", "true")],
        ));
        assert_eq!(program_names(&got), [interpreter], "{interpreter}: {got:?}");
        assert_eq!(got.programs[0].file, ".mcp.json");
    }
}

#[test]
fn an_interpreter_command_that_runs_inline_code_lists_the_interpreter_once() {
    let got = findings(&hook_command("sh -c 'ls'", vec![]));
    assert_eq!(program_names(&got), ["ls", "sh"]);
}

#[test]
fn a_direct_package_script_is_still_listed_once_as_its_package_path() {
    let got = findings(&hook_command(
        r#""${CLAUDE_PLUGIN_ROOT}/hooks/run.sh""#,
        vec![exe("hooks/run.sh", "true")],
    ));
    assert_eq!(program_names(&got), ["hooks/run.sh"]);
}
