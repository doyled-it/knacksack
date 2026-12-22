//! Agent adapters: install locked packages into Claude Code and Codex.
//!
//! Design: docs/proof/agent-assumptions.md and the agents epic design. One
//! `Adapter` trait is implemented per agent. The shared pieces live here.

pub mod build;
pub mod claude;
pub mod codex;
pub mod env;
pub mod local_trust;
pub mod marker;
mod native;
pub mod parts;
pub mod state;
pub mod support;
pub(crate) mod tree_compare;
pub mod types;
pub(crate) mod version;

#[cfg(test)]
pub(crate) use native::fixture_plugin;
pub(crate) use native::same_project;
pub use native::{Native, NativePlugin, NativeScope, NativeSource};
pub(crate) use native::{short_revision, version_label};
pub use types::{PackageKind, PartId, Parts};

use std::path::{Path, PathBuf};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

use knacksack_index::names::validate_package_name;
use semver::Version;
use sha2::{Digest, Sha256};

use crate::{
    ExitCode, checksum::Checksum, lock::Approval, output::diagnostic::Diagnostic, source::SourceId,
};

pub use env::AgentEnv;
pub use knacksack_index::Agent;
pub use marker::{Current, Owned, OwnerIdentity};

/// Identifies global installations or installations tied to a canonical project root.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScopeId {
    root: Option<PathBuf>,
    key: String,
    orphan_directory: Option<std::ffi::OsString>,
}

impl ScopeId {
    /// Identify the global installation.
    pub fn global() -> Self {
        Self {
            root: None,
            key: "global".into(),
            orphan_directory: None,
        }
    }

    /// Canonicalize the project root and derive its stable state key.
    pub fn project(root: &Path) -> Result<Self, AdapterError> {
        let canonical = root
            .canonicalize()
            .map_err(|error| AdapterError::io(root, error))?;
        #[cfg(windows)]
        let canonical = {
            use std::ffi::OsString;
            use std::os::windows::ffi::{OsStrExt, OsStringExt};

            let units: Vec<_> = canonical.as_os_str().encode_wide().collect();
            let normalized = normalize_windows_path(&units, true);
            PathBuf::from(OsString::from_wide(&normalized))
        };
        Ok(Self::from_project_root(canonical))
    }

    fn from_project_root(root: PathBuf) -> Self {
        Self {
            key: project_key(&root),
            root: Some(root),
            orphan_directory: None,
        }
    }

    fn orphan(directory: std::ffi::OsString) -> Self {
        Self {
            key: directory
                .to_str()
                .map(str::to_owned)
                .unwrap_or_else(|| project_key(Path::new(&directory))),
            root: None,
            orphan_directory: Some(directory),
        }
    }

    fn directory_name(&self) -> &std::ffi::OsStr {
        self.orphan_directory
            .as_deref()
            .unwrap_or_else(|| self.key.as_ref())
    }

    /// Return the canonical project root when recorded.
    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// Return the state directory key.
    pub fn key(&self) -> &str {
        &self.key
    }

    /// Return the name registered with the agent.
    pub fn marketplace_name(&self) -> String {
        format!("ks-{}", self.key())
    }

    /// Validate a package name and join it with this scope's marketplace name.
    pub fn plugin_key(&self, plugin: &str) -> Result<String, AdapterError> {
        if !validate_package_name(plugin) {
            return Err(AdapterError::Conflict {
                message: format!("invalid plugin name {plugin:?}"),
            });
        }
        Ok(format!("{plugin}@{}", self.marketplace_name()))
    }

    /// Whether the state folder lacks a readable marker or the recorded project is absent.
    pub fn is_orphan(&self) -> bool {
        self.orphan_directory.is_some() || self.root().is_some_and(|root| !root.is_dir())
    }
}

fn project_key(root: &Path) -> String {
    let hash = format!("{:x}", Sha256::digest(root.as_os_str().as_encoded_bytes()));
    format!("p-{}", &hash[..8])
}

// Use UTF-16 on Windows to preserve non-Unicode path units.
#[cfg(any(windows, test))]
fn normalize_windows_path(path: &[u16], is_windows: bool) -> Vec<u16> {
    if !is_windows {
        return path.to_vec();
    }
    const PREFIX: &[u16] = &[92, 92, 63, 92];
    const UNC: &[u16] = &[85, 78, 67, 92];
    let mut path = match path.strip_prefix(PREFIX) {
        Some(path) => match path.strip_prefix(UNC) {
            Some(tail) => [92, 92].into_iter().chain(tail.iter().copied()).collect(),
            None => path.to_vec(),
        },
        None => path.to_vec(),
    };
    if let [drive @ 65..=90, 58, 92, ..] = path.as_mut_slice() {
        *drive += 32;
    }
    path
}

/// Features available through the adapter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Capabilities {
    /// Whether plugins can be enabled for an individual project.
    pub project_install: bool,
    /// Whether the agent loads plugin agent definitions.
    pub agents_component: bool,
    /// Whether the agent keeps its own hook trust entries.
    pub hook_trust: bool,
}

/// How the installed version relates to the adapter's proof versions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VersionSupport {
    /// Exact match to the proof version.
    Tested,
    /// A newer stable patch on a tested major and minor version.
    CoveredPatch,
    /// A parsed version outside coverage.
    Untested,
    /// The output did not report a semantic version.
    Unknown,
}

impl VersionSupport {
    /// Whether the proof covers the installed version.
    pub fn covered(self) -> bool {
        matches!(self, Self::Tested | Self::CoveredPatch)
    }
}

/// The result of querying an agent's version.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Detection {
    /// The first semantic version found in the output.
    pub version: Option<Version>,
    /// Unmodified version output.
    pub raw_version: String,
    /// Coverage by the real-agent proof.
    pub support: VersionSupport,
    /// Adapter features for this agent.
    pub capabilities: Capabilities,
}

impl Detection {
    /// Describe the adapter when its CLI is unavailable for version detection.
    pub fn unavailable(agent: Agent) -> Self {
        Self::classify(agent, "")
    }

    /// Interpret version output and compare it to the versions used in the proof.
    pub fn classify(agent: Agent, raw: impl Into<String>) -> Self {
        let raw_version = raw.into();
        let version = version::parse(&raw_version);
        let support = version::support(agent, version.as_ref());
        Self {
            version,
            raw_version,
            support,
            capabilities: Capabilities {
                project_install: true,
                agents_component: agent == Agent::Claude,
                hook_trust: agent == Agent::Codex,
            },
        }
    }

    /// Report versions outside the adapter's proof coverage.
    pub fn version_warning(&self, agent: Agent) -> Option<AdapterWarning> {
        (!self.support.covered() && !self.raw_version.is_empty()).then(|| {
            AdapterWarning::UntestedAgentVersion {
                agent,
                version: self.raw_version.clone(),
            }
        })
    }
}

