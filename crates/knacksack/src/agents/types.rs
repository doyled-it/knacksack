//! Types shared by every adapter and by the shared build pipeline.

use knacksack_index::{
    Agent, ApprovalKind,
    checksum::fold_package_path,
    executable::{
        ExecPart, PartSource,
        applicability::{Runs, runs},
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
            PartSource::SkillFrontmatterHook => {
                let (folder, filename) = self.hook_file()?.rsplit_once('/')?;
                let (kind, name) = folder.split_once('/')?;
                (fold_package_path(kind) == "skills"
                    && fold_package_path(filename) == "skill.md"
                    && !name.contains('/'))
                .then(|| format!("skills/{name}"))
            }
            PartSource::CommandFrontmatterHook | PartSource::AgentFrontmatterHook => {
                let (kind, filename) = self.hook_file()?.split_once('/')?;
                let (name, extension) = filename.rsplit_once('.')?;
                (!name.contains('/') && extension.eq_ignore_ascii_case("md"))
                    .then(|| format!("{}/{name}", fold_package_path(kind)))
            }
            _ => Some(format!("{}:{}", self.kind.as_str(), self.id)),
        }
    }

    pub(crate) fn excluded_by(&self, selector: &str) -> bool {
        if matches!(
            (self.source, selector),
            (PartSource::PluginHook | PartSource::Module, "hooks")
                | (PartSource::CommandFrontmatterHook, "commands")
                | (PartSource::AgentFrontmatterHook, "agents")
        ) || self.selector().as_deref() == Some(selector)
        {
            return true;
        }
        let Some(path) = self.hook_file().map(fold_package_path) else {
            return false;
        };
        if selector == "hooks" && path.starts_with("hooks/") {
            return true;
        }
        match (self.source, selector.split_once('/')) {
            (PartSource::SkillFrontmatterHook, Some(("skills", _))) => {
                path.starts_with(&format!("{}/", fold_package_path(selector)))
            }
            (PartSource::CommandFrontmatterHook, Some(("commands", _)))
            | (PartSource::AgentFrontmatterHook, Some(("agents", _))) => {
                path == format!("{}.md", fold_package_path(selector))
            }
            _ => false,
        }
    }

    fn hook_file(&self) -> Option<&str> {
        (self.kind == ApprovalKind::Hook)
            .then(|| self.id.rsplitn(4, ':').nth(3))
            .flatten()
    }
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
        self.executable().filter(move |part| part.runs_on(agent))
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
