//! Which agents can run each kind of plugin component.

use super::{ExecPart, ExecutableParts, PartKind};
use crate::Agent;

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