/// A locked package prepared by the core for this adapter.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesiredPackage {
    /// Validated package name.
    pub name: String,
    /// Version from the lock, if present.
    pub version: Option<Version>,
    /// Canonical package source.
    pub source: SourceId,
    /// Checksum of the unmodified store tree.
    pub checksum: Checksum,
    /// Location of the store tree.
    pub tree: PathBuf,
    /// Components the user requested to omit.
    pub without: Vec<String>,
    /// Layout of the source package.
    pub kind: PackageKind,
    /// Expected components of the generated plugin after exclusions.
    pub parts: Parts,
    /// Lock approvals whose executable and powers digests the core verified
    /// against this exact package source and store tree.
    pub approvals: Vec<Approval>,
    pub(crate) sandbox: crate::sandbox::generation::Generation,
}

impl DesiredPackage {
    pub(crate) fn generation_fingerprint(&self) -> String {
        marker::package_fingerprint(self, marker::KS_VERSION)
    }

    /// Whether every executable part has an unambiguous verified lock approval.
    pub fn approved(&self, agent: Agent) -> bool {
        self.parts
            .for_agent(agent)
            .all(|part| self.approval_for(part).is_some())
    }

    fn approval_for(&self, part: &PartId) -> Option<&Approval> {
        let mut matches = self
            .approvals
            .iter()
            .filter(|approval| approval.kind == part.kind && approval.id == part.id);
        let approval = matches.next()?;
        matches.all(|other| other == approval).then_some(approval)
    }

    /// Confirm that the generated parts are the same set the core prepared.
    pub fn check_built_parts(&self, parts: &Parts, agent: Agent) -> Result<(), AdapterError> {
        if self.parts.skills != parts.skills
            || self.parts.commands != parts.commands
            || self.parts.agents != parts.agents
            || self.parts.for_agent(agent).ne(parts.for_agent(agent))
        {
            return Err(AdapterError::Conflict {
                message: format!(
                    "built parts differ from the desired parts for {:?}",
                    self.name
                ),
            });
        }
        Ok(())
    }
}

/// The complete package set requested for one agent and scope.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Desired {
    /// Packages in ascending name order, with each name present at most once.
    pub packages: Vec<DesiredPackage>,
    /// Rebuild managed installations even when their recorded inputs match.
    pub repair: bool,
}

impl Desired {
    /// Validate and sort the package set, refusing duplicate names.
    pub fn new(mut packages: Vec<DesiredPackage>) -> Result<Self, AdapterError> {
        packages.sort_by(|left, right| left.name.cmp(&right.name));
        for package in &packages {
            if !validate_package_name(&package.name) {
                return Err(AdapterError::Conflict {
                    message: format!("invalid plugin name {:?}", package.name),
                });
            }
        }
        if let Some(pair) = packages
            .windows(2)
            .find(|pair| pair[0].name == pair[1].name)
        {
            return Err(AdapterError::Conflict {
                message: format!("duplicate package {:?}", pair[0].name),
            });
        }
        Ok(Self {
            packages,
            repair: false,
        })
    }

    /// Recheck all executable approvals before applying any changes.
    pub fn check_approvals(&self, agent: Agent) -> Result<(), AdapterError> {
        for package in &self.packages {
            if !package.approved(agent) {
                return Err(AdapterError::Unapproved {
                    package: package.name.clone(),
                });
            }
        }
        Ok(())
    }

    /// Refuse installation until all verified approvals are confirmed locally.
    pub fn check_local_approvals(
        &self,
        state_dir: &Path,
        agent: Agent,
    ) -> Result<(), AdapterError> {
        self.check_approvals(agent)?;
        if self
            .packages
            .iter()
            .any(|package| package.parts.for_agent(agent).next().is_some())
        {
            let trust = local_trust::LocalTrust::open(state_dir)?;
            for package in &self.packages {
                for part in package.parts.for_agent(agent) {
                    let approval =
                        package
                            .approval_for(part)
                            .ok_or_else(|| AdapterError::Unapproved {
                                package: package.name.clone(),
                            })?;
                    trust.require_confirmation(
                        &package.name,
                        &package.source,
                        approval,
                        agent,
                        part,
                    )?;
                }
            }
        }
        Ok(())
    }
}

/// One operation in an adapter plan.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Step {
    /// Build a versioned marketplace from the desired packages.
    Materialise {
        /// Generation to build.
        generation: u64,
    },
    /// Register the marketplace with the agent.
    RegisterMarketplace {
        /// Generation to register.
        generation: u64,
    },
    /// Remove the marketplace registration.
    UnregisterMarketplace {
        /// Registered generation to remove.
        generation: u64,
    },
    /// Enable a managed plugin.
    EnablePlugin {
        /// Plugin key in the form `<plugin>@<marketplace>`.
        plugin: String,
    },
    /// Disable a managed plugin.
    DisablePlugin {
        /// Plugin key in the form `<plugin>@<marketplace>`.
        plugin: String,
    },
    /// Install or refresh a managed plugin.
    InstallPlugin {
        /// Plugin key in the form `<plugin>@<marketplace>`.
        plugin: String,
    },
    /// Remove a managed plugin.
    RemovePlugin {
        /// Plugin key in the form `<plugin>@<marketplace>`.
        plugin: String,
    },
    /// Set a project's enablement override.
    ScopeEnable {
        /// Plugin key in the form `<plugin>@<marketplace>`.
        plugin: String,
        /// Whether the plugin should be enabled.
        enabled: bool,
    },
    /// Delete a versioned marketplace directory.
    RemoveMarketplaceDir {
        /// Generation to delete.
        generation: u64,
    },
    /// Delete all generated marketplace directories for the scope.
    RemoveAllMarketplaceDirs,
}

impl Step {
    /// Describe this operation on one line for dry-run output.
    pub fn describe(&self) -> String {
        match self {
            Self::Materialise { generation } => {
                format!("Build marketplace generation {generation}")
            }
            Self::RegisterMarketplace { generation } => {
                format!("Register marketplace generation {generation}")
            }
            Self::UnregisterMarketplace { generation } => {
                format!("Unregister marketplace generation {generation}")
            }
            Self::EnablePlugin { plugin } => format!("Enable plugin {plugin}"),
            Self::DisablePlugin { plugin } => format!("Disable plugin {plugin}"),
            Self::InstallPlugin { plugin } => format!("Install plugin {plugin}"),
            Self::RemovePlugin { plugin } => format!("Remove plugin {plugin}"),
            Self::ScopeEnable {
                plugin,
                enabled: true,
            } => format!("Enable plugin {plugin} for this project"),
            Self::ScopeEnable {
                plugin,
                enabled: false,
            } => format!("Disable plugin {plugin} for this project"),
            Self::RemoveMarketplaceDir { generation } => {
                format!("Remove marketplace generation {generation}")
            }
            Self::RemoveAllMarketplaceDirs => "Remove all marketplace generations".into(),
        }
    }
}

/// Which restart explanation applies to the replaced code.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum RestartCode {
    /// A hook or MCP server was replaced.
    HookOrMcp,
    /// Code from another kind of part was replaced.
    Other,
}

impl RestartCode {
    pub(crate) fn for_kind(kind: crate::lock::ApprovalKind) -> Self {
        use crate::lock::ApprovalKind;
        match kind {
            ApprovalKind::Hook | ApprovalKind::Mcp => Self::HookOrMcp,
            ApprovalKind::Lsp
            | ApprovalKind::Monitor
            | ApprovalKind::Module
            | ApprovalKind::Setting => Self::Other,
        }
    }

