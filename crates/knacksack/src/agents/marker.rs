//! Ownership marker, durable writes, and inexpensive drift checks.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use semver::Version;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};

use crate::{checksum::Checksum, sandbox::generation::SandboxMode, source::SourceId};

use super::{
    AdapterError, Agent, Desired, DesiredPackage, ScopeId, project_key, state::write_json,
};

const FORMAT_VERSION: u32 = 1;
const MAX_MARKER_BYTES: u64 = 4 * 1024 * 1024;
pub(super) const KS_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Revision of the generated marketplace layout and staged hook IDs.
pub const GENERATOR_VERSION: u32 = 5;

const fn marketplace_generator_version(agent: Agent) -> u32 {
    match agent {
        Agent::Claude => 6,
        Agent::Codex => GENERATOR_VERSION,
    }
}

/// Marker view used by an adapter. An absent marker means no recorded ownership.
pub type Owned = Option<Owner>;

/// The agent, scope directory, and marketplace a marker must belong to.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OwnerIdentity {
    /// Agent whose files are managed.
    pub agent: Agent,
    /// Scope directory key.
    pub scope_key: String,
    /// Marketplace name registered with the agent.
    pub marketplace: String,
}

impl OwnerIdentity {
    /// Derive the expected identity for a scope.
    pub fn new(agent: Agent, scope: &ScopeId) -> Self {
        Self {
            agent,
            scope_key: scope.key().to_owned(),
            marketplace: scope.marketplace_name(),
        }
    }

    fn matches(&self, owner: &Owner) -> bool {
        owner.agent == self.agent
            && owner.scope == self.scope_key
            && owner.marketplace == self.marketplace
    }
}

/// Durable ownership records for one agent and scope.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Owner {
    /// Marker schema version.
    pub v: u32,
    /// Agent whose installation is recorded.
    #[serde(serialize_with = "serialize_agent")]
    pub agent: Agent,
    /// Scope directory key.
    pub scope: String,
    /// Canonical project root, when this marker belongs to a project.
    pub project_root: Option<PathBuf>,
    /// Marketplace name registered with the agent.
    pub marketplace: String,
    /// User settings path validated by the Claude adapter when it recorded ownership.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_settings: Option<PathBuf>,
    /// Knacksack version that built the marketplace.
    pub ks_version: String,
    /// Generator revision that built the marketplace.
    pub generator_version: u32,
    /// Current marketplace generation.
    pub generation: u64,
    /// Write-ahead record for an in-progress generation.
    pub pending: Option<Pending>,
    /// Packages owned by the current generation.
    pub packages: Vec<OwnedPackage>,
    /// Failed requests and the staged inputs available for retry.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failures: Vec<PackageFailure>,
    /// Entries written into files owned by the agent.
    pub external: Vec<ExternalEntry>,
    /// Agent-side trust written for owned plugins.
    pub trusted: Vec<TrustedRecord>,
    /// Previously managed hook trust the user removed for these exact contents.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub revoked: Vec<TrustedRecord>,
    /// Hooks trusted directly in Codex that knacksack leaves under user control.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub user_trusted: Vec<TrustedRecord>,
    /// File metadata captured after apply.
    pub last_files: Vec<FileStamp>,
}

/// A failed package operation in a committed marketplace generation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackageFailure {
    /// Requested inputs and the generated checksum, if staging succeeded.
    pub package: OwnedPackage,
    /// Failure reported by the adapter.
    pub message: String,
}

/// Intended changes recorded before changing the agent's files.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pending {
    /// Validated user settings paths involved in this unfinished apply.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub claude_settings: Vec<PathBuf>,
    /// Intended marketplace generation.
    pub generation: u64,
    /// Intended settings entries.
    pub external: Vec<ExternalEntry>,
}

/// Ownership record for one package in the current generation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnedPackage {
    /// Package name.
    pub name: String,
    /// Locked package version, if present.
    pub version: Option<Version>,
    /// Canonical package source.
    #[serde(
        serialize_with = "serialize_source",
        deserialize_with = "deserialize_source"
    )]
    pub source: SourceId,
    /// Checksum of the original store tree.
    pub store_checksum: Checksum,
    /// Checksum of the final generated tree, once built.
    pub generated_checksum: Option<Checksum>,
    /// The package contains a part that can run code.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_executable_parts: bool,
    /// Command hooks that Codex can grant for this generation.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub codex_hook_ids: Vec<String>,
    /// Agent-specific plugin key.
    pub plugin_key: String,
    /// Components excluded from the generated tree.
    pub without: Vec<String>,
    /// Digest of the inputs used to generate the tree.
    pub fingerprint: String,
    #[serde(default, skip_serializing_if = "SandboxMode::is_none")]
    pub(crate) sandbox: SandboxMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) launcher: Option<PathBuf>,
}

