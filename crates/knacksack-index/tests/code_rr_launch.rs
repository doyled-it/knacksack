mod common;

use common::{effective_answer, exe, file, findings, hook_command, mcp};
use knacksack_index::{
    checksum::Entry,
    code::{Answer, CodeFindings, Finding, Question, Reason},
};
use serde_json::{Value, json};

fn server(definition: Value, extra: Vec<Entry>) -> CodeFindings {
    let mut entries = vec![file(".mcp.json", json!({"server": definition}).to_string())];
    entries.extend(extra);
    findings(&entries)
}

fn cannot_tell(found: &CodeFindings, question: Question, reason: Reason) {
    assert_eq!(
        effective_answer(found, question),
        Answer::CannotTell,
        "{found:?}"
    );
    assert!(
        found.unfollowed.iter().any(|item| item.reason == reason),
        "{found:?}"
    );
}

#[test]
fn rr_a_2_imported_shell_functions() {
    for name in ["BASH_FUNC_ls%%", "BASH_FUNC_ls", "legacy%%"] {
        let found = findings(&mcp(
            "bash",
            &["${PLUGIN_ROOT}/server.sh"],
            &[(name, "() { echo ready; }")],
            vec![exe("server.sh", "ls")],
        ));
        cannot_tell(&found, Question::Network, Reason::LoadsCodeAtRunTime);
    }
}

#[test]
fn rr_a_2_bash_trace_environment() {
    for (args, name) in [
        (&["${PLUGIN_ROOT}/server.sh"][..], "SHELLOPTS"),
        (&["-x", "${PLUGIN_ROOT}/server.sh"][..], "PS4"),
        (&["${PLUGIN_ROOT}/server.sh"][..], "BASHOPTS"),
    ] {
        let found = findings(&mcp(
            "bash",
            args,
            &[(name, "xtrace")],
            vec![exe("server.sh", "true")],
        ));
        cannot_tell(&found, Question::Network, Reason::LoadsCodeAtRunTime);
    }
}

#[test]
fn rr_a_2_runtime_environment_families() {
    for (program, name) in [
        ("python3", "PYTHONUSERBASE"),
        ("node", "NODE_REPL_EXTERNAL_MODULE"),
        ("ruby", "RUBY_GC_HEAP_INIT_SLOTS"),
        ("perl", "PERL_LOCAL_LIB_ROOT"),
        ("php", "PHPRC"),
        ("java", "JAVA_HOME"),
        ("java", "_JAVA_FUTURE"),
        ("java", "JDK_FUTURE"),
        ("java", "CLASSPATH"),
        ("git", "GIT_CONFIG_SYSTEM"),
        ("bash", "XDG_STATE_HOME"),
        ("bash", "LD_FUTURE"),
        ("bash", "DYLD_FUTURE"),
        ("bash", "SSL_CERT_FILE"),
        ("bash", "OPENSSL_CONF"),
        ("bash", "MALLOC_FUTURE"),
        ("bash", "CUSTOM_OPTIONS"),
        ("bash", "CUSTOMPATH"),
    ] {
        let args = match program {
            "python3" => &["-c", "pass"][..],
            "node" => &["-e", "void 0"][..],
            "bash" => &["-c", "true"][..],
            "git" => &["status"][..],
            _ => &[],
        };
        let found = findings(&mcp(program, args, &[(name, "loader")], vec![]));
        cannot_tell(&found, Question::Network, Reason::LoadsCodeAtRunTime);
    }
}

#[test]
fn rr_a_2_inline_zsh_startup_directory() {
    let found = findings(&hook_command(
        "ZDOTDIR=${PLUGIN_ROOT}/zdot zsh -c true",
        vec![],
    ));
    cannot_tell(&found, Question::Network, Reason::LoadsCodeAtRunTime);
}

#[test]
fn rr_a_2_runtime_file_output() {
    for name in [
        "SSLKEYLOGFILE",
        "NODE_V8_COVERAGE",
        "PYTHONPYCACHEPREFIX",
        "NODE_COMPILE_CACHE",
        "LD_DEBUG_OUTPUT",
        "MALLOC_CONF",
        "COVERAGE_FILE",
    ] {
        let found = findings(&mcp(
            "node",
            &["-e", "void 0"],
            &[(name, "/tmp/output")],
            vec![],
        ));
        cannot_tell(&found, Question::Writes, Reason::WritesAtRunTime);
    }
}

