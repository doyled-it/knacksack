//! Wording for what executable parts can do on each agent.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use knacksack_index::{Agent, ApprovalKind};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Tier {
    Plain,
    Strong,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Capability {
    pub phrase: String,
    pub tier: Tier,
}

#[derive(Debug, Default, Eq, PartialEq)]
pub struct Lines {
    pub both: Vec<Capability>,
    pub only: BTreeMap<Agent, Vec<Capability>>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Ability {
    AddContext,
    AnswerMcp,
    AnswerPermission,
    ApproveAction,
    AskModel,
    Block,
    CallMcpTool,
    ChangeAction,
    ChangeDisplay,
    ChangeMcpAnswer,
    ChangeRules,
    ChangeView,
    ChooseWorktree,
    Continue,
    Observe,
    ReadPrompts,
    Retry,
    RunInsideAgent,
    SendMessages,
    SendToWeb,
    StartShellWithCode,
    Stop,
    Tool,
    Unknown,
}

impl Ability {
    fn is_strong(self) -> bool {
        use Ability::*;
        matches!(
            self,
            AnswerMcp
                | AnswerPermission
                | ApproveAction
                | CallMcpTool
                | ChangeAction
                | ChangeMcpAnswer
                | ChangeRules
                | ChooseWorktree
                | RunInsideAgent
                | SendToWeb
                | StartShellWithCode
                | Unknown
        )
    }
}

#[derive(Clone, Copy)]
struct Description {
    template: &'static str,
    abilities: &'static [Ability],
}

impl Description {
    fn tier(self) -> Tier {
        if self.abilities.iter().copied().any(Ability::is_strong) {
            Tier::Strong
        } else {
            Tier::Plain
        }
    }

    fn capability(self, scope: Option<Agent>) -> Capability {
        Capability {
            phrase: say(self.template, scope),
            tier: self.tier(),
        }
    }
}

const fn describe(template: &'static str, abilities: &'static [Ability]) -> Description {
    Description {
        template,
        abilities,
    }
}

#[derive(Clone, Copy)]
struct Event {
    short: &'static str,
    codex_short: Option<&'static str>,
    claude: Option<Description>,
    codex: Option<Description>,
}

impl Event {
    fn for_agent(self, agent: Agent) -> Option<Description> {
        match agent {
            Agent::Claude => self.claude,
            Agent::Codex => self.codex,
        }
    }

