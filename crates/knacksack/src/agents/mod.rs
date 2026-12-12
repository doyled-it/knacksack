//! Agent adapters: install locked packages into Claude Code and Codex.
//!
//! Design: docs/proof/agent-assumptions.md and the agents epic design. One
//! `Adapter` trait is implemented per agent. The shared pieces live here.

pub mod build;
pub mod env;
pub mod local_trust;
pub mod marker;
pub mod parts;
pub mod state;
pub mod types;

pub use types::{PartId, Parts};

use std::fmt;
use std::path::{Path, PathBuf};

use knacksack_index::names::validate_package_name;
use semver::Version;
use sha2::{Digest, Sha256};

use crate::{
    ExitCode, checksum::Checksum, lock::Approval, output::diagnostic::Diagnostic, source::SourceId,
};

pub use env::AgentEnv;
pub use knacksack_index::Agent;
pub use marker::Owned;

/// Identifies global installations or installations tied to a canonical project root.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ScopeId {
    /// The per-user installation.
    Global,
    /// A project installation. An empty root identifies an orphaned state folder.
    Project {
        /// Canonical project path as recorded at installation time.
        root: PathBuf,
        /// Stable directory key.
        key: String,
    },
}

impl ScopeId {
    /// Identify the global installation.
    pub fn global() -> Self {
        Self::Global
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
            let normalized = normalize_windows_path(&units);
            PathBuf::from(OsString::from_wide(&normalized))
        };
        Ok(Self::Project {
            key: project_key(&canonical),
            root: canonical,
        })
    }

    /// Return the state directory key.
    pub fn key(&self) -> &str {
        match self {
            Self::Global => "global",
            Self::Project { key, .. } => key,
        }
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
        matches!(self, Self::Project { root, .. } if root.as_os_str().is_empty() || !root.is_dir())
    }
}

fn project_key(root: &Path) -> String {
    let hash = format!("{:x}", Sha256::digest(root.as_os_str().as_encoded_bytes()));
    format!("p-{}", &hash[..8])
}

// Use UTF-16 on Windows to preserve non-Unicode path units.
#[cfg(any(windows, test))]
fn normalize_windows_path(path: &[u16]) -> Vec<u16> {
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

/// Whether the reported version matches a version proven with this adapter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VersionSupport {
    /// Exact match to the proof version.
    Tested,
    /// A parsed version outside the proof.
    Untested,
    /// The output did not report a semantic version.
    Unknown,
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
    /// Interpret version output and compare it to the exact version used in the proof.
    pub fn classify(agent: Agent, raw: impl Into<String>) -> Self {
        let raw_version = raw.into();
        let version = raw_version.split_whitespace().find_map(|token| {
            let token = token.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.');
            let token = token.strip_prefix(['v', 'V']).unwrap_or(token);
            token.trim_end_matches('.').parse::<Version>().ok()
        });
        let tested = match agent {
            Agent::Claude => Version::new(2, 1, 345),
            Agent::Codex => Version::new(0, 170, 0),
        };
        let support = match &version {
            Some(version) if *version == tested => VersionSupport::Tested,
            Some(_) => VersionSupport::Untested,
            None => VersionSupport::Unknown,
        };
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
}

/// Layout of the package's store tree.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PackageKind {
    /// A plugin directory.
    Plugin,
    /// A bare skill directory that needs a generated plugin wrapper.
    BareSkill,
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
    /// Components present in the package.
    pub parts: Parts,
    /// Whether the core verified the required executable approvals.
    pub approved: bool,
}

/// The complete package set requested for one agent and scope.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Desired {
    /// Installation scope.
    pub scope: ScopeId,
    /// Packages in ascending name order, with each name present at most once.
    pub packages: Vec<DesiredPackage>,
}

