use super::*;
use crate::{agents::PartId, powers::PowerTable};
use std::collections::BTreeMap;

const TABLE: &str = "eyJmcyI6eyJyZWFkIjpbXSwid3JpdGUiOltdfSwibmV0IjpbXSwiZW52IjpbXSwiZXhlYyI6W119";

fn rewrite(dir: &Path, agent: Agent) {
    let parts = parts::parse(dir).unwrap();
    let tables: BTreeMap<PartId, PowerTable> = parts
        .for_agent(agent)
        .filter(|part| part.id != "plain")
        .map(|part| (part.clone(), PowerTable::default()))
        .collect();
    SandboxRewrite {
        launcher: Path::new("/example/bin/ks"),
        tables: &tables,
        agent,
        codex_root: (agent == Agent::Codex).then(|| Path::new("/example/plugin cache")),
    }
    .rewrite(dir, &parts)
    .unwrap();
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
fn rewrites_declared_commands_in_hook_and_mcp_loaders() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    put(
        dir,
        ".claude-plugin/plugin.json",
        r#"{
        "name":"demo",
        "hooks":{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"/bin/echo","args":["a b","'quote'"]}]}]}},
        "mcpServers":{"inline":{"command":"/bin/cat","args":[],"env":{"KEEP":"a b"}}}
    }"#,
    );
    put(
        dir,
        "hooks/hooks.json",
        r#"{"hooks":{"PreToolUse":[{"hooks":[
        {"type":"command","command":"\"${CLAUDE_PLUGIN_ROOT}/guard\" 'a b'"},
        {"type":"http","url":"https://example.org/hook"},
        {"type":"prompt","prompt":"check"}
    ]}]}}"#,
    );
    put(
        dir,
        ".mcp.json",
        r#"{"mcpServers":{
        "stdio":{"command":"node","args":["${CLAUDE_PLUGIN_ROOT}/server.js"]},
        "plain":{"command":"node"},
        "remote":{"type":"http","url":"https://example.org/mcp","command":"unused"}
    }}"#,
    );
    rewrite(dir, Agent::Claude);
    let external = read(dir, "hooks/hooks.json");
    assert_eq!(
        external["hooks"]["PreToolUse"][0]["hooks"],
        json!([
            {"type":"command","command":format!("'/example/bin/ks' exec --powers {TABLE} --part 'hooks/hooks.json:pre_tool_use:0:0' --blocking -- \"${{CLAUDE_PLUGIN_ROOT}}\"'/guard' 'a b'")},
            {"type":"http","url":"https://example.org/hook"},
            {"type":"prompt","prompt":"check"}
        ])
    );
    let inline = read(dir, ".claude-plugin/plugin.json");
    assert_eq!(
        inline["hooks"]["hooks"]["Stop"][0]["hooks"][0],
        json!({
            "type":"command","command":"/example/bin/ks",
            "args":["exec","--powers",TABLE,"--part",".claude-plugin/plugin.json:stop:0:0","--blocking","--","/bin/echo","a b","'quote'"]
        })
    );
    assert_eq!(
        inline["mcpServers"]["inline"],
        json!({
            "command":"/example/bin/ks","args":["exec","--powers",TABLE,"--part","inline","--plugin-dir","${CLAUDE_PLUGIN_ROOT}","--","/bin/cat"],
            "env":{"KEEP":"a b"}
        })
    );
    let servers = read(dir, ".mcp.json");
    assert_eq!(
        servers["mcpServers"]["stdio"]["args"],
        json!([
            "exec",
            "--powers",
            TABLE,
            "--part",
            "stdio",
            "--plugin-dir",
            "${CLAUDE_PLUGIN_ROOT}",
            "--",
            "node",
            "${CLAUDE_PLUGIN_ROOT}/server.js"
        ])
    );
    assert_eq!(servers["mcpServers"]["plain"], json!({"command":"node"}));
    assert_eq!(
        servers["mcpServers"]["remote"],
        json!({
            "type":"http","url":"https://example.org/mcp","command":"unused"
        })
    );
}

