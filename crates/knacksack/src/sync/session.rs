//! Scope command locking and locally verified sync stamps.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    ExitCode,
    agents::{
        AdapterError, PackageKind, ScopeId,
        state::{self, ScopeLock},
    },
    lock::Lock,
    output::diagnostic::Diagnostic,
    resolve::lockgen::paths_match,
    scope::ScopePaths,
};

const SCHEMA: u32 = 1;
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
        ScopeLock::wait(&self.commands, timeout)?.ok_or_else(|| {
            Diagnostic::new("another ks command is using this scope", ExitCode::Failure)
                .cause(
                    self.scope
                        .root()
                        .map_or_else(|| "global".into(), |path| path.display().to_string()),
                )
                .help("wait for it to finish, or run `ks sync` again")
        })
    }

    /// Locate the stamp for this session.
    pub fn stamp_path(&self) -> PathBuf {
        self.commands.join("synced.json")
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
    kinds: Kinds,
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
        }
    }

    /// Return layouts only when all stamp inputs, including path package checksums, match.
    pub fn matching(
        path: &Path,
        session: &Session,
        manifest: &str,
        lock_bytes: &str,
        lock: &Lock,
    ) -> Option<Kinds> {
        let bytes = fs::read(path).ok()?;
        let stamp: Self = serde_json::from_slice(&bytes).ok()?;
        if stamp.schema != SCHEMA
            || stamp.scope != session.scope.key()
            || stamp.ks_version != KS_VERSION
            || stamp.manifest_sha256 != digest(manifest)
            || stamp.lock_sha256 != digest(lock_bytes)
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
        Some(stamp.kinds)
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
