//! Marketplace files read from Git and resolved to Git identities.

use std::collections::{BTreeMap, btree_map::Entry};
use std::fmt;

use serde::Deserialize;
use serde_json::Value;

use crate::ExitCode;
use crate::git::{CacheRepo, Commit, FetchUrl, GitError};
use crate::output::diagnostic::Diagnostic;
use crate::source::{SourceId, normalize_subdir};

mod plugin;

#[cfg(test)]
mod tests;

const MANIFESTS: [&str; 2] = [
    ".claude-plugin/marketplace.json",
    ".agents/plugins/marketplace.json",
];
const MAX_BYTES: u64 = 4 * 1024 * 1024;
const MAX_PLUGINS: usize = 5000;
const MAX_STRING_BYTES: usize = 4096;

pub struct Marketplace {
    pub name: String,
    pub plugin_root: Option<String>,
    pub renames: BTreeMap<String, Option<String>>,
    pub plugins: Vec<PluginEntry>,
}

impl fmt::Debug for Marketplace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Marketplace")
            .field("name", &self.name)
            .field("plugin_root", &self.plugin_root)
            .field("renames", &self.renames)
            .field("plugin_count", &self.plugins.len())
            .finish_non_exhaustive()
    }
}

pub enum PluginEntry {
    Supported(MarketplacePlugin),
    Invalid {
        name: String,
        reason: Diagnostic,
    },
    Unsupported {
        name: String,
        kind: String,
        reason: Diagnostic,
    },
}

pub struct MarketplacePlugin {
    pub name: String,
    pub version: Option<String>,
    pub source: SourceId,
    pub fetch: FetchUrl,
    pub pin: Pin,
    pub declared_dependencies: Vec<DeclaredDep>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Pin {
    None,
    Rev(Commit),
    Branch(String),
    Tag(String),
    /// An unqualified ref that the resolver classifies using `git ls-remote`.
    Ref(String),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(untagged)]
pub enum DeclaredDep {
    Bare(String),
    Qualified { name: String, marketplace: String },
}

pub struct MarketplaceError(Diagnostic);

impl fmt::Debug for MarketplaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MarketplaceError")
            .field("headline", &self.0.headline)
            .field("causes", &self.0.causes)
            .field("help", &self.0.help)
            .finish()
    }
}

impl fmt::Display for MarketplaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.headline)?;
        for cause in &self.0.causes {
            write!(f, ": {cause}")?;
        }
        Ok(())
    }
}

impl std::error::Error for MarketplaceError {}

impl From<MarketplaceError> for Diagnostic {
    fn from(error: MarketplaceError) -> Self {
        error.0
    }
}

impl Marketplace {
    /// Read the marketplace files at the root of an already cached commit.
    pub fn read(
        repo: &CacheRepo,
        commit: &Commit,
        marketplace_identity: &SourceId,
        marketplace_fetch: &FetchUrl,
    ) -> Result<Self, MarketplaceError> {
        for path in MANIFESTS {
            let blob = repo.read_blob(commit, path, MAX_BYTES).map_err(|error| {
                let (cause, help) = if matches!(error, GitError::OutputLimit("blob")) {
                    (
                        "the manifest exceeds the 4 MiB size limit".to_owned(),
                        "reduce the size of the marketplace manifest to 4 MiB or less",
                    )
                } else {
                    (
                        error.to_string(),
                        "check that the marketplace commit is available and the manifest is a file",
                    )
                };
                MarketplaceError(
                    Diagnostic::new(
                        format!("cannot read marketplace manifest {path}"),
                        ExitCode::Failure,
                    )
                    .cause(cause)
                    .help(help),
                )
            })?;
            if let Some(blob) = blob {
                return Self::parse(path, &blob, marketplace_identity, marketplace_fetch, commit);
            }
        }
        Err(MarketplaceError(
            Diagnostic::new("marketplace manifest is missing", ExitCode::Failure)
                .cause(format!(
                    "the commit {commit} contains neither {} nor {}",
                    MANIFESTS[0], MANIFESTS[1]
                ))
                .help("check the repository is a marketplace"),
        ))
    }

