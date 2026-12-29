use super::*;
use crate::agents::types::CODEX_HOOK_EVENTS;
use crate::executable::snake_case;

macro_rules! download_cases {
    ($($test:ident: $command:literal => $spec:literal, $source:literal, $exact:literal;)+) => {
        $(
            #[test]
            fn $test() {
                let download = downloaded_package($command, None).expect($command);
                assert_eq!(
                    (download.spec.as_str(), download.source.as_str(), download.exact),
                    ($spec, $source, $exact),
                );
            }
        )+
    };
}

download_cases! {
    download_npx: "npx -y @scope/pkg@1.2.3" => "@scope/pkg@1.2.3", "npm", true;
    download_bunx: "bunx pkg@latest" => "pkg@latest", "npm", false;
    download_pnpx: "pnpx pkg@^1.2.3" => "pkg@^1.2.3", "npm", false;
    download_npm_exec: "npm exec --package pkg@1.2.3 -- bin" => "pkg@1.2.3", "npm", true;
    download_pnpm_dlx: "pnpm dlx pkg@next" => "pkg@next", "npm", false;
    download_yarn_dlx: "yarn dlx pkg" => "pkg", "npm", false;
    download_bun_x: "bun x pkg@1.2" => "pkg@1.2", "npm", false;
    download_uvx: "uvx ruff==0.4.1" => "ruff==0.4.1", "PyPI", true;
    download_uv_x: "uv x ruff@0.4.1" => "ruff@0.4.1", "PyPI", true;
    download_uv_tool_run: "uv tool run --from ruff==0.4.1 ruff" => "ruff==0.4.1", "PyPI", true;
    download_pipx_run: "pipx run --spec ruff==0.4.1 ruff" => "ruff==0.4.1", "PyPI", true;
    download_docker_run: "docker run --rm -p 8080:80 org/img:1.4" => "org/img:1.4", "Docker Hub", false;
    download_podman_run: "podman run --name=demo registry.example.org/org/img" => "registry.example.org/org/img", "registry.example.org", false;
    download_podman_short_image: "podman run img" => "img", "a container registry", false;
    download_docker_digest: "docker run img@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef" => "img@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef", "Docker Hub", true;
    download_docker_short_digest: "docker run img@sha256:0123" => "img@sha256:0123", "Docker Hub", false;
    download_docker_registry_port: "docker run registry.example.org:5000/img:latest" => "registry.example.org:5000/img:latest", "registry.example.org", false;
    download_npm_registry: "npm --registry=https://registry.example.org/npm exec pkg@1.2.3" => "pkg@1.2.3", "registry.example.org", true;
    download_registry_without_scheme: "npx --registry=registry.example.org pkg" => "pkg", "registry.example.org", false;
    download_registry_with_double_slash: "npx --registry=//registry.example.org/ pkg" => "pkg", "registry.example.org", false;
    download_pypi_index: "uvx --index-url https://packages.example.org/simple ruff==0.4.1" => "ruff==0.4.1", "packages.example.org", true;
    download_pypi_short_index: "uvx -i https://packages.example.org/simple ruff" => "ruff", "packages.example.org", false;
    download_pypi_extra_index: "uvx --extra-index-url https://packages.example.org/simple ruff" => "ruff", "PyPI and packages.example.org", false;
    download_python_from_url: "uvx --from=https://packages.example.org/ruff.whl ruff" => "https://packages.example.org/ruff.whl", "packages.example.org", false;
    download_uvx_shorthand: "uvx ruff@0.4.1" => "ruff@0.4.1", "PyPI", true;
    download_uvx_from_is_not_shorthand: "uvx --from ruff@0.4.1 ruff" => "ruff@0.4.1", "PyPI", false;
    download_python_extras_exact: "uvx 'ruff[extra, another]==0.4.1'" => "ruff[extra, another]==0.4.1", "PyPI", true;
    download_pipx_without_pin: "pipx run ruff" => "ruff", "PyPI", false;
    download_python_wildcard: "uvx 'ruff==0.4.*'" => "ruff==0.4.*", "PyPI", false;
    download_python_range: "uvx 'ruff>=0.4.1'" => "ruff>=0.4.1", "PyPI", false;
    download_git_python_hash: "uvx --from git+https://git.example.org/org/tool.git@0123456789abcdef0123456789abcdef01234567 tool" => "git+https://git.example.org/org/tool.git@0123456789abcdef0123456789abcdef01234567", "git.example.org", true;
    download_git_npm_hash: "npx 'git+https://git.example.org/org/tool.git#0123456789abcdef0123456789abcdef01234567'" => "git+https://git.example.org/org/tool.git#0123456789abcdef0123456789abcdef01234567", "git.example.org", true;
    download_git_npm_short_hash: "npx 'git+https://git.example.org/org/tool.git#0123456'" => "git+https://git.example.org/org/tool.git#0123456", "git.example.org", false;
    download_npm_github_prefix: "npx github:org/repo" => "github:org/repo", "github.com", false;
    download_npm_github_shorthand: "npx org/repo" => "org/repo", "github.com", false;
    download_npm_gitlab_prefix: "npx gitlab:org/repo" => "gitlab:org/repo", "gitlab.com", false;
    download_npm_bitbucket_prefix: "npx bitbucket:org/repo" => "bitbucket:org/repo", "bitbucket.org", false;
    download_npm_git_url: "npx git+https://git.example.org/o/t.git" => "git+https://git.example.org/o/t.git", "git.example.org", false;
    download_npm_tarball_url: "npx 'https://example.org/pkg.tgz#0123456789abcdef0123456789abcdef01234567'" => "https://example.org/pkg.tgz#0123456789abcdef0123456789abcdef01234567", "example.org", false;
    download_pipx_script_url: "pipx run https://example.org/script.py" => "https://example.org/script.py", "example.org", false;
    download_pipx_git_spec: "pipx run --spec git+https://git.example.org/o/t.git tool" => "git+https://git.example.org/o/t.git", "git.example.org", false;
    download_docker_uppercase_digest: "docker run img@sha256:0123456789ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef" => "img@sha256:0123456789ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef", "Docker Hub", false;
    download_git_branch: "uvx --from git+https://git.example.org/org/tool.git@main tool" => "git+https://git.example.org/org/tool.git@main", "git.example.org", false;
    download_ignores_child_flags: "npx pkg --registry https://example.org" => "pkg", "npm", false;
}

