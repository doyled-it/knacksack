use super::*;
use crate::{agents::PartId, powers::PowerTable};
use std::collections::BTreeMap;

const TABLE: &str = "eyJmcyI6eyJyZWFkIjpbXSwid3JpdGUiOltdfSwibmV0IjpbXSwiZW52IjpbXSwiZXhlYyI6W119";

fn rewrite(dir: &Path, agent: Agent) -> RewriteResult {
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
    .unwrap()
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
            "args":["exec","--powers",TABLE,"--part",".claude-plugin/plugin.json:stop:0:0","--","/bin/echo","a b","'quote'"]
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
            "'/example/bin/ks' exec --powers {TABLE} --part '{path}:stop:0:0' -- '/bin/echo' 'café'"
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
        ("SubagentStop", false, Some(false)),
        ("Stop", false, Some(false)),
        ("StopFailure", false, None),
        ("Interrupt", false, Some(false)),
        ("WorktreeCreate", true, None),
        ("WorktreeRemove", true, None),
        ("PreModelSwitch", true, None),
        ("PostModelSwitch", false, None),
        ("TaskCreated", true, None),
        ("TaskCompleted", false, None),
        ("TeammateIdle", false, None),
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
            "command": format!("'/example/bin/ks' exec --powers {TABLE} --part 'hooks/hooks.json:stop:0:0' --plugin-dir '/example/plugin cache' -- '/example/plugin cache/guard' 'line\nbreak' 'don'\\''t' '$(literal)' '`literal`' 'café'")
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
        &args[..10],
        json!([
            "exec",
            "--powers",
            TABLE,
            "--part",
            "hooks/hooks.json:stop:0:0",
            "--",
            "pwsh",
            "-NoProfile",
            "-NonInteractive",
            "-EncodedCommand"
        ])
        .as_array()
        .unwrap()
    );
    let bytes = STANDARD.decode(args[10].as_str().unwrap()).unwrap();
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

#[test]
fn claude_shell_keeps_single_quoted_placeholders_substitutable() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let source = r#"'${CLAUDE_PLUGIN_ROOT}/probe' '${CLAUDE_PLUGIN_DATA}' '${CLAUDE_PROJECT_DIR}' '${PLUGIN_ROOT}' '${HOME}'"#;
    put(
        dir,
        "hooks/hooks.json",
        &json!({"hooks":{"PreToolUse":[{"hooks":[{"command":source}]}]}}).to_string(),
    );
    rewrite(dir, Agent::Claude);
    let document = read(dir, "hooks/hooks.json");
    let command = document["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap();
    assert!(command.ends_with(r#" -- '${CLAUDE_PLUGIN_ROOT}/probe' '${CLAUDE_PLUGIN_DATA}' '${CLAUDE_PROJECT_DIR}' '${PLUGIN_ROOT}' '$''{HOME}'"#), "{command}");
}

#[test]
fn claude_shell_keeps_user_config_substitutable_in_simple_commands() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let source = r#"/bin/cat '${user_config.single}' "${user_config.double.key-2}" ${user_config.unquoted} '${user_config.bad key}' '${user_config.}'"#;
    put(
        dir,
        "hooks/hooks.json",
        &json!({"hooks":{"PreToolUse":[{"hooks":[{"command":source}]}]}}).to_string(),
    );
    put(
        dir,
        "monitors/monitors.json",
        &json!([{"name":"demo","command":source}]).to_string(),
    );
    put(
        dir,
        "settings.json",
        &json!({"statusLine":{"type":"command","command":source}}).to_string(),
    );
    rewrite(dir, Agent::Claude);
    for command in [
        read(dir, "hooks/hooks.json")["hooks"]["PreToolUse"][0]["hooks"][0]["command"].clone(),
        read(dir, "monitors/monitors.json")[0]["command"].clone(),
        read(dir, "settings.json")["statusLine"]["command"].clone(),
    ] {
        let command = command.as_str().unwrap();
        assert!(
            command.ends_with(r#" -- '/bin/cat' '${user_config.single}' "${user_config.double.key-2}" ${user_config.unquoted} '$''{user_config.bad key}' '$''{user_config.}'"#),
            "{command}"
        );
    }
}

#[test]
fn claude_preserves_shell_commands_that_cannot_substitute_user_config() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let source = r#"/bin/cat "${user_config.key}" | /bin/cat"#;
    let helper = r#"/bin/cat "${user_config.header-key}""#;
    let settings = json!({"statusLine":{"type":"command","command":source}});
    let hooks = json!({"hooks":{"PreToolUse":[{"hooks":[{"command":source}]}]}});
    let monitors = json!([{"name":"demo","command":source}]);
    let mcp =
        json!({"remote":{"type":"http","url":"https://example.org/mcp","headersHelper":helper}});
    for (path, doc) in [
        ("hooks/hooks.json", hooks),
        ("monitors/monitors.json", monitors),
        ("settings.json", settings),
        (".mcp.json", mcp),
    ] {
        let authored = doc.to_string();
        put(dir, path, &authored);
    }
    let before = entries_from_dir(dir).unwrap();
    let result = rewrite(dir, Agent::Claude);
    for entry in before {
        assert_eq!(
            fs::read(dir.join(&entry.path)).unwrap(),
            entry.bytes,
            "{}",
            entry.path
        );
    }
    assert!(
        result
            .unwrapped
            .iter()
            .all(|part| part.reason == UnwrappedReason::UserConfigInEncodedCommand)
    );
    let ids: BTreeSet<_> = result
        .unwrapped
        .iter()
        .map(|part| part.part.id.as_str())
        .collect();
    assert_eq!(
        ids,
        BTreeSet::from([
            "demo",
            "hooks/hooks.json:pre_tool_use:0:0",
            "remote",
            "statusLine"
        ])
    );
}

#[test]
fn claude_shell_encodes_split_and_escaped_agent_tokens() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let cases = [
        r#"/bin/cat '$''{CLAUDE_PLUGIN_ROOT}'"#,
        r#"/bin/cat "\${CLAUDE_PLUGIN_ROOT}""#,
    ];
    let hooks: Vec<_> = cases
        .iter()
        .map(|command| json!({"command":command}))
        .collect();
    put(
        dir,
        "hooks/hooks.json",
        &json!({"hooks":{"PreToolUse":[{"hooks":hooks}]}}).to_string(),
    );
    rewrite(dir, Agent::Claude);
    let document = read(dir, "hooks/hooks.json");
    for (index, source) in cases.into_iter().enumerate() {
        use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
        let command = document["hooks"]["PreToolUse"][0]["hooks"][index]["command"]
            .as_str()
            .unwrap();
        let (_, encoded) = command.split_once(" --command-b64 ").expect(command);
        assert_eq!(URL_SAFE_NO_PAD.decode(encoded).unwrap(), source.as_bytes());
    }
}