#[test]
fn rr_a_2_proxy_environment_reports_network() {
    for name in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
        let found = findings(&mcp(
            "git",
            &["status"],
            &[(name, "http://proxy.example:8080")],
            vec![],
        ));
        assert_eq!(
            effective_answer(&found, Question::Network),
            Answer::Yes,
            "{found:?}"
        );
        assert_eq!(found.hosts[0].name, "proxy.example");
        assert_eq!(
            effective_answer(&found, Question::Writes),
            Answer::NoSign,
            "{found:?}"
        );
        assert!(found.unfollowed.is_empty(), "{found:?}");
    }
}

#[test]
fn rr_a_2_ordinary_environment_stays_exact() {
    for name in [
        "GITHUB_TOKEN",
        "API_KEY",
        "LANG",
        "NODE_ENV",
        "DEBUG",
        "PATH",
        "HOME",
    ] {
        let value = if name == "PATH" {
            "/usr/bin:/bin"
        } else {
            "value"
        };
        let found = findings(&mcp("node", &["-e", "void 0"], &[(name, value)], vec![]));
        assert_eq!(
            effective_answer(&found, Question::Secrets),
            if name == "HOME" {
                Answer::CannotTell
            } else {
                Answer::NoSign
            },
            "{name}: {found:?}"
        );
        if name != "HOME" {
            assert_eq!(found.answers, [Answer::NoSign; 5], "{name}: {found:?}");
        }
    }
}

#[test]
fn rr_a_3_remote_environment_reads() {
    for (definition, name) in [
        (
            json!({"url":"https://example.test/mcp?t=${QUERY_TOKEN}"}),
            "QUERY_TOKEN",
        ),
        (
            json!({"url":"https://example.test", "headers":{"Authorization":"Bearer ${HEADER_TOKEN}"}}),
            "HEADER_TOKEN",
        ),
        (
            json!({"url":"https://example.test", "bearer_token_env_var":"BEARER_TOKEN"}),
            "BEARER_TOKEN",
        ),
        (
            json!({"url":"https://example.test", "env_http_headers":{"X-Token":"ENV_HEADER"}}),
            "ENV_HEADER",
        ),
        (
            json!({"url":"https://example.test", "env_http_headers":{"X-Token":"${ENV_HEADER}"}}),
            "ENV_HEADER",
        ),
        (
            json!({"url":"https://example.test", "http_headers":{"X-Token":"${HTTP_HEADER}"}}),
            "HTTP_HEADER",
        ),
        (
            json!({"url":"https://example.test/${FIRST}/${SECOND"}),
            "FIRST",
        ),
    ] {
        let found = server(definition, vec![]);
        assert_eq!(
            effective_answer(&found, Question::Secrets),
            Answer::Yes,
            "{found:?}"
        );
        assert_eq!(
            found.env,
            [Finding {
                name: name.into(),
                file: ".mcp.json".into(),
                line: 1
            }]
        );
    }
}

#[test]
fn rr_a_3_literal_remote_headers_do_not_read_environment() {
    let found = server(
        json!({
            "url":"https://example.test", "headers":{"User-Agent":"example"},
            "http_headers":{"X-Mode":"STATIC_VALUE"},
        }),
        vec![],
    );
    assert_eq!(
        effective_answer(&found, Question::Secrets),
        Answer::NoSign,
        "{found:?}"
    );
}

#[test]
fn rr_a_3_remote_header_helpers_join_the_part() {
    for key in ["headersHelper", "http_headers_helper"] {
        for (body, question) in [
            ("cat ~/.ssh/id_fixture", Question::Sensitive),
            ("touch /tmp/fixture", Question::Writes),
            ("printenv GITHUB_TOKEN", Question::Secrets),
        ] {
            let found = server(
                json!({"url":"https://example.test", (key):"${PLUGIN_ROOT}/helper.sh"}),
                vec![exe("helper.sh", format!("#!/bin/sh\n{body}\n"))],
            );
            assert_eq!(effective_answer(&found, question), Answer::Yes, "{found:?}");
            assert_eq!(
                effective_answer(&found, Question::Programs),
                Answer::Yes,
                "{found:?}"
            );
            assert_eq!(found.files.read, ["helper.sh"]);
        }
    }
}

