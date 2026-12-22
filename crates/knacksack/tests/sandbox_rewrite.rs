#![cfg(target_os = "macos")]

use std::{
    fs,
    io::Write as _,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use knacksack::{
    agents::Agent,
    exec_support::write_executable,
    powers::{FsTable, PowerTable},
    test_support::rewrite_sandbox_fixture,
};
use serde_json::{Value, json};

fn launcher() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_ks"))
}

fn put(root: &Path, path: &str, content: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

fn read(root: &Path, path: &str) -> Value {
    serde_json::from_slice(&fs::read(root.join(path)).unwrap()).unwrap()
}

#[test]
fn generated_hook_runs_under_seatbelt_without_reparsing_argv() {
    let Some(real) = RealLaunch::new() else {
        return;
    };
    let root = real.root.path().canonicalize().unwrap();
    let plugin = root.join("plugin with spaces");
    let allowed = root.join("allowed");
    let denied = root.join("denied");
    fs::create_dir(&plugin).unwrap();
    fs::create_dir(&allowed).unwrap();
    fs::create_dir(&denied).unwrap();
    write_executable(
        &plugin.join("guard"),
        "#!/bin/sh\n[ \"$#\" = 1 ] || exit 91\nIFS= read -r input\nprintf '%s|%s' \"$1\" \"$input\"\nprintf yes > ../allowed/result || exit 92\nprintf no > ../denied/result && exit 93\nexit 17\n",
    );
    let expected = "a b\n'quote' $(literal) `literal` café";
    let direct = format!(
        "\"${{CLAUDE_PLUGIN_ROOT}}/guard\" '{}'",
        expected.replace('\'', "'\\''")
    );
    let shell = format!("{}; exit $?", direct);
    put(
        &plugin,
        "hooks/hooks.json",
        &json!({"hooks":{"PreToolUse":[{"hooks":[
            {"command":direct}, {"command":shell}
        ]}]}})
        .to_string(),
    );
    let table = PowerTable {
        fs: FsTable {
            read: Vec::new(),
            write: vec![allowed.to_str().unwrap().to_owned()],
        },
        exec: vec![plugin.join("guard").to_str().unwrap().to_owned()],
        ..PowerTable::default()
    };
    rewrite_sandbox_fixture(&plugin, launcher(), Agent::Claude, &table);
    let generated = read(&plugin, "hooks/hooks.json");
    for hook in generated["hooks"]["PreToolUse"][0]["hooks"]
        .as_array()
        .unwrap()
    {
        let command = hook["command"].as_str().unwrap();
        let mut child = Command::new("/bin/sh")
            .args(["-c", command])
            .env_clear()
            .env("HOME", &root)
            .env("PATH", "/bin:/usr/bin")
            .env("CLAUDE_PLUGIN_ROOT", &plugin)
            .env("KNACKSACK_STATE_DIR", root.join("state"))
            .env("KNACKSACK_CACHE_DIR", root.join("cache"))
            .current_dir(&plugin)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"hook input\n")
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert_eq!(
            output.status.code(),
            Some(17),
            "{command}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.stdout, format!("{expected}|hook input").as_bytes());
        assert_eq!(fs::read(allowed.join("result")).unwrap(), b"yes");
        assert!(!denied.join("result").exists());
    }
}

struct RealLaunch {
    root: tempfile::TempDir,
}

impl RealLaunch {
    fn new() -> Option<Self> {
        let status = Command::new("/usr/bin/sandbox-exec")
            .args(["-p", "(version 1)(allow default)", "/usr/bin/true"])
            .env_clear()
            .env("HOME", "/nonexistent")
            .current_dir("/tmp")
            .output();
        let reason = match status {
            Ok(output) if output.status.success() => None,
            Ok(output) => Some(String::from_utf8_lossy(&output.stderr).trim().to_owned()),
            Err(error) => Some(error.to_string()),
        };
        if let Some(reason) = reason {
            assert_ne!(
                std::env::var("KS_REQUIRE_SANDBOX").as_deref(),
                Ok("1"),
                "/usr/bin/sandbox-exec is required: {reason}"
            );
            eprintln!(
                "Skipping Seatbelt rewrite test because sandbox-exec is unavailable: {reason}"
            );
            return None;
        }
        Some(Self {
            root: tempfile::tempdir_in("/tmp").unwrap(),
        })
    }

    fn plugin(&self, name: &str) -> PathBuf {
        let plugin = self.root.path().canonicalize().unwrap().join(name);
        fs::create_dir(&plugin).unwrap();
        write_executable(
            &plugin.join("probe"),
            "#!/bin/sh\nIFS= read -r input\nprintf '[%s]\\n' \"$@\"\nprintf '%s\\n' \"$input\"\nexit 23\n",
        );
        plugin
    }

    fn wrap(&self, plugin: &Path, agent: Agent) {
        let table = PowerTable {
            exec: vec![plugin.join("probe").to_str().unwrap().to_owned()],
            ..PowerTable::default()
        };
        rewrite_sandbox_fixture(plugin, launcher(), agent, &table);
    }

    fn run(&self, plugin: &Path, program: &str, args: &[&str]) -> std::process::Output {
        let mut child = Command::new(program)
            .args(args)
            .env_clear()
            .env("HOME", self.root.path())
            .env("PATH", "/usr/bin:/bin")
            .env("CLAUDE_PLUGIN_ROOT", plugin)
            .env("PLUGIN_ROOT", plugin)
            .env("KNACKSACK_STATE_DIR", self.root.path().join("state"))
            .env("KNACKSACK_CACHE_DIR", self.root.path().join("cache"))
            .current_dir(plugin)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"hook input\n")
            .unwrap();
        child.wait_with_output().unwrap()
    }

    fn shell(&self, plugin: &Path, text: &str) -> std::process::Output {
        self.run(plugin, "/bin/sh", &["-c", &substitute(text, plugin)])
    }

    fn check(&self, output: &std::process::Output, expected: &[u8]) {
        assert_eq!(
            output.status.code(),
            Some(23),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.stdout, expected);
    }
}