    pub(crate) fn cause(self) -> &'static str {
        match self {
            Self::HookOrMcp => "the previous version of a hook or MCP server may run once more",
            Self::Other => "the previous version of code this package runs may run once more",
        }
    }
}

/// A condition an adapter can report without failing the operation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdapterWarning {
    /// The agent does not load plugin agent definitions.
    AgentsIgnored {
        /// Package containing the definitions.
        package: String,
        /// Definitions ignored by the agent.
        names: Vec<String>,
    },
    /// An unsupported component was ignored.
    PartIgnored {
        /// Package containing the component.
        package: String,
        /// Component ignored by the agent.
        part: String,
    },
    /// Declared commands in a package that must run in their original form.
    UnwrappedCommands {
        /// Package containing the commands.
        package: String,
        /// Parts and the reason each kept its original command.
        parts: Vec<build::UnwrappedPart>,
    },
    /// Hooks in one package need variable substitutions the adapter cannot verify.
    HookCommandUnsupported {
        /// Package containing the hooks.
        package: String,
        /// Each hook's lock-format ID and its first unsupported expression.
        hooks: Vec<(String, String)>,
    },
    /// Hooks whose events are unavailable in the agent.
    HookEventUnsupported {
        /// Package containing the hooks.
        package: String,
        /// Original event keys by lock-format hook ID.
        hooks: BTreeMap<String, String>,
    },
    /// The detected version is outside the real-agent proof.
    UntestedAgentVersion {
        /// Agent reporting the version.
        agent: Agent,
        /// Version text shown to the user.
        version: String,
    },
    /// The agent has yet to trust the project.
    ProjectNotTrusted {
        /// Project whose configuration is gated on trust.
        project: PathBuf,
    },
    /// Existing agent sessions may need to restart.
    NeedsRestart,
    /// The previous code may still run during the first restart.
    NeedsRestartAfterExecutableChange(RestartCode),
    /// A user-selected enablement value was preserved.
    PluginEnablementChanged {
        /// Settings containing the override.
        file: PathBuf,
        /// Plugin with a user-selected value.
        plugin: String,
    },
}

impl AdapterWarning {
    /// Convert the condition to a user-facing diagnostic.
    pub fn diagnostic(&self) -> Diagnostic {
        self.diagnostic_with_details(false)
    }

    pub(crate) fn diagnostic_with_details(&self, verbose: bool) -> Diagnostic {
        match self {
            Self::AgentsIgnored { package, names } => {
                let count = names.len();
                let (noun, verb) = if count == 1 {
                    ("definition", "is")
                } else {
                    ("definitions", "are")
                };
                let mut note = Diagnostic::note(format!(
                    "{count} agent {noun} in {package} {verb} Claude Code only"
                ));
                if verbose {
                    note.causes.extend(names.iter().cloned());
                }
                note
            }
            Self::PartIgnored { package, part } => {
                Diagnostic::warning(format!("a component in {package:?} was ignored"))
                    .cause(format!("the agent does not support {part}"))
            }
            Self::UnwrappedCommands { package, parts } => {
                let mut warning = Diagnostic::warning(format!(
                    "parts in {package:?} run without the sandbox"
                ))
                .help(
                    "remove the placeholder from the shell text or use exec form where supported",
                );
                warning.causes.extend(parts.iter().map(|part| {
                    let id = crate::output::sanitize::entry(&part.part.id);
                    let explanation = match part.reason {
                        build::UnwrappedReason::UserConfigInEncodedCommand => {
                            "Claude Code cannot substitute the user configuration placeholder inside a wrapped command"
                        }
                    };
                    format!("{id}: {explanation}")
                }));
                warning
            }
            Self::HookCommandUnsupported { package, hooks } => {
                Self::hook_command_diagnostic(package, hooks, verbose)
            }
            Self::HookEventUnsupported { package, hooks } => {
                Self::hook_event_diagnostic(package, hooks, verbose)
            }
            Self::UntestedAgentVersion { agent, version } => {
                Diagnostic::warning(format!("untested {} version", agent.as_str()))
                    .cause(version)
                    .cause(self::version::tested_cause(*agent))
            }
            Self::ProjectNotTrusted { project } => {
                Diagnostic::warning("the agent has yet to trust this project")
                    .cause(project.display().to_string())
                    .help("open the project in the agent to review its trust prompt")
            }
            Self::NeedsRestart => Diagnostic::warning("restart the agent to load the changes"),
            Self::NeedsRestartAfterExecutableChange(code) => {
                Diagnostic::warning("restart the agent to load the changes")
                    .cause(code.cause())
                    .help("two restarts may be needed to load the new version")
            }
            Self::PluginEnablementChanged { file, plugin } => Diagnostic::warning(format!(
                "preserving user-selected plugin enablement for {plugin:?}"
            ))
            .cause(file.display().to_string()),
        }
    }

    fn hook_event_diagnostic(
        package: &str,
        hooks: &BTreeMap<String, String>,
        verbose: bool,
    ) -> Diagnostic {
        let count = hooks.len();
        let (subject, verb, hint) = if count == 1 {
            ("hook", "does", " (-v lists it)")
        } else {
            ("hooks", "do", " (-v lists them)")
        };
        let hint = if verbose { "" } else { hint };
        let mut note = Diagnostic::note(format!(
            "{count} {subject} in {package} {verb} not run on Codex{hint}"
        ));
        let mut counts = BTreeMap::new();
        for event in hooks.values() {
            *counts.entry(event.as_str()).or_insert(0) += 1;
        }
        let tested = version::tested_versions(Agent::Codex);
        note.causes.extend(counts.into_iter().map(|(event, count)| {
            let label = match event {
                "PostToolUseFailure" => "post tool use failure".into(),
                "UserPromptExpansion" => "user prompt expansion".into(),
                _ => format!("`{}`", crate::output::sanitize::entry(event)),
            };
            let noun = if count == 1 { "hook" } else { "hooks" };
            format!("Codex {tested} has no {label} hook ({count} {noun})")
        }));
        if verbose {
            note.causes.extend(hooks.keys().cloned());
        }
        note
    }

    fn hook_command_diagnostic(
        package: &str,
        hooks: &[(String, String)],
        verbose: bool,
    ) -> Diagnostic {
        let count = hooks.len();
        let (noun, pronoun, verb, hint) = if count == 1 {
            ("hook", "it", "does", "; -v lists it")
        } else {
            ("hooks", "they", "do", "; -v lists them")
        };
        let hint = if verbose { "" } else { hint };
        let mut diagnostic = Diagnostic::note(format!(
            "ks did not approve {count} {noun} in {package} for Codex, so {pronoun} {verb} not run{hint}"
        ))
        .help("use ${PLUGIN_ROOT} or ${CLAUDE_PLUGIN_ROOT} for the plugin folder in the hook command, then run ks lock");
        if verbose {
            diagnostic
                .causes
                .extend(hooks.iter().map(|(id, expression)| {
                    format!("{id} uses `{}`", expression.replace('`', "\\x60"))
                }));
        }
        diagnostic
    }
}

