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
            shell_warning(command, 0, false)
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

fn shell_warning(input: &str, depth: usize, payload: bool) -> Option<Risk> {
    if depth >= 32 {
        return Some(Risk::Unknown);
    }
    let commands = match shell_commands(input) {
        Ok(commands) => commands,
        Err(ShellSyntax::Substitution) => return Some(Risk::Unknown),
        Err(ShellSyntax::Unsupported) => {
            let mut words = input.split_whitespace();
            let leading = words.next().unwrap_or("").trim_matches(['\'', '"']);
            let program = program_name(leading);
            let known = wrapper_options(&program).is_some()
                || matches!(
                    program.as_str(),
                    "eval"
                        | "ssh"
                        | "su"
                        | "script"
                        | "docker"
                        | "podman"
                        | "npm"
                        | "npx"
                        | "pnpm"
                        | "pnpx"
                        | "uv"
                        | "uvx"
                        | "yarn"
                        | "bun"
                        | "bunx"
                        | "pip"
                        | "pip3"
                        | "pipx"
                        | "cargo"
                        | "deno"
                        | "gem"
                        | "bundle"
                )
                || (is_shell(&program)
                    && (input.contains("<<")
                        || words.any(|word| shell_command_flag(&program, word))));
            return (payload || known).then_some(Risk::Unknown);
        }
    };
    let mut complex = false;
    let risk = commands
        .iter()
        .filter_map(|command| {
            let mut words = command.words.iter().map(String::as_str).peekable();
            if words
                .peek()
                .is_some_and(|word| matches!(*word, "function" | "case") || word.ends_with("()"))
            {
                return Some(Risk::Unknown);
            }
            while words.peek().is_some_and(|word| {
                matches!(
                    *word,
                    "{" | "}"
                        | "if"
                        | "then"
                        | "elif"
                        | "else"
                        | "fi"
                        | "for"
                        | "while"
                        | "until"
                        | "esac"
                        | "do"
                        | "done"
                        | "select"
                        | "coproc"
                )
            }) {
                complex = true;
                words.next();
            }
            let program = words.next()?;
            command_warning(
                program,
                &words.collect::<Vec<_>>(),
                command.download_input,
                depth,
            )
        })
        .max();
    if complex && (payload || risk.is_some()) {
        Some(Risk::Unknown)
    } else {
        risk
    }
}

struct ShellCommand {
    words: Vec<String>,
    download_input: bool,
}

enum ShellSyntax {
    Substitution,
    Unsupported,
}

/// Read shell words without expanding variables, opening files, or evaluating
/// substitutions. Connect known downloads to downstream pipeline stages.
fn shell_commands(input: &str) -> Result<Vec<ShellCommand>, ShellSyntax> {
    let mut chars = input.chars().peekable();
    let mut commands = Vec::new();
    let mut words = Vec::new();
    let mut download_input = false;
    let mut redirection = false;
    let mut braces = 0usize;
    while let Some(&ch) = chars.peek() {
        match ch {
            ' ' | '\t' | '\r' => {
                chars.next();
            }
            '#' => {
                while chars.peek().is_some_and(|ch| *ch != '\n') {
                    chars.next();
                }
            }
            '&' | '|' | ';' | '\n' => {
                chars.next();
                let joined = matches!(ch, '&' | '|') && chars.next_if_eq(&ch).is_some();
                if !words.is_empty() {
                    let download = words.first().is_some_and(|word: &String| {
                        matches!(program_name(word).as_str(), "curl" | "wget")
                    });
                    commands.push(ShellCommand {
                        words: std::mem::take(&mut words),
                        download_input,
                    });
                    download_input = ch == '|' && !joined && (download_input || download);
                }
                redirection = false;
            }
            '<' | '>' => {
                chars.next();
                if chars.peek() == Some(&'(') {
                    return Err(ShellSyntax::Substitution);
                }
                if ch == '<' && chars.peek() == Some(&'<') {
                    return Err(ShellSyntax::Unsupported);
                }
                chars.next_if_eq(&ch);
                chars.next_if_eq(&'&');
                redirection = true;
            }
            '(' => {
                chars.next();
                if chars.next_if_eq(&')').is_some() && words.len() == 1 && function_name(&words[0])
                {
                    words[0].push_str("()");
                } else if !words.is_empty() {
                    commands.push(ShellCommand {
                        words: std::mem::take(&mut words),
                        download_input,
                    });
                    download_input = false;
                }
            }
            ')' => {
                chars.next();
            }
            '{' if words.is_empty()
                || (words.len() <= 2
                    && words
                        .first()
                        .is_some_and(|word| word == "function" || word.ends_with("()"))) =>
            {
                chars.next();
                braces += 1;
            }
            '}' if braces != 0 => {
                chars.next();
                braces -= 1;
            }
            '!' if words.is_empty() => {
                chars.next();
            }
            _ => {
                let word = shell_word(&mut chars, braces != 0)?;
                let fd = matches!(chars.peek(), Some('<' | '>'))
                    && !word.is_empty()
                    && word.bytes().all(|byte| byte.is_ascii_digit());
                if !redirection && !fd {
                    words.push(word);
                }
                redirection = false;
            }
        }
    }
    if !words.is_empty() {
        commands.push(ShellCommand {
            words,
            download_input,
        });
    }
    Ok(commands)
}