fn substitute(text: &str, plugin: &Path) -> String {
    text.replace("${CLAUDE_PLUGIN_ROOT}", plugin.to_str().unwrap())
        .replace("${PLUGIN_ROOT}", plugin.to_str().unwrap())
}

#[test]
fn real_claude_hook_argv_matches_the_original_after_text_replacement() {
    let Some(real) = RealLaunch::new() else {
        return;
    };
    for folder in ["plain", "with space"] {
        let plugin = real.plugin(folder);
        let program = plugin.join("probe");
        let program = program.to_str().unwrap();
        let cases = [
            r#"'${CLAUDE_PLUGIN_ROOT}/probe' '${CLAUDE_PLUGIN_ROOT}/word' '${HOME}'"#.to_owned(),
            r#""${CLAUDE_PLUGIN_ROOT}/probe" "${CLAUDE_PLUGIN_ROOT}/word""#.to_owned(),
            format!("'{program}' ${{CLAUDE_PLUGIN_ROOT}}/word"),
            format!("'{program}' '${{CLAUDE_PLUGIN_ROOT}}/word'; exit $?"),
            format!(r#"'{program}' '$''{{CLAUDE_PLUGIN_ROOT}}'"#),
            format!(r#"'{program}' "\${{CLAUDE_PLUGIN_ROOT}}""#),
        ];
        let hooks: Vec<_> = cases
            .iter()
            .map(|command| json!({"command":command}))
            .collect();
        put(
            &plugin,
            "hooks/hooks.json",
            &json!({"hooks":{"PreToolUse":[{"hooks":hooks}]}}).to_string(),
        );
        real.wrap(&plugin, Agent::Claude);
        let generated = read(&plugin, "hooks/hooks.json");
        for (index, original) in cases.iter().enumerate() {
            let wrapped = generated["hooks"]["PreToolUse"][0]["hooks"][index]["command"]
                .as_str()
                .unwrap();
            let expected = real.shell(&plugin, original);
            let actual = real.shell(&plugin, wrapped);
            assert_eq!(expected.status.code(), Some(23));
            real.check(&actual, &expected.stdout);
        }
    }
}

#[test]
fn real_codex_hook_and_both_mcp_launch_forms_pass_arguments_and_stdio() {
    let Some(real) = RealLaunch::new() else {
        return;
    };
    for (agent, label) in [(Agent::Claude, "claude test"), (Agent::Codex, "codex test")] {
        let plugin = real.plugin(label);
        put(
            &plugin,
            ".mcp.json",
            r#"{"stdio":{"command":"${PLUGIN_ROOT}/probe","args":["two words","line\nend"]}}"#,
        );
        if agent == Agent::Codex {
            put(
                &plugin,
                "hooks/hooks.json",
                r#"{"hooks":{"PreToolUse":[{"hooks":[{"command":"\"${PLUGIN_ROOT}/probe\" 'two words'"}]}]}}"#,
            );
        }
        real.wrap(&plugin, agent);
        let document = read(&plugin, ".mcp.json");
        let server = &document["stdio"];
        let args: Vec<_> = server["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| substitute(value.as_str().unwrap(), &plugin))
            .collect();
        let args: Vec<_> = args.iter().map(String::as_str).collect();
        real.check(
            &real.run(&plugin, server["command"].as_str().unwrap(), &args),
            b"[two words]\n[line\nend]\nhook input\n",
        );
        if agent == Agent::Codex {
            let document = read(&plugin, "hooks/hooks.json");
            let command = document["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
                .as_str()
                .unwrap();
            real.check(&real.shell(&plugin, command), b"[two words]\nhook input\n");
        }
    }
}

#[test]
fn real_lsp_and_remote_header_helper_run_in_the_sandbox() {
    let Some(real) = RealLaunch::new() else {
        return;
    };
    let plugin = real.plugin("helpers test");
    put(
        &plugin,
        ".lsp.json",
        r#"{"lsp":{"command":"${CLAUDE_PLUGIN_ROOT}/probe","args":["--stdio"]}}"#,
    );
    put(
        &plugin,
        ".mcp.json",
        r#"{"remote":{"type":"http","url":"https://example.org","headersHelper":"\"${CLAUDE_PLUGIN_ROOT}/probe\" helper"}}"#,
    );
    real.wrap(&plugin, Agent::Claude);
    let lsp = read(&plugin, ".lsp.json");
    let server = &lsp["lsp"];
    let args: Vec<_> = server["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| substitute(value.as_str().unwrap(), &plugin))
        .collect();
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    real.check(
        &real.run(&plugin, server["command"].as_str().unwrap(), &args),
        b"[--stdio]\nhook input\n",
    );
    let remote = read(&plugin, ".mcp.json");
    real.check(
        &real.shell(&plugin, remote["remote"]["headersHelper"].as_str().unwrap()),
        b"[helper]\nhook input\n",
    );
}
