//! Which agents can run each kind of plugin component.

use super::{ExecPart, ExecutableParts, PartKind, frontmatter};
use crate::{Agent, ApprovalKind};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum PartSource {
    PluginHook,
    SkillFrontmatterHook,
    CommandFrontmatterHook,
    AgentFrontmatterHook,
    Mcp,
    Lsp,
    Monitor,
    Module,
    Setting,
}

impl PartSource {
    /// Recover applicability from a registry record or lock without its source tree.
    pub fn from_approval(kind: ApprovalKind, id: &str) -> Self {
        match kind {
            ApprovalKind::Hook => {
                match frontmatter::markdown_hook_path(id).map(frontmatter::source) {
                    None => Self::PluginHook,
                    // An approval exists only for a runnable part. If it names an agent
                    // file, the manifest loaded that file as a command or skill.
                    Some(Self::AgentFrontmatterHook) => Self::SkillFrontmatterHook,
                    Some(source) => source,
                }
            }
            ApprovalKind::Mcp => Self::Mcp,
            ApprovalKind::Lsp => Self::Lsp,
            ApprovalKind::Monitor => Self::Monitor,
            ApprovalKind::Module => Self::Module,
            ApprovalKind::Setting => Self::Setting,
        }
    }

    pub(super) fn kind(self) -> PartKind {
        match self {
            Self::PluginHook
            | Self::SkillFrontmatterHook
            | Self::CommandFrontmatterHook
            | Self::AgentFrontmatterHook => PartKind::Hook,
            Self::Mcp => PartKind::Mcp,
            Self::Lsp => PartKind::Lsp,
            Self::Monitor => PartKind::Monitor,
            Self::Module => PartKind::Module,
            Self::Setting => PartKind::Setting,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Runs {
    Yes,
    No(&'static str),
}

pub fn runs(agent: Agent, source: PartSource) -> Runs {
    match (agent, source) {
        (_, PartSource::PluginHook | PartSource::Mcp) => Runs::Yes,
        (Agent::Claude, PartSource::AgentFrontmatterHook) => {
            Runs::No("Claude Code ignores hooks in plugin agents")
        }
        (Agent::Claude, _) => Runs::Yes,
        (Agent::Codex, _) => Runs::No("Codex does not load this"),
    }
}

pub fn runs_on_any(source: PartSource) -> bool {
    [Agent::Claude, Agent::Codex]
        .into_iter()
        .any(|agent| runs(agent, source) == Runs::Yes)
}

/// Parts that can receive an approval or a registry record.
pub fn approval_parts(parts: &ExecutableParts) -> impl Iterator<Item = &ExecPart> {
    parts.parts.iter().filter(|part| runs_on_any(part.source))
}
