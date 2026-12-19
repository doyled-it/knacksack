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
    if let Some(command) = command {
        let risk = if args.is_empty() {
            shell_warning(command, 0)
        } else {
            command_warning(command, args, false, 0)
        }?;
        return Some(strong(match risk {
            Risk::Unpinned => UNPINNED_LAUNCH,
            Risk::Unknown => UNKNOWN_FETCH,
        }));
    }
    let url = mcp_url?;
    (!loopback_url(url)).then(|| {
        strong(if http_url(url) {
            REMOTE_HTTP
        } else {
            "talks to a server it does not control"
        })
    })
}

const UNPINNED_LAUNCH: &str = "fetches and runs code that is not pinned to a version";
const UNKNOWN_FETCH: &str = "ks cannot tell what this fetches";
const REMOTE_HTTP: &str = "talks to a server it does not control over HTTP, which is not encrypted";

fn strong(phrase: &str) -> Capability {
    Capability {
        phrase: phrase.into(),
        tier: Tier::Strong,
    }
}

fn http_url(url: &str) -> bool {
    url.split_once("://")
        .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("http"))
}

fn loopback_url(url: &str) -> bool {
    let Ok(uri) = url.parse::<ureq::http::Uri>() else {
        return false;
    };
    let Some(host) = uri.host() else { return false };
    if !matches!(host, "127.0.0.1" | "[::1]") && !host.eq_ignore_ascii_case("localhost") {
        return false;
    }
    // Uri::port() returns None for both absent and invalid ports.
    uri.authority()
        .and_then(|authority| authority.as_str().rsplit('@').next())
        .and_then(|authority| authority.strip_prefix(host))
        .is_some_and(|suffix| suffix.is_empty() || uri.port_u16().is_some())
}

