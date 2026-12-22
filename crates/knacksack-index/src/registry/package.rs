use std::collections::{BTreeMap, BTreeSet};

use semver::{Version, VersionReq};
use serde::{Deserialize, Deserializer, Serialize, de};
use serde_json::Value;

use super::{PackageKey, RegistryError, Timestamp, key::registry_source_owner, strict};
use crate::{
    Agent, ApprovalKind, checksum::Checksum, names::validate_package_name, powers::PowerTable,
    source::SourceId,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PackageFile {
    pub key: PackageKey,
    pub identity: PackageIdentity,
    pub created_at: Timestamp,
    pub delisted: bool,
    pub versions: BTreeMap<Version, VersionState>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
pub struct PackageIdentity {
    pub owner_id: u64,
    pub repo_id: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VersionState {
    pub record: PublishRecord,
    pub yank: Option<YankKind>,
    pub yank_reason: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct PublishRecord {
    pub version: Version,
    #[serde(deserialize_with = "source_id")]
    pub source: SourceId,
    pub commit: String,
    pub tag: String,
    pub checksum: Checksum,
    pub dependencies: Vec<DependencyRecord>,
    pub executables: Vec<ExecutableRecord>,
    pub agents: Vec<Agent>,
    pub description: Option<String>,
    pub checks: PublishChecks,
    pub publisher: Publisher,
    pub published_at: Timestamp,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct DependencyRecord {
    pub name: String,
    pub req: VersionReq,
    #[serde(deserialize_with = "source_id")]
    pub source: SourceId,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ExecutableRecord {
    pub kind: ApprovalKind,
    pub id: String,
    pub digest: Checksum,
    pub powers: Checksum,
    /// The declared powers that hash to `powers`, in canonical form.
    pub declared: PowerTable,
}

impl ExecutableRecord {
    /// The declared powers must be canonical, within the caps, and hash to `powers`.
    /// The parser and the publish service share this check.
    pub fn check_declared(&self) -> Result<(), RegistryError> {
        self.declared
            .check_shape()
            .map_err(RegistryError::invalid)?;
        if self.declared.digest() != self.powers {
            return Err(RegistryError::invalid(format!(
                "declared powers of {} {:?} do not match its powers digest",
                self.kind.as_str(),
                self.id
            )));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct PublishChecks {
    pub manifest_valid: bool,
    pub flagged: Vec<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Publisher {
    Oidc,
    Device,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum YankKind {
    Yank,
    Malware,
}

#[derive(Deserialize)]
struct IdentityEvent {
    #[serde(flatten)]
    key: PackageKey,
    #[serde(flatten)]
    ids: PackageIdentity,
    created_at: Timestamp,
}

#[derive(Deserialize)]
struct TransferEvent {
    #[serde(flatten)]
    ids: PackageIdentity,
    #[serde(rename = "at")]
    _at: Timestamp,
    #[serde(rename = "reason")]
    _reason: String,
}

#[derive(Deserialize)]
struct YankEvent {
    version: Version,
    kind: YankKind,
    reason: String,
    #[serde(rename = "at")]
    _at: Timestamp,
}

#[derive(Deserialize)]
struct UnyankEvent {
    version: Version,
    #[serde(rename = "at")]
    _at: Timestamp,
}

#[derive(Deserialize)]
struct DelistEvent {
    #[serde(rename = "at")]
    _at: Timestamp,
    #[serde(rename = "reason")]
    _reason: String,
}

impl PackageFile {
    pub fn parse(key: &PackageKey, text: &str) -> Result<Self, RegistryError> {
        let mut lines = text.split_terminator('\n');
        let first = lines
            .next()
            .ok_or_else(|| RegistryError::invalid("package file is empty"))?;
        let mut file = Self::from_identity(key, first).map_err(|error| error.at_line(1))?;
        for (index, line) in lines.enumerate() {
            file.apply_line(line)
                .map_err(|error| error.at_line(index + 2))?;
        }
        Ok(file)
    }

    pub fn latest_ids(&self) -> (u64, u64) {
        (self.identity.owner_id, self.identity.repo_id)
    }

    pub fn is_delisted(&self) -> bool {
        self.delisted
    }

    pub fn resolvable_versions(
        &self,
    ) -> impl DoubleEndedIterator<Item = (&Version, &VersionState)> {
        self.versions
            .iter()
            .filter(|(_, state)| state.yank.is_none())
    }

    pub fn version(&self, version: &Version) -> Option<&VersionState> {
        self.versions.get(version)
    }

    fn from_identity(key: &PackageKey, line: &str) -> Result<Self, RegistryError> {
        let value = strict::line(line)?;
        if event_type(&value)? != "identity" {
            return Err(RegistryError::invalid("first event must be identity"));
        }
        let identity: IdentityEvent = serde_json::from_value(value)?;
        if identity.key != *key {
            return Err(RegistryError::invalid(format!(
                "identity key {} does not match package key {key}",
                identity.key
            )));
        }
        Ok(Self {
            key: key.clone(),
            identity: identity.ids,
            created_at: identity.created_at,
            delisted: false,
            versions: BTreeMap::new(),
        })
    }

    fn apply_line(&mut self, line: &str) -> Result<(), RegistryError> {
        let value = strict::line(line)?;
        match event_type(&value)? {
            "identity" => {
                return Err(RegistryError::invalid(
                    "identity is only allowed as the first event",
                ));
            }
            "transfer" => self.identity = serde_json::from_value::<TransferEvent>(value)?.ids,
            "publish" => self.publish(serde_json::from_value(value)?)?,
            "yank" => self.yank(serde_json::from_value(value)?)?,
            "unyank" => self.unyank(serde_json::from_value(value)?)?,
            "delist" => {
                serde_json::from_value::<DelistEvent>(value)?;
                if self.versions.is_empty() {
                    return Err(RegistryError::invalid(
                        "delist requires an earlier publish event",
                    ));
                }
                self.delisted = true;
            }
            kind => {
                return Err(RegistryError::invalid(format!(
                    "unknown registry event type {kind:?}"
                )));
            }
        }
        Ok(())
    }

    fn publish(&mut self, record: PublishRecord) -> Result<(), RegistryError> {
        record.validate(&self.key, self.created_at)?;
        match self.versions.entry(record.version.clone()) {
            std::collections::btree_map::Entry::Occupied(entry) => Err(RegistryError::invalid(
                format!("version {} was already published", entry.key()),
            )),
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(VersionState {
                    record,
                    yank: None,
                    yank_reason: None,
                });
                Ok(())
            }
        }
    }

    fn published_version(
        &mut self,
        event: &str,
        version: &Version,
    ) -> Result<&mut VersionState, RegistryError> {
        self.versions.get_mut(version).ok_or_else(|| {
            RegistryError::invalid(format!("{event} refers to unpublished version {version}"))
        })
    }

    fn yank(&mut self, event: YankEvent) -> Result<(), RegistryError> {
        let state = self.published_version("yank", &event.version)?;
        // A later ordinary yank cannot downgrade an existing malware yank.
        if state.yank != Some(YankKind::Malware) || event.kind == YankKind::Malware {
            state.yank = Some(event.kind);
            state.yank_reason = Some(event.reason);
        }
        Ok(())
    }

    fn unyank(&mut self, event: UnyankEvent) -> Result<(), RegistryError> {
        let state = self.published_version("unyank", &event.version)?;
        if state.yank == Some(YankKind::Malware) {
            return Err(RegistryError::invalid(format!(
                "cannot unyank version {} after a malware yank",
                event.version
            )));
        }
        state.yank = None;
        state.yank_reason = None;
        Ok(())
    }
}

impl PublishRecord {
    fn validate(&self, key: &PackageKey, created_at: Timestamp) -> Result<(), RegistryError> {
        if !self.version.build.is_empty() {
            return Err(RegistryError::invalid(format!(
                "publish version {} must omit build metadata",
                self.version
            )));
        }
        let owner = registry_source_owner(&self.source).ok_or_else(|| {
            RegistryError::invalid("publish source must be a github.com repository")
        })?;
        if owner != key.owner {
            return Err(RegistryError::invalid(format!(
                "publish source owner {owner:?} does not match registry owner {:?}",
                key.owner
            )));
        }
        if self.commit.len() != 40
            || !self
                .commit
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(RegistryError::invalid(
                "publish commit must contain 40 lowercase hex digits",
            ));
        }
        for dependency in &self.dependencies {
            if !validate_package_name(&dependency.name) {
                return Err(RegistryError::invalid(format!(
                    "invalid dependency name {:?}",
                    dependency.name
                )));
            }
            if !dependency.source.as_str().starts_with("git+") {
                return Err(RegistryError::invalid(format!(
                    "dependency {:?} source must be a canonical Git source",
                    dependency.name
                )));
            }
        }
        if self
            .executables
            .iter()
            .any(|executable| executable.id.is_empty())
        {
            return Err(RegistryError::invalid("executable id must be nonempty"));
        }
        for executable in &self.executables {
            executable.check_declared()?;
        }
        let mut agents = BTreeSet::new();
        if self
            .agents
            .iter()
            .any(|agent| !agents.insert(agent.as_str()))
        {
            return Err(RegistryError::invalid(
                "publish agents must not contain duplicates",
            ));
        }
        if self
            .description
            .as_ref()
            .is_some_and(|description| description.contains(['\n', '\r']))
        {
            return Err(RegistryError::invalid(
                "publish description must be one line",
            ));
        }
        if self.published_at < created_at {
            return Err(RegistryError::invalid(
                "published_at is earlier than identity created_at",
            ));
        }
        Ok(())
    }
}

fn event_type(value: &Value) -> Result<&str, RegistryError> {
    strict::check_version_field(value, "v")?;
    strict::field(value, "type")?
        .as_str()
        .ok_or_else(|| RegistryError::invalid("field `type` must be a string"))
}

fn source_id<'de, D: Deserializer<'de>>(deserializer: D) -> Result<SourceId, D::Error> {
    String::deserialize(deserializer)?
        .parse()
        .map_err(de::Error::custom)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_a_publish_line_with_all_new_executable_kinds() {
        let identity = json!({
            "v": 1, "type": "identity", "owner": "team", "name": "demo",
            "owner_id": 1, "repo_id": 2, "created_at": "2026-01-01T00:00:00Z",
        });
        let parts = [
            ("lsp", ApprovalKind::Lsp, "pyright"),
            ("monitor", ApprovalKind::Monitor, "watch"),
            ("module", ApprovalKind::Module, "code/mod.js"),
            ("setting", ApprovalKind::Setting, "statusLine"),
        ];
        let digest = Checksum::from_digest([1; 32]);
        let declared = PowerTable::default();
        let executables = parts.map(|(kind, _, id)| {
            json!({
                "kind": kind, "id": id, "digest": digest,
                "powers": declared.digest(), "declared": declared,
            })
        });
        let publish = json!({
            "v": 1, "type": "publish", "version": "1.0.0", "tag": "v1.0.0",
            "source": "git+https://github.com/team/demo", "commit": "a".repeat(40),
            "checksum": digest, "dependencies": [], "executables": executables, "agents": [],
            "checks": {"manifest_valid": true, "flagged": []},
            "publisher": "oidc", "published_at": "2026-01-02T00:00:00Z",
        });
        let package = PackageFile::parse(
            &"team/demo".parse().unwrap(),
            &format!("{identity}\n{publish}\n"),
        )
        .unwrap();
        let records = &package.versions.values().next().unwrap().record.executables;
        let parsed: Vec<_> = records
            .iter()
            .map(|part| (part.kind, part.id.as_str()))
            .collect();
        assert_eq!(parsed, parts.map(|(_, kind, id)| (kind, id)));
    }
}