/// Inspectable operations and warnings produced by planning.
///
/// Construct an empty plan with [`Plan::default`].
///
/// ```compile_fail
/// let _ = knacksack::agents::Plan {
///     steps: vec![],
///     warnings: vec![],
///     stale_cleanup: false,
/// };
/// ```
#[derive(Clone, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub struct Plan {
    /// Operations in apply order.
    pub steps: Vec<Step>,
    /// Warnings discovered during planning.
    pub warnings: Vec<AdapterWarning>,
    stale_cleanup: bool,
}

impl Plan {
    /// Build an installation plan with ordered operations and warnings.
    pub fn new(steps: Vec<Step>, warnings: Vec<AdapterWarning>) -> Self {
        Self {
            steps,
            warnings,
            ..Self::default()
        }
    }

    /// Build a removal plan for a stale project.
    pub(crate) fn stale_cleanup() -> Self {
        Self {
            stale_cleanup: true,
            ..Self::default()
        }
    }

    /// Whether apply must recheck project availability and retain the marker on failure.
    pub(crate) fn is_stale_cleanup(&self) -> bool {
        self.stale_cleanup
    }

    /// Check the cleanup condition under the same locks used to edit settings.
    pub(crate) fn check_stale_cleanup(&self, scope: &ScopeId) -> Result<(), AdapterError> {
        if self.stale_cleanup && !scope.root().is_some_and(state::missing_project_with_parent) {
            return Err(AdapterError::Conflict {
                message: "the recorded project or its parent changed".into(),
            });
        }
        Ok(())
    }

    /// Whether the plan describes no changes against the marker. Check
    /// `Adapter::current` before skipping apply because drift repair can still be needed.
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }
}

/// Result of applying changes for one package.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PackageOutcome {
    /// Affected package.
    pub package: String,
    /// The result or a human-readable failure.
    pub result: Result<(), String>,
}

/// Results of applying a plan.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Applied {
    /// Independent per-package results.
    pub outcomes: Vec<PackageOutcome>,
    /// Warnings discovered during apply.
    pub warnings: Vec<AdapterWarning>,
    /// Whether the agent should restart to load changes.
    pub needs_restart: bool,
}

/// What an agent reported after applying changes.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Verification {
    /// Differences from the marker. Empty when the loaded state matches.
    pub findings: Vec<String>,
    /// Typed differences for callers that can suggest a repair.
    pub issues: Vec<VerifyIssue>,
    /// Diagnostic notes about intentionally unsupported components.
    pub warnings: Vec<AdapterWarning>,
    /// Package names and relative cache paths ignored during the comparison.
    pub skipped_bytecode: BTreeSet<(String, String)>,
}

impl Verification {
    /// Build the human-readable findings from the typed issues.
    pub fn from_issues(issues: Vec<VerifyIssue>) -> Self {
        Self {
            findings: issues.iter().map(|issue| issue.detail.clone()).collect(),
            issues,
            warnings: Vec::new(),
            skipped_bytecode: BTreeSet::new(),
        }
    }
}

/// The reason the observed agent state differs from the ownership record.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VerifyKind {
    /// A managed setting or generated file changed.
    Drift,
    /// An installed plugin is absent.
    Missing,
    /// A plugin is disabled.
    Disabled,
    /// A project plugin is enabled at user scope.
    EnabledUnexpectedly,
    /// The installed version differs from the recorded version.
    VersionMismatch,
    /// An expected hook lacks agent-side trust.
    HookUntrusted,
    /// An expected plugin component is absent.
    PartMissing,
    /// A check could not be completed.
    CouldNotCheck,
    /// The agent reports a hook event newer than the supported list.
    UntestedHookEvent,
    /// Another difference in observed state.
    Other,
}

/// One verification result with its existing human-readable wording.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VerifyIssue {
    /// Classification of the difference.
    pub kind: VerifyKind,
    /// Agent-specific plugin key, when the difference concerns a single plugin.
    pub plugin: Option<String>,
    /// Human-readable finding.
    pub detail: String,
}

impl VerifyIssue {
    pub(super) fn new(kind: VerifyKind, plugin: Option<&str>, detail: String) -> Self {
        Self {
            kind,
            plugin: plugin.map(str::to_owned),
            detail,
        }
    }

    pub(crate) fn into_detail(self) -> (String, Vec<String>) {
        if self.kind == VerifyKind::UntestedHookEvent {
            return (self.detail, vec![UPDATE_HOOK_EVENT_LIST.into()]);
        }
        if self.kind == VerifyKind::Other
            && let Some((detail, help)) = self.detail.split_once("\nhelp: ")
        {
            return (
                detail.into(),
                help.split("\nhelp: ").map(str::to_owned).collect(),
            );
        }
        (self.detail, Vec::new())
    }

    pub(crate) fn untrusted_hook_key(&self) -> Option<&str> {
        if self.kind != VerifyKind::HookUntrusted {
            return None;
        }
        let (key, _) = self.detail.rsplit_once(" is ")?;
        Some(key)
    }
}

/// Findings from inspecting installed state without an agent process.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Inspection {
    /// Missing or altered files or settings.
    pub drift: Vec<String>,
    /// Agent entries without matching ownership records.
    pub orphans: Vec<String>,
    /// State scopes without a usable marker or project path.
    pub orphaned_scopes: Vec<String>,
    /// Conditions discovered without running the agent.
    pub warnings: Vec<AdapterWarning>,
    /// Package names and relative cache paths ignored during the comparison.
    pub skipped_bytecode: BTreeSet<(String, String)>,
}

/// An owned hook still awaiting agent-side trust.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TrustItem {
    /// Managed plugin key.
    pub plugin_key: String,
    /// Lock-format hook identity.
    pub hook: PartId,
    /// Hook command shown to the user.
    pub command: String,
    /// Store checksum shown to the user.
    pub store_checksum: Checksum,
    /// Whether the store checksum changed since the last grant.
    pub needs_reprompt: bool,
}

/// A hook whose lock approval matches its store tree and declared powers.
#[derive(Debug)]
pub struct ApprovedTrust {
    item: TrustItem,
    approval: Approval,
    source: SourceId,
    freshly_confirmed: std::cell::RefCell<Option<PathBuf>>,
}

