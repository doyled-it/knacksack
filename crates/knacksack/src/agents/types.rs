//! Types shared by every adapter and by the shared build pipeline.

use knacksack_index::ApprovalKind;

/// A hook or MCP server that can run code, identified the way the lock names it.
///
/// A hook id is `<hooks file path>:<event in snake_case>:<group>:<hook>`, for
/// example `hooks/hooks.json:session_start:0:0`, which equals the suffix of a
/// Codex hook trust key. An MCP id is the server name.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct PartId {
    pub kind: ApprovalKind,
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
    pub hooks: Vec<PartId>,
    pub mcp: Vec<PartId>,
}