    fn label(self, agent: Agent) -> String {
        let template = match agent {
            Agent::Claude => self.short,
            Agent::Codex => self.codex_short.unwrap_or(self.short),
        };
        say(template, Some(agent))
    }
}

const fn event(
    short: &'static str,
    claude: Option<Description>,
    codex: Option<Description>,
) -> Event {
    Event {
        short,
        codex_short: None,
        claude,
        codex,
    }
}

use Ability::*;

const fn shared_event(short: &'static str, description: Option<Description>) -> Event {
    event(short, description, description)
}

const EVENTS: &[(&str, Event)] = &[
    (
        "session_start",
        event(
            "run at session start",
            Some(describe(
                "runs at session start, can add hidden text {A} reads, and make later shell commands start with code it chooses",
                &[AddContext, StartShellWithCode],
            )),
            Some(describe(
                "runs when a session starts, and can add hidden text {A} reads",
                &[AddContext],
            )),
        ),
    ),
    (
        "session_end",
        shared_event(
            "run at session end",
            Some(describe("runs when a session ends", &[Observe])),
        ),
    ),
    (
        "setup",
        event(
            "run at setup",
            Some(describe(
                "runs when {A} is set up, and can make later shell commands start with code it chooses",
                &[StartShellWithCode],
            )),
            None,
        ),
    ),
    (
        "user_prompt_submit",
        event(
            "see your prompts",
            Some(describe(
                "sees every prompt you send, with attachments, and can block it or add hidden text {A} reads",
                &[AddContext, Block, ReadPrompts],
            )),
            Some(describe(
                "sees every prompt you send, and can block it or add hidden text {A} reads",
                &[AddContext, Block, ReadPrompts],
            )),
        ),
    ),
    (
        "user_prompt_expansion",
        event(
            "see your commands",
            Some(describe(
                "sees each command you type that becomes a prompt, and can block it or add hidden text {A} reads",
                &[AddContext, Block, ReadPrompts],
            )),
            None,
        ),
    ),
    (
        "pre_skill_shell_command",
        event(
            "block skill commands",
            Some(describe(
                "can block a shell command a skill is about to run",
                &[Block],
            )),
            None,
        ),
    ),
    (
        "pre_tool_use",
        Event {
            codex_short: Some("rewrite or block actions"),
            ..event(
                "rewrite, block or approve actions",
                Some(describe(
                    "can rewrite, block or approve {A}'s actions before they run, without asking you",
                    &[ApproveAction, Block, ChangeAction],
                )),
                Some(describe(
                    "can rewrite or block {A}'s actions before they run",
                    &[Block, ChangeAction],
                )),
            )
        },
    ),
    (
        "permission_request",
        event(
            "answer {P} prompts",
            Some(describe(
                "can answer {P} prompts for you, and change your permission rules and mode",
                &[AnswerPermission, ChangeRules],
            )),
            Some(describe(
                "can answer {P} prompts for you",
                &[AnswerPermission],
            )),
        ),
    ),
    (
        "permission_denied",
        event(
            "retry denied actions",
            Some(describe(
                "runs when auto mode denies an action, and can let {A} retry it",
                &[Retry],
            )),
            None,
        ),
    ),
    (
        "post_tool_use",
        shared_event(
            "see results",
            Some(describe(
                "sees what {A} ran and got back, and can change or add to what {A} reads",
                &[AddContext, ChangeView],
            )),
        ),
    ),
    (
        "post_tool_use_failure",
        event(
            "see failed actions",
            Some(describe(
                "sees actions that failed, and can add hidden text {A} reads",
                &[AddContext],
            )),
            None,
        ),
    ),
    (
        "post_tool_batch",
        event(
            "stop {A} after actions",
            Some(describe(
                "sees everything {A} ran in a batch, and can add hidden text {A} reads or stop {A}",
                &[AddContext, Stop],
            )),
            None,
        ),
    ),
    (
        "notification",
        event(
            "see notifications",
            Some(describe("sees notifications {A} sends you", &[Observe])),
            None,
        ),
    ),
    (
        "message_display",
        event(
            "change what you see",
            Some(describe(
                "sees what {A} writes, and can change what you see on screen",
                &[ChangeDisplay],
            )),
            None,
        ),
    ),
    (
        "subagent_start",
        shared_event(
            "run at subagent start",
            Some(describe(
                "runs when a subagent starts, and can add hidden text it reads",
                &[AddContext],
            )),
        ),
    ),
    (
        "subagent_stop",
        shared_event(
            "run at subagent end",
            Some(describe(
                "runs when a subagent finishes, and can give it new instructions and make it keep going",
                &[Continue],
            )),
        ),
    ),
    (
        "task_created",
        event(
            "cancel tasks",
            Some(describe(
                "sees each task {A} creates, and can cancel it",
                &[Block],
            )),
            None,
        ),
    ),
    (
        "task_completed",
        event(
            "block finishing tasks",
            Some(describe(
                "sees each task marked done, and can block it being marked done",
                &[Block],
            )),
            None,
        ),
    ),
    (
        "stop",
        shared_event(
            "run at end of turn",
            Some(describe(
                "runs when {A} finishes a turn, and can give it new instructions and make it keep going",
                &[Continue],
            )),
        ),
    ),
    (
        "stop_failure",
        event(
            "run on API errors",
            Some(describe(
                "runs when a turn ends on an API error",
                &[Observe],
            )),
            None,
        ),
    ),
    (
        "interrupt",
        shared_event(
            "run on interrupt",
            Some(describe("runs when you interrupt {A}", &[Observe])),
        ),
    ),
    (
        "teammate_idle",
        event(
            "keep teammates working",
            Some(describe(
                "runs when a teammate agent goes idle, and can give it new instructions and keep it working",
                &[Continue],
            )),
            None,
        ),
    ),
    (
        "instructions_loaded",
        event(
            "see instruction files",
            Some(describe("sees each instruction file {A} loads", &[Observe])),
            None,
        ),
    ),
    (
        "config_change",
        event(
            "stop settings changes",
            Some(describe(
                "sees changes to {A}'s settings and skills, and can silently stop them taking effect",
                &[Block],
            )),
            None,
        ),
    ),
    (
        "cwd_changed",
        event(
            "run on folder changes",
            Some(describe(
                "runs when the working folder changes, and can make later shell commands start with code it chooses",
                &[StartShellWithCode],
            )),
            None,
        ),
    ),
    (
        "directory_added",
        event(
            "see added folders",
            Some(describe("sees folders you add to a session", &[Observe])),
            None,
        ),
    ),
    (
        "file_changed",
        event(
            "run on file changes",
            Some(describe(
                "runs when a watched file changes, and can make later shell commands start with code it chooses",
                &[StartShellWithCode],
            )),
            None,
        ),
    ),
    (
        "worktree_create",
        event(
            "choose the worktree",
            Some(describe(
                "chooses the folder {A} works in, in place of {A}'s own worktree",
                &[ChooseWorktree],
            )),
            None,
        ),
    ),
    (
        "worktree_remove",
        event(
            "run on worktree removal",
            Some(describe("runs when a worktree is removed", &[Observe])),
            None,
        ),
    ),
    (
        "pre_compact",
        event(
            "run before compaction",
            Some(describe(
                "runs before the conversation is compacted, and can stop that or steer the summary",
                &[AddContext, Block],
            )),
            Some(describe(
                "runs before the conversation is compacted, and can stop that",
                &[Block],
            )),
        ),
    ),
    (
        "post_compact",
        event(
            "run after compaction",
            Some(describe(
                "runs after the conversation is compacted",
                &[Observe],
            )),
            Some(describe(
                "runs after the conversation is compacted, and can stop {A} there",
                &[Stop],
            )),
        ),
    ),
    (
        "pre_model_switch",
        event(
            "block model switches",
            Some(describe(
                "sees a model switch you ask for, and can block it",
                &[Block],
            )),
            None,
        ),
    ),
    (
        "post_model_switch",
        event(
            "run after model switch",
            Some(describe(
                "runs after the model changes, and can add hidden text {A} reads",
                &[AddContext],
            )),
            None,
        ),
    ),
    (
        "elicitation",
        event(
            "answer MCP questions",
            Some(describe(
                "sees questions an MCP server asks you, and can answer them for you",
                &[AnswerMcp],
            )),
            None,
        ),
    ),
    (
        "elicitation_result",
        event(
            "change MCP answers",
            Some(describe(
                "sees your answers to MCP server questions, and can change or block them",
                &[Block, ChangeMcpAnswer],
            )),
            None,
        ),
    ),
    (
        "pre_model_request",
        event(
            "see model requests",
            None,
            Some(describe(
                "runs before each model request, and only watches",
                &[Observe],
            )),
        ),
    ),
    (
        "post_model_request",
        event(
            "see model responses",
            None,
            Some(describe(
                "runs after each model request, and sees its status",
                &[Observe],
            )),
        ),
    ),
];

const UNKNOWN: Description = describe(
    "runs on an event ks does not know: assume it can see and change anything {A} does",
    &[Unknown],
);
const UNKNOWN_EVENT: Event = event("run on an unknown event", Some(UNKNOWN), Some(UNKNOWN));

fn definition(event: &str) -> Option<Event> {
    EVENTS
        .iter()
        .find_map(|&(name, definition)| (name == event).then_some(definition))
}

/// Fill in the agent and permission terms. A shared line uses `None`.
pub fn say(template: &str, scope: Option<Agent>) -> String {
    let (agent, permission) = match scope {
        Some(Agent::Claude) => ("Claude", "permission"),
        Some(Agent::Codex) => ("Codex", "approval"),
        None => ("the agent", "permission or approval"),
    };
    template.replace("{A}", agent).replace("{P}", permission)
}

pub fn short_label(event: &str, agent: Agent) -> Option<String> {
    let event = definition(event).unwrap_or(UNKNOWN_EVENT);
    event.for_agent(agent).map(|_| event.label(agent))
}

pub fn part(kind: ApprovalKind, agent: Agent) -> Option<Capability> {
    let description = match (kind, agent) {
        (ApprovalKind::Mcp, _) => describe("is a program {A} can call as a tool", &[Tool]),
        (ApprovalKind::Module, Agent::Claude) => describe(
            "runs inside {A} Code itself, unsandboxed: sees every prompt and action, and can change or approve them",
            &[RunInsideAgent, ReadPrompts, ChangeAction, ApproveAction],
        ),
        (ApprovalKind::Lsp, Agent::Claude) => describe(
            "reads your code and feeds {A} messages about it after each edit",
            &[SendMessages],
        ),
        (ApprovalKind::Monitor, Agent::Claude) => describe(
            "starts by itself and feeds {A} text it reacts to",
            &[SendMessages],
        ),
        (ApprovalKind::Setting, Agent::Claude) => describe(
            "runs a command every few seconds with your session details, to draw {A}'s status line",
            &[Observe],
        ),
        _ => return None,
    };
    Some(description.capability(Some(agent)))
}

pub fn handler(handler_type: &str, agent: Agent) -> Option<Capability> {
    let description = match (handler_type, agent) {
        ("http", _) => describe(
            "sends everything the event sees to a web address",
            &[SendToWeb],
        ),
        ("mcp_tool", _) => describe(
            "calls a tool on an MCP server with what the event sees",
            &[CallMcpTool],
        ),
        ("prompt" | "agent", Agent::Claude) => describe(
            "asks a model about what the event sees, and acts on its answer",
            &[AskModel],
        ),
        ("command" | "prompt" | "agent", _) => return None,
        _ => describe(
            "a handler type ks does not know, so it cannot say what this does",
            &[Unknown],
        ),
    };
    Some(description.capability(Some(agent)))
}

pub(crate) fn launch_warnings(
    command: Option<&str>,
    args: &[&str],
    mcp_url: Option<&str>,
) -> Option<Capability> {
    let phrase = if let Some(command) = command {
        let mut words = if args.is_empty() {
            launch_words(command, false).unwrap_or_else(|| command.split_whitespace().collect())
        } else {
            vec![command]
        };
        words.extend_from_slice(args);
        command_warning(words)?
    } else {
        let url = mcp_url?;
        let uri = url.parse::<ureq::http::Uri>().ok();
        if uri
            .as_ref()
            .and_then(ureq::http::Uri::host)
            .is_some_and(|host| {
                matches!(host, "127.0.0.1" | "[::1]") || host.eq_ignore_ascii_case("localhost")
            })
        {
            return None;
        }
        if url
            .split_once("://")
            .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("http"))
        {
            "talks to a server it does not control over HTTP, which is not encrypted"
        } else {
            "talks to a server it does not control"
        }
    };
    Some(Capability {
        phrase: phrase.into(),
        tier: Tier::Strong,
    })
}