fn function_name(name: &str) -> bool {
    name.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn shell_word(
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
    brace_group: bool,
) -> Result<String, ShellSyntax> {
    let mut word = String::new();
    let mut quote = None;
    let mut parameter_braces = 0usize;
    while let Some(&ch) = chars.peek() {
        if quote.is_none()
            && (matches!(
                ch,
                ' ' | '\t' | '\r' | '\n' | '&' | '|' | ';' | '<' | '>' | '(' | ')'
            ) || (brace_group && ch == '}' && parameter_braces == 0 && !word.ends_with('{')))
        {
            break;
        }
        chars.next();
        match ch {
            '\'' | '"' if quote.is_none() => quote = Some(ch),
            '\'' | '"' if quote == Some(ch) => quote = None,
            '`' if quote != Some('\'') => return Err(ShellSyntax::Substitution),
            '$' if quote != Some('\'') && chars.peek() == Some(&'(') => {
                chars.next();
                if chars.next_if_eq(&'(').is_none() {
                    return Err(ShellSyntax::Substitution);
                }
                word.push_str("$((");
                shell_arithmetic(chars, &mut word)?;
            }
            '$' if quote != Some('\'') && chars.next_if_eq(&'{').is_some() => {
                parameter_braces += 1;
                word.push('$');
                word.push('{');
            }
            '}' if parameter_braces != 0 => {
                parameter_braces -= 1;
                word.push(ch);
            }
            '\\' if quote != Some('\'') => {
                let windows_path =
                    matches!(word.as_bytes(), [drive, b':', ..] if drive.is_ascii_alphabetic());
                if let Some(escaped) = chars.next_if(|next| {
                    if quote == Some('"') {
                        matches!(next, '\\' | '"' | '$' | '`' | '\n')
                    } else {
                        !windows_path
                    }
                }) {
                    if escaped != '\n' {
                        if quote.is_none() {
                            word.push('\\');
                        }
                        word.push(escaped);
                    }
                } else {
                    word.push(ch);
                }
            }
            _ => word.push(ch),
        }
    }
    if quote.is_some() {
        Err(ShellSyntax::Unsupported)
    } else {
        Ok(word)
    }
}

/// Keep arithmetic in the same shell word while still detecting command
/// substitutions embedded in the expression.
fn shell_arithmetic(
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
    word: &mut String,
) -> Result<(), ShellSyntax> {
    let mut depth = 2;
    while let Some(ch) = chars.next() {
        word.push(ch);
        match ch {
            '`' => return Err(ShellSyntax::Substitution),
            '$' if chars.next_if_eq(&'(').is_some() => {
                if chars.next_if_eq(&'(').is_none() {
                    return Err(ShellSyntax::Substitution);
                }
                word.push_str("((");
                depth += 2;
            }
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Ok(());
                }
            }
            '\\' => {
                if let Some(escaped) = chars.next() {
                    word.push(escaped);
                }
            }
            _ => {}
        }
    }
    Err(ShellSyntax::Unsupported)
}

fn program_name(program: &str) -> String {
    let name = program
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    match name.rsplit_once('.') {
        Some((stem, "cmd" | "exe" | "bat")) => stem.to_owned(),
        _ => name,
    }
}

fn is_shell(name: &str) -> bool {
    matches!(
        name,
        "sh" | "bash" | "dash" | "ksh" | "zsh" | "fish" | "powershell" | "pwsh" | "cmd"
    )
}

fn is_interpreter(name: &str) -> bool {
    is_shell(name)
        || matches!(
            name,
            "python" | "python3" | "perl" | "ruby" | "node" | "deno" | "php"
        )
}