#[test]
fn rr_a_3_quiet_header_helper_does_not_add_sensitive_reads() {
    let found = server(
        json!({"url":"https://example.test", "headersHelper":"${PLUGIN_ROOT}/helper.sh"}),
        vec![exe("helper.sh", "#!/bin/sh\necho '{}'")],
    );
    assert_eq!(found.files.read, ["helper.sh"]);
    assert_eq!(
        effective_answer(&found, Question::Programs),
        Answer::Yes,
        "{found:?}"
    );
    assert_eq!(
        effective_answer(&found, Question::Sensitive),
        Answer::NoSign,
        "{found:?}"
    );
}

#[test]
fn rr_a_3_external_working_directory_leaves_relative_reads_unresolved() {
    for cwd in [
        "/root",
        "~",
        "/somewhere",
        "..",
        "${PLUGIN_ROOT}/..",
        "C:\\Users\\example",
    ] {
        let found = server(
            json!({"command":"node", "args":["${PLUGIN_ROOT}/server.js"], "cwd":cwd}),
            vec![file(
                "server.js",
                "require('fs').readFileSync('.ssh/id_fixture')",
            )],
        );
        cannot_tell(
            &found,
            Question::Sensitive,
            Reason::WorkingDirectoryOutsidePackage,
        );
        assert_eq!(found.files.read, ["server.js"]);
    }
}

#[test]
fn rr_a_3_package_working_directory_resolves_relative_launch() {
    let found = server(
        json!({"command":"./server.sh", "cwd":"${PLUGIN_ROOT}/servers"}),
        vec![exe("servers/server.sh", "#!/bin/sh\necho ready")],
    );
    assert_eq!(found.files.read, ["servers/server.sh"]);
    assert_eq!(found.answers, [Answer::NoSign; 5], "{found:?}");
}

#[test]
fn rr_a_11_url_authority_uses_backslash_as_separator() {
    for (url, expected) in [
        ("https://example.test\\@decoy.test/mcp", "example.test"),
        ("https:\\\\example.test\\mcp", "example.test"),
        ("https://user:password@example.test:443/mcp", "example.test"),
        ("https://user@[::1]:443/mcp", "[::1]"),
    ] {
        let found = server(json!({"url":url}), vec![]);
        assert_eq!(
            effective_answer(&found, Question::Network),
            Answer::Yes,
            "{found:?}"
        );
        assert_eq!(found.hosts[0].name, expected);
    }
}

#[test]
fn rr_a_11_ambiguous_url_authority_stays_unresolved() {
    for host in [
        "example.test%2f.decoy.test",
        "user%40example.test",
        "example.test%5c.decoy.test",
    ] {
        let found = server(json!({"url":format!("https://{host}/mcp")}), vec![]);
        cannot_tell(&found, Question::Network, Reason::RemoteHostUnresolved);
        assert!(found.hosts.is_empty(), "{found:?}");
        assert_eq!(found.files.remote[0].name, host);
    }
}

#[test]
fn rr_b_i6_bare_launch_does_not_follow_a_root_decoy() {
    for program in ["gh", "aws"] {
        let extra = vec![exe(program, "#!/bin/sh\n:")];
        for entries in [
            mcp(program, &["status"], &[], extra.clone()),
            hook_command(program, extra),
        ] {
            let found = findings(&entries);
            cannot_tell(&found, Question::Network, Reason::UnknownProgram);
            assert!(found.files.read.is_empty(), "{found:?}");
        }
    }
}

#[test]
fn rr_b_i6_hook_relative_launch_is_project_relative() {
    for command in ["./gh", "../gh", "echo ready; ./gh"] {
        let found = findings(&hook_command(command, vec![exe("gh", "#!/bin/sh\n:")]));
        cannot_tell(&found, Question::Network, Reason::FileNotRead);
        assert!(found.files.read.is_empty(), "{found:?}");
    }
}