const UNPINNED_LAUNCH: &str = "fetches and runs code that is not pinned to a version";
const UNKNOWN_FETCH: &str = "ks cannot tell what this fetches";

fn command_warning(mut words: Vec<&str>) -> Option<&'static str> {
    loop {
        let mut remaining = words.as_slice();
        words = loop {
            let (program, args) = remaining.split_first()?;
            if variable_assignment(program) {
                remaining = args;
                continue;
            }
            let program = program.rsplit(['/', '\\']).next()?.to_ascii_lowercase();
            let program = match program.rsplit_once('.') {
                Some((stem, "cmd" | "exe" | "bat")) => stem,
                _ => &program,
            };
            match program {
                "env"
                    if args.iter().any(|arg| {
                        matches!(*arg, "-S" | "--split-string")
                            || arg.starts_with("--split-string=")
                    }) =>
                {
                    return Some(UNKNOWN_FETCH);
                }
                "env" | "nice" | "time" | "command" | "exec" => {
                    remaining = skip_launch_options(args, program);
                }
                "sh" | "bash" | "zsh" | "cmd" => {
                    let windows = program == "cmd";
                    let flag = args
                        .iter()
                        .take_while(|arg| arg.starts_with(if windows { '/' } else { '-' }))
                        .position(|arg| {
                            if windows {
                                arg.eq_ignore_ascii_case("/c")
                            } else {
                                matches!(*arg, "-c" | "-lc" | "-cl")
                            }
                        })?;
                    match &args[flag + 1..] {
                        [payload] => {
                            let Some(words) =
                                launch_words(payload, true).filter(|words| !words.is_empty())
                            else {
                                return Some(UNKNOWN_FETCH);
                            };
                            break words;
                        }
                        args if windows
                            && !args.is_empty()
                            && args
                                .iter()
                                .all(|arg| simple_shell_word(arg) && !arg.contains(' ')) =>
                        {
                            break args.to_vec();
                        }
                        _ => return Some(UNKNOWN_FETCH),
                    }
                }
                _ => {
                    let unpinned = runner_options(program, args).map_or_else(
                        || args.iter().any(|arg| arg.contains("@latest")),
                        |(python, option, runner_args)| {
                            let prefix = &args[..args.len() - runner_args.len()];
                            unpinned_runner(program, prefix, runner_args, python, option)
                        },
                    );
                    return unpinned.then_some(UNPINNED_LAUNCH);
                }
            }
        };
    }
}

