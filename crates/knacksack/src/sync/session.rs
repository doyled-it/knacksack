//! Scope command locking and locally verified sync stamps.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    ExitCode,
    agents::{
        AdapterError, Agent, PackageKind, ScopeId,
        state::{self, ScopeLock},
    },
    lock::{Approval, Lock},
    output::diagnostic::Diagnostic,
    resolve::lockgen::paths_match,
    sandbox::{
        generation::{NotProbed, SandboxMode},
        part::Run,
    },
    scope::ScopePaths,
};

// Earlier stamps may have verified package-wide approvals.
const SCHEMA: u32 = 4;
const KS_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Paths and identity for one scope. Acquire the command lock before reading inputs.
pub struct Session {
    /// Manifest and lock paths.
    pub paths: ScopePaths,
    /// Canonical adapter scope.
    pub scope: ScopeId,
    commands: PathBuf,
}

impl Session {
    /// Bind scope files to a state directory.
    pub fn new(paths: ScopePaths, scope: ScopeId, state_dir: &Path) -> Self {
        let commands = state_dir.join("commands").join(scope.key());
        Self {
            paths,
            scope,
            commands,
        }
    }

    /// Wait up to ten seconds for exclusive access to this scope.
    pub fn acquire(&self) -> Result<ScopeLock, Diagnostic> {
        self.acquire_with_timeout(Duration::from_secs(10))
    }

    pub(super) fn acquire_with_timeout(&self, timeout: Duration) -> Result<ScopeLock, Diagnostic> {
        crate::progress::phase("Waiting for scope", None);
        ScopeLock::wait(&self.commands, timeout)?.ok_or_else(|| self.busy())
    }

    /// Acquire the lock when agent state is usable. A held lock still blocks resolution.
    pub(crate) fn acquire_for_lock(&self) -> Result<Option<ScopeLock>, Diagnostic> {
        crate::progress::phase("Waiting for scope", None);
        match ScopeLock::wait(&self.commands, Duration::from_secs(10)) {
            Ok(Some(lock)) => Ok(Some(lock)),
            Ok(None) => Err(self.busy()),
            Err(_) => Ok(None),
        }
    }

    fn busy(&self) -> Diagnostic {
        Diagnostic::new("another ks command is using this scope", ExitCode::Failure)
            .cause(
                self.scope
                    .root()
                    .map_or_else(|| "global".into(), |path| path.display().to_string()),
            )
            .help("wait for it to finish, or run `ks sync` again")
    }

    /// Locate the stamp for this session.
    pub fn stamp_path(&self) -> PathBuf {
        self.commands.join("synced.json")
    }

    pub(crate) fn grant_evidence_path(&self) -> PathBuf {
        self.commands.join("pending-hook-grants.json")
    }

    /// Locate the command lock for cleanup of a removed scope.
    pub(crate) fn command_lock_path(&self) -> PathBuf {
        self.commands.join("scope.lock")
    }

    /// Directory relative to which path dependencies are declared.
    pub fn manifest_dir(&self) -> &Path {
        self.paths
            .manifest
            .parent()
            .expect("scope paths have a parent")
    }
}

/// Package layout metadata recorded after preparation of the full desired set.
pub type Kinds = BTreeMap<String, BTreeMap<String, PackageKind>>;

/// Why sync left a package out of an agent's desired set.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SkipReason {
    /// Codex cannot load hooks split across multiple files.
    HookFiles,
    /// Codex does not load agent definitions.
    AgentsOnly,
}

/// Skip reasons keyed by agent name and then by locked package name.
pub(crate) type Skips = BTreeMap<String, BTreeMap<String, SkipReason>>;

/// Local evidence that the current manifest and lock went through a full sync.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Stamp {
    schema: u32,
    scope: String,
    ks_version: String,
    manifest_sha256: String,
    lock_sha256: String,
    path_packages: Vec<PathBuf>,
    pub(super) kinds: Kinds,
    pub(crate) skipped: Skips,
    #[serde(default)]
    pub(crate) sandbox_mode: SandboxMode,
    #[serde(default)]
    pub(super) sandbox_packages: BTreeMap<String, BTreeSet<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) sandbox_inputs: Option<Vec<super::trust::PartStatus>>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub(super) sandbox_agents: BTreeSet<String>,
    // Accept the old rendered field without retaining platform-specific claims.
    #[serde(default, rename = "sandbox_status", skip_serializing)]
    _legacy_sandbox_status: Option<serde::de::IgnoredAny>,

    #[serde(default)]
    approvals: BTreeMap<String, StampedApprovals>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StampedApprovals {
    source: String,
    parts: BTreeSet<Approval>,
}