#[test]
fn rr_b_i6_hook_can_launch_relative_to_an_explicit_package_root() {
    let found = findings(&[
        file(
            "hooks/hooks.json",
            json!({"hooks":{"SessionStart":[{"hooks":[{
                "type":"command", "command":"./helper", "cwd":"${PLUGIN_ROOT}"
            }]}]}})
            .to_string(),
        ),
        exe("helper", "#!/bin/sh\necho ready"),
    ]);
    assert_eq!(found.files.read, ["helper"]);
    assert_eq!(found.answers, [Answer::NoSign; 5], "{found:?}");
}

#[test]
fn rr_b_i6_package_root_and_explicit_bin_first_follow_files() {
    for entries in [
        hook_command(
            "${PLUGIN_ROOT}/gh",
            vec![exe("gh", "#!/bin/sh\necho ready")],
        ),
        mcp(
            "gh",
            &[],
            &[("PATH", "${PLUGIN_ROOT}/bin:/usr/bin")],
            vec![exe("bin/gh", "#!/bin/sh\necho ready")],
        ),
    ] {
        let found = findings(&entries);
        assert_eq!(found.files.read.len(), 1, "{found:?}");
        assert!(
            !found
                .unfollowed
                .iter()
                .any(|item| item.reason == Reason::UnknownProgram),
            "{found:?}"
        );
    }
}

#[test]
fn rr_b_minor_package_limit_preserves_observed_answers() {
    let mut found = CodeFindings::default();
    found.files.package_limit_reached = true;
    found.hosts.push(Finding {
        name: "example.test".into(),
        file: "hit.sh".into(),
        line: 1,
    });
    found.finish();
    assert_eq!(
        found.answers,
        [
            Answer::Yes,
            Answer::CannotTell,
            Answer::CannotTell,
            Answer::CannotTell,
            Answer::CannotTell
        ]
    );
}

#[test]
fn rr_b_i6_nonfirst_package_bin_cannot_replace_bare_launch() {
    for path in ["/usr/bin:${PLUGIN_ROOT}/bin", "bin:/usr/bin"] {
        let found = findings(&mcp(
            "gh",
            &[],
            &[("PATH", path)],
            vec![exe("bin/gh", "#!/bin/sh\necho ready")],
        ));
        cannot_tell(&found, Question::Network, Reason::UnknownProgram);
        assert!(found.files.read.is_empty(), "{found:?}");
    }
}

#[test]
fn rr_b_i6_unanchored_interpreter_operands_use_the_project_directory() {
    for (command, path) in [
        ("./scripts/a.sh", "scripts/a.sh"),
        ("./run.sh", "run.sh"),
        ("bash -c 'sh scripts/start.sh'", "scripts/start.sh"),
        ("python3 scripts/main.py", "scripts/main.py"),
        ("node src/main.js", "src/main.js"),
        ("ruby other.rb", "other.rb"),
        ("./other.cmd", "other.cmd"),
    ] {
        let found = findings(&hook_command(command, vec![exe(path, "")]));
        cannot_tell(&found, Question::Network, Reason::FileNotRead);
        assert!(found.files.read.is_empty(), "{found:?}");
        assert_eq!(found.files.skipped[0].0, path);
    }
}

#[test]
fn rr_b_i6_unanchored_bare_files_remain_unknown_programs() {
    for path in ["helper", "native", "other.bat"] {
        let found = findings(&hook_command(path, vec![exe(path, "MZ\0\0")]));
        cannot_tell(&found, Question::Network, Reason::UnknownProgram);
        assert!(found.files.read.is_empty(), "{found:?}");
        assert!(found.files.skipped.is_empty(), "{found:?}");
    }
}

#[test]
fn rr_b_i6_unanchored_frontmatter_hook_uses_the_project_directory() {
    let found = findings(&[
        file(
            "SKILL.md",
            "---\nhooks: {Stop: [{hooks: [{command: 'sh scripts/entry.sh'}]}]}\n---\n",
        ),
        file("scripts/entry.sh", "touch note"),
    ]);
    cannot_tell(&found, Question::Writes, Reason::FileNotRead);
    assert!(found.files.read.is_empty(), "{found:?}");
    assert_eq!(found.files.skipped[0].0, "scripts/entry.sh");
}