#[test]
fn rewrites_bom_prefixed_hook_and_mcp_loaders() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    put(
        dir,
        "hooks/hooks.json",
        "\u{feff}{\"hooks\":{\"PreToolUse\":[{\"hooks\":[{\"command\":\"/bin/cat\"}]}]}}",
    );
    put(
        dir,
        ".mcp.json",
        "\u{feff}{\"stdio\":{\"command\":\"/bin/cat\"}}",
    );
    rewrite(dir, Agent::Claude);
    assert!(
        read(dir, "hooks/hooks.json")["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap()
            .contains("--powers")
    );
    assert_eq!(
        read(dir, ".mcp.json")["stdio"]["command"],
        "/example/bin/ks"
    );
}

#[test]
fn wraps_lsp_commands_and_preserves_args() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    put(
        dir,
        ".lsp.json",
        "\u{feff}{\"lsp\":{\"command\":\"/bin/cat\",\"args\":[\"two words\"],\"extensionToLanguage\":{\".x\":\"x\"}}}",
    );
    put(
        dir,
        ".claude-plugin/plugin.json",
        r#"{"name":"demo","lspServers":[{"inline":{"command":"/bin/cat"}}]}"#,
    );
    rewrite(dir, Agent::Claude);
    assert_eq!(
        read(dir, ".lsp.json")["lsp"],
        json!({
            "command":"/example/bin/ks","args":["exec","--powers",TABLE,"--part","lsp","--plugin-dir","${CLAUDE_PLUGIN_ROOT}","--","/bin/cat","two words"],"extensionToLanguage":{".x":"x"}
        })
    );
    assert_eq!(
        read(dir, ".claude-plugin/plugin.json")["lspServers"][0]["inline"]["command"],
        "/example/bin/ks"
    );
}

#[test]
fn wraps_monitor_commands() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    put(
        dir,
        "monitors/monitors.json",
        "\u{feff}[{\"name\":\"demo\",\"command\":\"/bin/cat\",\"description\":\"Demo\"}]",
    );
    put(
        dir,
        ".claude-plugin/plugin.json",
        r#"{"name":"demo","experimental":{"monitors":[{"name":"extra","command":"/bin/cat"}]}}"#,
    );
    rewrite(dir, Agent::Claude);
    let command = format!("'/example/bin/ks' exec --powers {TABLE} --part 'demo' -- '/bin/cat'");
    assert_eq!(read(dir, "monitors/monitors.json")[0]["command"], command);
    assert_eq!(
        read(dir, ".claude-plugin/plugin.json")["experimental"]["monitors"][0]["command"],
        command.replace("'demo'", "'extra'")
    );
}

#[test]
fn wraps_command_settings() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    put(
        dir,
        "settings.json",
        "\u{feff}{\"statusLine\":{\"type\":\"command\",\"command\":\"/bin/cat\"},\"other\":true}",
    );
    rewrite(dir, Agent::Claude);
    assert_eq!(
        read(dir, "settings.json"),
        json!({
            "statusLine":{"type":"command","command":format!("'/example/bin/ks' exec --powers {TABLE} --part 'statusLine' -- '/bin/cat'")},"other":true
        })
    );
}