impl Stamp {
    /// Record the exact input bytes and package layouts.
    pub fn new(
        scope: &ScopeId,
        manifest: &str,
        lock_bytes: &str,
        lock: &Lock,
        kinds: Kinds,
    ) -> Self {
        Self {
            schema: SCHEMA,
            scope: scope.key().into(),
            ks_version: KS_VERSION.into(),
            manifest_sha256: digest(manifest),
            lock_sha256: digest(lock_bytes),
            path_packages: path_packages(lock),
            kinds,
            skipped: Skips::new(),
            sandbox_mode: SandboxMode::select(false, &NotProbed),
            sandbox_packages: BTreeMap::new(),
            sandbox_inputs: None,
            sandbox_agents: BTreeSet::new(),
            _legacy_sandbox_status: None,

            approvals: lock
                .packages
                .iter()
                .filter(|package| !package.approvals.is_empty())
                .map(|package| {
                    (
                        package.name.clone(),
                        StampedApprovals {
                            source: package.source.to_string(),
                            parts: package.approvals.iter().cloned().collect(),
                        },
                    )
                })
                .collect(),
        }
    }

    pub(crate) fn read(path: &Path, scope: &ScopeId) -> Option<Self> {
        let bytes = fs::read(path).ok()?;
        let stamp: Self = serde_json::from_slice(&bytes).ok()?;
        (stamp.schema == SCHEMA && stamp.scope == scope.key()).then_some(stamp)
    }

    /// Read installation facts for the same lock, even after a manifest edit.
    /// An audit still requires the full input checks in `matching`.
    pub(crate) fn for_lock(session: &Session, lock_bytes: &str) -> Option<Self> {
        Self::read(&session.stamp_path(), &session.scope)
            .filter(|stamp| stamp.matches_lock(lock_bytes))
    }

    pub(super) fn matches_lock(&self, bytes: &str) -> bool {
        self.lock_sha256 == digest(bytes)
    }

    pub(super) fn recorded_approval(&self, name: &str, source: &str, part: &Approval) -> bool {
        self.approvals
            .get(name)
            .is_some_and(|record| record.source == source && record.parts.contains(part))
    }

    /// Return the stamp only when all inputs, including path package checksums, match.
    pub fn matching(
        path: &Path,
        session: &Session,
        manifest: &str,
        lock_bytes: &str,
        lock: &Lock,
    ) -> Option<Self> {
        let stamp = Self::read(path, &session.scope)?;
        if stamp.ks_version != KS_VERSION
            || stamp.manifest_sha256 != digest(manifest)
            || !stamp.matches_lock(lock_bytes)
            || stamp.path_packages != path_packages(lock)
            || lock.packages.iter().any(|p| {
                stamp
                    .kinds
                    .get(p.source.as_str())
                    .and_then(|entry| entry.get(&p.checksum.to_string()))
                    .is_none()
            })
            || !paths_match(lock, session.manifest_dir()).unwrap_or(false)
        {
            return None;
        }
        Some(stamp)
    }

    pub(super) fn with_skips(mut self, skipped: Skips) -> Self {
        self.skipped = skipped;
        self
    }

    pub(super) fn with_sandbox(
        mut self,
        mode: SandboxMode,
        packages: BTreeMap<String, BTreeSet<String>>,
        inputs: Vec<super::trust::PartStatus>,
        agents: BTreeSet<String>,
    ) -> Self {
        self.sandbox_mode = mode;
        self.sandbox_packages = packages;
        self.sandbox_inputs = Some(inputs);
        self.sandbox_agents = agents;
        self
    }

    /// Check whether this stamp records that an agent skipped the package.
    pub(crate) fn is_skipped(&self, agent: Agent, name: &str) -> bool {
        self.skipped
            .get(agent.as_str())
            .is_some_and(|skips| skips.contains_key(name))
    }

    pub(crate) fn probe_failures(&self) -> BTreeMap<String, BTreeSet<String>> {
        let mut failed = BTreeMap::<String, BTreeSet<String>>::new();
        for part in self.sandbox_inputs.iter().flatten() {
            if part.run == Run::ProbeFailed {
                failed
                    .entry(part.agent.clone())
                    .or_default()
                    .insert(part.package.clone());
            }
        }
        failed
    }

    /// Atomically replace the stamp after a successful full sync.
    pub fn write(&self, path: &Path) -> Result<(), AdapterError> {
        let bytes = serde_json::to_vec(self).expect("stamp serializes");
        state::atomic_write(path, &bytes).map_err(|err| AdapterError::io(path, err))
    }
}

fn path_packages(lock: &Lock) -> Vec<PathBuf> {
    let mut paths: Vec<_> = lock
        .packages
        .iter()
        .filter_map(|p| p.source.as_str().strip_prefix("path+").map(PathBuf::from))
        .collect();
    paths.sort_unstable();
    paths
}

fn digest(text: &str) -> String {
    format!("{:x}", Sha256::digest(text))
}
