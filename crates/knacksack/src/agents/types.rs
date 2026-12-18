//! Types shared by every adapter and by the shared build pipeline.

use std::collections::BTreeMap;

use knacksack_index::{
    Agent, ApprovalKind,
    checksum::fold_package_path,
    executable::{
        ExecPart, PartSource,
        applicability::{Runs, runs},
        markdown_hook_path,
    },
};

/// A component that can run code, identified the way the lock names it.
///
/// A hook id is `<hooks file path>:<event in snake_case>:<group>:<hook>`, for
/// example `hooks/hooks.json:session_start:0:0`, which equals the suffix of a
/// Codex hook trust key. An MCP id is the server name.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct PartId {
    /// Type of executable component.
    pub kind: ApprovalKind,
    /// The loader or container that defines the part.
    pub source: PartSource,
    /// Identifier within the approval kind.
    pub id: String,
}

impl From<&ExecPart> for PartId {
    fn from(part: &ExecPart) -> Self {
        Self {
            kind: part.kind.into(),
            source: part.source,
            id: part.id.clone(),
        }
    }
}

impl PartId {
    pub(crate) fn runs_on(&self, agent: Agent) -> bool {
        runs(agent, self.source) == Runs::Yes
    }

    pub(crate) fn selector(&self) -> Option<String> {
        match self.source {
            PartSource::PluginHook => {
                crate::lock::hook_event(&self.id).map(|event| format!("hook:{event}"))
            }
            PartSource::SkillFrontmatterHook
            | PartSource::CommandFrontmatterHook
            | PartSource::AgentFrontmatterHook => {
                let (root, relative) = markdown_hook_path(&self.id)?.split_once('/')?;
                let root = fold_package_path(root);
                match root.as_str() {
                    "skills" => {
                        let (name, filename) = relative.split_once('/')?;
                        (fold_package_path(filename) == "skill.md")
                            .then(|| format!("skills/{name}"))
                    }
                    "commands" | "agents" => {
                        let (name, extension) = relative.rsplit_once('.')?;
                        (!name.contains('/') && extension.eq_ignore_ascii_case("md"))
                            .then(|| format!("{root}/{name}"))
                    }
                    _ => None,
                }
            }
            PartSource::Mcp
            | PartSource::Lsp
            | PartSource::Monitor
            | PartSource::Module
            | PartSource::Setting => Some(format!("{}:{}", self.kind.as_str(), self.id)),
        }
    }

    pub(crate) fn excluded_by(&self, selector: &str) -> bool {
        crate::lock::approval_excluded_by(self.kind, &self.id, selector)
    }
}

// Keep this list in step with the live plugin loader proof for the tested version.
// Version 0.170.0 also supports marketplace listing and scoped plugin listing.
pub(super) const CODEX_HOOK_EVENTS: [&str; 14] = [
    "PreModelRequest",
    "PostModelRequest",
    "PreToolUse",
    "PermissionRequest",
    "PostToolUse",
    "PreCompact",
    "PostCompact",
    "SessionStart",
    "SessionEnd",
    "UserPromptSubmit",
    "SubagentStart",
    "SubagentStop",
    "Stop",
    "Interrupt",
];

pub(super) fn codex_hook_event_supported(event: &str) -> bool {
    CODEX_HOOK_EVENTS.contains(&event)
}

/// What a plugin directory carries, as found by `parts::parse`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Parts {
    /// Skill names, from `skills/<name>/SKILL.md`.
    pub skills: Vec<String>,
    /// Command names, from `commands/<name>.md`.
    pub commands: Vec<String>,
    /// Agent names, from `agents/<name>.md`.
    pub agents: Vec<String>,
    /// Hooks ordered by file, event, group and hook number.
    pub hooks: Vec<PartId>,
    /// Original event keys for plugin hooks the tested Codex loader ignores, by approval ID.
    pub unsupported_codex_hook_events: BTreeMap<String, String>,
    /// MCP servers in name order.
    pub mcp: Vec<PartId>,
    /// Language servers in name order.
    pub lsp: Vec<PartId>,
    /// Monitors in name order.
    pub monitors: Vec<PartId>,
    /// Modules in path order.
    pub modules: Vec<PartId>,
    /// Settings that start a command, in key order.
    pub settings: Vec<PartId>,
}

impl Parts {
    pub(crate) fn executable(&self) -> impl Iterator<Item = &PartId> {
        self.hooks
            .iter()
            .chain(&self.mcp)
            .chain(&self.lsp)
            .chain(&self.monitors)
            .chain(&self.modules)
            .chain(&self.settings)
    }

    pub(crate) fn for_agent(&self, agent: Agent) -> impl Iterator<Item = &PartId> {
        self.executable()
            .filter(move |part| self.runs_on(part, agent))
    }

    pub(crate) fn hooks_for_agent(&self, agent: Agent) -> impl Iterator<Item = &PartId> {
        self.hooks
            .iter()
            .filter(move |part| self.runs_on(part, agent))
    }

    fn runs_on(&self, part: &PartId, agent: Agent) -> bool {
        part.runs_on(agent)
            && (agent != Agent::Codex
                || part.source != PartSource::PluginHook
                || !self.unsupported_codex_hook_events.contains_key(&part.id))
    }
}

/// Layout of the package's store tree.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PackageKind {
    /// A plugin directory.
    Plugin,
    /// A bare skill directory that needs a generated plugin wrapper.
    BareSkill,
}