/// Evidence of a particular settings entry written by the adapter.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalEntry {
    /// Agent settings file containing the entry.
    pub file: PathBuf,
    /// Settings syntax and kind of entry.
    pub kind: ExternalKind,
    /// Individual path segments to the entry.
    pub path: Vec<String>,
    /// Value written by the adapter. For `JsonKey`, this is compact
    /// `serde_json` text. For `TomlTable` and `TomlKey`, this is the
    /// `toml_edit` text of the table or value, respectively.
    pub value: String,
}

/// An entry the adapter can own in an agent settings file.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternalKind {
    /// An entry in a JSON object.
    JsonKey,
    /// A JSON settings file created by the adapter.
    JsonFile,
    /// A project settings directory created by the adapter.
    JsonDirectory,
    /// A TOML table.
    TomlTable,
    /// A TOML key.
    TomlKey,
}

/// The store contents and settings keys covered by an agent-side trust grant.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrustedRecord {
    /// Agent-specific plugin key.
    pub plugin_key: String,
    /// Store checksum at the time of confirmation.
    pub store_checksum: Checksum,
    /// Agent trust keys written by the adapter.
    pub keys: Vec<String>,
}

/// Metadata for one file tracked by the adapter.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileStamp {
    /// File inspected for drift.
    pub path: PathBuf,
    /// File length in bytes at the time of apply.
    pub size: u64,
    /// Modification time as whole seconds from the Unix epoch.
    pub modified_secs: i64,
    /// Nanosecond offset from the recorded whole second.
    #[serde(default)]
    pub modified_nanos: u32,
}

/// Pure inputs to a package generation fingerprint.
#[derive(Clone, Copy, Debug)]
pub struct FingerprintInputs<'a> {
    /// Package name.
    pub name: &'a str,
    /// Locked version, if present.
    pub version: Option<&'a Version>,
    /// Layout of the package store tree.
    pub kind: super::PackageKind,
    /// Checksum of the original store tree.
    pub store_checksum: &'a Checksum,
    /// Components to exclude. Input order is ignored.
    pub without: &'a [String],
    /// Version of knacksack doing the generation.
    pub ks_version: &'a str,
}

/// Result of comparing the recorded generation to the desired package inputs.
///
/// ```
/// use knacksack::agents::Current;
///
/// fn describe(current: Current) -> String {
///     match current {
///         Current::Yes => "current".into(),
///         Current::No(reason) => reason,
///     }
/// }
/// ```
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Current {
    /// The package sets and fingerprints match.
    Yes,
    /// The installation needs reconciliation or a hook trust review.
    No(String),
}

impl Owner {
    pub(crate) fn uses_current_generator(&self) -> bool {
        self.ks_version == KS_VERSION
            && self.generator_version == marketplace_generator_version(self.agent)
    }

    /// Create an empty v1 marker for the agent and scope.
    pub fn new(agent: Agent, scope: &ScopeId) -> Self {
        Self {
            v: FORMAT_VERSION,
            agent,
            scope: scope.key().to_owned(),
            project_root: scope.root().map(Path::to_owned),
            marketplace: scope.marketplace_name(),
            claude_settings: None,
            ks_version: KS_VERSION.into(),
            generator_version: marketplace_generator_version(agent),
            generation: 0,
            pending: None,
            packages: Vec::new(),
            failures: Vec::new(),
            external: Vec::new(),
            trusted: Vec::new(),
            revoked: Vec::new(),
            user_trusted: Vec::new(),
            last_files: Vec::new(),
        }
    }