#[test]
fn rewrites_markdown_hooks_and_preserves_body() {
    let root = tempfile::tempdir().unwrap();
    for path in [
        "skills/demo/SKILL.md",
        "commands/demo.md",
        "agents/named.md",
    ] {
        let dir = root.path().join(path.replace('/', "-"));
        put(
            &dir,
            ".claude-plugin/plugin.json",
            r#"{"name":"demo","commands":["./agents/named.md"]}"#,
        );
        put(
            &dir,
            path,
            "---\nname: demo\ndescription: Example\nhooks: {Stop: [{hooks: [{command: '/bin/echo café'}]}]}\n---\n",
        );
        let file = dir.join(path);
        use std::io::Write as _;
        OpenOptions::new()
            .append(true)
            .open(&file)
            .unwrap()
            .write_all(b"body\xff\n")
            .unwrap();
        rewrite(&dir, Agent::Claude);
        let bytes = fs::read(&file).unwrap();
        assert!(bytes.ends_with(b"---\nbody\xff\n"));
        assert!(String::from_utf8_lossy(&bytes).contains(&format!(
            "'/example/bin/ks' exec --powers {TABLE} --part '{path}:stop:0:0' --blocking -- '/bin/echo' 'café'"
        )));
    }
}

#[test]
fn codex_rewrites_only_supported_hooks_and_expands_before_encoding() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    put(
        dir,
        "hooks/hooks.json",
        r#"{"hooks":{
        "PreToolUse":[{"hooks":[{"command":"\"${PLUGIN_ROOT}/guard\" && printf '%s' \"${CLAUDE_PLUGIN_ROOT}\""}]}],
        "TaskCompleted":[{"hooks":[{"command":"/bin/cat"}]}]
    }}"#,
    );
    rewrite(dir, Agent::Codex);
    let actual = read(dir, "hooks/hooks.json");
    let command = actual["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap();
    let prefix = format!(
        "'/example/bin/ks' exec --powers {TABLE} --part 'hooks/hooks.json:pre_tool_use:0:0' --blocking --plugin-dir '/example/plugin cache' --command-b64 "
    );
    let encoded = command.strip_prefix(&prefix).unwrap();
    use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
    assert_eq!(
        URL_SAFE_NO_PAD.decode(encoded).unwrap(),
        b"\"/example/plugin cache/guard\" && printf '%s' \"/example/plugin cache\""
    );
    assert_eq!(
        actual["hooks"]["TaskCompleted"][0]["hooks"][0]["command"],
        "/bin/cat"
    );
}

#[test]
fn blocking_matches_the_event_contract_for_both_agents() {
    let cases = [
        ("PreModelRequest", false, Some(false)),
        ("PostModelRequest", false, Some(false)),
        ("PreToolUse", true, Some(true)),
        ("PermissionRequest", false, Some(true)),
        ("PostToolUse", false, Some(true)),
        ("PostToolUseFailure", false, None),
        ("PostToolBatch", true, None),
        ("PermissionDenied", false, None),
        ("PreCompact", true, Some(false)),
        ("PostCompact", false, Some(false)),
        ("SessionStart", false, Some(false)),
        ("SessionEnd", false, Some(false)),
        ("UserPromptSubmit", true, Some(true)),
        ("UserPromptExpansion", true, None),
        ("PreSkillShellCommand", true, None),
        ("SubagentStart", false, Some(false)),
        ("SubagentStop", true, Some(true)),
        ("Stop", true, Some(true)),
        ("StopFailure", false, None),
        ("Interrupt", false, Some(false)),
        ("WorktreeCreate", true, None),
        ("WorktreeRemove", true, None),
        ("PreModelSwitch", true, None),
        ("PostModelSwitch", false, None),
        ("TaskCreated", true, None),
        ("TaskCompleted", true, None),
        ("TeammateIdle", true, None),
        ("ConfigChange", true, None),
        ("Setup", false, None),
        ("CwdChanged", false, None),
        ("DirectoryAdded", false, None),
        ("FileChanged", false, None),
        ("InstructionsLoaded", false, None),
        ("MessageDisplay", false, None),
        ("Notification", false, None),
        ("Elicitation", true, None),
        ("ElicitationResult", true, None),
    ];
    assert_eq!(
        cases.iter().filter(|case| case.2.is_some()).count(),
        crate::agents::types::CODEX_HOOK_EVENTS.len()
    );
    for agent in [Agent::Claude, Agent::Codex] {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let hooks: serde_json::Map<_, _> = cases
            .iter()
            .map(|(event, _, _)| {
                (
                    (*event).to_owned(),
                    json!([{"hooks":[{"command":"/bin/cat"}]}]),
                )
            })
            .collect();
        put(dir, "hooks/hooks.json", &json!({"hooks":hooks}).to_string());
        rewrite(dir, agent);
        let generated = read(dir, "hooks/hooks.json");
        for (event, claude, codex) in cases {
            let expected = match agent {
                Agent::Claude => Some(claude),
                Agent::Codex => codex,
            };
            let command = generated["hooks"][event][0]["hooks"][0]["command"]
                .as_str()
                .unwrap();
            assert_eq!(
                command.starts_with("'/example/bin/ks' exec "),
                expected.is_some(),
                "{agent:?} {event}"
            );
            assert_eq!(
                command.contains(" --blocking "),
                expected.unwrap_or(false),
                "{agent:?} {event}"
            );
        }
    }
}