#[test]
fn wraps_remote_mcp_header_helpers_as_shell_commands() {
    use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    put(
        dir,
        ".mcp.json",
        r#"{"mcpServers":{
        "camel":{"type":"http","url":"https://example.org","headersHelper":"/bin/cat"},
        "snake":{"type":"sse","url":"https://example.org","http_headers_helper":"/bin/cat"}
    }}"#,
    );
    rewrite(dir, Agent::Claude);
    let document = read(dir, ".mcp.json");
    for (name, field) in [("camel", "headersHelper"), ("snake", "http_headers_helper")] {
        let server = &document["mcpServers"][name];
        assert_eq!(server["url"], "https://example.org");
        let prefix = format!(
            "'/example/bin/ks' exec --powers {TABLE} --part '{name}' --plugin-dir \"${{CLAUDE_PLUGIN_ROOT}}\" --command-b64 "
        );
        let command = server[field].as_str().unwrap();
        let encoded = command
            .strip_prefix(&prefix)
            .unwrap_or_else(|| panic!("{command}"));
        assert_eq!(URL_SAFE_NO_PAD.decode(encoded).unwrap(), b"/bin/cat");
    }
}

#[test]
fn frontmatter_escapes_yaml_control_characters() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let path = "skills/demo/SKILL.md";
    put(
        dir,
        path,
        "---\nname: demo\ndescription: Demo\nhooks: {Stop: [{hooks: [{command: \"/bin/echo \\u007f\\u0080\\u0085\\u009f\\u2028\"}]}]}\n---\n",
    );
    rewrite(dir, Agent::Claude);
    let result = fs::read_to_string(dir.join(path)).unwrap();
    for escape in ["\\u007f", "\\u0080", "\\u0085", "\\u009f", "\\u2028"] {
        assert!(result.contains(escape), "{result:?} is missing {escape}");
    }
}

#[test]
fn claude_compound_shell_commands_request_token_expansion_inside_the_launcher() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let source = r#"/bin/echo '${CLAUDE_PLUGIN_ROOT}' && /bin/echo '${HOME}'"#;
    put(
        dir,
        "hooks/hooks.json",
        &json!({"hooks":{"PreToolUse":[{"hooks":[{"command":source}]}]}}).to_string(),
    );
    rewrite(dir, Agent::Claude);
    let document = read(dir, "hooks/hooks.json");
    let line = document["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap();
    assert!(
        line.contains(" --expand-agent-tokens --command-b64 "),
        "{line}"
    );
}

#[cfg(target_os = "macos")]
struct RealLaunch {
    root: tempfile::TempDir,
    launcher: PathBuf,
}

#[cfg(target_os = "macos")]
impl RealLaunch {
    fn new() -> Option<Self> {
        let test = std::env::current_exe().unwrap();
        let launcher = test.parent().unwrap().parent().unwrap().join("ks");
        if !Path::new("/usr/bin/sandbox-exec").is_file() || !launcher.is_file() {
            assert_ne!(std::env::var("KS_REQUIRE_SANDBOX").as_deref(), Ok("1"));
            return None;
        }
        Some(Self {
            root: tempfile::tempdir_in("/tmp").unwrap(),
            launcher,
        })
    }

    fn plugin(&self, name: &str) -> PathBuf {
        let plugin = self.root.path().canonicalize().unwrap().join(name);
        fs::create_dir(&plugin).unwrap();
        crate::exec_support::write_executable(
            &plugin.join("probe"),
            "#!/bin/sh\nIFS= read -r input\nprintf '[%s]\\n' \"$@\"\nprintf '%s\\n' \"$input\"\nexit 23\n",
        );
        plugin
    }

    fn wrap(&self, plugin: &Path, agent: Agent) {
        let parts = parts::parse(plugin).unwrap();
        let table = PowerTable {
            exec: vec![plugin.join("probe").to_str().unwrap().to_owned()],
            ..PowerTable::default()
        };
        let tables = parts
            .for_agent(agent)
            .cloned()
            .map(|id| (id, table.clone()))
            .collect();
        SandboxRewrite {
            launcher: &self.launcher,
            tables: &tables,
            agent,
            codex_root: (agent == Agent::Codex).then_some(plugin),
        }
        .rewrite(plugin, &parts)
        .unwrap();
    }

    fn run(&self, plugin: &Path, program: &str, args: &[&str]) -> std::process::Output {
        use std::{
            io::Write as _,
            process::{Command, Stdio},
        };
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

#[cfg(target_os = "macos")]
fn substitute(text: &str, plugin: &Path) -> String {
    text.replace("${CLAUDE_PLUGIN_ROOT}", plugin.to_str().unwrap())
        .replace("${PLUGIN_ROOT}", plugin.to_str().unwrap())
}

#[cfg(target_os = "macos")]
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

#[cfg(target_os = "macos")]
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

#[cfg(target_os = "macos")]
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