    /// Read a marker, returning no ownership when the file is absent.
    pub fn read(path: &Path, identity: &OwnerIdentity) -> Result<Owned, AdapterError> {
        let file = match fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(AdapterError::io(path, error)),
        };
        let invalid = |message| AdapterError::Unparsable {
            file: path.to_owned(),
            message,
        };
        let mut bytes = Vec::new();
        file.take(MAX_MARKER_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| AdapterError::io(path, error))?;
        if bytes.len() as u64 > MAX_MARKER_BYTES {
            return Err(invalid("ownership marker exceeds 4 MiB".into()));
        }
        #[derive(Deserialize)]
        struct Header {
            v: u32,
        }
        let Header { v } =
            serde_json::from_slice(&bytes).map_err(|error| invalid(error.to_string()))?;
        if v != FORMAT_VERSION {
            let help = if v > FORMAT_VERSION {
                "; run ks self update"
            } else {
                ""
            };
            return Err(invalid(format!(
                "unknown ownership marker version {v}{help}"
            )));
        }
        let owner: Self =
            serde_json::from_slice(&bytes).map_err(|error| invalid(error.to_string()))?;
        if !identity.matches(&owner) {
            return Err(invalid(
                "ownership marker identity differs from its scope".into(),
            ));
        }
        let mut names = BTreeSet::new();
        for package in &owner.packages {
            if !knacksack_index::names::validate_package_name(&package.name) {
                return Err(invalid(format!("invalid package name {:?}", package.name)));
            }
            if package.plugin_key != format!("{}@{}", package.name, identity.marketplace) {
                return Err(invalid(format!(
                    "invalid plugin key {:?}",
                    package.plugin_key
                )));
            }
            if !names.insert(&package.name) {
                return Err(invalid(format!(
                    "duplicate package name {:?}",
                    package.name
                )));
            }
        }
        let mut failed = BTreeSet::new();
        for failure in &owner.failures {
            let package = &failure.package;
            if !knacksack_index::names::validate_package_name(&package.name)
                || package.plugin_key != format!("{}@{}", package.name, identity.marketplace)
                || !failed.insert(&package.name)
            {
                return Err(invalid(format!(
                    "invalid or duplicate failed package {:?}",
                    package.name
                )));
            }
        }
        for record in &owner.trusted {
            let valid = record
                .plugin_key
                .split_once('@')
                .is_some_and(|(name, market)| {
                    knacksack_index::names::validate_package_name(name)
                        && market == identity.marketplace
                });
            if !valid {
                return Err(invalid(format!(
                    "invalid plugin key {:?}",
                    record.plugin_key
                )));
            }
        }
        for entry in owner
            .external
            .iter()
            .chain(owner.pending.iter().flat_map(|pending| &pending.external))
        {
            if !entry.file.is_absolute() {
                return Err(invalid("external entry file must be absolute".into()));
            }
            if entry.path.is_empty() {
                return Err(invalid("external entry path is empty".into()));
            }
        }
        Ok(Some(owner))
    }

    /// Replace the marker atomically after syncing the temporary file.
    pub fn write(&self, path: &Path) -> Result<(), AdapterError> {
        write_json(path, self)
    }

    pub(super) fn scope_id(&self) -> Option<ScopeId> {
        match self.project_root.as_ref() {
            None if self.scope == "global" => Some(ScopeId::global()),
            Some(root) if root.is_absolute() && self.scope == project_key(root) => {
                Some(ScopeId::from_project_root(root.clone()))
            }
            _ => None,
        }
    }

    /// Compare package names, sources and fingerprints without reading files or spawning a process.
    pub fn is_current(&self, desired: &Desired, identity: &OwnerIdentity) -> Current {
        if !identity.matches(self) {
            return Current::No("ownership marker identity changed".into());
        }
        if self.pending.is_some() {
            return Current::No("marketplace update is pending".into());
        }
        if desired.packages.is_empty() && !self.external.is_empty() {
            return Current::No("owned settings remain".into());
        }
        if !self.uses_current_generator() {
            return Current::No("marketplace generator changed".into());
        }
        let mut found: BTreeMap<_, _> = self
            .packages
            .iter()
            .map(|package| (&package.name, package))
            .collect();
        if found.len() != desired.packages.len() || found.len() != self.packages.len() {
            return Current::No("package set changed".into());
        }
        for package in &desired.packages {
            let Some(previous) = found.remove(&package.name) else {
                return Current::No(format!(
                    "package {:?} is missing from the marker",
                    package.name
                ));
            };
            if previous.source != package.source {
                return Current::No(format!("source changed for {:?}", package.name));
            }
            if previous.fingerprint != package_fingerprint(package, KS_VERSION) {
                return Current::No(format!("generation inputs changed for {:?}", package.name));
            }
        }
        Current::Yes
    }

    /// Compare the last recorded file sizes and modification times to current metadata.
    pub fn drift(&self) -> Vec<String> {
        self.last_files
            .iter()
            .filter_map(|stamp| {
                let path = &stamp.path;
                match FileStamp::read(path) {
                    Ok(current) if current == *stamp => None,
                    Ok(_) => Some(format!("{} changed", path.display())),
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {
                        Some(format!("{} is missing", path.display()))
                    }
                    Err(error) => Some(format!("cannot inspect {}: {error}", path.display())),
                }
            })
            .collect()
    }
}