impl ApprovedTrust {
    /// Recompute the approval digests and bind the result to the hook being reviewed.
    pub fn new(
        scope: &ScopeId,
        package: &DesiredPackage,
        item: TrustItem,
    ) -> Result<Self, AdapterError> {
        use crate::checksum::{Domain, checksum, entries_from_dir};
        use crate::executable::{EntryFiles, PartKind, executable_parts};
        use crate::lock::approval_manifest;
        let unapproved = || AdapterError::Unapproved {
            package: package.name.clone(),
        };
        if item.plugin_key != scope.plugin_key(&package.name)?
            || item.store_checksum != package.checksum
            || !package.parts.hooks.contains(&item.hook)
            || item.hook.kind != knacksack_index::ApprovalKind::Hook
        {
            return Err(unapproved());
        }
        let approval = package.approval_for(&item.hook).ok_or_else(unapproved)?;
        let entries = entries_from_dir(&package.tree)
            .map_err(|error| AdapterError::io(&package.tree, error))?;
        if checksum(Domain::Tree, &entries).map_err(|_| unapproved())? != package.checksum {
            return Err(unapproved());
        }
        let executable = executable_parts(&entries, &EntryFiles::new(&entries))
            .map_err(|error| AdapterError::invalid_package(&package.name, error))?;
        let part = executable
            .parts
            .iter()
            .find(|part| {
                part.kind == PartKind::Hook
                    && part.id == item.hook.id
                    && crate::executable::applicability::runs(Agent::Codex, part.source)
                        == crate::executable::applicability::Runs::Yes
            })
            .ok_or_else(unapproved)?;
        let manifest = approval_manifest(&entries)
            .map_err(|error| AdapterError::invalid_package(&package.name, error))?;
        if Approval::for_part(part, &manifest).0 != *approval {
            return Err(unapproved());
        }
        Ok(Self {
            item,
            approval: approval.clone(),
            source: package.source.clone(),
            freshly_confirmed: std::cell::RefCell::new(None),
        })
    }
}

/// Problems encountered by an adapter.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdapterError {
    /// The package requires a verified executable approval.
    Unapproved {
        /// Package lacking approval.
        package: String,
    },
    /// The package has invalid executable loaders or powers declarations.
    InvalidPackage {
        /// Package containing the invalid component.
        package: String,
        /// Reason the component could not be read.
        cause: String,
    },
    /// A verified lock approval still requires confirmation on this machine.
    LocalApprovalRequired {
        /// Package containing the executable component.
        package: String,
        /// Lock identity for the component that needs confirmation.
        part: PartId,
    },
    /// An agent entry has no matching ownership record.
    Foreign {
        /// File containing the entry.
        file: PathBuf,
        /// Key the adapter refused to change.
        entry: String,
    },
    /// The marker owns the entry, but its value changed outside the adapter.
    OwnedValueChanged {
        /// File containing the entry.
        file: PathBuf,
        /// Key the adapter refused to edit.
        entry: String,
    },
    /// The launcher bin directory is a link or has unsafe permissions.
    SandboxLauncherDirectory {
        /// Directory the launcher refused to use.
        path: PathBuf,
    },
    /// The settings file is a symbolic link.
    SettingsSymlink {
        /// Link the adapter refused to edit.
        file: PathBuf,
    },
    /// A file could not be read in its expected format.
    Unparsable {
        /// File with invalid or unsupported contents.
        file: PathBuf,
        /// Reason parsing stopped.
        message: String,
    },
    /// An agent command failed.
    Command {
        /// Command the user can run for diagnosis.
        command: String,
        /// Reason for the failure.
        message: String,
    },
    /// The installed plugins for one marketplace could not be read.
    MarketplaceInventory {
        /// Marketplace name and failure detail.
        message: String,
    },
    /// The agent rejected a generated plugin during adoption.
    PluginValidation {
        /// Diagnostics from the validator.
        message: String,
    },
    /// An agent settings path is linked or has the wrong file type.
    InvalidSettingsPath {
        /// Path requiring replacement.
        path: PathBuf,
        /// Whether the path should be a directory.
        directory: bool,
        /// Whether these settings belong to a project.
        project: bool,
    },
    /// A filesystem operation failed.
    Io {
        /// Affected path.
        path: PathBuf,
        /// Reason for the failure.
        message: String,
    },
    /// The adapter does not offer the requested operation.
    Unsupported {
        /// Operation requested by the caller.
        what: String,
    },
    /// The agent reports an event outside the hook event list for this build.
    UntestedHookEvent,
    /// State or input conflicts with the requested operation.
    Conflict {
        /// Reason the operation cannot proceed.
        message: String,
    },
}

impl AdapterError {
    pub(crate) fn invalid_package(package: &str, error: impl fmt::Display) -> Self {
        Self::InvalidPackage {
            package: package.to_owned(),
            cause: error.to_string(),
        }
    }

    pub(crate) fn io(path: &Path, error: impl fmt::Display) -> Self {
        Self::Io {
            path: path.to_owned(),
            message: error.to_string(),
        }
    }
}

const UPDATE_HOOK_EVENT_LIST: &str =
    "update ks to use a hook event list tested with your Codex version";

impl fmt::Display for AdapterError {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unapproved { package } => write!(output, "package {package:?} needs approval"),
            Self::InvalidPackage { package, cause } => {
                write!(
                    output,
                    "cannot read executable parts for package {package:?}: {cause}"
                )
            }
            Self::LocalApprovalRequired { package, part } => write!(
                output,
                "package {package:?} needs local confirmation for {} {:?}",
                part.kind.as_str(),
                part.id
            ),
            Self::Foreign { file, entry } => write!(
                output,
                "entry {entry:?} in {} is not owned by knacksack",
                file.display()
            ),
            Self::OwnedValueChanged { file, entry } => write!(
                output,
                "owned entry {entry:?} in {} has a different value",
                file.display()
            ),
            Self::SettingsSymlink { file } => {
                write!(output, "{} is a symbolic link", file.display())
            }
            Self::Unparsable { file, message } => {
                write!(output, "cannot parse {}: {message}", file.display())
            }
            Self::Command { command, message } => write!(output, "{command}: {message}"),
            Self::PluginValidation { message } => {
                write!(output, "plugin validation failed: {message}")
            }
            Self::InvalidSettingsPath { path, .. } => {
                write!(output, "invalid agent settings path {}", path.display())
            }
            Self::SandboxLauncherDirectory { path } => write!(
                output,
                "{} must be a real sandbox launcher directory with mode 0700",
                path.display(),
            ),
            Self::Io { path, message } => write!(output, "{}: {message}", path.display()),
            Self::Unsupported { what } => write!(output, "unsupported agent operation: {what}"),
            Self::UntestedHookEvent => output.write_str(
                "Codex reported a hook event outside the list supported by this build of ks",
            ),
            Self::Conflict { message } | Self::MarketplaceInventory { message } => {
                output.write_str(message)
            }
        }
    }
}

impl std::error::Error for AdapterError {}