pub(crate) fn hook_http_warning(url: &str) -> Option<Capability> {
    (http_url(url) && !loopback_url(url)).then(|| strong(REMOTE_HTTP))
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Risk {
    Unpinned,
    Unknown,
}

fn shell_warning(input: &str, depth: usize) -> Option<Risk> {
    if depth >= 32 {
        return Some(Risk::Unknown);
    }
    // The script parser verifies the plugin-root path and the whole invocation.
    if matches!(
        super::script::parse(input),
        super::script::Launch::Script { .. }
    ) {
        return None;
    }
    let Some(commands) = shell_commands(input) else {
        return Some(Risk::Unknown);
    };
    if commands.iter().any(|(words, _)| {
        matches!(
            words.first().copied(),
            Some(
                "!" | "{"
                    | "}"
                    | "if"
                    | "then"
                    | "elif"
                    | "else"
                    | "fi"
                    | "for"
                    | "while"
                    | "until"
                    | "case"
                    | "esac"
                    | "do"
                    | "done"
                    | "function"
                    | "select"
                    | "coproc"
            )
        )
    }) {
        return Some(Risk::Unknown);
    }
    commands
        .iter()
        .filter_map(|(words, piped)| {
            let (program, args) = words.split_first()?;
            command_warning(program, args, *piped, depth)
        })
        .max()
}

/// Read simple commands without evaluating shell syntax. Retain pipeline inputs
/// so the classifier can detect a shell that reads executable code from a pipe.
fn shell_commands(mut input: &str) -> Option<Vec<(Vec<&str>, bool)>> {
    let mut commands = Vec::new();
    let mut words = Vec::new();
    let mut piped = false;
    let mut needs_command = false;
    loop {
        input = input.trim_start_matches([' ', '\t']);
        let Some(first) = input.chars().next() else {
            if needs_command && words.is_empty() {
                return None;
            }
            if !words.is_empty() {
                commands.push((words, piped))
            }
            return Some(commands);
        };
        if matches!(first, '&' | '|' | ';' | '\n') {
            let joined = input.starts_with("&&") || input.starts_with("||");
            if words.is_empty() {
                if first != '\n' {
                    return None;
                }
            } else {
                commands.push((std::mem::take(&mut words), piped));
                piped = first == '|' && !joined;
                needs_command = piped || joined;
            }
            input = &input[if joined { 2 } else { 1 }..];
            continue;
        }
        let (word, rest) = if matches!(first, '"' | '\'') {
            let (word, rest) = input[1..].split_once(first)?;
            if word.contains('\\')
                || (first == '"' && word.contains(['$', '`']))
                || (!rest.is_empty() && !rest.starts_with([' ', '\t', '&', '|', ';', '\n']))
            {
                return None;
            }
            (word, rest)
        } else {
            let end = input
                .find([' ', '\t', '&', '|', ';', '\n'])
                .unwrap_or(input.len());
            let (word, rest) = input.split_at(end);
            let windows_path =
                matches!(word.as_bytes(), [drive, b':', b'\\', ..] if drive.is_ascii_alphabetic());
            if word.contains(['<', '>', '$', '(', ')', '`', '\'', '"'])
                || (word.contains('\\') && !windows_path)
            {
                return None;
            }
            (word, rest)
        };
        if word.contains(char::is_control) {
            return None;
        }
        words.push(word);
        input = rest;
    }
}

fn command_warning<'a>(
    mut program: &'a str,
    mut args: &[&'a str],
    piped: bool,
    depth: usize,
) -> Option<Risk> {
    loop {
        let name = program.rsplit(['/', '\\']).next()?.to_ascii_lowercase();
        let name = match name.rsplit_once('.') {
            Some((stem, "cmd" | "exe" | "bat")) => stem,
            _ => &name,
        };
        if matches!(
            name,
            "sh" | "bash" | "dash" | "ksh" | "zsh" | "fish" | "powershell" | "pwsh" | "cmd"
        ) {
            return if piped {
                Some(Risk::Unknown)
            } else {
                shell_invocation(name, args, depth)
            };
        }
        if !variable_assignment(program) {
            let Some(options) = wrapper_options(name) else {
                return runner_warning(name, args);
            };
            args = match skip_options(args, options, name == "env") {
                Ok(args) => args,
                Err(()) => return Some(Risk::Unknown),
            };
            if name == "timeout" {
                let Some((duration, command)) = args.split_first() else {
                    return Some(Risk::Unknown);
                };
                if !duration.starts_with(|ch: char| ch.is_ascii_digit()) {
                    return Some(Risk::Unknown);
                }
                args = command;
            }
            if name == "watch"
                && let [command] = args
            {
                return shell_warning(command, depth + 1);
            }
            if name == "xargs" && args.is_empty() {
                return Some(Risk::Unknown);
            }
        }
        let (next, rest) = args.split_first()?;
        program = next;
        args = rest;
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

fn shell_invocation(name: &str, mut args: &[&str], depth: usize) -> Option<Risk> {
    if args.is_empty() {
        return None;
    }
    let windows = name == "cmd";
    let powershell = matches!(name, "powershell" | "pwsh");
    while let Some((arg, rest)) = args.split_first() {
        if *arg == "--" {
            args = rest;
            break;
        }
        let (flag, inline) = arg.split_once('=').unwrap_or((arg, ""));
        let lower = flag.to_ascii_lowercase();
        let short = flag.strip_prefix('-').filter(|short| {
            !short.starts_with('-') && short.bytes().all(|byte| byte.is_ascii_alphabetic())
        });
        let command = if windows {
            matches!(lower.as_str(), "/c" | "/k")
        } else if powershell {
            matches!(lower.as_str(), "-c" | "-command")
        } else {
            short.is_some_and(|short| short.contains('c')) || flag == "--command"
        };
        if command {
            if !inline.is_empty() {
                return shell_warning(inline, depth + 1);
            }
            return match rest {
                [payload, ..] if !windows && !powershell => shell_warning(payload, depth + 1),
                [payload] if windows && payload.contains(['^', '%', '!']) => Some(Risk::Unknown),
                [payload] => shell_warning(payload, depth + 1),
                [program, args @ ..]
                    if depth < 32
                        && rest.iter().all(|word| {
                            !word.contains(char::is_whitespace)
                                && !word.contains([
                                    '&', '|', ';', '<', '>', '$', '(', ')', '`', '^', '%', '!',
                                ])
                        }) =>
                {
                    command_warning(program, args, false, depth + 1)
                }
                _ => Some(Risk::Unknown),
            };
        }
        if powershell && matches!(lower.as_str(), "-file" | "-f") {
            args = rest;
            break;
        }
        if !flag.starts_with(if windows { '/' } else { '-' }) || flag == "-" {
            break;
        }
        let takes_value = if powershell {
            matches!(
                lower.as_str(),
                "-executionpolicy" | "-inputformat" | "-outputformat" | "-windowstyle"
            )
        } else {
            matches!(flag, "--rcfile" | "--init-file")
                || short.is_some_and(|short| short.ends_with(['o', 'O']))
        };
        args = if takes_value && inline.is_empty() {
            let Some(rest) = rest.get(1..) else {
                return Some(Risk::Unknown);
            };
            rest
        } else {
            rest
        };
    }
    let looks_like_file = args.first().is_some_and(|arg| {
        !arg.starts_with('-')
            && (arg.contains(['/', '\\'])
                || arg
                    .rsplit_once('.')
                    .is_some_and(|(stem, suffix)| !stem.is_empty() && !suffix.is_empty()))
    });
    (!looks_like_file).then_some(Risk::Unknown)
}

#[derive(Clone, Copy)]
struct Options {
    switches: &'static str,
    values: &'static str,
    attached: &'static str,
}

fn wrapper_options(program: &str) -> Option<Options> {
    let (switches, values, attached) = match program {
        "env" => (
            "-i --ignore-environment -v --debug -0",
            "-u --unset -C --chdir",
            "uC",
        ),
        "nice" => ("", "-n --adjustment", "n"),
        "time" => (
            "-p -a -v --portability --append --verbose",
            "-f --format -o --output",
            "fo",
        ),
        "command" => ("-p", "", ""),
        "exec" => ("-c -l", "-a", "a"),
        "sudo" => (
            "-n -E -H -S -b --non-interactive --preserve-env --set-home --stdin --background",
            "-u --user -g --group -h --host -p --prompt -C -D",
            "ugphCD",
        ),
        "xargs" => (
            "-0 -r -t -p -x --null --no-run-if-empty --verbose",
            "-a --arg-file -d --delimiter -E -I -L -n -P -s --max-args --max-procs",
            "adEILnPs",
        ),
        "timeout" => (
            "--foreground --preserve-status -v --verbose",
            "-k --kill-after -s --signal",
            "ks",
        ),
        "setsid" => ("-c -f -w --ctty --fork --wait", "", ""),
        "watch" => (
            "-x -d -t -g -e -b -c --exec --no-title --differences",
            "-n --interval",
            "n",
        ),
        "stdbuf" => ("", "-i -o -e --input --output --error", "ioe"),
        "chronic" => ("-v -e", "", ""),
        "corepack" | "nohup" => ("", "", ""),
        _ => return None,
    };
    Some(Options {
        switches,
        values,
        attached,
    })
}

fn skip_options<'a, 'word>(
    mut args: &'a [&'word str],
    options: Options,
    assignments: bool,
) -> Result<&'a [&'word str], ()> {
    while let Some((arg, rest)) = args.split_first() {
        if *arg == "--" {
            return Ok(rest);
        }
        if assignments && variable_assignment(arg) {
            args = rest;
            continue;
        }
        if !arg.starts_with('-') || *arg == "-" {
            break;
        }
        let (flag, inline) = arg.split_once('=').unwrap_or((arg, ""));
        if options.values.split_whitespace().any(|value| value == flag) {
            args = if inline.is_empty() {
                rest.get(1..).ok_or(())?
            } else {
                rest
            };
        } else if options
            .switches
            .split_whitespace()
            .any(|switch| switch == flag)
            || flag
                .strip_prefix('-')
                .and_then(|flag| flag.chars().next())
                .is_some_and(|short| flag.len() > 2 && options.attached.contains(short))
        {
            args = rest;
        } else {
            return Err(());
        }
    }
    Ok(args)
}

struct PackageRunner<'a> {
    python: bool,
    package_option: &'static str,
    args: &'a [&'a str],
}