fn command_warning<'a>(
    mut program: &'a str,
    mut args: &[&'a str],
    download_input: bool,
    depth: usize,
) -> Option<Risk> {
    loop {
        if unresolved_program(program) {
            return Some(Risk::Unknown);
        }
        let name = program_name(program);
        let name = name.as_str();
        if download_input && is_interpreter(name) {
            return Some(Risk::Unknown);
        }
        if is_shell(name) {
            return shell_invocation(name, args, depth);
        }
        if !variable_assignment(program) {
            if matches!(name, "trap" | "find" | "parallel") {
                return hidden_command_warning(name, args, depth);
            }
            if matches!(name, "eval" | "su" | "ssh" | "script")
                || (matches!(name, "docker" | "podman") && args.first() == Some(&"exec"))
            {
                return command_payload_warning(name, args, depth);
            }
            if name == "command"
                && args
                    .iter()
                    .take_while(|arg| arg.starts_with('-'))
                    .any(|arg| matches!(*arg, "-v" | "-V"))
            {
                return None;
            }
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
            if matches!(name, "chrt" | "taskset" | "flock") {
                args = args.get(1..)?;
                if name == "flock" && matches!(args.first().copied(), Some("-c" | "--command")) {
                    return args.get(1).map_or(Some(Risk::Unknown), |payload| {
                        shell_warning(payload, depth + 1, true)
                    });
                }
            }
            if name == "watch"
                && let [command] = args
            {
                return shell_warning(command, depth + 1, true);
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

fn unresolved_program(program: &str) -> bool {
    let windows_path = matches!(program.as_bytes(), [drive, b':', b'\\', ..] if drive.is_ascii_alphabetic())
        || program.starts_with(r"\\");
    (program.starts_with('$') && !rooted_program_path(program))
        || (program.contains('\\') && !windows_path)
}

fn rooted_program_path(program: &str) -> bool {
    let Some(expansion) = program.strip_prefix('$') else {
        return false;
    };
    let (root, suffix) = if let Some(braced) = expansion.strip_prefix('{') {
        let mut depth = 1;
        let Some(end) = braced.char_indices().find_map(|(index, ch)| {
            match ch {
                '{' => depth += 1,
                '}' => depth -= 1,
                _ => {}
            }
            (depth == 0).then_some(index)
        }) else {
            return false;
        };
        let (root, suffix) = braced.split_at(end);
        (root, &suffix[1..])
    } else {
        let Some(slash) = expansion.find('/') else {
            return false;
        };
        expansion.split_at(slash)
    };
    suffix.starts_with('/')
        && (matches!(
            root,
            "HOME"
                | "PWD"
                | "TMPDIR"
                | "XDG_DATA_HOME"
                | "CLAUDE_PLUGIN_DATA"
                | "PLUGIN_ROOT"
                | "CLAUDE_PLUGIN_ROOT"
                | "PROJECT_DIR"
                | "CLAUDE_PROJECT_DIR"
        ) || (expansion.starts_with('{') && root.starts_with("XDG_DATA_HOME:-")))
}

fn hidden_command_warning(program: &str, args: &[&str], depth: usize) -> Option<Risk> {
    if depth >= 32 {
        return Some(Risk::Unknown);
    }
    match program {
        "trap" => {
            let args = args.strip_prefix(&["--"]).unwrap_or(args);
            let action = args.first()?;
            if matches!(*action, "-" | "-l" | "-p") {
                return None;
            }
            shell_warning(action, depth + 1, true)
        }
        "parallel" => {
            let options = Options {
                switches: "--dry-run --keep-order -k --ungroup -u",
                values: "-j --jobs -a --arg-file -S --sshlogin",
                attached: "jaS",
            };
            let Ok(args) = skip_options(args, options, false) else {
                return Some(Risk::Unknown);
            };
            let end = args
                .iter()
                .position(|arg| arg.starts_with(":::"))
                .unwrap_or(args.len());
            if end == 0 {
                return Some(Risk::Unknown);
            }
            shell_warning(&args[..end].join(" "), depth + 1, true)
        }
        "find" => {
            let mut remaining = args;
            let mut warning = None;
            while let Some(start) = remaining
                .iter()
                .position(|arg| matches!(*arg, "-exec" | "-execdir" | "-ok" | "-okdir"))
            {
                remaining = &remaining[start + 1..];
                let Some(end) = remaining
                    .iter()
                    .position(|arg| matches!(*arg, ";" | r"\;" | "+"))
                else {
                    return Some(Risk::Unknown);
                };
                let Some((command, args)) = remaining[..end].split_first() else {
                    return Some(Risk::Unknown);
                };
                warning = warning.max(command_warning(command, args, false, depth + 1));
                remaining = &remaining[end + 1..];
            }
            warning
        }
        _ => None,
    }
}

fn command_payload_warning(program: &str, args: &[&str], depth: usize) -> Option<Risk> {
    if depth >= 32 {
        return Some(Risk::Unknown);
    }
    match program {
        "eval" => shell_warning(&args.join(" "), depth + 1, true),
        "su" | "script" => args
            .iter()
            .position(|arg| matches!(*arg, "-c" | "--command") || arg.starts_with("--command="))
            .and_then(|flag| shell_invocation("sh", &args[flag..], depth)),
        "ssh" => {
            let options = Options {
                switches: "-4 -6 -A -a -C -K -k -n -q -T -t -tt -v -vv -vvv -X -x -Y",
                values: "-B -b -c -E -e -F -i -J -l -o -p -S",
                attached: "BbcEeFiJlopS",
            };
            match skip_options(args, options, false) {
                Ok([_, command @ ..]) => shell_warning(&command.join(" "), depth + 1, true),
                Ok([]) => None,
                Err(()) => Some(Risk::Unknown),
            }
        }
        "docker" | "podman" => {
            let options = Options {
                switches: "-d --detach -i --interactive -t --tty -it -ti --privileged",
                values: "-e --env --env-file -u --user -w --workdir",
                attached: "euw",
            };
            match skip_options(&args[1..], options, false) {
                Ok([_, command, args @ ..]) if !command.contains(char::is_whitespace) => {
                    command_warning(command, args, false, depth + 1)
                }
                _ => Some(Risk::Unknown),
            }
        }
        _ => None,
    }
}

fn variable_assignment(word: &str) -> bool {
    word.split_once('=')
        .is_some_and(|(name, _)| function_name(name))
}

fn shell_invocation(name: &str, mut args: &[&str], depth: usize) -> Option<Risk> {
    if args.is_empty() {
        return None;
    }
    let windows = name == "cmd";
    let powershell = matches!(name, "powershell" | "pwsh");
    while let Some((arg, rest)) = args.split_first() {
        if *arg == "--" {
            break;
        }
        let (flag, inline) = arg.split_once('=').unwrap_or((arg, ""));
        let lower = flag.to_ascii_lowercase();
        if shell_command_flag(name, flag) {
            if !inline.is_empty() {
                return shell_warning(inline, depth + 1, true);
            }
            let script = if windows || powershell {
                rest
            } else {
                let skipped = rest
                    .iter()
                    .take_while(|arg| arg.starts_with('-') && **arg != "--")
                    .count();
                let rest = &rest[skipped..];
                rest.strip_prefix(&["--"]).unwrap_or(rest)
            };
            return match script {
                [payload, ..] if !windows && !powershell => shell_warning(payload, depth + 1, true),
                [payload] if windows && payload.contains(['^', '%', '!']) => Some(Risk::Unknown),
                [payload] => shell_warning(payload, depth + 1, true),
                [program, args @ ..]
                    if depth < 32
                        && script.iter().all(|word| {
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
                || short_shell_options(flag).is_some_and(|short| short.ends_with(['o', 'O']))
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
    None
}

fn short_shell_options(flag: &str) -> Option<&str> {
    flag.strip_prefix('-')
        .filter(|short| !short.is_empty() && short.bytes().all(|byte| byte.is_ascii_alphabetic()))
}

fn shell_command_flag(name: &str, flag: &str) -> bool {
    match name {
        "cmd" => flag.eq_ignore_ascii_case("/c") || flag.eq_ignore_ascii_case("/k"),
        "powershell" | "pwsh" => {
            flag.eq_ignore_ascii_case("-c") || flag.eq_ignore_ascii_case("-command")
        }
        _ => {
            flag == "--command"
                || short_shell_options(flag).is_some_and(|short| short.contains('c'))
        }
    }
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
        "doas" => ("-n -s", "-u -C", "uC"),
        "caffeinate" => ("-d -i -m -s -u", "-t -w", "tw"),
        "arch" => (
            "-arm64 -arm64e -x86_64 -x86_64h -i386 -c",
            "-arch -e -u",
            "eu",
        ),
        "ionice" => ("-t --ignore", "-c --class -n --classdata -p --pid", "cnp"),
        "chrt" => ("-r -f -o -b -i -d -p -a -R", "-T -P -D", "TPD"),
        "taskset" => ("-c --cpu-list -a --all-tasks -p --pid", "", ""),
        "unbuffer" => ("-p", "", ""),
        "flock" => (
            "-s --shared -x --exclusive -n --nonblock -u --unlock -o --close -F --no-fork",
            "-w --wait -E --conflict-exit-code",
            "wE",
        ),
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
        args = option_tail(arg, rest, options)?;
    }
    Ok(args)
}

fn option_tail<'a, 'word>(
    arg: &str,
    rest: &'a [&'word str],
    options: Options,
) -> Result<&'a [&'word str], ()> {
    let (flag, inline) = arg.split_once('=').unwrap_or((arg, ""));
    if options.values.split_whitespace().any(|value| value == flag) {
        return if inline.is_empty() {
            rest.get(1..).ok_or(())
        } else {
            Ok(rest)
        };
    }
    if options
        .switches
        .split_whitespace()
        .any(|switch| switch == flag)
        || flag
            .strip_prefix('-')
            .and_then(|flag| flag.chars().next())
            .is_some_and(|short| flag.len() > 2 && options.attached.contains(short))
    {
        Ok(rest)
    } else {
        Err(())
    }
}

struct PackageRunner<'a> {
    python: bool,
    package_option: &'static str,
    args: &'a [&'a str],
}

fn runner_cli_options(program: &str) -> Options {
    Options {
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
    }
}

fn runner_invocation<'a, 'word>(
    program: &str,
    mut args: &'a [&'word str],
) -> Result<&'a [&'word str], ()> {
    let options = runner_cli_options(program);
    if let Ok(invocation) = skip_options(args, options, false) {
        return Ok(invocation);
    }
    let subcommand = |word: &str| match program {
        "npm" => matches!(word, "exec" | "x" | "install" | "i" | "ci"),
        "pnpm" => matches!(word, "exec" | "dlx" | "add"),
        "yarn" => matches!(word, "dlx" | "add"),
        "bun" => matches!(word, "x" | "add"),
        "uv" => matches!(word, "tool" | "x" | "pip" | "run"),
        "pipx" => matches!(word, "run" | "install"),
        _ => false,
    };
    // An unfamiliar leading option may be a switch or take one value. Only
    // proceed when a recognized subcommand follows the option prefix.
    while let Some((arg, rest)) = args.split_first() {
        if *arg == "--" {
            args = rest;
            break;
        }
        if !arg.starts_with('-') {
            break;
        }
        args = option_tail(arg, rest, options).unwrap_or_else(|()| {
            if !arg.contains('=')
                && rest
                    .first()
                    .is_some_and(|word| !word.starts_with('-') && !subcommand(word))
            {
                &rest[1..]
            } else {
                rest
            }
        });
    }
    if args.first().is_some_and(|word| subcommand(word)) {
        Ok(args)
    } else {
        Err(())
    }
}

fn runner_options<'a>(program: &str, args: &'a [&'a str]) -> Result<Option<PackageRunner<'a>>, ()> {
    let runner = |python, package_option, args| PackageRunner {
        python,
        package_option,
        args,
    };
    Ok(match (program, args) {
        ("npx" | "bunx" | "pnpx", args)
        | ("npm", ["exec" | "x", args @ ..])
        | ("pnpm", ["exec" | "dlx", args @ ..])
        | ("yarn", ["dlx", args @ ..])
        | ("bun", ["x", args @ ..]) => Some(runner(false, "--package", args)),
        ("uvx", args) | ("uv", ["x", args @ ..]) => Some(runner(true, "--from", args)),
        ("uv", ["tool", args @ ..]) => {
            match skip_options(args, runner_cli_options(program), false)? {
                ["run", args @ ..] => Some(runner(true, "--from", args)),
                _ => None,
            }
        }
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
        is_package_source_flag(flag) && http_url(value)
    })
}

fn is_package_source_flag(flag: &str) -> bool {
    matches!(
        flag,
        "--registry" | "--index-url" | "--extra-index-url" | "-i" | "--from" | "--package-url"
    )
}

fn runner_warning(program: &str, args: &[&str]) -> Option<Risk> {
    let invocation = if matches!(program, "pnpm" | "npm" | "yarn" | "bun" | "uv" | "pipx") {
        match runner_invocation(program, args) {
            Ok(args) => args,
            Err(()) => return Some(Risk::Unknown),
        }
    } else {
        args
    };
    let options = match runner_options(program, invocation) {
        Ok(options) => options,
        Err(()) => return Some(Risk::Unknown),
    };
    let install = match (program, invocation) {
        ("pip" | "pip3" | "pipx", ["install", args @ ..])
        | ("python" | "python3", ["-m", "pip", "install", args @ ..])
        | ("uv", ["pip", "install", args @ ..]) => Some((true, args)),
        ("npm", ["install" | "i", args @ ..]) | ("pnpm" | "yarn" | "bun", ["add", args @ ..]) => {
            Some((false, args))
        }
        _ => None,
    };
    if let Some((python, requirements)) = install {
        return if remote_package_option(args) {
            Some(Risk::Unknown)
        } else {
            install_risk(requirements, python)
        };
    }
    let other = match (program, invocation) {
        ("deno", ["run", args @ ..]) => args
            .iter()
            .any(|arg| web_url(arg))
            .then_some(Risk::Unpinned),
        ("gem" | "bundle", ["exec", ..]) => Some(Risk::Unpinned),
        ("node" | "python" | "python3" | "perl" | "ruby", _) => return None,
        ("uv", ["run", args @ ..])
            if args
                .iter()
                .take_while(|arg| **arg != "--")
                .any(|arg| *arg == "--with" || arg.starts_with("--with=")) =>
        {
            Some(Risk::Unpinned)
        }
        ("docker" | "podman", ["run", args @ ..]) => docker_run_risk(args),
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
        return package_runner_risk(
            program,
            prefix,
            runner.args,
            runner.python,
            runner.package_option,
        );
    }
    other.or_else(|| {
        let go_run = program == "go" && args.first() == Some(&"run");
        (args.iter().any(|arg| {
            arg.strip_prefix("--from=")
                .is_some_and(|spec| spec.ends_with("@latest"))
        }) || (go_run && args.iter().any(|arg| arg.ends_with("@latest"))))
        .then_some(Risk::Unpinned)
    })
}

fn install_risk(mut args: &[&str], python: bool) -> Option<Risk> {
    let options = Options {
        switches: "-D -E -O -P -S -g -w --global --save --save-dev --save-exact --save-optional --save-peer --save-prod --no-save --ignore-scripts --no-audit --no-fund --package-lock-only --production --silent --quiet --dry-run --force --legacy-peer-deps",
        values: "--registry --workspace --prefix --omit --include --index-url --extra-index-url -i --from --package-url",
        attached: "",
    };
    let mut positional = false;
    let mut risk = None;
    while let Some((arg, rest)) = args.split_first() {
        if !positional && *arg == "--" {
            positional = true;
            args = rest;
        } else if !positional && arg.starts_with('-') {
            let (flag, value) = arg.split_once('=').unwrap_or_else(|| {
                if python && (arg.starts_with("-r") || arg.starts_with("-c")) {
                    arg.split_at(2)
                } else {
                    (arg, "")
                }
            });
            if python
                && matches!(
                    flag,
                    "-r" | "--requirement" | "-c" | "--constraint" | "-e" | "--editable"
                )
            {
                let (spec, tail) = if value.is_empty() {
                    let Some((spec, tail)) = rest.split_first() else {
                        return Some(Risk::Unknown);
                    };
                    (*spec, tail)
                } else {
                    (value, rest)
                };
                if matches!(flag, "-e" | "--editable") {
                    risk = risk.max(install_spec_risk(spec, python));
                } else if web_url(spec) {
                    return Some(Risk::Unknown);
                }
                args = tail;
            } else if python
                && matches!(
                    flag,
                    "--user"
                        | "-U"
                        | "--upgrade"
                        | "--require-hashes"
                        | "--no-deps"
                        | "--quiet"
                        | "-q"
                        | "--break-system-packages"
                )
            {
                args = rest;
            } else {
                let Ok(tail) = option_tail(arg, rest, options) else {
                    return Some(Risk::Unknown);
                };
                args = tail;
            }
        } else {
            risk = risk.max(install_spec_risk(arg, python));
            args = rest;
        }
    }
    risk
}

fn install_spec_risk(spec: &str, python: bool) -> Option<Risk> {
    let explicit_path = matches!(spec, "." | "..")
        || ["./", "../", "/", "file:"]
            .iter()
            .any(|prefix| spec.starts_with(prefix));
    let pip_file = python
        && !spec.contains([':', '$'])
        && (spec.contains(['/', '\\']) || package_archive_name(spec));
    if explicit_path || pip_file {
        None
    } else {
        package_spec_risk(spec, python)
    }
}

fn container_run<'a>(mut args: &[&'a str]) -> Option<(&'a str, Option<&'a str>)> {
    let options = Options {
        switches: "--rm --init -d --detach -i -t -it -ti --interactive --tty",
        values: "--name --platform --pull --env -e --publish -p --volume -v --mount --workdir -w --entrypoint --network -u --user",
        attached: "epvwu",
    };
    let mut pull = None;
    while let Some((&arg, rest)) = args.split_first() {
        if arg == "--" {
            return Some((*rest.first()?, pull));
        }
        if !arg.starts_with('-') || arg == "-" {
            return Some((arg, pull));
        }
        let (flag, inline) = split_option(arg);
        if flag == "--pull" {
            pull = inline.or_else(|| rest.first().copied());
        }
        args = option_tail(arg, rest, options).ok()?;
    }
    None
}

fn docker_run_risk(args: &[&str]) -> Option<Risk> {
    let Some((image, _)) = container_run(args) else {
        return Some(Risk::Unknown);
    };
    let tag = !image.contains('@')
        && image.rsplit('/').next().is_some_and(|name| {
            name.rsplit_once(':')
                .is_some_and(|(repo, tag)| !repo.is_empty() && !tag.is_empty() && tag != "latest")
        });
    (!(exact_image_digest(image) || tag)).then_some(Risk::Unpinned)
}

fn exact_image_digest(image: &str) -> bool {
    image.rsplit_once("@sha256:").is_some_and(|(name, digest)| {
        !name.is_empty()
            && digest.len() == 64
            && digest
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    })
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

/// Identify the package of a direct runner invocation for the code review.
pub(crate) fn downloaded_package(command: &str, args: Option<&[&str]>) -> Option<Download> {
    let shell;
    let words;
    let (program, args) = if let Some(args) = args {
        (command, args)
    } else {
        shell = shell_commands(command).ok()?;
        let [invocation] = shell.as_slice() else {
            return None;
        };
        let (program, args) = invocation.words.split_first()?;
        words = args.iter().map(String::as_str).collect::<Vec<_>>();
        (program.as_str(), words.as_slice())
    };
    let program = program_name(program);
    if let ("docker" | "podman", ["run", args @ ..]) = (program.as_str(), args) {
        let (image, pull) = container_run(args)?;
        if image.is_empty() || image.contains('$') || pull == Some("never") {
            return None;
        }
        return Some(Download {
            spec: image.into(),
            source: image_registry(image).unwrap_or_else(|| {
                if program == "docker" {
                    "Docker Hub".into()
                } else {
                    "a container registry".into()
                }
            }),
            exact: exact_image_digest(image),
            every_start: pull == Some("always"),
        });
    }
    let invocation = if matches!(
        program.as_str(),
        "pnpm" | "npm" | "yarn" | "bun" | "uv" | "pipx"
    ) {
        runner_invocation(&program, args).ok()?
    } else {
        args
    };
    if program == "pnpm" && invocation.first() == Some(&"exec") {
        return None;
    }
    let runner = runner_options(&program, invocation).ok()??;
    let mut explicit = None;
    let mut positional = None;
    let mut registry = None;
    let mut extra_indexes = Vec::new();
    let prefix = &args[..args.len() - runner.args.len()];
    for (prefix, args) in [(true, prefix), (false, runner.args)] {
        let mut args = args.iter().copied();
        while let Some(arg) = args.next() {
            let (flag, inline) = split_option(arg);
            if let Some(spec) =
                package_option_value(arg, &mut args, &program, runner.package_option)
            {
                if explicit.replace(spec).is_some() {
                    return None;
                }
            } else if is_package_source_flag(flag) {
                let value = inline.or_else(|| args.next())?;
                match flag {
                    "--registry" | "--index-url" | "-i" => registry = registry_host(value),
                    "--extra-index-url" if runner.python => {
                        if let Some(host) = registry_host(value) {
                            extra_indexes.push(host);
                        }
                    }
                    _ => {}
                }
            } else if prefix {
                if inline.is_none()
                    && runner_cli_options(&program)
                        .values
                        .split_whitespace()
                        .any(|value| value == flag)
                {
                    args.next()?;
                }
            } else if arg == "--" {
                positional = args.next();
                break;
            } else if !arg.starts_with('-') {
                positional = Some(arg);
                break;
            } else if !matches!(arg, "-y" | "--yes" | "-q" | "--quiet" | "--silent") {
                return None;
            }
        }
    }
    let spec = explicit.or(positional)?;
    if spec.is_empty()
        || spec.contains('$')
        || spec.starts_with(['.', '/', '~'])
        || spec.starts_with("file:")
    {
        return None;
    }
    let source = spec_host(spec, runner.python).unwrap_or_else(|| {
        let mut hosts =
            vec![registry.unwrap_or_else(|| if runner.python { "PyPI" } else { "npm" }.into())];
        for host in extra_indexes {
            if !hosts.contains(&host) {
                hosts.push(host);
            }
        }
        hosts.join(" and ")
    });
    Some(Download {
        spec: spec.into(),
        source,
        exact: exact_package_version(spec, runner.python)
            || (explicit.is_none()
                && matches!(program.as_str(), "uvx" | "uv")
                && exact_uv_version(spec))
            || exact_git_ref(spec, runner.python),
        every_start: true,
    })
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, serde::Serialize)]
pub(crate) struct Download {
    pub spec: String,
    pub source: String,
    pub exact: bool,
    pub every_start: bool,
}

fn image_registry(image: &str) -> Option<String> {
    let (registry, _) = image.split_once('/')?;
    if !registry.contains(['.', ':']) && registry != "localhost" {
        return None;
    }
    let authority = registry.parse::<ureq::http::uri::Authority>().ok()?;
    Some(authority.host().into())
}

fn split_option(arg: &str) -> (&str, Option<&str>) {
    arg.split_once('=')
        .map_or((arg, None), |(flag, value)| (flag, Some(value)))
}

fn registry_host(url: &str) -> Option<String> {
    let location = url.split_once("://").map_or_else(
        || url.strip_prefix("//").unwrap_or(url),
        |(_, location)| location,
    );
    let authority = location.split(['/', '?', '#']).next()?;
    let authority = authority.parse::<ureq::http::uri::Authority>().ok()?;
    Some(authority.host().into())
}

fn hosted_git_source(spec: &str) -> Option<&'static str> {
    match spec.split_once(':')?.0 {
        "github" => Some("github.com"),
        "gitlab" => Some("gitlab.com"),
        "bitbucket" => Some("bitbucket.org"),
        _ => None,
    }
}