impl Desired {
    /// Validate and sort the package set, refusing duplicate names.
    pub fn new(scope: ScopeId, mut packages: Vec<DesiredPackage>) -> Result<Self, AdapterError> {
        packages.sort_by(|left, right| left.name.cmp(&right.name));
        for package in &packages {
            scope.plugin_key(&package.name)?;
        }
        if let Some(pair) = packages
            .windows(2)
            .find(|pair| pair[0].name == pair[1].name)
        {
            return Err(AdapterError::Conflict {
                message: format!("duplicate package {:?}", pair[0].name),
            });
        }
        Ok(Self { scope, packages })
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
    RegisterMarketplace,
    /// Remove the marketplace registration.
    UnregisterMarketplace,
    /// Enable a managed plugin.
    EnablePlugin {
        /// Name of the managed plugin.
        plugin: String,
    },
    /// Disable a managed plugin.
    DisablePlugin {
        /// Name of the managed plugin.
        plugin: String,
    },
    /// Install or refresh a managed plugin.
    InstallPlugin {
        /// Name of the managed plugin.
        plugin: String,
    },
    /// Remove a managed plugin.
    RemovePlugin {
        /// Name of the managed plugin.
        plugin: String,
    },
    /// Set a project's enablement override.
    ScopeEnable {
        /// Name of the managed plugin.
        plugin: String,
        /// Whether the plugin should be enabled.
        enabled: bool,
    },
    /// Delete a versioned marketplace directory.
    RemoveMarketplaceDir {
        /// Generation to delete.
        generation: u64,
    },
    /// Remove a plugin installed through the agent.
    RemoveNative {
        /// Plugin to remove.
        native: NativePlugin,
    },
}

impl Step {
    /// Describe this operation on one line for dry-run output.
    pub fn describe(&self) -> String {
        match self {
            Self::Materialise { generation } => {
                format!("Build marketplace generation {generation}")
            }
            Self::RegisterMarketplace => "Register the marketplace".into(),
            Self::UnregisterMarketplace => "Unregister the marketplace".into(),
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
            Self::RemoveNative { native } => format!("Remove native plugin {}", native.key),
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
}

impl AdapterWarning {
    /// Convert the condition to a user-facing warning.
    pub fn diagnostic(&self) -> Diagnostic {
        match self {
            Self::AgentsIgnored { package, names } => {
                Diagnostic::warning(format!("agent definitions in {package:?} were ignored"))
                    .cause(names.join(", "))
            }
            Self::PartIgnored { package, part } => {
                Diagnostic::warning(format!("a component in {package:?} was ignored"))
                    .cause(format!("the agent does not support {part}"))
            }
            Self::UntestedAgentVersion { agent, version } => {
                Diagnostic::warning(format!("untested {} version", agent.as_str())).cause(version)
            }
            Self::ProjectNotTrusted { project } => {
                Diagnostic::warning("the agent has yet to trust this project")
                    .cause(project.display().to_string())
                    .help("open the project in the agent to review its trust prompt")
            }
            Self::NeedsRestart => Diagnostic::warning("restart the agent to load the changes"),
        }
    }
}

/// Inspectable operations and warnings produced by planning.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Plan {
    /// Operations in apply order.
    pub steps: Vec<Step>,
    /// Warnings discovered during planning.
    pub warnings: Vec<AdapterWarning>,
}

impl Plan {
    /// Whether the plan has no operations to apply.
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
}

/// A plugin discovered through the agent's native installation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NativePlugin {
    /// Agent-specific identity.
    pub key: String,
    /// Plugin name.
    pub name: String,
    /// Native marketplace name.
    pub marketplace: String,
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

/// An agent-side trust item paired with a verified lock approval.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ApprovedTrust {
    /// Hook awaiting trust.
    pub item: TrustItem,
    /// Lock approval verified by the caller.
    pub approval: Approval,
}

/// Problems encountered by an adapter.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdapterError {
    /// The package requires a verified executable approval.
    Unapproved {
        /// Package lacking approval.
        package: String,
    },
    /// An agent entry has no matching ownership record.
    Foreign {
        /// File containing the entry.
        file: PathBuf,
        /// Key the adapter refused to change.
        entry: String,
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
    /// State or input conflicts with the requested operation.
    Conflict {
        /// Reason the operation cannot proceed.
        message: String,
    },
}

impl AdapterError {
    fn io(path: &Path, error: impl fmt::Display) -> Self {
        Self::Io {
            path: path.to_owned(),
            message: error.to_string(),
        }
    }
}

impl fmt::Display for AdapterError {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unapproved { package } => write!(output, "package {package:?} needs approval"),
            Self::Foreign { file, entry } => write!(
                output,
                "entry {entry:?} in {} is not owned by knacksack",
                file.display()
            ),
            Self::Unparsable { file, message } => {
                write!(output, "cannot parse {}: {message}", file.display())
            }
            Self::Command { command, message } => write!(output, "{command}: {message}"),
            Self::Io { path, message } => write!(output, "{}: {message}", path.display()),
            Self::Unsupported { what } => write!(output, "unsupported agent operation: {what}"),
            Self::Conflict { message } => output.write_str(message),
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
            AdapterError::Foreign { file, entry } => (
                "agent settings contain a conflicting entry",
                format!("{entry:?} in {} is not owned by knacksack", file.display()),
                "review the entry and remove or rename it before retrying".into(),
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

    /// Read the ownership marker without spawning the agent.
    fn owned(&self, env: &AgentEnv, scope: &ScopeId) -> Result<Owned, AdapterError>;

    /// Compare the desired packages with the marker and return a plan without effects.
    fn plan(
        &self,
        env: &AgentEnv,
        scope: &ScopeId,
        desired: &Desired,
        owned: &Owned,
    ) -> Result<Plan, AdapterError>;

    /// Execute a plan and report package outcomes.
    fn apply(&self, env: &AgentEnv, scope: &ScopeId, plan: &Plan) -> Result<Applied, AdapterError>;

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
    fn list_native(&self, _env: &AgentEnv) -> Result<Vec<NativePlugin>, AdapterError> {
        Err(AdapterError::Unsupported {
            what: "listing native plugins".into(),
        })
    }
}

/// Optional interface for agents that gate hooks on their own trust records.
pub trait HookTrust {
    /// Identify owned hooks that the agent still refuses to run.
    fn pending(&self, env: &AgentEnv, scope: &ScopeId) -> Result<Vec<TrustItem>, AdapterError>;