fn runner_options<'a>(program: &str, args: &'a [&'a str]) -> Result<Option<PackageRunner<'a>>, ()> {
    let runner = |python, package_option, args| PackageRunner {
        python,
        package_option,
        args,
    };
    match program {
        "npx" | "bunx" | "pnpx" => return Ok(Some(runner(false, "--package", args))),
        "uvx" => return Ok(Some(runner(true, "--from", args))),
        "pnpm" | "npm" | "yarn" | "bun" | "uv" | "pipx" => {}
        _ => return Ok(None),
    };
    let options = Options {
        switches: if program != "pnpm" {
            "-q --quiet --silent -y --yes --help -h --version -v --global -g --offline --no-install --recursive -r --workspace-root"
        } else {
            "-q --quiet --silent -y --yes --help -h --version -v --global -g --offline --no-install --recursive -r --workspace-root -w"
        },
        values: if program == "npm" {
            "-C --dir --cwd --directory --prefix --project --package --from --loglevel --workspace -w --filter -F --reporter --registry --index-url --extra-index-url -i --package-url"
        } else {
            "-C --dir --cwd --directory --prefix --project --package --from --loglevel --workspace --filter -F --reporter --registry --index-url --extra-index-url -i --package-url"
        },
        attached: "",
    };
    Ok(match (program, skip_options(args, options, false)?) {
        ("npm", ["exec" | "x", args @ ..])
        | ("pnpm", ["exec" | "dlx", args @ ..])
        | ("yarn", ["dlx", args @ ..])
        | ("bun", ["x", args @ ..]) => Some(runner(false, "--package", args)),
        ("uv", ["x", args @ ..]) => Some(runner(true, "--from", args)),
        ("uv", ["tool", args @ ..]) => match skip_options(args, options, false)? {
            ["run", args @ ..] => Some(runner(true, "--from", args)),
            _ => None,
        },
        ("pipx", ["run", args @ ..]) => Some(runner(true, "--spec", args)),
        _ => None,
    })
}

fn web_url(value: &str) -> bool {
    value.split_once("://").is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
    })
}