fn npm_git_shorthand(repo: &str) -> bool {
    repo.split_once('/')
        .is_some_and(|(owner, name)| package_name_segment(owner) && package_name_segment(name))
}

fn spec_host(spec: &str, python: bool) -> Option<String> {
    if let Some(host) = hosted_git_source(spec) {
        Some(host.into())
    } else if spec.contains("://") {
        registry_host(spec)
    } else if !python && npm_git_shorthand(spec.split('#').next()?) {
        Some("github.com".into())
    } else {
        None
    }
}

fn hex_digest(value: &str, length: usize) -> bool {
    value.len() == length && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn exact_uv_version(spec: &str) -> bool {
    spec.split_once('@').is_some_and(|(name, version)| {
        package_name_segment(name)
            && semver::Version::parse(version)
                .is_ok_and(|version| version.pre.is_empty() && version.build.is_empty())
    })
}

fn exact_git_ref(spec: &str, python: bool) -> bool {
    if let Some((repo, revision)) = spec.rsplit_once('#') {
        let git_repo = repo.starts_with("git+")
            || repo.starts_with("git://")
            || hosted_git_source(repo).is_some()
            || repo.ends_with(".git")
            || (!python && npm_git_shorthand(repo));
        git_repo && hex_digest(revision, 40)
    } else {
        spec.starts_with("git+")
            && spec
                .rsplit_once('@')
                .is_some_and(|(_, revision)| hex_digest(revision, 40))
    }
}

fn package_runner_risk(
    program: &str,
    prefix: &[&str],
    args: &[&str],
    python: bool,
    package_option: &str,
) -> Option<Risk> {
    let mut explicit_package = false;
    let mut prefix = prefix.iter().copied();
    while let Some(arg) = prefix.next() {
        if let Some(spec) = package_option_value(arg, &mut prefix, program, package_option) {
            if let Some(risk) = package_spec_risk(spec, python) {
                return Some(risk);
            }
            explicit_package = true;
        }
    }
    let mut args = args.iter().copied();
    while let Some(arg) = args.next() {
        if let Some(spec) = package_option_value(arg, &mut args, program, package_option) {
            if let Some(risk) = package_spec_risk(spec, python) {
                return Some(risk);
            }
            explicit_package = true;
        } else if arg == "--" {
            return if explicit_package {
                None
            } else {
                package_spec_risk(args.next().unwrap_or(""), python)
            };
        } else if !arg.starts_with('-') {
            return if explicit_package {
                None
            } else {
                package_spec_risk(arg, python)
            };
        } else if is_package_source_flag(arg.split_once('=').map_or(arg, |(flag, _)| flag)) {
            if !arg.contains('=') && args.next().is_none() {
                return Some(Risk::Unknown);
            }
        } else if !matches!(
            arg,
            "-y" | "--yes" | "-q" | "--quiet" | "--silent" | "--no-install"
        ) {
            // An unknown runner option can introduce another package or take a value.
            return Some(Risk::Unknown);
        }
    }
    (!explicit_package).then_some(Risk::Unpinned)
}

fn package_spec_risk(spec: &str, python: bool) -> Option<Risk> {
    if spec.contains('$') {
        Some(Risk::Unknown)
    } else {
        (!exact_package_version(spec, python)).then_some(Risk::Unpinned)
    }
}

fn package_name_segment(name: &str) -> bool {
    name.starts_with(|ch: char| ch.is_ascii_alphanumeric() || ch == '_')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
        && !package_archive_name(name)
}

fn exact_package_version(spec: &str, python: bool) -> bool {
    if python {
        spec.split_once("==").is_some_and(|(name, version)| {
            python_package_name(name)
                && version.starts_with(|ch: char| ch.is_ascii_digit())
                && version
                    .bytes()
                    .all(|ch| ch.is_ascii_alphanumeric() || b".+-_".contains(&ch))
        })
    } else {
        spec.rsplit_once('@').is_some_and(|(name, version)| {
            let valid_name = if let Some(scoped) = name.strip_prefix('@') {
                scoped.split_once('/').is_some_and(|(scope, package)| {
                    package_name_segment(scope) && package_name_segment(package)
                })
            } else {
                package_name_segment(name)
            };
            valid_name && semver::Version::parse(version).is_ok()
        })
    }
}

fn python_package_name(name: &str) -> bool {
    let Some((package, extras)) = name.split_once('[') else {
        return package_name_segment(name);
    };
    package_name_segment(package)
        && extras.strip_suffix(']').is_some_and(|extras| {
            extras
                .split(',')
                .all(|extra| package_name_segment(extra.trim()))
        })
}

fn package_archive_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    [
        ".tgz", ".tar", ".tar.gz", ".tar.bz2", ".tar.xz", ".zip", ".whl",
    ]
    .iter()
    .any(|suffix| name.ends_with(suffix))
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
