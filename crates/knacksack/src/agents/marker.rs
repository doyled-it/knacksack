//! Ownership marker, durable writes, and inexpensive drift checks.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use semver::Version;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};

use crate::{checksum::Checksum, source::SourceId};

use super::{
    AdapterError, Agent, Desired, DesiredPackage, ScopeId, project_key, state::write_json,
};

const FORMAT_VERSION: u32 = 1;

/// Revision of the generated marketplace layout.
pub const GENERATOR_VERSION: u32 = 1;

/// Marker view used by an adapter. An absent marker means no recorded ownership.
pub type Owned = Option<Owner>;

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
    /// Entries written into files owned by the agent.
    pub external: Vec<ExternalEntry>,
    /// Agent-side trust written for owned plugins.
    pub trusted: Vec<TrustedRecord>,
    /// File metadata captured after apply.
    pub last_files: Vec<FileStamp>,
}

/// Intended changes recorded before changing the agent's files.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pending {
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
    /// Agent-specific plugin key.
    pub plugin_key: String,
    /// Components excluded from the generated tree.
    pub without: Vec<String>,
    /// Digest of the inputs used to generate the tree.
    pub fingerprint: String,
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
    /// Exact value written by the adapter.
    pub value: String,
}

/// An entry the adapter can own in an agent settings file.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternalKind {
    /// An entry in a JSON object.
    JsonKey,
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
}

/// Pure inputs to a package generation fingerprint.
#[derive(Clone, Copy, Debug)]
pub struct FingerprintInputs<'a> {
    /// Package name.
    pub name: &'a str,
    /// Checksum of the original store tree.
    pub store_checksum: &'a Checksum,
    /// Components to exclude. Input order is ignored.
    pub without: &'a [String],
    /// Version of knacksack doing the generation.
    pub ks_version: &'a str,
}

/// Result of comparing the recorded generation to the desired package inputs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Current {
    /// The package sets and fingerprints match.
    Yes,
    /// The marker differs from the desired inputs.
    No(String),
}

impl Owner {
    /// Create an empty v1 marker for the agent and scope.
    pub fn new(agent: Agent, scope: &ScopeId) -> Self {
        Self {
            v: FORMAT_VERSION,
            agent,
            scope: scope.key().to_owned(),
            project_root: match scope {
                ScopeId::Global => None,
                ScopeId::Project { root, .. } => Some(root.clone()),
            },
            marketplace: scope.marketplace_name(),
            ks_version: env!("CARGO_PKG_VERSION").into(),
            generator_version: GENERATOR_VERSION,
            generation: 0,
            pending: None,
            packages: Vec::new(),
            external: Vec::new(),
            trusted: Vec::new(),
            last_files: Vec::new(),
        }
    }

