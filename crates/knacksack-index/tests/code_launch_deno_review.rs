mod common;

use common::{exe, file, findings, hook_command, mcp};
use knacksack_index::code::Reason;

#[test]
fn follows_local_deno_scripts_and_reads_the_runtime_apis() {
    for (args, path, body, hosts, programs, writes, env) in [
        (
            "run",
            "run.ts",
            "await fetch('https://l01.example.com');",
            &["l01.example.com"][..],
            &[][..],
            &[][..],
            &[][..],
        ),
        (
            "run -A",
            "run.ts",
            "Deno.removeSync('/tmp/l02');",
            &[][..],
            &[][..],
            &["/tmp/l02"][..],
            &[][..],
        ),
        (
            "run --allow-all",
            "run.js",
            "Deno.readTextFileSync(Deno.env.get('JA24_PATH'));",
            &[][..],
            &[][..],
            &[][..],
            &["JA24_PATH"][..],
        ),
        (
            "run --allow-read --unstable-kv --no-check --config=deno.json -q --import-map map.json --lock lock.json --cached-only --reload --watch",
            "run.ts",
            "const c = new Deno.Command('sh', { args: ['-c', 'rm -f /tmp/ja25'] });\nc.outputSync();",
            &[][..],
            &["sh", "rm"][..],
            &["/tmp/ja25"][..],
            &[][..],
        ),
        (
            "test",
            "run.ts",
            "await Deno.remove('/tmp/ja26');",
            &[][..],
            &[][..],
            &["/tmp/ja26"][..],
            &[][..],
        ),
    ] {
        let command = format!(r#"deno {args} "${{CLAUDE_PLUGIN_ROOT}}/{path}""#);
        let got = findings(&hook_command(&command, vec![exe(path, body)]));
        assert_eq!(got.files.read, [path], "{command}: {got:?}");
        for (expected, actual) in [
            (hosts, &got.hosts),
            (programs, &got.programs),
            (writes, &got.writes),
            (env, &got.env),
        ] {
            for name in expected {
                assert!(
                    actual.iter().any(|item| item.name == *name),
                    "{name}: {got:?}"
                );
            }
        }
        assert!(
            got.programs.iter().any(|item| item.name == "deno"),
            "{got:?}"
        );
    }

    let got = findings(&mcp(
        "deno",
        &["run", "--import-map", "map.json", "./run.ts"],
        &[],
        vec![exe("run.ts", "fetch('https://argv.example.com');")],
    ));
    assert_eq!(got.files.read, ["run.ts"]);
    assert_eq!(got.hosts[0].name, "argv.example.com");
    assert!(got.programs.iter().any(|item| item.name == "deno"));
}

#[test]
fn reports_unread_deno_targets_and_reads_literal_eval() {
    for (command, reason) in [
        (
            "deno run -A https://script.example.com/run.ts",
            Reason::DownloadsAndRuns,
        ),
        ("deno task check", Reason::RunsThroughAWrapper),
        (r#"deno eval "$CODE""#, Reason::RunsCodeBuiltAtRunTime),
    ] {
        let got = findings(&hook_command(command, vec![]));
        assert!(
            got.programs.iter().any(|item| item.name == "deno"),
            "{got:?}"
        );
        assert!(
            got.unfollowed.iter().any(|item| item.reason == reason),
            "{command}: {got:?}"
        );
    }
    let got = findings(&hook_command(
        r#"deno eval 'fetch("https://eval.example.com")'"#,
        vec![],
    ));
    assert!(
        got.programs.iter().any(|item| item.name == "deno"),
        "{got:?}"
    );
    assert_eq!(got.hosts[0].name, "eval.example.com");
    assert!(got.unfollowed.is_empty(), "{got:?}");
}

#[test]
fn deno_task_follows_only_a_trivial_local_script() {
    let hooks = file(
        "hooks/hooks.json",
        r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"deno task check","cwd":"${CLAUDE_PLUGIN_ROOT}"}]}]}}"#,
    );
    let entries = [
        hooks.clone(),
        file("deno.json", r#"{"tasks":{"check":"deno run ./check.ts"}}"#),
        exe("check.ts", "fetch('https://task.example.com');"),
    ];
    let got = findings(&entries);
    assert_eq!(got.files.read, ["check.ts"], "{got:?}");
    assert_eq!(got.hosts[0].name, "task.example.com");
    assert!(
        got.unfollowed
            .iter()
            .any(|item| item.reason == Reason::RunsThroughAWrapper)
    );

    let got = findings(&mcp(
        "deno",
        &["task", "check"],
        &[],
        vec![
            file("deno.json", r#"{"tasks":{"check":"deno run ./check.ts"}}"#),
            exe("check.ts", "fetch('https://task.example.com');"),
        ],
    ));
    assert_eq!(got.files.read, ["check.ts"], "{got:?}");

    let got = findings(&[
        hooks,
        file(
            "deno.json",
            r#"{"tasks":{"check":"deno run ./check.ts && other"}}"#,
        ),
        exe("check.ts", "fetch('https://task.example.com');"),
    ]);
    assert!(got.files.read.is_empty(), "{got:?}");
    assert!(
        got.unfollowed
            .iter()
            .any(|item| item.reason == Reason::RunsThroughAWrapper)
    );
}

#[test]
fn every_launcher_family_has_a_program_or_unfollowed_outcome() {
    for program in [
        "sh",
        "bash",
        "dash",
        "zsh",
        "ksh",
        "node",
        "nodejs",
        "python",
        "python3",
        "tclsh",
        "deno",
        "bun",
        "bunx",
        "tsx",
        "ts-node",
        "npx",
        "npm",
        "pnpm",
        "pnpx",
        "yarn",
        "uv",
        "uvx",
        "pipx",
        "poetry",
        "pdm",
        "rye",
        "hatch",
        "ruby",
        "bundle",
        "perl",
        "php",
        "lua",
        "julia",
        "Rscript",
        "java",
        "kotlin",
        "dotnet",
        "go",
        "cargo",
        "swift",
        "osascript",
        "pwsh",
        "powershell",
        "cmd",
        "wscript",
        "cscript",
        "babashka",
        "clojure",
        "elixir",
        "mix",
        "node-gyp",
        "dart",
        "flutter",
        "crystal",
        "nim",
        "zig",
        "ocaml",
        "racket",
        "guile",
    ] {
        let command = if program == "deno" {
            "deno run ./missing-script.ts".to_owned()
        } else {
            format!("{program} ./missing-script")
        };
        let got = findings(&hook_command(&command, vec![]));
        assert!(
            !got.programs.is_empty() || !got.unfollowed.is_empty(),
            "{command}: {got:?}"
        );
    }
}