fn remote_package_option(args: &[&str]) -> bool {
    args.iter().enumerate().any(|(index, arg)| {
        let (flag, value) = arg
            .split_once('=')
            .unwrap_or((arg, args.get(index + 1).copied().unwrap_or_default()));
        matches!(
            flag,
            "--registry" | "--index-url" | "--extra-index-url" | "-i" | "--from" | "--package-url"
        ) && web_url(value)
    })
}

fn runner_warning(program: &str, args: &[&str]) -> Option<Risk> {
    let options = match runner_options(program, args) {
        Ok(options) => options,
        Err(()) => return Some(Risk::Unknown),
    };
    let other = match (program, args) {
        ("deno", ["run", args @ ..]) => args
            .iter()
            .any(|arg| web_url(arg))
            .then_some(Risk::Unpinned),
        ("pip" | "pip3", ["install", ..])
        | ("python" | "python3", ["-m", "pip", "install", ..])
        | ("gem" | "bundle", ["exec", ..]) => Some(Risk::Unpinned),
        ("node" | "python" | "python3", _) => return None,
        ("docker", ["run", args @ ..]) => docker_run_risk(args),
        ("cargo", ["install", args @ ..])
            if !args
                .iter()
                .any(|arg| *arg == "--path" || arg.starts_with("--path=")) =>
        {
            Some(Risk::Unpinned)
        }
        ("cargo", ["run", args @ ..]) if cargo_registry_run(args) => Some(Risk::Unpinned),
        _ => None,
    };
    if (options.is_some() || other.is_some()) && remote_package_option(args) {
        return Some(Risk::Unknown);
    }
    if let Some(runner) = options {
        let prefix = &args[..args.len() - runner.args.len()];
        return unpinned_runner(
            program,
            prefix,
            runner.args,
            runner.python,
            runner.package_option,
        )
        .then_some(Risk::Unpinned);
    }
    other.or_else(|| {
        args.iter()
            .any(|arg| arg.contains("@latest"))
            .then_some(Risk::Unpinned)
    })
}

fn docker_run_risk(args: &[&str]) -> Option<Risk> {
    let options = Options {
        switches: "--rm --init -d --detach -i -t -it -ti --interactive --tty",
        values: "--name --platform --pull --env -e --publish -p --volume -v --mount --workdir -w --entrypoint --network -u --user",
        attached: "epvwu",
    };
    let Some(image) = skip_options(args, options, false)
        .ok()
        .and_then(|args| args.first())
    else {
        return Some(Risk::Unknown);
    };
    let pinned = image.rsplit_once("@sha256:").is_some_and(|(name, digest)| {
        !name.is_empty()
            && digest.len() == 64
            && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
    });
    (!pinned).then_some(Risk::Unpinned)
}

fn cargo_registry_run(mut args: &[&str]) -> bool {
    while let Some((arg, rest)) = args.split_first() {
        match arg.split_once('=').map_or(*arg, |(flag, _)| flag) {
            "--" => return false,
            "-p" | "--package" | "--registry" => return true,
            "--bin" | "--example" | "--manifest-path" | "--target" | "--profile" | "--features"
            | "-F"
                if !arg.contains('=') =>
            {
                args = rest.get(1..).unwrap_or_default()
            }
            flag if flag.starts_with('-') => args = rest,
            _ => return true,
        }
    }
    false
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
