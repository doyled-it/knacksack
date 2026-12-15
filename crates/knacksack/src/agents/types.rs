//! Types shared by every adapter and by the shared build pipeline.

use knacksack_index::ApprovalKind;

/// A hook or MCP server that can run code, identified the way the lock names it.
///
/// A hook id is `<hooks file path>:<event in snake_case>:<group>:<hook>`, for
/// example `hooks/hooks.json:session_start:0:0`, which equals the suffix of a
/// Codex hook trust key. An MCP id is the server name.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct PartId {
    /// Type of executable component.
    pub kind: ApprovalKind,
    /// Identifier within the approval kind.
    pub id: String,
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
    /// MCP servers in name order.
    pub mcp: Vec<PartId>,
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