    /// Read a marker, returning no ownership when the file is absent.
    pub fn read(path: &Path) -> Result<Owned, AdapterError> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(AdapterError::io(path, error)),
        };
        let invalid = |message| AdapterError::Unparsable {
            file: path.to_owned(),
            message,
        };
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
        let mut names = BTreeSet::new();
        for package in &owner.packages {
            if !knacksack_index::names::validate_package_name(&package.name) {
                return Err(invalid(format!("invalid package name {:?}", package.name)));
            }
            if !names.insert(&package.name) {
                return Err(invalid(format!(
                    "duplicate package name {:?}",
                    package.name
                )));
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
            None if self.scope == "global" => Some(ScopeId::Global),
            Some(root) if root.is_absolute() && self.scope == project_key(root) => {
                Some(ScopeId::Project {
                    root: root.clone(),
                    key: self.scope.clone(),
                })
            }
            _ => None,
        }
    }

    /// Compare package names and fingerprints without reading files or spawning a process.
    pub fn is_current(&self, desired: &Desired) -> Current {
        let found: BTreeMap<_, _> = self
            .packages
            .iter()
            .map(|package| (&package.name, &package.fingerprint))
            .collect();
        if found.len() != desired.packages.len() {
            return Current::No("package set changed".into());
        }
        for package in &desired.packages {
            let Some(&previous) = found.get(&package.name) else {
                return Current::No(format!(
                    "package {:?} is missing from the marker",
                    package.name
                ));
            };
            if previous != &package_fingerprint(package) {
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
    /// Prepare a package marker entry before the generated tree has been built.
    pub fn from_desired(scope: &ScopeId, package: &DesiredPackage) -> Result<Self, AdapterError> {
        let mut without = package.without.clone();
        without.sort();
        Ok(Self {
            name: package.name.clone(),
            version: package.version.clone(),
            source: package.source.clone(),
            store_checksum: package.checksum.clone(),
            generated_checksum: None,
            plugin_key: scope.plugin_key(&package.name)?,
            without,
            fingerprint: package_fingerprint(package),
        })
    }
}

impl FileStamp {
    /// Capture a file's size and modification time.
    pub fn read(path: &Path) -> io::Result<Self> {
        let metadata = fs::metadata(path)?;
        Ok(Self {
            path: path.to_owned(),
            size: metadata.len(),
            modified_secs: timestamp(metadata.modified()?),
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

fn package_fingerprint(package: &DesiredPackage) -> String {
    fingerprint(&FingerprintInputs {
        name: &package.name,
        store_checksum: &package.checksum,
        without: &package.without,
        ks_version: env!("CARGO_PKG_VERSION"),
    })
}

/// Hash the package generation inputs in the v1 agent fingerprint domain.
///
/// After the NUL-terminated tag, write the package name and canonical checksum,
/// then a big-endian u64 count and the sorted exclusion strings, then the
/// generator revision as big-endian u32 and the knacksack version. Each string
/// is UTF-8 with a big-endian u64 byte length prefix.
pub fn fingerprint(inputs: &FingerprintInputs<'_>) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"knacksack-agent-fingerprint-v1\0");
    hash_field(&mut hasher, inputs.name);
    hash_field(&mut hasher, &inputs.store_checksum.to_string());
    let mut without: Vec<_> = inputs.without.iter().collect();
    without.sort();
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
            name: name.into(),
            version: Some("1.2.3".parse().unwrap()),
            source: SourceId::path("fixture").unwrap(),
            checksum: format!("sha256:{}", "1".repeat(64)).parse().unwrap(),
            tree: "tree".into(),
            without: vec!["agents".into(), "commands".into()],
            kind: PackageKind::Plugin,
            parts: Parts::default(),
            approved: true,
        }
    }

    #[test]
    fn round_trips_marker_deterministically() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("owner.json");
        assert_eq!(Owner::read(&path).unwrap(), None);
        let scope = ScopeId::global();
        let mut owner = Owner::new(Agent::Claude, &scope);
        owner
            .packages
            .push(OwnedPackage::from_desired(&scope, &package("demo")).unwrap());
        owner.pending = Some(Pending {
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
        assert_eq!(Owner::read(&path).unwrap().unwrap(), owner);
        owner.write(&path).unwrap();
        assert_eq!(fs::read(&path).unwrap(), before);
    }

    #[test]
    fn rejects_duplicate_names_unknown_fields_and_newer_versions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("owner.json");
        let scope = ScopeId::global();
        let mut owner = Owner::new(Agent::Codex, &scope);
        let package = OwnedPackage::from_desired(&scope, &package("demo")).unwrap();
        owner.packages = vec![package.clone(), package];
        fs::write(&path, serde_json::to_vec(&owner).unwrap()).unwrap();
        assert!(
            Owner::read(&path)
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
                Owner::read(&path)
                    .unwrap_err()
                    .to_string()
                    .contains(expected)
            );
        }
    }

    #[test]
    fn compares_input_fingerprints_without_touching_files() {
        let scope = ScopeId::global();
        let mut owner = Owner::new(Agent::Claude, &scope);
        let mut package = package("demo");
        owner
            .packages
            .push(OwnedPackage::from_desired(&scope, &package).unwrap());
        package.without.reverse();
        let desired = Desired::new(scope.clone(), vec![package.clone()]).unwrap();
        assert_eq!(owner.is_current(&desired), Current::Yes);
        package.without.push("skills".into());
        assert!(matches!(
            owner.is_current(&Desired::new(scope.clone(), vec![package]).unwrap()),
            Current::No(_)
        ));
        assert!(matches!(
            owner.is_current(&Desired::new(scope, vec![]).unwrap()),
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