impl OwnedPackage {
    pub(crate) fn changes_wrapping(&self, desired: &DesiredPackage) -> bool {
        self.name == desired.name
            && self.source == desired.source
            && self.store_checksum == desired.checksum
            && self.launcher.is_some() != desired.sandbox.launcher.is_some()
    }

    /// Prepare a package marker entry before the generated tree has been built.
    pub fn from_desired(
        scope: &ScopeId,
        package: &DesiredPackage,
        ks_version: &str,
    ) -> Result<Self, AdapterError> {
        let mut without = package.without.clone();
        without.sort();
        without.dedup();
        Ok(Self {
            name: package.name.clone(),
            version: package.version.clone(),
            source: package.source.clone(),
            store_checksum: package.checksum.clone(),
            generated_checksum: None,
            has_executable_parts: package
                .parts
                .executable()
                .any(|part| crate::executable::applicability::runs_on_any(part.source)),
            codex_hook_ids: Vec::new(),
            plugin_key: scope.plugin_key(&package.name)?,
            without,
            fingerprint: package_fingerprint(package, ks_version),
            sandbox: package.sandbox.mode,
            launcher: package
                .sandbox
                .launcher
                .as_ref()
                .map(|launcher| launcher.link.clone()),
        })
    }
}

impl FileStamp {
    /// Capture a file's size and modification time.
    pub fn read(path: &Path) -> io::Result<Self> {
        let metadata = fs::metadata(path)?;
        let modified = metadata.modified()?;
        let modified_nanos = match modified.duration_since(UNIX_EPOCH) {
            Ok(duration) => duration.subsec_nanos(),
            Err(error) => (1_000_000_000 - error.duration().subsec_nanos()) % 1_000_000_000,
        };
        Ok(Self {
            path: path.to_owned(),
            size: metadata.len(),
            modified_secs: timestamp(modified),
            modified_nanos,
        })
    }
}

pub(super) fn timestamp(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(duration) => i64::try_from(duration.as_secs()).unwrap_or(i64::MAX),
        Err(error) => {
            let duration = error.duration();
            let seconds = duration
                .as_secs()
                .saturating_add(u64::from(duration.subsec_nanos() != 0));
            -i64::try_from(seconds).unwrap_or(i64::MAX)
        }
    }
}

pub(super) fn package_fingerprint(package: &DesiredPackage, ks_version: &str) -> String {
    if let Some(fingerprint) = &package.sandbox.retained_fingerprint {
        return fingerprint.clone();
    }
    let original = fingerprint(&FingerprintInputs {
        name: &package.name,
        version: package.version.as_ref(),
        kind: package.kind,
        store_checksum: &package.checksum,
        without: &package.without,
        ks_version,
    });
    if package.sandbox.mode == SandboxMode::None {
        return original;
    }
    let mut hasher = Sha256::new_with_prefix(b"knacksack-sandbox-generation-v2\0");
    hash_field(&mut hasher, &original);
    if let Some(launcher) = &package.sandbox.launcher {
        hash_field(&mut hasher, "enforced");
        hash_field(
            &mut hasher,
            launcher.link.to_str().expect("validated launcher path"),
        );
        hash_field(
            &mut hasher,
            launcher.target.to_str().expect("validated launcher target"),
        );
        hash_field(&mut hasher, &launcher.identity);
    } else {
        hash_field(&mut hasher, "off");
    }
    format!("{hasher:x}", hasher = hasher.finalize())
}