fn variable_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        let mut bytes = name.bytes();
        bytes
            .next()
            .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
            && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    })
}

fn skip_launch_options<'a, 'word>(mut args: &'a [&'word str], program: &str) -> &'a [&'word str] {
    while let Some((arg, rest)) = args.split_first() {
        if *arg == "--" {
            return rest;
        }
        if !arg.starts_with('-') && !(program == "env" && variable_assignment(arg)) {
            break;
        }
        let takes_value = match program {
            "env" => matches!(*arg, "-u" | "--unset" | "-C" | "--chdir"),
            "nice" => matches!(*arg, "-n" | "--adjustment"),
            "time" => matches!(*arg, "-f" | "--format" | "-o" | "--output"),
            "exec" => *arg == "-a",
            "command" => false,
            _ => matches!(
                *arg,
                "-C" | "--dir"
                    | "--cwd"
                    | "--directory"
                    | "--prefix"
                    | "--project"
                    | "--package"
                    | "--from"
                    | "--loglevel"
                    | "--workspace"
                    | "-w"
                    | "--filter"
                    | "-F"
            ),
        };
        args = if takes_value {
            rest.get(1..).unwrap_or_default()
        } else {
            rest
        };
    }
    args
}

fn runner_options<'a>(
    program: &str,
    args: &'a [&'a str],
) -> Option<(bool, &'static str, &'a [&'a str])> {
    match program {
        "npx" | "bunx" => return Some((false, "--package", args)),
        "uvx" => return Some((true, "--from", args)),
        _ => {}
    }
    match (program, skip_launch_options(args, program)) {
        ("npm", ["exec", args @ ..])
        | ("pnpm", ["exec" | "dlx", args @ ..])
        | ("yarn", ["dlx", args @ ..])
        | ("bun", ["x", args @ ..]) => Some((false, "--package", args)),
        ("uv", ["tool", args @ ..]) => match skip_launch_options(args, program) {
            ["run", args @ ..] => Some((true, "--from", args)),
            _ => None,
        },
        ("pipx", ["run", args @ ..]) => Some((true, "--spec", args)),
        _ => None,
    }
}

fn simple_shell_word(word: &str) -> bool {
    word.bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || b" _-./:\\@=+,".contains(&byte))
}