impl From<AdapterError> for Diagnostic {
    fn from(error: AdapterError) -> Self {
        let (headline, cause, help) = match error {
            AdapterError::Unapproved { package } => (
                "package needs approval",
                format!("{package:?} declares executable parts without verified approval"),
                "review the declared powers and run ks sync --trust to approve them".into(),
            ),
            AdapterError::InvalidPackage { package, cause } => {
                return Self::new(
                    format!("cannot read executable parts for package {package:?}"),
                    ExitCode::Failure,
                )
                .cause(cause)
                .help("fix the reported component in the package source, then run `ks lock`");
            }

            AdapterError::LocalApprovalRequired { package, part } => (
                "package needs local confirmation",
                format!(
                    "{package:?} declares {} {:?} without confirmation on this machine",
                    part.kind.as_str(),
                    part.id
                ),
                "run ks sync --trust interactively to review and confirm the approval".into(),
            ),
            AdapterError::Foreign { file, entry } => (
                "agent settings contain a conflicting entry",
                format!("{entry:?} in {} is not owned by knacksack", file.display()),
                "review the entry and remove or rename it before retrying".into(),
            ),
            AdapterError::OwnedValueChanged { file, entry } => (
                "agent settings contain a changed owned entry",
                format!(
                    "knacksack recorded {entry:?} in {} as owned, and its value changed",
                    file.display()
                ),
                "restore the recorded value or remove the entry, then run ks sync".into(),
            ),
            AdapterError::SettingsSymlink { file } => (
                "cannot update a symbolic link to agent settings",
                file.display().to_string(),
                format!(
                    "replace the symbolic link at {} with a regular settings file, then run ks sync",
                    file.display()
                ),
            ),
            AdapterError::Unparsable { file, message } => {
                let help = if message.contains("run ks self update") {
                    "run ks self update".into()
                } else {
                    format!("review and fix the contents of {}", file.display())
                };
                (
                    "cannot parse agent state or settings",
                    format!("{}: {message}", file.display()),
                    help,
                )
            }
            AdapterError::Command { command, message } => (
                "agent command failed",
                message,
                format!("run {command} to diagnose the failure"),
            ),
            AdapterError::MarketplaceInventory { message } => {
                return Self::problem(message)
                    .help("check the registrations with `codex plugin marketplace list --json`");
            }
            AdapterError::PluginValidation { message } => (
                "plugin validation failed",
                message,
                "review the validator diagnostics and fix the package at its source".into(),
            ),
            AdapterError::InvalidSettingsPath {
                path,
                directory,
                project,
            } => (
                "agent settings path is linked or has the wrong file type",
                path.display().to_string(),
                if directory && project {
                    format!(
                        "replace {} with a real directory containing the project settings",
                        path.display()
                    )
                } else if directory {
                    format!(
                        "replace {} with a real directory, or set CODEX_HOME to the actual directory",
                        path.display()
                    )
                } else {
                    format!(
                        "replace {} with a regular file containing your settings",
                        path.display()
                    )
                },
            ),
            AdapterError::SandboxLauncherDirectory { path } => (
                "cannot use sandbox launcher directory",
                format!("{} must be a real directory with mode 0700", path.display()),
                "use a real directory with mode 0700 for the launcher, then run ks sync".into(),
            ),
            AdapterError::Io { path, message } => {
                let help = if message.contains("KNACKSACK_STATE_DIR") {
                    "set KNACKSACK_STATE_DIR to an absolute path"
                } else {
                    "check permissions and available disk space, then retry"
                };
                (
                    "cannot access agent state or settings",
                    format!("{}: {message}", path.display()),
                    help.into(),
                )
            }
            AdapterError::Unsupported { what } => (
                "unsupported agent operation",
                what,
                "choose an agent that supports this operation".into(),
            ),
            AdapterError::UntestedHookEvent => (
                "cannot verify a Codex hook event",
                error.to_string(),
                UPDATE_HOOK_EVENT_LIST.into(),
            ),
            AdapterError::Conflict { message } => {
                let help = if message.starts_with("timed out waiting for ") {
                    "wait for the other operation to finish, then retry"
                } else {
                    "resolve the conflict and retry"
                };
                ("cannot update agent state", message, help.into())
            }
        };
        Self::new(headline, ExitCode::Failure)
            .cause(cause)
            .help(help)
    }
}

/// Contract implemented by every supported agent installer.
pub trait Adapter {
    /// The agent targeted by the adapter.
    fn agent(&self) -> Agent;

    /// Run the agent's version command without reading agent settings.
    fn detect(&self, env: &AgentEnv) -> Result<Detection, AdapterError>;

    /// Read only the ownership marker. An absent marker means no ownership.
    fn owned(&self, env: &AgentEnv, scope: &ScopeId) -> Result<Owned, AdapterError> {
        marker::Owner::read(
            &state::owner_path(&env.state_dir, self.agent(), scope),
            &OwnerIdentity::new(self.agent(), scope),
        )
    }

    /// Check the marker fingerprint and stat the files recorded by apply.
    ///
    /// Adapters may also read the owned JSON or TOML keys to detect drift.
    /// This path never executes an agent or rehashes generated trees.
    fn current(
        &self,
        env: &AgentEnv,
        scope: &ScopeId,
        desired: &Desired,
    ) -> Result<Current, AdapterError> {
        let Some(owner) = self.owned(env, scope)? else {
            return Ok(if desired.packages.is_empty() {
                Current::Yes
            } else {
                Current::No("ownership marker is absent".into())
            });
        };
        let current = owner.is_current(desired, &OwnerIdentity::new(self.agent(), scope));
        if current == Current::Yes {
            let drift = owner.drift();
            if !drift.is_empty() {
                return Ok(Current::No(drift.join(", ")));
            }
        }
        Ok(current)
    }

    /// Check whether the installation itself needs to change before applying.
    /// A review for an already installed hook does not require another install.
    fn current_installation(
        &self,
        env: &AgentEnv,
        scope: &ScopeId,
        desired: &Desired,
    ) -> Result<Current, AdapterError> {
        self.current(env, scope, desired)
    }

    /// Compare the supplied scope, desired packages, marker and detection.
    ///
    /// Planning reads only these inputs. It performs no filesystem I/O and
    /// launches no processes. The steps describe changes against the marker.
    /// Call `current_installation` before skipping apply because drift repair is outside the plan.
    /// Version warnings come from `detection`.
    fn plan(
        &self,
        scope: &ScopeId,
        desired: &Desired,
        owned: &Owned,
        detection: &Detection,
    ) -> Result<Plan, AdapterError>;

    /// Execute a plan and report package outcomes.
    ///
    /// Preflight reads the marker, agent settings, and inputs for this scope.
    /// Run `Desired::check_local_approvals` before writing anything. Refuse foreign settings
    /// entries with `AdapterError::Foreign` and report an untrusted project in
    /// `Applied::warnings`. Check the parts in each staged plugin against its
    /// desired parts and return `AdapterError::Conflict` before publishing a
    /// mismatch. Apply may run agent commands necessary to enact the plan.
    fn apply(
        &self,
        env: &AgentEnv,
        scope: &ScopeId,
        desired: &Desired,
        plan: &Plan,
    ) -> Result<Applied, AdapterError>;

    /// Query what the agent loaded and compare it with the marker.
    fn verify(
        &self,
        env: &AgentEnv,
        scope: &ScopeId,
        owned: &Owned,
    ) -> Result<Verification, AdapterError>;

    /// Return the agent-side hook trust handler when supported.
    fn hook_trust(&self) -> Option<&dyn HookTrust> {
        None
    }

    /// Inspect file-level drift without spawning the agent.
    fn inspect(&self, _env: &AgentEnv, _scope: &ScopeId) -> Result<Inspection, AdapterError> {
        Ok(Inspection::default())
    }