/// Hash the package generation inputs in the v2 agent fingerprint domain.
///
/// After the NUL-terminated tag, write the package name, optional version, kind and canonical checksum,
/// then a big-endian u64 count and the sorted unique exclusion strings, then the
/// generator revision as big-endian u32 and the knacksack version. Each string
/// is UTF-8 with a big-endian u64 byte length prefix.
pub fn fingerprint(inputs: &FingerprintInputs<'_>) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"knacksack-agent-fingerprint-v2\0");
    hash_field(&mut hasher, inputs.name);
    hash_field(
        &mut hasher,
        &inputs.version.map(ToString::to_string).unwrap_or_default(),
    );
    hash_field(
        &mut hasher,
        match inputs.kind {
            super::PackageKind::Plugin => "plugin",
            super::PackageKind::BareSkill => "bare-skill",
        },
    );
    hash_field(&mut hasher, &inputs.store_checksum.to_string());
    let mut without: Vec<_> = inputs.without.iter().collect();
    without.sort();
    without.dedup();
    hasher.update((without.len() as u64).to_be_bytes());
    for part in without {
        hash_field(&mut hasher, part);
    }
    hasher.update(GENERATOR_VERSION.to_be_bytes());
    hash_field(&mut hasher, inputs.ks_version);
    format!("{:x}", hasher.finalize())
}

pub(super) fn hash_field(hasher: &mut Sha256, field: &str) {
    hasher.update((field.len() as u64).to_be_bytes());
    hasher.update(field.as_bytes());
}

fn serialize_agent<S: Serializer>(agent: &Agent, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(agent.as_str())
}

fn serialize_source<S: Serializer>(source: &SourceId, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(source.as_str())
}