#[test]
fn download_excludes_local_specs() {
    for command in [
        "npx ./local-script.js",
        "npx ../local-script.js",
        "npx /tmp/local-script.js",
        "npx ~/local-script.js",
        "npx file:../x",
        "npx .",
        "npx ..",
        "pipx run ./script.py",
    ] {
        assert_eq!(downloaded_package(command, None), None, "{command}");
    }
}

#[test]
fn download_excludes_containers_that_never_pull() {
    for command in [
        "docker run --pull=never img",
        "docker run --pull never img",
        "podman run --pull never img",
    ] {
        assert_eq!(downloaded_package(command, None), None, "{command}");
    }
}

#[test]
fn download_excludes_unsupported_runners() {
    for command in [
        "go run example.org/tool@latest",
        "cargo install tool",
        "deno run https://example.org/main.ts",
        "pip install tool",
        "pnpm exec tool",
        "docker pull img",
    ] {
        assert_eq!(downloaded_package(command, None), None, "{command}");
    }
}

macro_rules! event_tests {
    ($($event:ident: $claude:ident, $codex:ident;)*) => {
        const TESTED_EVENTS: &[&str] = &[$(stringify!($event)),*];

        $(
            #[test]
            fn $event() {
                check_event(stringify!($event), Agent::Claude, $claude);
                check_event(stringify!($event), Agent::Codex, $codex);
            }
        )*
    };
}

const STRONG: Option<Tier> = Some(Tier::Strong);
const PLAIN: Option<Tier> = Some(Tier::Plain);
const SKIP: Option<Tier> = None;

event_tests! {
    session_start: STRONG, PLAIN;
    session_end: PLAIN, PLAIN;
    setup: STRONG, SKIP;
    user_prompt_submit: PLAIN, PLAIN;
    user_prompt_expansion: PLAIN, SKIP;
    pre_skill_shell_command: PLAIN, SKIP;
    pre_tool_use: STRONG, STRONG;
    permission_request: STRONG, STRONG;
    permission_denied: PLAIN, SKIP;
    post_tool_use: PLAIN, PLAIN;
    post_tool_use_failure: PLAIN, SKIP;
    post_tool_batch: PLAIN, SKIP;
    notification: PLAIN, SKIP;
    message_display: PLAIN, SKIP;
    subagent_start: PLAIN, PLAIN;
    subagent_stop: PLAIN, PLAIN;
    task_created: PLAIN, SKIP;
    task_completed: PLAIN, SKIP;
    stop: PLAIN, PLAIN;
    stop_failure: PLAIN, SKIP;
    interrupt: PLAIN, PLAIN;
    teammate_idle: PLAIN, SKIP;
    instructions_loaded: PLAIN, SKIP;
    config_change: PLAIN, SKIP;
    cwd_changed: STRONG, SKIP;
    directory_added: PLAIN, SKIP;
    file_changed: STRONG, SKIP;
    worktree_create: STRONG, SKIP;
    worktree_remove: PLAIN, SKIP;
    pre_compact: PLAIN, PLAIN;
    post_compact: PLAIN, PLAIN;
    pre_model_switch: PLAIN, SKIP;
    post_model_switch: PLAIN, SKIP;
    elicitation: STRONG, SKIP;
    elicitation_result: STRONG, SKIP;
    pre_model_request: SKIP, PLAIN;
    post_model_request: SKIP, PLAIN;
}

fn check_event(event: &str, agent: Agent, tier: Option<Tier>) {
    let lines = lines_for(&[event], &[agent]);
    let Some(tier) = tier else {
        assert_eq!(lines, Lines::default(), "{event} {agent:?}");
        assert_eq!(short_label(event, agent), None);
        return;
    };
    let [capability] = lines.both.as_slice() else {
        panic!("{event} {agent:?}: {lines:?}");
    };
    assert_eq!(capability.tier, tier, "{event} {agent:?}");
    check_text(&capability.phrase);
    let label = short_label(event, agent).expect("supported event has a label");
    assert!(label.is_ascii() && !label.is_empty() && label.len() <= 34);
}

fn check_text(phrase: &str) {
    assert!(
        phrase.is_ascii() && !phrase.is_empty() && phrase.len() < 120,
        "{phrase}"
    );
    assert!(!phrase.contains(['{', '}']), "{phrase}");
}

fn running(event: &str, agent: Agent) -> Capability {
    let lines = lines_for(&[event], &[agent]);
    assert_eq!(lines.both.len(), 1, "{event} {agent:?}");
    lines.both.into_iter().next().unwrap()
}

#[test]
fn event_tests_cover_the_table_and_codex_loader() {
    let table: BTreeSet<_> = EVENTS.iter().map(|(event, _)| *event).collect();
    assert_eq!(table.len(), EVENTS.len());
    assert_eq!(table, TESTED_EVENTS.iter().copied().collect());
    let table_codex: BTreeSet<_> = table
        .iter()
        .filter(|&&event| !lines_for(&[event], &[Agent::Codex]).both.is_empty())
        .map(|event| (*event).to_owned())
        .collect();
    assert_eq!(
        table_codex,
        CODEX_HOOK_EVENTS.into_iter().map(snake_case).collect()
    );
}

fn has_words(text: &str, words: &str) -> bool {
    let tokens: Vec<_> = text
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|token| !token.is_empty())
        .collect();
    let words: Vec<_> = words.split_ascii_whitespace().collect();
    tokens.windows(words.len()).any(|window| window == words)
}