    /// Enumerate recorded scopes, including orphaned state folders.
    fn scopes(&self, env: &AgentEnv) -> Result<Vec<ScopeId>, AdapterError> {
        state::scopes(&env.state_dir, self.agent())
    }

    /// List plugins installed directly through the agent.
    fn list_native(&self, _env: &AgentEnv) -> Result<Native, AdapterError> {
        Err(AdapterError::Unsupported {
            what: "listing native plugins".into(),
        })
    }

    /// List the names of the marketplaces an agent registered.
    fn registered_marketplaces(&self, _env: &AgentEnv) -> Result<Vec<String>, AdapterError> {
        Ok(Vec::new())
    }

    /// Resolve the marketplace source of a native install.
    fn native_source(
        &self,
        _env: &AgentEnv,
        _plugin: &NativePlugin,
    ) -> Result<NativeSource, AdapterError> {
        Err(AdapterError::Unsupported {
            what: "reading native plugin sources".into(),
        })
    }

    /// Resolve sources in inventory order for one read-only adoption preview.
    fn native_sources(&self, env: &AgentEnv, plugins: &[NativePlugin]) -> Vec<NativeSource> {
        plugins
            .iter()
            .map(|plugin| {
                self.native_source(env, plugin)
                    .unwrap_or_else(|error| NativeSource::Unknown {
                        why: error.to_string(),
                    })
            })
            .collect()
    }

    /// Remove a native install after the caller verifies its managed replacement.
    fn remove_native(&self, _env: &AgentEnv, _plugin: &NativePlugin) -> Result<(), AdapterError> {
        Err(AdapterError::Unsupported {
            what: "removing native plugins".into(),
        })
    }
}

/// Optional interface for agents that gate hooks on their own trust records.
///
/// Codex hooks need both local confirmations. [LocalTrust::record](local_trust::LocalTrust::record)
/// is checked by [Desired::check_local_approvals]. The Codex-specific
/// [LocalTrust::confirm_hook](local_trust::LocalTrust::confirm_hook) binds the
/// store checksum and is checked by [HookTrust::grant]. Sync records both
/// confirmations from the same acceptance.
pub trait HookTrust {
    /// Read the missing settings keys for the current marker's hooks without starting the agent.
    fn missing_grants(
        &self,
        _env: &AgentEnv,
        _scope: &ScopeId,
        _owner: &marker::Owner,
        _include_revoked: bool,
    ) -> Result<BTreeSet<(String, Checksum)>, AdapterError> {
        Ok(BTreeSet::new())
    }

    /// Find managed grants that will be replaced when sync changes wrapping.
    fn wrapping_grants(
        &self,
        _env: &AgentEnv,
        _scope: &ScopeId,
        _owner: &marker::Owner,
        _desired: &Desired,
    ) -> Result<BTreeSet<(String, Checksum)>, AdapterError> {
        Ok(BTreeSet::new())
    }

    /// Identify owned hooks that the agent still refuses to run.
    fn pending(&self, env: &AgentEnv, scope: &ScopeId) -> Result<Vec<TrustItem>, AdapterError>;

    /// Observe pending hooks and hooks that Codex already trusts.
    fn observe(&self, env: &AgentEnv, scope: &ScopeId) -> Result<HookObservations, AdapterError> {
        Ok(HookObservations {
            pending: self.pending(env, scope)?,
            trusted: Vec::new(),
        })
    }

    /// Remember trust managed by the user without adopting any settings keys.
    fn remember_user_trust(
        &self,
        _env: &AgentEnv,
        _scope: &ScopeId,
        _trusted: &[marker::TrustedRecord],
    ) -> Result<(), AdapterError> {
        Ok(())
    }

    /// Write agent-side trust after checking the caller's verified approvals.
    fn grant(
        &self,
        env: &AgentEnv,
        scope: &ScopeId,
        items: &[ApprovedTrust],
    ) -> Result<(), AdapterError>;
}

/// Trust states reported for the scope's installed hooks.
#[derive(Default)]
pub struct HookObservations {
    /// Hooks still awaiting agent-side trust.
    pub pending: Vec<TrustItem>,
    /// Hooks already trusted by the agent.
    pub trusted: Vec<marker::TrustedRecord>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scopes_use_stable_keys_and_validate_plugin_names() {
        let dir = tempfile::tempdir().unwrap();
        let scope = ScopeId::project(dir.path()).unwrap();
        let via_parent = ScopeId::project(&dir.path().join(".")).unwrap();
        assert_eq!(scope, via_parent);
        assert_eq!(scope.key().len(), 10);
        assert!(scope.key().starts_with("p-"));
        assert_eq!(scope.marketplace_name(), format!("ks-{}", scope.key()));
        assert_eq!(
            ScopeId::global().plugin_key("demo").unwrap(),
            "demo@ks-global"
        );
        for invalid in ["bad@name", "bad:name", "bad/name"] {
            assert!(scope.plugin_key(invalid).is_err());
        }
    }

    #[test]
    fn normalizes_drive_and_unc_paths() {
        let cases: &[(&[u8], &[u8])] = &[
            (br"\\?\C:\project", br"c:\project"),
            (br"D:\project", br"d:\project"),
            (br"\\?\UNC\server\share", br"\\server\share"),
        ];
        for &(input, expected) in cases {
            let input: Vec<_> = input.iter().map(|&byte| u16::from(byte)).collect();
            let expected: Vec<_> = expected.iter().map(|&byte| u16::from(byte)).collect();
            assert_eq!(normalize_windows_path(&input, true), expected);
            assert_eq!(normalize_windows_path(&input, false), input);
        }
    }

    #[test]
    fn detects_first_version_token_and_proof_versions() {
        for (agent, raw, version, support) in [
            (
                Agent::Claude,
                "Claude Code v2.1.345 (build)",
                Some("2.1.345"),
                VersionSupport::Tested,
            ),
            (
                Agent::Claude,
                "2.1.347 (Claude Code)",
                Some("2.1.347"),
                VersionSupport::Tested,
            ),
            (
                Agent::Codex,
                "codex-cli 0.170.0\n",
                Some("0.170.0"),
                VersionSupport::Tested,
            ),
            (
                Agent::Codex,
                "codex [0.170.0-rc.1], then 0.170.0",
                Some("0.170.0-rc.1"),
                VersionSupport::Untested,
            ),
            (Agent::Codex, "unknown", None, VersionSupport::Unknown),
        ] {
            let detection = Detection::classify(agent, raw);
            assert_eq!(detection.raw_version, raw);
            assert_eq!(
                detection
                    .version
                    .map(|version| version.to_string())
                    .as_deref(),
                version
            );
            assert_eq!(detection.support, support);
            assert_eq!(detection.capabilities.hook_trust, agent == Agent::Codex);
            assert_eq!(
                detection.capabilities.agents_component,
                agent == Agent::Claude
            );
            assert!(detection.capabilities.project_install);
        }
    }