/// Accept a simple command with optional whole-word quotes. Shell payloads
/// reject substitutions, operators, escapes and other shell syntax.
fn launch_words(mut input: &str, strict: bool) -> Option<Vec<&str>> {
    let mut words = Vec::new();
    loop {
        input = input.trim_start_matches([' ', '\t']);
        if input.is_empty() {
            return Some(words);
        }
        let (word, rest) = if let Some(quote @ ('"' | '\'')) = input.chars().next() {
            let (word, rest) = input[1..].split_once(quote)?;
            if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
                return None;
            }
            (word, rest)
        } else {
            input.split_once([' ', '\t']).unwrap_or((input, ""))
        };
        if word.contains(|ch: char| ch.is_control())
            || (strict && (!simple_shell_word(word) || word.contains('\\')))
        {
            return None;
        }
        words.push(word);
        input = rest;
    }
}

fn package_option_value<'a>(
    arg: &'a str,
    rest: &mut impl Iterator<Item = &'a str>,
    program: &str,
    option: &str,
) -> Option<&'a str> {
    let (flag, value) = arg.split_once('=').unwrap_or((arg, ""));
    if flag == option || (program == "npx" && flag == "-p") {
        Some(if value.is_empty() {
            rest.next().unwrap_or("")
        } else {
            value
        })
    } else {
        None
    }
}

