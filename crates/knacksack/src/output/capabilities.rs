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
        let mut words = command.split_whitespace().chain(args.iter().copied());
        let program = words.next()?.rsplit(['/', '\\']).next()?;
        let args: Vec<_> = words.collect();
        if args.iter().any(|arg| arg.contains("@latest")) || unpinned_runner(program, &args) {
            "fetches and runs code that is not pinned to a version".into()
        } else {
            return None;
        }
    } else {
        let url = mcp_url?;
        let (scheme, _) = url.split_once("://")?;
        if !scheme.eq_ignore_ascii_case("https") {
            return None;
        }
        format!(
            "talks to a server it does not control: {}",
            super::sanitize::entry(url)
        )
    };
    Some(Capability {
        phrase,
        tier: Tier::Strong,
    })
}

fn unpinned_runner(program: &str, args: &[&str]) -> bool {
    let (python, package_option, args) = match (program, args) {
        ("npx" | "bunx", args) => (false, "--package", args),
        ("pnpm", ["dlx", args @ ..]) => (false, "--package", args),
        ("uvx", args) => (true, "--from", args),
        ("pipx", ["run", args @ ..]) => (true, "--spec", args),
        _ => return false,
    };
    let mut args = args.iter().copied();
    let mut explicit_package = false;
    while let Some(arg) = args.next() {
        let (flag, value) = arg.split_once('=').unwrap_or((arg, ""));
        if flag == package_option || (program == "npx" && flag == "-p") {
            let spec = if value.is_empty() {
                args.next().unwrap_or("")
            } else {
                value
            };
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
        } else if !matches!(arg, "-y" | "--yes" | "-q" | "--quiet" | "--no-install") {
            // An unknown runner option can introduce another package or take a value.
            return true;
        }
    }
    !explicit_package
}

fn exact_package_version(spec: &str, python: bool) -> bool {
    if python {
        spec.split_once("==").is_some_and(|(name, version)| {
            !name.is_empty()
                && version.starts_with(|ch: char| ch.is_ascii_digit())
                && version
                    .bytes()
                    .all(|ch| ch.is_ascii_alphanumeric() || b".+-_".contains(&ch))
        })
    } else {
        spec.rsplit_once('@').is_some_and(|(name, version)| {
            !name.is_empty() && semver::Version::parse(version).is_ok()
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