    #[test]
    fn desired_sorts_names_and_rejects_duplicates() {
        let alpha = marker::tests::package("alpha");
        let beta = marker::tests::package("beta");
        let desired = Desired::new(vec![beta, alpha.clone()]).unwrap();
        assert_eq!(
            desired
                .packages
                .iter()
                .map(|package| package.name.as_str())
                .collect::<Vec<_>>(),
            ["alpha", "beta"]
        );
        assert!(Desired::new(vec![alpha.clone(), alpha]).is_err());
    }

    #[test]
    fn plans_describe_steps_and_render_diagnostics() {
        let mut plan = Plan::default();
        plan.warnings.push(AdapterWarning::NeedsRestart);
        assert!(plan.is_empty());
        assert_eq!(plan.warnings[0].diagnostic().code, ExitCode::Success);
        plan.steps.push(Step::RegisterMarketplace { generation: 4 });
        assert!(!plan.is_empty());
        assert_eq!(
            plan.steps[0].describe(),
            "Register marketplace generation 4"
        );
        let diagnostic = Diagnostic::from(AdapterError::Command {
            command: "codex --version".into(),
            message: "timed out".into(),
        });
        assert_eq!(diagnostic.code, ExitCode::Failure);
        assert_eq!(diagnostic.causes, ["timed out"]);
        assert!(diagnostic.help[0].contains("codex --version"));
    }
}

#[cfg(test)]
mod contract_tests {
    use super::*;

    struct TestAdapter;

    impl Adapter for TestAdapter {
        fn agent(&self) -> Agent {
            Agent::Claude
        }

        fn detect(&self, _: &AgentEnv) -> Result<Detection, AdapterError> {
            Ok(Detection::classify(self.agent(), "0.0.1"))
        }

        fn plan(
            &self,
            _: &ScopeId,
            _: &Desired,
            _: &Owned,
            detection: &Detection,
        ) -> Result<Plan, AdapterError> {
            Ok(Plan::new(
                Vec::new(),
                detection
                    .version_warning(self.agent())
                    .into_iter()
                    .collect(),
            ))
        }

        fn apply(
            &self,
            _: &AgentEnv,
            _: &ScopeId,
            desired: &Desired,
            _: &Plan,
        ) -> Result<Applied, AdapterError> {
            desired.check_approvals(self.agent())?;
            Ok(Applied::default())
        }

        fn verify(
            &self,
            _: &AgentEnv,
            _: &ScopeId,
            _: &Owned,
        ) -> Result<Verification, AdapterError> {
            unreachable!("the no-process path should never verify")
        }
    }

    #[test]
    fn default_marker_reads_do_not_spawn_and_report_drift() {
        let root = tempfile::tempdir().unwrap();
        let env = AgentEnv::new(
            root.path().to_owned(),
            root.path().join("state"),
            std::sync::Arc::new(env::FakeRunner::with_handler(|_| {
                panic!("unexpected command")
            })),
        );
        let scope = ScopeId::global();
        let desired = Desired::new(vec![]).unwrap();
        let adapter = TestAdapter;
        assert!(adapter.owned(&env, &scope).unwrap().is_none());
        let path = state::owner_path(&env.state_dir, adapter.agent(), &scope);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let tracked = root.path().join("settings.json");
        std::fs::write(&tracked, "{}").unwrap();
        let mut owner = marker::Owner::new(adapter.agent(), &scope);
        owner
            .last_files
            .push(marker::FileStamp::read(&tracked).unwrap());
        owner.write(&path).unwrap();
        assert_eq!(
            adapter.current(&env, &scope, &desired).unwrap(),
            marker::Current::Yes
        );
        std::fs::remove_file(tracked).unwrap();
        assert!(matches!(
            adapter.current(&env, &scope, &desired).unwrap(),
            marker::Current::No(_)
        ));
        let detection = adapter.detect(&env).unwrap();
        assert!(matches!(
            adapter
                .plan(&scope, &desired, &None, &detection)
                .unwrap()
                .warnings
                .as_slice(),
            [AdapterWarning::UntestedAgentVersion { .. }]
        ));
    }

    #[test]
    fn apply_validation_refuses_unapproved_packages_and_changed_parts() {
        let mut package = marker::tests::package("demo");
        let part = PartId {
            kind: crate::lock::ApprovalKind::Hook,
            source: crate::executable::PartSource::PluginHook,
            id: "hooks/hooks.json:session_start:0:0".into(),
        };
        package.parts.hooks.push(part.clone());
        assert!(
            matches!(Desired::new(vec![package.clone()]).unwrap().check_approvals(Agent::Claude), Err(AdapterError::Unapproved { package }) if package == "demo")
        );
        package.approvals.push(Approval {
            kind: part.kind,
            id: part.id,
            digest: package.checksum.clone(),
            powers: package.checksum.clone(),
        });
        assert!(
            Desired::new(vec![package.clone()])
                .unwrap()
                .check_approvals(Agent::Claude)
                .is_ok()
        );
        assert!(
            package
                .check_built_parts(&package.parts, Agent::Claude)
                .is_ok()
        );
        let parts = Parts {
            skills: vec!["surprise".to_owned()],
            ..Parts::default()
        };
        assert!(matches!(
            package.check_built_parts(&parts, Agent::Claude),
            Err(AdapterError::Conflict { .. })
        ));
    }

    #[test]
    fn verified_approvals_match_every_executable_part_and_require_local_confirmation() {
        use crate::lock::ApprovalKind;
        let scratch = tempfile::tempdir().unwrap();
        let mut package = marker::tests::package("demo");
        let part = PartId {
            kind: ApprovalKind::Mcp,
            source: crate::executable::PartSource::Mcp,
            id: "sample-server".into(),
        };
        package.parts.mcp.push(part.clone());
        let approval = Approval {
            kind: part.kind,
            id: part.id.clone(),
            digest: package.checksum.clone(),
            powers: package.checksum.clone(),
        };
        for approvals in [
            vec![],
            vec![Approval {
                kind: ApprovalKind::Hook,
                ..approval.clone()
            }],
            vec![Approval {
                id: "different-server".into(),
                ..approval.clone()
            }],
            vec![
                approval.clone(),
                Approval {
                    powers: format!("sha256:{}", "2".repeat(64)).parse().unwrap(),
                    ..approval.clone()
                },
            ],
        ] {
            package.approvals = approvals;
            assert!(!package.approved(Agent::Claude));
            assert!(matches!(
                Desired::new(vec![package.clone()])
                    .unwrap()
                    .check_local_approvals(scratch.path(), Agent::Claude),
                Err(AdapterError::Unapproved { .. })
            ));
        }
        package.approvals = vec![approval.clone()];
        assert!(package.approved(Agent::Claude));
        let desired = Desired::new(vec![package.clone()]).unwrap();
        let error = desired
            .check_local_approvals(scratch.path(), Agent::Claude)
            .unwrap_err();
        assert!(matches!(error, AdapterError::LocalApprovalRequired { .. }));
        assert!(Diagnostic::from(error).help[0].contains("ks sync --trust"));
        local_trust::LocalTrust::open(scratch.path())
            .unwrap()
            .record(&package.name, &package.source, &approval)
            .unwrap();
        assert!(
            desired
                .check_local_approvals(scratch.path(), Agent::Claude)
                .is_ok()
        );
    }
}