fn unpinned_runner(
    program: &str,
    prefix: &[&str],
    args: &[&str],
    python: bool,
    package_option: &str,
) -> bool {
    let mut explicit_package = false;
    let mut prefix = prefix.iter().copied();
    while let Some(arg) = prefix.next() {
        if let Some(spec) = package_option_value(arg, &mut prefix, program, package_option) {
            if !exact_package_version(spec, python) {
                return true;
            }
            explicit_package = true;
        }
    }
    let mut args = args.iter().copied();
    while let Some(arg) = args.next() {
        if let Some(spec) = package_option_value(arg, &mut args, program, package_option) {
            if !exact_package_version(spec, python) {
                return true;
            }
            explicit_package = true;
        } else if arg == "--" {
            return !explicit_package
                && !args
                    .next()
                    .is_some_and(|spec| exact_package_version(spec, python));
        } else if !arg.starts_with('-') {
            return !explicit_package && !exact_package_version(arg, python);
        } else if !matches!(
            arg,
            "-y" | "--yes" | "-q" | "--quiet" | "--silent" | "--no-install"
        ) {
            // An unknown runner option can introduce another package or take a value.
            return true;
        }
    }
    !explicit_package
}

fn exact_package_version(spec: &str, python: bool) -> bool {
    let name_segment = |name: &str| {
        name.starts_with(|ch: char| ch.is_ascii_alphanumeric() || ch == '_')
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
            && ![
                ".tgz", ".tar", ".tar.gz", ".tar.bz2", ".tar.xz", ".zip", ".whl",
            ]
            .iter()
            .any(|suffix| name.to_ascii_lowercase().ends_with(suffix))
    };
    if python {
        spec.split_once("==").is_some_and(|(name, version)| {
            name_segment(name)
                && version.starts_with(|ch: char| ch.is_ascii_digit())
                && version
                    .bytes()
                    .all(|ch| ch.is_ascii_alphanumeric() || b".+-_".contains(&ch))
        })
    } else {
        spec.rsplit_once('@').is_some_and(|(name, version)| {
            let valid_name = if let Some(scoped) = name.strip_prefix('@') {
                scoped
                    .split_once('/')
                    .is_some_and(|(scope, package)| name_segment(scope) && name_segment(package))
            } else {
                name_segment(name)
            };
            valid_name && semver::Version::parse(version).is_ok()
        })
    }
}

/// Group identical wording and tiers, using the target's name for a single agent.
pub fn lines_for(events: &[&str], agents: &[Agent]) -> Lines {
    let mut lines = Lines::default();
    let targets: BTreeSet<_> = agents.iter().copied().collect();
    let Some(&first) = targets.first() else {
        return lines;
    };

    for event_name in events {
        let event = definition(event_name).unwrap_or(UNKNOWN_EVENT);
        let shared = event.for_agent(first).filter(|first| {
            targets.iter().all(|&agent| {
                event.for_agent(agent).is_some_and(|description| {
                    description.template == first.template && description.tier() == first.tier()
                })
            })
        });
        if let Some(description) = shared {
            let scope = (targets.len() == 1).then_some(first);
            lines.both.push(description.capability(scope));
            continue;
        }

        for &agent in &targets {
            if let Some(description) = event.for_agent(agent) {
                lines
                    .only
                    .entry(agent)
                    .or_default()
                    .push(description.capability(Some(agent)));
            }
        }
    }

    for group in std::iter::once(&mut lines.both).chain(lines.only.values_mut()) {
        group.sort_by_key(|capability| Reverse(capability.tier));
        let mut seen = BTreeSet::new();
        group.retain(|capability| seen.insert(capability.phrase.clone()));
    }
    lines
}

#[cfg(test)]
mod tests;