    /// Write agent-side trust after checking the caller's verified approvals.
    fn grant(
        &self,
        env: &AgentEnv,
        scope: &ScopeId,
        items: &[ApprovedTrust],
    ) -> Result<(), AdapterError>;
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
            assert_eq!(normalize_windows_path(&input), expected);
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
        let scope = ScopeId::global();
        let alpha = marker::tests::package("alpha");
        let beta = marker::tests::package("beta");
        let desired = Desired::new(scope.clone(), vec![beta, alpha.clone()]).unwrap();
        assert_eq!(
            desired
                .packages
                .iter()
                .map(|package| package.name.as_str())
                .collect::<Vec<_>>(),
            ["alpha", "beta"]
        );
        assert!(Desired::new(scope, vec![alpha.clone(), alpha]).is_err());
    }

    #[test]
    fn plans_describe_steps_and_render_diagnostics() {
        let mut plan = Plan::default();
        plan.warnings.push(AdapterWarning::NeedsRestart);
        assert!(plan.is_empty());
        assert_eq!(plan.warnings[0].diagnostic().code, ExitCode::Success);
        plan.steps.push(Step::RegisterMarketplace);
        assert!(!plan.is_empty());
        assert_eq!(plan.steps[0].describe(), "Register the marketplace");
        let diagnostic = Diagnostic::from(AdapterError::Command {
            command: "codex --version".into(),
            message: "timed out".into(),
        });
        assert_eq!(diagnostic.code, ExitCode::Failure);
        assert_eq!(diagnostic.causes, ["timed out"]);
        assert!(diagnostic.help[0].contains("codex --version"));
    }
}
