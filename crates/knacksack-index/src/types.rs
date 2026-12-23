use serde::Deserialize;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Agent {
    Claude,
    Codex,
}

impl Agent {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }

    /// The name people use for the agent.
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Codex => "Codex",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ApprovalKind {
    Hook,
    Mcp,
    Lsp,
    Monitor,
    Module,
    Setting,
}

impl ApprovalKind {
    pub const ALL: [Self; 6] = [
        Self::Hook,
        Self::Mcp,
        Self::Lsp,
        Self::Monitor,
        Self::Module,
        Self::Setting,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hook => "hook",
            Self::Mcp => "mcp",
            Self::Lsp => "lsp",
            Self::Monitor => "monitor",
            Self::Module => "module",
            Self::Setting => "setting",
        }
    }
}