#[test]
fn capability_verbs_match_the_documented_abilities() {
    use Ability::*;

    let words: &[(&str, &[Ability])] = &[
        ("block", &[Block]),
        ("answer", &[AnswerMcp, AnswerPermission]),
        ("approve", &[ApproveAction]),
        ("cancel", &[Block]),
        ("stop", &[Block, Stop]),
        ("rewrite", &[ChangeAction]),
        (
            "change",
            &[
                ChangeAction,
                ChangeRules,
                ChangeMcpAnswer,
                ChangeView,
                ChangeDisplay,
                Unknown,
            ],
        ),
        ("hidden text", &[AddContext]),
        ("add to what", &[AddContext]),
        ("steer", &[AddContext]),
        ("keep going", &[Continue]),
        ("keep it working", &[Continue]),
        ("start with code", &[StartShellWithCode]),
        ("retry", &[Retry]),
    ];
    for &(event, definition) in EVENTS {
        for agent in [Agent::Claude, Agent::Codex] {
            if let Some(description) = definition.for_agent(agent) {
                let phrase = running(event, agent).phrase;
                // Action clauses avoid reading nouns like "changes" as claims.
                let actions = phrase
                    .split_once(" can ")
                    .map_or("", |(_, actions)| actions);
                for (word, allowed) in words {
                    if has_words(actions, word) {
                        assert!(
                            allowed
                                .iter()
                                .any(|ability| description.abilities.contains(ability)),
                            "{event} {agent:?} claims {word}: {phrase}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn observe_only_and_nonblocking_events_do_not_claim_control() {
    for event in [
        "post_tool_use",
        "post_tool_use_failure",
        "permission_denied",
        "notification",
        "subagent_start",
        "session_start",
        "setup",
        "session_end",
        "cwd_changed",
        "directory_added",
        "file_changed",
        "post_compact",
        "post_model_switch",
        "stop_failure",
        "interrupt",
        "instructions_loaded",
        "message_display",
    ] {
        let phrase = running(event, Agent::Claude).phrase;
        for word in ["block", "answer", "approve", "rewrite", "cancel", "stop"] {
            assert!(!has_words(&phrase, word), "{event}: {phrase}");
        }
    }
    for event in [
        "session_end",
        "pre_model_request",
        "post_model_request",
        "interrupt",
    ] {
        let capability = running(event, Agent::Codex);
        assert_eq!(capability.tier, Tier::Plain);
        for word in [
            "block", "answer", "approve", "rewrite", "cancel", "stop", "change",
        ] {
            assert!(
                !has_words(&capability.phrase, word),
                "{event}: {}",
                capability.phrase
            );
        }
    }
}

#[test]
fn high_impact_powers_and_agent_differences_are_explicit() {
    assert!(
        running("permission_request", Agent::Claude)
            .phrase
            .contains("permission rules")
    );
    let claude_pre_tool = running("pre_tool_use", Agent::Claude);
    assert!(claude_pre_tool.phrase.contains("rewrite, block or approve"));
    let codex_pre_tool = running("pre_tool_use", Agent::Codex);
    assert_eq!(
        codex_pre_tool.phrase,
        "can rewrite or block Codex's actions before they run"
    );
    assert_eq!(
        short_label("pre_tool_use", Agent::Codex).as_deref(),
        Some("rewrite or block actions")
    );
    assert_eq!(
        short_label("permission_request", Agent::Claude).as_deref(),
        Some("answer permission prompts")
    );
    assert_eq!(
        short_label("permission_request", Agent::Codex).as_deref(),
        Some("answer approval prompts")
    );
    assert!(
        running("user_prompt_submit", Agent::Claude)
            .phrase
            .contains("with attachments")
    );
    assert!(
        !running("user_prompt_submit", Agent::Codex)
            .phrase
            .contains("attachments")
    );
    assert!(
        running("elicitation_result", Agent::Claude)
            .phrase
            .contains("change or block")
    );
    assert!(
        running("session_start", Agent::Codex)
            .phrase
            .contains("hidden text")
    );
    for event in ["session_start", "setup", "cwd_changed", "file_changed"] {
        assert!(
            running(event, Agent::Claude)
                .phrase
                .contains("start with code")
        );
    }
}

#[test]
fn unknown_event_uses_the_strong_fallback() {
    for (agent, name) in [(Agent::Claude, "Claude"), (Agent::Codex, "Codex")] {
        let capability = running("future_event", agent);
        assert_eq!(capability.tier, Tier::Strong);
        assert_eq!(
            capability.phrase,
            format!(
                "runs on an event ks does not know: assume it can see and change anything {name} does"
            )
        );
        check_text(&capability.phrase);
        assert_eq!(
            short_label("future_event", agent).as_deref(),
            Some("run on an unknown event")
        );
    }
}

#[test]
fn non_hook_parts_have_agent_specific_applicability() {
    for (kind, tier, phrase) in [
        (
            ApprovalKind::Module,
            Tier::Strong,
            "runs inside Claude Code itself, unsandboxed: sees every prompt and action, and can change or approve them",
        ),
        (
            ApprovalKind::Mcp,
            Tier::Plain,
            "is a program Claude can call as a tool",
        ),
        (
            ApprovalKind::Lsp,
            Tier::Plain,
            "reads your code and feeds Claude messages about it after each edit",
        ),
        (
            ApprovalKind::Monitor,
            Tier::Plain,
            "starts by itself and feeds Claude text it reacts to",
        ),
        (
            ApprovalKind::Setting,
            Tier::Plain,
            "runs a command every few seconds with your session details, to draw Claude's status line",
        ),
    ] {
        let capability = part(kind, Agent::Claude).expect("part runs on Claude Code");
        assert_eq!(
            capability,
            Capability {
                phrase: phrase.into(),
                tier
            }
        );
        check_text(&capability.phrase);
        assert_eq!(
            part(kind, Agent::Codex),
            (kind == ApprovalKind::Mcp).then(|| Capability {
                phrase: "is a program Codex can call as a tool".into(),
                tier: Tier::Plain,
            })
        );
    }
    assert_eq!(part(ApprovalKind::Hook, Agent::Claude), None);
    assert_eq!(part(ApprovalKind::Hook, Agent::Codex), None);
}

#[test]
fn non_command_handlers_describe_what_they_do() {
    for agent in [Agent::Claude, Agent::Codex] {
        for (kind, tier, phrase) in [
            (
                "http",
                Tier::Strong,
                "sends everything the event sees to a web address",
            ),
            (
                "mcp_tool",
                Tier::Strong,
                "calls a tool on an MCP server with what the event sees",
            ),
            (
                "prompt",
                Tier::Plain,
                "asks a model about what the event sees, and acts on its answer",
            ),
            (
                "agent",
                Tier::Plain,
                "asks a model about what the event sees, and acts on its answer",
            ),
        ] {
            let runs = agent == Agent::Claude || matches!(kind, "http" | "mcp_tool");
            assert_eq!(
                handler(kind, agent),
                runs.then(|| Capability {
                    phrase: phrase.into(),
                    tier
                })
            );
            check_text(phrase);
        }
        assert_eq!(handler("command", agent), None);
        assert_eq!(
            handler("unknown_handler", agent),
            Some(Capability {
                phrase: "a handler type ks does not know, so it cannot say what this does".into(),
                tier: Tier::Strong,
            })
        );
    }
}

#[test]
fn scope_supplies_both_placeholders() {
    assert_eq!(say("{A} {P}", None), "the agent permission or approval");
    assert_eq!(say("{A} {P}", Some(Agent::Claude)), "Claude permission");
    assert_eq!(say("{A} {P}", Some(Agent::Codex)), "Codex approval");
}

#[test]
fn lines_merge_identical_templates_and_report_agent_specific_lines() {
    let lines = lines_for(
        &[
            "post_tool_use_failure",
            "session_end",
            "post_tool_use",
            "pre_tool_use",
            "post_tool_use_failure",
            "first_future_event",
            "second_future_event",
        ],
        &[Agent::Codex, Agent::Claude],
    );
    assert_eq!(lines.both, [
        Capability {
            tier: Tier::Strong,
            phrase: "runs on an event ks does not know: assume it can see and change anything the agent does".into(),
        },
        running("session_end", Agent::Claude),
        Capability {
            tier: Tier::Plain,
            phrase: "sees what the agent ran and got back, and can change or add to what the agent reads".into(),
        },
    ]);
    assert_eq!(
        lines.only[&Agent::Claude],
        [
            running("pre_tool_use", Agent::Claude),
            running("post_tool_use_failure", Agent::Claude),
        ]
    );
    assert_eq!(
        lines.only[&Agent::Codex],
        [running("pre_tool_use", Agent::Codex)]
    );
}

#[test]
fn one_target_gets_deduplicated_lines_in_tier_order() {
    let events = [
        "post_tool_use",
        "post_tool_use",
        "pre_tool_use",
        "permission_request",
    ];
    let lines = lines_for(&events, &[Agent::Claude, Agent::Claude]);
    assert_eq!(
        lines.both,
        [
            running("pre_tool_use", Agent::Claude),
            running("permission_request", Agent::Claude),
            running("post_tool_use", Agent::Claude),
        ]
    );
    assert!(lines.only.is_empty());
    assert_eq!(lines_for(&events, &[]), Lines::default());
}

#[test]
fn launcher_warnings_follow_wrappers_and_require_exact_package_pins() {
    use super::launch_warnings;

    let unpinned = "fetches and runs code that is not pinned to a version";
    let unknown = "ks cannot tell what this fetches";
    let cases: &[(&str, &[&str], Option<&str>)] = &[
        ("env FOO=1 npx pkg", &[], Some(unpinned)),
        ("env -i FOO=1 npx pkg@1.2.3", &[], None),
        (
            "nice -n 5 time -p command -- exec npx pkg",
            &[],
            Some(unpinned),
        ),
        ("nice -n 5 time -p command -- exec npx pkg@1.2.3", &[], None),
        (r#"sh -c "npx pkg""#, &[], Some(unpinned)),
        ("bash", &["-c", "npx pkg"], Some(unpinned)),
        ("zsh", &["-c", "npx '@scope/pkg@1.2.3'"], None),
        ("bash", &["-c", "npx pkg | cat"], Some(unpinned)),
        ("sh", &["-c", "npx ${PACKAGE}"], Some(unknown)),
        ("cmd /c npx -y pkg", &[], Some(unpinned)),
        ("cmd.exe", &["/C", "npx -y pkg@1.2.3"], None),
        ("cmd", &["/c", "npx pkg & echo done"], Some(unpinned)),
        ("npm exec pkg", &[], Some(unpinned)),
        ("npm --package pkg exec demo@1.2.3", &[], Some(unpinned)),
        ("npm --package=pkg@1.2.3 exec demo", &[], None),
        ("npm --loglevel silent exec pkg", &[], Some(unpinned)),
        ("npm", &["--silent", "exec", "--", "pkg@1.2.3"], None),
        ("pnpm --silent dlx pkg", &[], Some(unpinned)),
        ("pnpm exec", &[], Some(unpinned)),
        ("pnpm --silent exec @scope/pkg@1.2.3", &[], None),
        ("yarn dlx pkg", &[], Some(unpinned)),
        ("yarn --silent dlx @scope/pkg@1.2.3", &[], None),
        ("bun x pkg", &[], Some(unpinned)),
        ("bun --silent x pkg@1.2.3", &[], None),
        ("bunx pkg", &[], Some(unpinned)),
        ("bunx pkg@1.2.3", &[], None),
        ("uv tool run pkg", &[], Some(unpinned)),
        ("uv --quiet tool --quiet run pkg==1.2.3", &[], None),
        ("uvx --from pkg==1.2.3 command", &[], None),
        ("pipx run --spec pkg==1.2.3 command", &[], None),
        ("npx.cmd -y pkg", &[], Some(unpinned)),
        (r"C:\Tools\NPX.EXE", &["pkg@1.2.3"], None),
        ("NPX.BAT -y pkg@1.2.3", &[], None),
        ("npx https://example.org/x.tgz@1.0.0", &[], Some(unpinned)),
        ("npx git+https://example.org/x@1.0.0", &[], Some(unpinned)),
        ("npx github:example/pkg@1.0.0", &[], Some(unpinned)),
        ("npx example/pkg@1.0.0", &[], Some(unpinned)),
        ("npx ./pkg@1.0.0", &[], Some(unpinned)),
        ("npx pkg.tgz@1.0.0", &[], Some(unpinned)),
        ("uvx ./pkg==1.2.3", &[], Some(unpinned)),
        ("npx -y pkg@latest", &[], Some(unpinned)),
        ("npx pkg@^1.2.3", &[], Some(unpinned)),
        ("npx pkg@beta", &[], Some(unpinned)),
        ("uvx pkg==1.*", &[], Some(unpinned)),
        ("npx -p @scope/pkg@1.2.3 cmd", &[], None),
        (
            "npx --package=pkg@1.2.3 --package=other cmd",
            &[],
            Some(unpinned),
        ),
        ("node local.js", &[], None),
    ];
    for &(command, args, phrase) in cases {
        assert_eq!(
            launch_warnings(Some(command), args, None),
            phrase.map(|phrase| Capability {
                phrase: phrase.into(),
                tier: Tier::Strong
            }),
            "{command} {args:?}"
        );
    }
}

fn assert_launch_cases(cases: &[(&str, &[&str], Option<&str>)]) {
    for &(command, args, expected) in cases {
        let warning = super::launch_warnings(Some(command), args, None);
        assert_eq!(
            warning
                .as_ref()
                .map(|warning| (warning.phrase.as_str(), warning.tier)),
            expected.map(|phrase| (phrase, Tier::Strong)),
            "{command} {args:?}"
        );
    }
}

#[test]
fn compound_launches_check_every_step_and_reject_ambiguous_shell_syntax() {
    use super::{UNKNOWN_FETCH as unknown, UNPINNED_LAUNCH as unpinned};
    assert_launch_cases(&[
        ("npx -y pkg@1.2.3 && npx other", &[], Some(unpinned)),
        ("cd x && npx pkg", &[], Some(unpinned)),
        ("true || npx pkg; echo done", &[], Some(unpinned)),
        ("true\nnpx pkg", &[], Some(unpinned)),
        (r#"bash -c "npx pkg; echo done""#, &[], Some(unpinned)),
        ("curl https://example.org/a.sh | sh", &[], Some(unknown)),
        ("wget -O- https://example.org/a.sh | sh", &[], Some(unknown)),
        ("npx pkg@1.0.0 $(echo arg)", &[], Some(unknown)),
        ("npx pkg@1.0.0 `echo arg`", &[], Some(unknown)),
        ("sh <<EOF\ntrue\nEOF", &[], Some(unknown)),
        ("if true; then npx pkg; fi", &[], Some(unknown)),
        (
            "curl https://example.org/a.sh | { sh; }",
            &[],
            Some(unknown),
        ),
        ("npx pkg@1.2.3 > output", &[], None),
        ("npx pkg@1.2.3 && echo 'a | b; c & d'", &[], None),
        ("node", &["-e", "console.log(1);"], None),
    ]);
}

#[test]
fn shell_launches_find_scripts_after_combined_and_value_taking_flags() {
    use super::UNPINNED_LAUNCH as unpinned;
    assert_launch_cases(&[
        ("bash -ec 'npx pkg'", &[], Some(unpinned)),
        ("sh -xc 'npx pkg'", &[], Some(unpinned)),
        ("sh -ic 'npx pkg'", &[], Some(unpinned)),
        ("zsh -fc 'npx pkg'", &[], Some(unpinned)),
        ("bash -euo pipefail -c 'npx pkg'", &[], Some(unpinned)),
        ("bash -o pipefail -c 'npx pkg'", &[], Some(unpinned)),
        ("bash -O extglob -c 'npx pkg'", &[], Some(unpinned)),
        ("bash --rcfile x -c 'npx pkg'", &[], Some(unpinned)),
        ("bash --init-file x -c 'npx pkg@1.2.3'", &[], None),
        ("dash -c 'npx pkg'", &[], Some(unpinned)),
        ("ksh -c 'npx pkg'", &[], Some(unpinned)),
        ("fish -c 'npx pkg'", &[], Some(unpinned)),
        (
            "powershell -NoProfile -Command 'npx pkg'",
            &[],
            Some(unpinned),
        ),
        ("pwsh -c 'npx pkg'", &[], Some(unpinned)),
        ("cmd /k npx pkg", &[], Some(unpinned)),
        ("pwsh", &["-File", "script.ps1"], None),
        ("bash", &["-x", "./local.sh"], None),
        ("bash", &["npx"], None),
        ("sh", &["-s"], None),
    ]);
}

#[test]
fn subcommands_and_launch_wrappers_keep_the_package_visible() {
    use super::{UNKNOWN_FETCH as unknown, UNPINNED_LAUNCH as unpinned};
    assert_launch_cases(&[
        ("pnpm -w dlx pkg", &[], Some(unpinned)),
        ("pnpm --reporter silent dlx pkg", &[], Some(unpinned)),
        (
            "pnpm --registry http://example.org dlx pkg",
            &[],
            Some(unknown),
        ),
        (
            "npm --registry http://example.org exec pkg",
            &[],
            Some(unknown),
        ),
        ("npm --unrecognized value exec pkg", &[], Some(unpinned)),
        ("npm --unrecognized value", &[], Some(unknown)),
        ("npm x pkg", &[], Some(unpinned)),
        ("uv x pkg", &[], Some(unpinned)),
        ("pnpx pkg", &[], Some(unpinned)),
        ("corepack pnpm dlx pkg", &[], Some(unpinned)),
        ("sudo -u user npx pkg", &[], Some(unpinned)),
        ("xargs -n 1 npx pkg", &[], Some(unpinned)),
        ("timeout 5s npx pkg", &[], Some(unpinned)),
        ("nohup npx pkg", &[], Some(unpinned)),
        ("setsid -w npx pkg", &[], Some(unpinned)),
        ("watch -n 1 'npx pkg'", &[], Some(unpinned)),
        ("stdbuf -o L npx pkg", &[], Some(unpinned)),
        ("nice -n 4 npx pkg", &[], Some(unpinned)),
        ("chronic npx pkg", &[], Some(unpinned)),
        ("sudo -- nohup npx pkg@1.2.3", &[], None),
        ("xargs -n 1 npx", &[], Some(unpinned)),
    ]);
}

#[test]
fn additional_runners_and_remote_index_flags_warn_at_the_right_tier() {
    use super::{UNKNOWN_FETCH as unknown, UNPINNED_LAUNCH as unpinned};
    let pinned_image = format!("repo/image@sha256:{}", "a".repeat(64));
    assert_launch_cases(&[
        ("deno run https://example.org/tool.ts", &[], Some(unpinned)),
        (
            "deno run tool.ts https://example.org/data",
            &[],
            Some(unpinned),
        ),
        ("deno run tool.ts", &[], None),
        ("pip install pkg", &[], Some(unpinned)),
        ("pip3 install pkg", &[], Some(unpinned)),
        ("python -m pip install pkg", &[], Some(unpinned)),
        ("python -m pkg", &[], None),
        ("node file.js", &[], None),
        ("node -e 'console.log(1)'", &[], None),
        ("node", &["-e", "console.log('pkg@latest')"], None),
        ("python", &["-m", "pkg", "info@latest"], None),
        ("docker run --rm repo/image:latest", &[], Some(unpinned)),
        ("docker", &["run", "--rm", &pinned_image], None),
        ("go run example.org/mod@latest", &[], Some(unpinned)),
        ("cargo install pkg", &[], Some(unpinned)),
        ("cargo run --package pkg", &[], Some(unpinned)),
        ("cargo run --bin local -- arg", &[], None),
        ("cargo install --path .", &[], None),
        ("gem exec pkg", &[], Some(unpinned)),
        ("bundle exec pkg", &[], Some(unpinned)),
        ("npx pkg@1.2.3 --registry https://example.org", &[], None),
        ("uvx pkg==1.2.3 --index-url=https://example.org", &[], None),
        (
            "pip install pkg --extra-index-url http://example.org",
            &[],
            Some(unknown),
        ),
        ("uvx pkg==1.2.3 -i https://example.org", &[], None),
        ("uvx pkg==1.2.3 --from https://example.org", &[], None),
        ("npx pkg@1.2.3 --package-url https://example.org", &[], None),
        ("npx pkg@1.2.3 --registry default", &[], None),
    ]);
}

#[test]
fn ordinary_hook_commands_do_not_warn_about_fetches() {
    for command in [
        r#"bash "${CLAUDE_PLUGIN_ROOT}/hooks/sg-python.sh" "${CLAUDE_PLUGIN_ROOT}/hooks/x.py""#,
        r#""${CLAUDE_PLUGIN_ROOT}/hooks/run-hook.cmd" session-start"#,
        r#"sh "${CLAUDE_PLUGIN_ROOT}/skills/roadmap/scripts/python.sh" --hook "${CLAUDE_PLUGIN_ROOT}/hooks/roadmap_hook.py" stop"#,
        r#"python3 "${CLAUDE_PLUGIN_ROOT}/hooks/pretooluse.py""#,
        r#"node "${CLAUDE_PLUGIN_ROOT}/hooks/guard-printable-mesh.js""#,
        r#"${CLAUDE_PLUGIN_ROOT}/hooks/run.sh ; node ${CLAUDE_PLUGIN_ROOT}/x.js ; sh ${PLUGIN_ROOT}/a.sh https://example.org/x"#,
        r#"echo done >> log ; cd "$CLAUDE_PROJECT_DIR" && ./check.sh ; prettier --write "$FILE" ; sh -c "echo $HOME" ; command -v node"#,
        "uvx --index-url https://pypi.org/simple pkg==1.0.0 ; npx --registry=https://registry.npmjs.org pkg@1.0.0",
        "node server.js ; python -m pkg ; ./run.sh ; echo hi ; uvx pkg==1.0 ; npx pkg@1.2.3",
        "echo done 2>&1 | bash ./run.sh",
        "cat local.py | python",
        "npm install ; npm ci ; npm install --ignore-scripts",
        r#"node -e 'console.log("@latest")' ; python -c 'print("@latest")' ; perl -e 'print "@latest"' ; ruby -e 'puts "@latest"'"#,
    ] {
        assert_launch_cases(&[(command, &[], None)]);
    }
}

#[test]
fn shell_payloads_and_added_wrappers_keep_fetches_visible() {
    use super::{UNKNOWN_FETCH as unknown, UNPINNED_LAUNCH as unpinned};
    assert_launch_cases(&[
        ("bash -c -e 'npx pkg'", &[], Some(unpinned)),
        ("bash -c -- 'npx pkg'", &[], Some(unpinned)),
        ("bash", &["-c", "-e", "npx pkg"], Some(unpinned)),
        ("bash", &["-c", "--", "npx pkg"], Some(unpinned)),
        ("eval 'npx pkg'", &[], Some(unpinned)),
        ("su -c 'npx pkg' account", &[], Some(unpinned)),
        ("su account -c 'npx pkg'", &[], Some(unpinned)),
        ("ssh host 'npx pkg'", &[], Some(unpinned)),
        ("ssh -p 22 host npx pkg", &[], Some(unpinned)),
        ("ssh host 'for'", &[], Some(unknown)),
        ("script -c 'npx pkg' log", &[], Some(unpinned)),
        ("doas -u user npx pkg", &[], Some(unpinned)),
        ("caffeinate -i npx pkg", &[], Some(unpinned)),
        ("arch -arm64 npx pkg", &[], Some(unpinned)),
        ("ionice -c 2 -n 4 npx pkg", &[], Some(unpinned)),
        ("chrt -r 5 npx pkg", &[], Some(unpinned)),
        ("taskset -c 0-3 npx pkg", &[], Some(unpinned)),
        ("unbuffer npx pkg", &[], Some(unpinned)),
        ("flock /tmp/lock npx pkg", &[], Some(unpinned)),
        ("flock /tmp/lock -c 'npx pkg'", &[], Some(unpinned)),
        ("docker exec c npx pkg", &[], Some(unpinned)),
        ("podman exec -i c npx pkg", &[], Some(unpinned)),
        ("docker exec c sh -c", &[], Some(unknown)),
        ("curl https://example.org/a.py | python", &[], Some(unknown)),
        (
            "curl https://example.org/a.py | tee local | python3",
            &[],
            Some(unknown),
        ),
        ("sh -c 'echo done >> log; npx pkg'", &[], Some(unpinned)),
        ("echo $(printf x)", &[], Some(unknown)),
        ("echo $VAR 2>&1 ; npx pkg", &[], Some(unpinned)),
        ("npx `echo pkg`", &[], Some(unknown)),
    ]);
}

#[test]
fn install_commands_warn_for_added_packages_and_only_http_registry_overrides() {
    use super::{UNKNOWN_FETCH as unknown, UNPINNED_LAUNCH as unpinned};
    assert_launch_cases(&[
        ("uv pip install pkg", &[], Some(unpinned)),
        ("uv run --with pkg tool", &[], Some(unpinned)),
        ("uv run --with=pkg tool", &[], Some(unpinned)),
        ("npm install pkg", &[], Some(unpinned)),
        ("npm i --save-dev pkg", &[], Some(unpinned)),
        ("yarn add pkg", &[], Some(unpinned)),
        ("pnpm add pkg", &[], Some(unpinned)),
        ("bun add pkg", &[], Some(unpinned)),
        ("pipx install pkg", &[], Some(unpinned)),
        ("podman run image", &[], Some(unpinned)),
        (
            "npx --registry http://example.org pkg@1.2.3",
            &[],
            Some(unknown),
        ),
        (
            "uvx --index-url=http://example.org pkg==1.2.3",
            &[],
            Some(unknown),
        ),
        ("uvx --index-url=https://example.org pkg==1.2.3", &[], None),
        (
            "npx --registry https://example.org pkg",
            &[],
            Some(unpinned),
        ),
    ]);
}

#[test]
fn subshells_and_hidden_commands_reveal_unpinned_runners() {
    use super::{UNKNOWN_FETCH as unknown, UNPINNED_LAUNCH as unpinned};
    assert_launch_cases(&[
        ("(npx pkg)", &[], Some(unpinned)),
        ("( npx pkg )", &[], Some(unpinned)),
        ("cd x; (npx pkg)", &[], Some(unpinned)),
        ("echo hi && (npx pkg)", &[], Some(unpinned)),
        ("time (npx pkg)", &[], Some(unpinned)),
        (r#"sh -c "(npx pkg)""#, &[], Some(unpinned)),
        ("(cd x && npx pkg)", &[], Some(unpinned)),
        ("{ npx pkg; }", &[], Some(unpinned)),
        ("! (npx pkg)", &[], Some(unpinned)),
        ("((npx pkg))", &[], Some(unpinned)),
        ("(echo hi; npx pkg@1.0.0)", &[], None),
        ("function f { npx pkg; }; f", &[], Some(unknown)),
        ("f() { npx pkg; }; f", &[], Some(unknown)),
        ("case value in value) npx pkg ;; esac", &[], Some(unknown)),
        ("trap 'npx pkg' EXIT", &[], Some(unpinned)),
        ("trap 'npx pkg@1.0.0' EXIT", &[], None),
        (r"find . -exec npx pkg {} \;", &[], Some(unpinned)),
        (r"find . -execdir npx pkg {} +", &[], Some(unpinned)),
        ("parallel npx pkg ::: a", &[], Some(unpinned)),
        ("parallel 'npx pkg' ::: a", &[], Some(unpinned)),
        ("find . -name '*.md'", &[], None),
    ]);
}

#[test]
fn process_substitution_and_unresolved_programs_warn() {
    use super::UNKNOWN_FETCH as unknown;
    assert_launch_cases(&[
        ("bash <(curl http://example.org/x)", &[], Some(unknown)),
        ("source <(curl http://example.org/x)", &[], Some(unknown)),
        (". <(curl http://example.org/x)", &[], Some(unknown)),
        ("sh < <(curl http://example.org/x)", &[], Some(unknown)),
        ("echo data > >(npx pkg)", &[], Some(unknown)),
        ("$RUNNER pkg", &[], Some(unknown)),
        ("X=npx; $X pkg", &[], Some(unknown)),
        ("$'npx' pkg", &[], Some(unknown)),
        (r"npx\ pkg", &[], Some(unknown)),
        (r"n\px pkg", &[], Some(unknown)),
        ("env $RUNNER pkg", &[], Some(unknown)),
        ("$OTHER_ROOT/npx pkg", &[], Some(unknown)),
        ("$CLAUDE_PROJECT_DIR/bin/local.sh", &[], None),
        ("$PLUGIN_ROOT/bin/local.sh", &[], None),
        ("echo '<(curl x)'", &[], None),
    ]);
}

#[test]
fn pinned_installs_and_tagged_images_are_quiet_without_masking_unpinned_packages() {
    use super::{UNKNOWN_FETCH as unknown, UNPINNED_LAUNCH as unpinned};
    assert_launch_cases(&[
        ("npm install pkg@1.0.0", &[], None),
        ("npm install -g pkg@1.0.0", &[], None),
        ("npm install pkg@1.0.0 other", &[], Some(unpinned)),
        ("pip install pkg==1.0.0", &[], None),
        ("pip install .", &[], None),
        ("pip install -e .", &[], None),
        ("pip install -r requirements.txt", &[], None),
        ("pip install -r requirements.txt other", &[], Some(unpinned)),
        (
            "pip install pkg==1.0.0 --index-url http://example.org",
            &[],
            Some(unknown),
        ),
        ("docker run image:1.0", &[], None),
        ("podman run registry.example.org:5000/image:tag", &[], None),
        (
            "docker run registry.example.org:5000/image",
            &[],
            Some(unpinned),
        ),
        ("docker run image:latest", &[], Some(unpinned)),
        ("pnpm --color dlx pkg", &[], Some(unpinned)),
        ("npm -ws exec pkg", &[], Some(unpinned)),
        ("bun --foo bar x pkg", &[], Some(unpinned)),
        ("bun --foo bar x pkg@1.0.0", &[], None),
        ("bun --foo bar unknown pkg", &[], Some(unknown)),
    ]);
}

#[test]
fn local_program_paths_and_arithmetic_do_not_warn_about_fetches() {
    use super::{UNKNOWN_FETCH as unknown, UNPINNED_LAUNCH as unpinned};
    assert_launch_cases(&[
        ("$HOME/bin/check", &[], None),
        ("${HOME}/bin/check", &[], None),
        (r#""$HOME/bin/check" start"#, &[], None),
        ("~/bin/check", &[], None),
        ("$PWD/bin/check", &[], None),
        ("$TMPDIR/bin/check", &[], None),
        ("$CLAUDE_PLUGIN_DATA/bin/check", &[], None),
        ("${XDG_DATA_HOME:-/tmp/data}/bin/check", &[], None),
        (
            r#""${XDG_DATA_HOME:-${HOME}/.local/share}/bin/check" start"#,
            &[],
            None,
        ),
        ("$VAR start", &[], Some(unknown)),
        ("$1 start", &[], Some(unknown)),
        ("$@ start", &[], Some(unknown)),
        ("echo $((1 + (2 * 3)))", &[], None),
        (r#"echo "$((1 + 2))"; npx pkg"#, &[], Some(unpinned)),
        ("echo $((1 + $(printf 2)))", &[], Some(unknown)),
    ]);
}

#[test]
fn local_installs_and_pip_switches_stay_quiet() {
    use super::UNPINNED_LAUNCH as unpinned;
    assert_launch_cases(&[
        ("npm install ./local", &[], None),
        ("npm install .", &[], None),
        ("npm install ../x", &[], None),
        ("npm install file:../x", &[], None),
        ("pip install x.whl", &[], None),
        ("pip install x.tar.gz", &[], None),
        ("pip install x.zip", &[], None),
        ("pip install x.tar.bz2", &[], None),
        ("pip install dist/project", &[], None),
        ("pip install -e dist/project", &[], None),
        (
            "pip install --user -U --upgrade --require-hashes --no-deps -q --quiet --break-system-packages x.whl",
            &[],
            None,
        ),
        ("pip install --upgrade --quiet pkg", &[], Some(unpinned)),
        ("pip install https://example.org/x.whl", &[], Some(unpinned)),
        (
            "pip install git+https://example.org/x.tar.gz",
            &[],
            Some(unpinned),
        ),
        ("npm install ./local pkg", &[], Some(unpinned)),
    ]);
}

#[test]
fn remote_pip_inputs_and_interactive_find_commands_warn() {
    use super::{UNKNOWN_FETCH as unknown, UNPINNED_LAUNCH as unpinned};
    assert_launch_cases(&[
        (
            "pip install -r https://example.org/requirements.txt",
            &[],
            Some(unknown),
        ),
        (
            "pip install --requirement http://example.org/requirements.txt",
            &[],
            Some(unknown),
        ),
        (
            "pip install --requirement=https://example.org/requirements.txt",
            &[],
            Some(unknown),
        ),
        (
            "pip install -c https://example.org/constraints.txt pkg==1.0",
            &[],
            Some(unknown),
        ),
        (
            "pip install --constraint http://example.org/constraints.txt pkg==1.0",
            &[],
            Some(unknown),
        ),
        (
            "pip install --constraint=https://example.org/constraints.txt pkg==1.0",
            &[],
            Some(unknown),
        ),
        (
            "pip install --constraint=constraints.txt pkg==1.0",
            &[],
            None,
        ),
        (
            "pip install -rhttps://example.org/requirements.txt",
            &[],
            Some(unknown),
        ),
        (r"find . -ok npx pkg {} \;", &[], Some(unpinned)),
        (r"find . -okdir npx pkg {} \;", &[], Some(unpinned)),
        (r"find . -okdir npx pkg@1.0.0 {} \;", &[], None),
    ]);
}

#[test]
fn remote_mcp_warnings_identify_plain_http_and_exclude_loopback() {
    use super::launch_warnings;

    for (url, remote, unencrypted) in [
        ("https://example.org/mcp", true, false),
        ("http://example.org/mcp", true, true),
        ("http://localhost.example.org/mcp", true, true),
        ("http://127.0.0.1:8080/mcp", false, false),
        ("http://localhost:abc/mcp", true, true),
        ("http://[::1]:8080/mcp", false, false),
        ("https://LOCALHOST/mcp", false, false),
    ] {
        let warning = launch_warnings(None, &[], Some(url));
        assert_eq!(warning.is_some(), remote, "{url}");
        if let Some(warning) = warning {
            assert_eq!(warning.tier, Tier::Strong, "{url}");
            assert!(
                warning
                    .phrase
                    .contains("talks to a server it does not control"),
                "{url}"
            );
            assert_eq!(
                warning.phrase.contains("not encrypted"),
                unencrypted,
                "{url}"
            );
        }
    }
}