fn deserialize_source<'de, D: Deserializer<'de>>(deserializer: D) -> Result<SourceId, D::Error> {
    String::deserialize(deserializer)?
        .parse()
        .map_err(serde::de::Error::custom)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::agents::{PackageKind, Parts};

    pub(in crate::agents) fn package(name: &str) -> DesiredPackage {
        DesiredPackage {
            sandbox: Default::default(),
            name: name.into(),
            version: Some("1.2.3".parse().unwrap()),
            source: SourceId::path("fixture").unwrap(),
            checksum: format!("sha256:{}", "1".repeat(64)).parse().unwrap(),
            tree: "tree".into(),
            without: vec!["agents".into(), "commands".into()],
            kind: PackageKind::Plugin,
            parts: Parts::default(),
            approvals: Vec::new(),
        }
    }

    #[test]
    fn round_trips_marker_deterministically() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("owner.json");
        let scope = ScopeId::global();
        let identity = OwnerIdentity::new(Agent::Claude, &scope);
        let mut owner = Owner::new(Agent::Claude, &scope);
        owner
            .packages
            .push(OwnedPackage::from_desired(&scope, &package("demo"), KS_VERSION).unwrap());
        owner.pending = Some(Pending {
            claude_settings: Vec::new(),
            generation: 2,
            external: vec![ExternalEntry {
                file: dir.path().join("config.toml"),
                kind: ExternalKind::TomlKey,
                path: vec!["plugins".into(), "demo@ks-global".into()],
                value: "true".into(),
            }],
        });
        owner.write(&path).unwrap();
        let before = fs::read(&path).unwrap();
        assert_eq!(Owner::read(&path, &identity).unwrap().unwrap(), owner);
        owner.write(&path).unwrap();
        assert_eq!(fs::read(&path).unwrap(), before);
    }

    #[test]
    fn rejects_duplicate_names_unknown_fields_and_newer_versions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("owner.json");
        let scope = ScopeId::global();
        let identity = OwnerIdentity::new(Agent::Codex, &scope);
        let mut owner = Owner::new(Agent::Codex, &scope);
        let package = OwnedPackage::from_desired(&scope, &package("demo"), KS_VERSION).unwrap();
        owner.packages = vec![package.clone(), package];
        fs::write(&path, serde_json::to_vec(&owner).unwrap()).unwrap();
        assert!(
            Owner::read(&path, &identity)
                .unwrap_err()
                .to_string()
                .contains("duplicate")
        );
        for (text, expected) in [
            (r#"{"v":2,"future":true}"#, "ks self update"),
            (r#"{"v":0}"#, "unknown"),
            (r#"{"v":1,"unknown":true}"#, "unknown field"),
            (r#"{"v":1,"v":1}"#, "duplicate field"),
        ] {
            fs::write(&path, text).unwrap();
            assert!(
                Owner::read(&path, &identity)
                    .unwrap_err()
                    .to_string()
                    .contains(expected)
            );
        }
    }

    #[test]
    fn compares_input_fingerprints_without_touching_files() {
        let scope = ScopeId::global();
        let identity = OwnerIdentity::new(Agent::Claude, &scope);
        let mut owner = Owner::new(Agent::Claude, &scope);
        let mut package = package("demo");
        owner
            .packages
            .push(OwnedPackage::from_desired(&scope, &package, KS_VERSION).unwrap());
        package.without.reverse();
        let desired = Desired::new(vec![package.clone()]).unwrap();
        assert_eq!(owner.is_current(&desired, &identity), Current::Yes);
        package.without.push("skills".into());
        assert!(matches!(
            owner.is_current(&Desired::new(vec![package]).unwrap(), &identity),
            Current::No(_)
        ));
        assert!(matches!(
            owner.is_current(&Desired::new(vec![]).unwrap(), &identity),
            Current::No(_)
        ));
    }

    #[test]
    fn treats_an_identical_tree_from_a_new_source_as_changed() {
        let scope = ScopeId::global();
        let identity = OwnerIdentity::new(Agent::Claude, &scope);
        let mut package = package("demo");
        let mut owner = Owner::new(Agent::Claude, &scope);
        owner
            .packages
            .push(OwnedPackage::from_desired(&scope, &package, KS_VERSION).unwrap());

        package.source = SourceId::marketplace_path("../skills/demo").unwrap();
        let desired = Desired::new(vec![package]).unwrap();
        assert!(matches!(
            owner.is_current(&desired, &identity),
            Current::No(_)
        ));
    }

    #[test]
    fn detects_changed_and_missing_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tracked");
        fs::write(&path, "one").unwrap();
        let mut owner = Owner::new(Agent::Codex, &ScopeId::global());
        owner.last_files.push(FileStamp::read(&path).unwrap());
        assert!(owner.drift().is_empty());
        fs::write(&path, "larger").unwrap();
        assert!(owner.drift()[0].contains("changed"));
        fs::remove_file(&path).unwrap();
        assert!(owner.drift()[0].contains("missing"));
    }
}

#[cfg(test)]
mod review_tests {
    use super::tests::package;
    use super::*;
    use crate::agents::PackageKind;

    #[test]
    fn marker_read_checks_identity_paths_keys_and_size() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("owner.json");
        let scope = ScopeId::global();
        let identity = OwnerIdentity::new(Agent::Claude, &scope);
        let mut owner = Owner::new(Agent::Claude, &scope);
        owner.write(&path).unwrap();
        for wrong in [
            OwnerIdentity {
                agent: Agent::Codex,
                ..identity.clone()
            },
            OwnerIdentity {
                scope_key: "p-invalid".into(),
                ..identity.clone()
            },
            OwnerIdentity {
                marketplace: "other".into(),
                ..identity.clone()
            },
        ] {
            assert!(
                Owner::read(&path, &wrong)
                    .unwrap_err()
                    .to_string()
                    .contains("identity")
            );
        }
        let mut entry = ExternalEntry {
            file: "relative.json".into(),
            kind: ExternalKind::JsonKey,
            path: vec!["plugins".into()],
            value: "true".into(),
        };
        owner.external.push(entry.clone());
        owner.write(&path).unwrap();
        assert!(
            Owner::read(&path, &identity)
                .unwrap_err()
                .to_string()
                .contains("absolute")
        );
        entry.file = temp.path().join("settings.json");
        entry.path.clear();
        owner.external.clear();
        owner.pending = Some(Pending {
            claude_settings: Vec::new(),
            generation: 1,
            external: vec![entry],
        });
        owner.write(&path).unwrap();
        assert!(
            Owner::read(&path, &identity)
                .unwrap_err()
                .to_string()
                .contains("path")
        );
        owner.pending = None;
        let mut pkg =
            OwnedPackage::from_desired(&scope, &package("demo"), env!("CARGO_PKG_VERSION"))
                .unwrap();
        pkg.plugin_key = "demo@foreign".into();
        owner.packages.push(pkg);
        owner.write(&path).unwrap();
        assert!(
            Owner::read(&path, &identity)
                .unwrap_err()
                .to_string()
                .contains("plugin key")
        );
        fs::File::create(&path)
            .unwrap()
            .set_len(5 * 1024 * 1024)
            .unwrap();
        assert!(
            Owner::read(&path, &identity)
                .unwrap_err()
                .to_string()
                .contains("4 MiB")
        );
    }

    #[test]
    fn pending_and_leftover_settings_are_never_current() {
        let dir = tempfile::tempdir().unwrap();
        let scope = ScopeId::global();
        let identity = OwnerIdentity::new(Agent::Claude, &scope);
        let desired = Desired::new(vec![]).unwrap();
        let mut owner = Owner::new(Agent::Claude, &scope);
        assert_eq!(owner.is_current(&desired, &identity), Current::Yes);
        assert!(matches!(
            owner.is_current(&desired, &OwnerIdentity::new(Agent::Codex, &scope)),
            Current::No(_)
        ));
        owner.pending = Some(Pending {
            claude_settings: Vec::new(),
            generation: 1,
            external: vec![],
        });
        assert!(matches!(
            owner.is_current(&desired, &identity),
            Current::No(_)
        ));
        owner.pending = None;
        owner.external.push(ExternalEntry {
            file: dir.path().join("settings.json"),
            kind: ExternalKind::JsonKey,
            path: vec!["plugins".into()],
            value: "true".into(),
        });
        assert!(matches!(
            owner.is_current(&desired, &identity),
            Current::No(_)
        ));
    }

    #[test]
    fn duplicate_desired_names_cannot_hide_a_removed_package() {
        let scope = ScopeId::global();
        let identity = OwnerIdentity::new(Agent::Codex, &scope);
        let mut owner = Owner::new(Agent::Codex, &scope);
        let one = package("one");
        let two = package("two");
        for package in [&one, &two] {
            owner
                .packages
                .push(OwnedPackage::from_desired(&scope, package, KS_VERSION).unwrap());
        }
        let desired = Desired {
            packages: vec![one.clone(), one],
            repair: false,
        };
        assert!(matches!(
            owner.is_current(&desired, &identity),
            Current::No(_)
        ));
    }

    #[test]
    fn version_kind_and_generator_binary_version_change_fingerprints() {
        let original = package("demo");
        let mut changed = original.clone();
        changed.version = None;
        assert_ne!(
            package_fingerprint(&original, "1.0.0"),
            package_fingerprint(&changed, "1.0.0")
        );
        changed = original.clone();
        changed.kind = PackageKind::BareSkill;
        assert_ne!(
            package_fingerprint(&original, "1.0.0"),
            package_fingerprint(&changed, "1.0.0")
        );
        assert_ne!(
            package_fingerprint(&original, "1.0.0"),
            package_fingerprint(&original, "1.1.0")
        );
    }

    #[test]
    fn round_trips_json_and_toml_external_values() {
        let temp = tempfile::tempdir().unwrap();
        let scope = ScopeId::global();
        let path = temp.path().join("owner.json");
        let json = serde_json::json!({"enabled": true, "nested": [1, 2]});
        let toml: toml_edit::DocumentMut = "[plugins]\nenabled = true\n".parse().unwrap();
        let mut owner = Owner::new(Agent::Codex, &scope);
        for (kind, value) in [
            (ExternalKind::JsonKey, json.to_string()),
            (
                ExternalKind::TomlTable,
                toml["plugins"].as_table().unwrap().to_string(),
            ),
            (
                ExternalKind::TomlKey,
                toml["plugins"]["enabled"].as_value().unwrap().to_string(),
            ),
        ] {
            owner.external.push(ExternalEntry {
                file: temp.path().join("settings"),
                kind,
                path: vec!["plugins".into()],
                value,
            });
        }
        owner.write(&path).unwrap();
        let actual = Owner::read(&path, &OwnerIdentity::new(Agent::Codex, &scope))
            .unwrap()
            .unwrap();
        assert_eq!(actual.external, owner.external);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&actual.external[0].value).unwrap(),
            json
        );
        let table: toml_edit::DocumentMut = actual.external[1].value.parse().unwrap();
        assert_eq!(table["enabled"].as_bool(), Some(true));
        let value: toml_edit::Value = actual.external[2].value.trim().parse().unwrap();
        assert_eq!(value.as_bool(), Some(true));
    }
}