#[test]
fn codex_serializes_exec_form_hooks_as_native_shell_commands() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    put(
        dir,
        "hooks/hooks.json",
        r#"{"hooks":{"Stop":[{"hooks":[{
        "command":"${PLUGIN_ROOT}/guard","args":["line\nbreak","don't","$(literal)","`literal`","café"]
    }]}]}}"#,
    );
    rewrite(dir, Agent::Codex);
    let actual = read(dir, "hooks/hooks.json");
    assert_eq!(
        actual["hooks"]["Stop"][0]["hooks"][0],
        json!({
            "command": format!("'/example/bin/ks' exec --powers {TABLE} --part 'hooks/hooks.json:stop:0:0' --blocking --plugin-dir '/example/plugin cache' -- '/example/plugin cache/guard' 'line\nbreak' 'don'\\''t' '$(literal)' '`literal`' 'café'")
        })
    );
}

#[cfg(target_os = "macos")]
#[test]
fn generated_hook_runs_under_seatbelt_without_reparsing_argv() {
    use crate::{exec_support::write_executable, powers::FsTable};
    use std::{
        io::Write as _,
        process::{Command, Stdio},
    };

    if !Path::new("/usr/bin/sandbox-exec").is_file() {
        assert_ne!(std::env::var("KS_REQUIRE_SANDBOX").as_deref(), Ok("1"));
        return;
    }
    let exe = std::env::current_exe().unwrap();
    let launcher = exe.parent().unwrap().parent().unwrap().join("ks");
    if !launcher.is_file() {
        assert_ne!(
            std::env::var("KS_REQUIRE_SANDBOX").as_deref(),
            Ok("1"),
            "build ks before running this test"
        );
        return;
    }
    let scratch = tempfile::tempdir_in("/tmp").unwrap();
    let root = scratch.path().canonicalize().unwrap();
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
    let parts = parts::parse(&plugin).unwrap();
    let table = PowerTable {
        fs: FsTable {
            read: Vec::new(),
            write: vec![allowed.to_str().unwrap().to_owned()],
        },
        exec: vec![plugin.join("guard").to_str().unwrap().to_owned()],
        ..PowerTable::default()
    };
    let tables = parts
        .hooks
        .iter()
        .cloned()
        .map(|hook| (hook, table.clone()))
        .collect();
    SandboxRewrite {
        launcher: &launcher,
        tables: &tables,
        agent: Agent::Claude,
        codex_root: None,
    }
    .rewrite(&plugin, &parts)
    .unwrap();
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

#[test]
fn claude_powershell_hooks_keep_their_interpreter() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    put(
        dir,
        "hooks/hooks.json",
        r#"{"hooks":{"Stop":[{"hooks":[{
        "type":"command","shell":"powershell","command":"Write-Output \"${CLAUDE_PLUGIN_ROOT}/café\""
    }]}]}}"#,
    );
    rewrite(dir, Agent::Claude);
    let actual = read(dir, "hooks/hooks.json");
    let hook = &actual["hooks"]["Stop"][0]["hooks"][0];
    assert_eq!(hook["command"], "/example/bin/ks");
    let args = hook["args"].as_array().unwrap();
    assert_eq!(
        &args[..11],
        json!([
            "exec",
            "--powers",
            TABLE,
            "--part",
            "hooks/hooks.json:stop:0:0",
            "--blocking",
            "--",
            "pwsh",
            "-NoProfile",
            "-NonInteractive",
            "-EncodedCommand"
        ])
        .as_array()
        .unwrap()
    );
    let bytes = STANDARD.decode(args[11].as_str().unwrap()).unwrap();
    let command = String::from_utf16(
        &bytes
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .collect::<Vec<_>>(),
    )
    .unwrap();
    assert_eq!(command, "Write-Output \"${env:CLAUDE_PLUGIN_ROOT}/café\"");
}