    /// Group supported declarations by canonical identity, preserving their manifest order.
    pub fn by_identity(&self) -> BTreeMap<&SourceId, Vec<&MarketplacePlugin>> {
        let mut groups = BTreeMap::<_, Vec<_>>::new();
        for entry in &self.plugins {
            if let PluginEntry::Supported(plugin) = entry {
                groups.entry(&plugin.source).or_default().push(plugin);
            }
        }
        groups
    }

    fn parse(
        path: &str,
        blob: &[u8],
        identity: &SourceId,
        fetch: &FetchUrl,
        commit: &Commit,
    ) -> Result<Self, MarketplaceError> {
        let invalid = |cause| invalid_manifest(path, cause);
        let document: serde_json::Map<String, Value> =
            serde_json::from_slice(blob).map_err(|error| invalid(error.to_string()))?;
        let RawMarketplace {
            name,
            metadata,
            renames,
            plugins,
        } = serde_json::from_value(Value::Object(document))
            .map_err(|error| invalid(error.to_string()))?;
        validate_string("name", &name).map_err(invalid)?;
        let plugin_root = metadata
            .and_then(|metadata| metadata.plugin_root)
            .map(|root| {
                validate_string("metadata.pluginRoot", &root)?;
                normalize_subdir(&root)
                    .map_err(|error| format!("metadata.pluginRoot is invalid: {error}"))
            })
            .transpose()
            .map_err(invalid)?;

        for (old, new) in &renames {
            validate_string("renames key", old).map_err(invalid)?;
            if let Some(new) = new {
                validate_string("renames value", new).map_err(invalid)?;
            }
        }

        let Value::Array(entries) = plugins else {
            return Err(invalid("plugins must be an array".into()));
        };
        if entries.len() > MAX_PLUGINS {
            return Err(invalid(format!(
                "plugins contains more than {MAX_PLUGINS} entries"
            )));
        }

        let mut names = BTreeMap::new();
        let mut plugins = Vec::with_capacity(entries.len());
        for (index, entry) in entries.into_iter().enumerate() {
            let field = format!("plugins[{index}]");
            if !entry.is_object() {
                return Err(invalid(format!("{field} must be an object")));
            }
            let raw: plugin::RawPlugin = serde_json::from_value(entry)
                .map_err(|error| invalid(format!("{field} is invalid: {error}")))?;
            validate_string(&format!("{field}.name"), &raw.name).map_err(invalid)?;
            match names.entry(raw.name.clone()) {
                Entry::Vacant(entry) => {
                    entry.insert(index);
                }
                Entry::Occupied(entry) => {
                    return Err(MarketplaceError(
                        Diagnostic::new(
                            format!("duplicate plugin name {:?} in {path}", raw.name),
                            ExitCode::Failure,
                        )
                        .cause(format!(
                            "plugins[{}] and {field} declare the same name",
                            entry.get()
                        ))
                        .help("give each marketplace plugin a distinct name"),
                    ));
                }
            }
            plugins.push(raw.resolve(&field, plugin_root.as_deref(), identity, fetch, commit));
        }
        Ok(Self {
            name,
            plugin_root,
            renames,
            plugins,
        })
    }
}

#[derive(Deserialize)]
struct RawMarketplace {
    name: String,
    metadata: Option<RawMetadata>,
    #[serde(default)]
    renames: BTreeMap<String, Option<String>>,
    plugins: Value,
}

#[derive(Deserialize)]
struct RawMetadata {
    #[serde(rename = "pluginRoot")]
    plugin_root: Option<String>,
}

fn invalid_manifest(path: &str, cause: String) -> MarketplaceError {
    MarketplaceError(
        Diagnostic::new(
            format!("invalid marketplace manifest {path}"),
            ExitCode::Failure,
        )
        .cause(cause)
        .help(format!(
            "correct the `{path}` file in the marketplace repository"
        )),
    )
}

fn validate_string(field: &str, value: &str) -> Result<(), String> {
    if value.len() > MAX_STRING_BYTES {
        return Err(format!("{field} exceeds {MAX_STRING_BYTES} bytes"));
    }
    Ok(())
}
