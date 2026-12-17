//! Parse marketplace manifests and resolve their plugin sources to Git identities.

use std::collections::{BTreeMap, btree_map::Entry};
use std::fmt;

use serde::Deserialize;
use serde::de::{self, MapAccess, Visitor};
use serde_json::Value;

use crate::ExitCode;
use crate::git::{CacheRepo, Commit, FetchUrl, GitError};
use crate::output::diagnostic::Diagnostic;
use crate::source::{SourceError, SourceId, normalize_subdir};

pub(crate) mod folder;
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
const MAX_NAME_BYTES: usize = 128;

pub struct Marketplace {
    pub name: String,
    pub plugin_root: Option<String>,
    pub renames: BTreeMap<String, Option<String>>,
    pub plugins: Vec<PluginEntry>,
}

#[derive(Clone, Copy)]
pub enum MarketplaceSource<'a> {
    Git {
        path: &'a str,
        identity: &'a SourceId,
        fetch: &'a FetchUrl,
        commit: &'a Commit,
    },
    Url {
        key: &'a str,
    },
    Folder {
        path: &'a str,
        identity: &'a SourceId,
    },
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
    Folder(FolderPlugin),
    Invalid {
        /// Zero-based position in the manifest's plugin list.
        index: usize,
        name: Option<String>,
        diagnostic: Diagnostic,
    },
    Unsupported {
        name: String,
        kind: String,
        reason: Diagnostic,
    },
}

pub struct FolderPlugin {
    pub name: String,
    pub source: SourceId,
    pub declared_dependencies: Vec<DeclaredDep>,
}

pub struct MarketplacePlugin {
    pub name: String,
    pub version: Option<String>,
    /// Full canonical identity for the lock, including the package subdirectory.
    pub source: SourceId,
    /// Canonical repository identity for the bare Git cache.
    pub repo: SourceId,
    /// Normalized path inside the repository, if the package is below the root.
    pub subdir: Option<String>,
    pub fetch: FetchUrl,
    /// A relative source is read from the listing's commit by marketplace callers.
    /// Its implicit revision does not constrain dependency resolution.
    pub is_local: bool,
    pub pin: Pin,
    /// The original ref when the declaration supplies both a SHA and a ref.
    /// A resolver can use it to locate the commit pinned by the SHA.
    pub ref_hint: Option<String>,
    pub declared_dependencies: Vec<DeclaredDep>,
}

impl fmt::Debug for MarketplacePlugin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MarketplacePlugin")
            .field("name", &self.name)
            .field("version", &self.version)
            .field("source", &self.source)
            .field("repo", &self.repo)
            .field("subdir", &self.subdir)
            .field("pin", &self.pin)
            .field("ref_hint", &self.ref_hint)
            .field("declared_dependencies", &self.declared_dependencies)
            .finish_non_exhaustive()
    }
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
    Qualified {
        name: String,
        marketplace: Option<String>,
        version: Option<String>,
    },
}

pub struct MarketplaceError {
    diagnostic: Diagnostic,
    cache_changed: bool,
}

impl fmt::Debug for MarketplaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MarketplaceError")
            .field("headline", &self.diagnostic.headline)
            .field("causes", &self.diagnostic.causes)
            .field("help", &self.diagnostic.help)
            .finish()
    }
}

impl fmt::Display for MarketplaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.diagnostic.headline)?;
        for cause in &self.diagnostic.causes {
            write!(f, ": {cause}")?;
        }
        Ok(())
    }
}

impl std::error::Error for MarketplaceError {}

impl From<MarketplaceError> for Diagnostic {
    fn from(error: MarketplaceError) -> Self {
        error.diagnostic
    }
}

impl MarketplaceError {
    fn new(diagnostic: Diagnostic) -> Self {
        Self {
            diagnostic,
            cache_changed: false,
        }
    }

    pub(crate) fn cache_changed(&self) -> bool {
        self.cache_changed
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
        let identity = marketplace_identity.as_str();
        if !identity.starts_with("git+") || identity.contains('?') {
            return Err(MarketplaceError::new(
                Diagnostic::new("invalid marketplace identity", ExitCode::Failure)
                    .cause("a marketplace must identify the root of a Git repository")
                    .help("use a Git identity without a package subdirectory"),
            ));
        }
        for path in MANIFESTS {
            let blob = repo.read_blob(commit, path, MAX_BYTES).map_err(|error| {
                if matches!(error, GitError::CacheChanged { .. }) {
                    return MarketplaceError {
                        diagnostic: error.into(),
                        cache_changed: true,
                    };
                }
                if matches!(
                    error,
                    GitError::InvalidOutput("manifest path is not a regular file")
                ) {
                    return MarketplaceError::new(
                        Diagnostic::new(
                            format!("marketplace manifest path {path} is not a regular file"),
                            ExitCode::Failure,
                        )
                        .cause("Git records an object other than a regular file at this path")
                        .help("commit the marketplace manifest as a regular file"),
                    );
                }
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
                MarketplaceError::new(
                    Diagnostic::new(
                        format!("cannot read marketplace manifest {path}"),
                        ExitCode::Failure,
                    )
                    .cause(cause)
                    .help(help),
                )
            })?;
            if let Some(blob) = blob {
                return Self::parse_bytes(
                    &blob,
                    MarketplaceSource::Git {
                        path,
                        identity: marketplace_identity,
                        fetch: marketplace_fetch,
                        commit,
                    },
                );
            }
        }
        Err(MarketplaceError::new(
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

    #[cfg(test)]
    fn parse(
        path: &str,
        blob: &[u8],
        identity: &SourceId,
        fetch: &FetchUrl,
        commit: &Commit,
    ) -> Result<Self, MarketplaceError> {
        Self::parse_bytes(
            blob,
            MarketplaceSource::Git {
                path,
                identity,
                fetch,
                commit,
            },
        )
    }

    pub fn parse_bytes(
        blob: &[u8],
        source: MarketplaceSource<'_>,
    ) -> Result<Self, MarketplaceError> {
        let (path, help) = match source {
            MarketplaceSource::Git { path, .. } => (
                path,
                format!("correct the `{path}` file in the marketplace repository"),
            ),
            MarketplaceSource::Url { key } => (
                key,
                "correct the marketplace manifest at this URL".to_owned(),
            ),
            MarketplaceSource::Folder { path, .. } => (
                path,
                format!("correct the `{path}` file in the marketplace folder"),
            ),
        };
        let invalid = |cause| invalid_manifest(path, cause, &help);
        let blob = blob.strip_prefix(b"\xef\xbb\xbf").unwrap_or(blob);
        if blob
            .iter()
            .copied()
            .find(|byte| !byte.is_ascii_whitespace())
            != Some(b'{')
        {
            return Err(invalid("the marketplace must be a JSON object".into()));
        }
        let RawMarketplace {
            name,
            metadata,
            renames,
            plugins,
        } = serde_json::from_slice(blob).map_err(|error| invalid(error.to_string()))?;
        validate_name("name", &name).map_err(invalid)?;
        let plugin_root = metadata
            .and_then(|metadata| metadata.plugin_root)
            .map(|root| {
                validate_string("metadata.pluginRoot", &root)?;
                normalize_local_path(&root)
                    .map_err(|error| format!("metadata.pluginRoot is invalid: {error}"))
            })
            .transpose()
            .map_err(invalid)?
            .flatten();
        let renames = renames.map(|renames| renames.0).unwrap_or_default();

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
            let name = entry.get("name").and_then(Value::as_str);
            let Some(name) = name else {
                plugins.push(invalid_plugin(
                    index,
                    None,
                    "the entry must be an object with a string name",
                ));
                continue;
            };
            if let Err(cause) = validate_name("name", name) {
                plugins.push(invalid_plugin(index, Some(name), cause));
                continue;
            }
            match names.entry(name.to_lowercase()) {
                Entry::Vacant(entry) => {
                    entry.insert((index, name.to_owned()));
                }
                Entry::Occupied(entry) => {
                    let (first_index, first_name) = entry.get();
                    return Err(MarketplaceError::new(
                        Diagnostic::new(
                            format!("duplicate plugin names {first_name:?} and {name:?} in {path}"),
                            ExitCode::Failure,
                        )
                        .cause(format!(
                            "plugins[{first_index}] and plugins[{index}] declare the same name ignoring case"
                        ))
                        .help("give each marketplace plugin a distinct name"),
                    ));
                }
            }
            let raw = match plugin::RawPlugin::deserialize(&entry) {
                Ok(raw) => raw,
                Err(_) => {
                    plugins.push(invalid_plugin(
                        index,
                        Some(name),
                        "version must be a string and dependencies must be an array of valid declarations",
                    ));
                    continue;
                }
            };
            plugins.push(raw.resolve(index, plugin_root.as_deref(), source));
        }
        let mut marketplace = Self {
            name,
            plugin_root,
            renames,
            plugins,
        };
        if matches!(source, MarketplaceSource::Url { .. }) {
            crate::https_marketplace::restrict_to_https_sources(&mut marketplace);
        }
        Ok(marketplace)
    }
}

#[derive(Deserialize)]
struct RawMarketplace {
    name: String,
    metadata: Option<RawMetadata>,
    renames: Option<Renames>,
    plugins: Value,
}

#[derive(Deserialize)]
struct RawMetadata {
    #[serde(rename = "pluginRoot")]
    plugin_root: Option<String>,
}

struct Renames(BTreeMap<String, Option<String>>);

impl<'de> Deserialize<'de> for Renames {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct RenameMap;

        impl<'de> Visitor<'de> for RenameMap {
            type Value = Renames;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object mapping old plugin names to names or null")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut entries: A) -> Result<Renames, A::Error> {
                let mut renames = BTreeMap::new();
                while let Some((old, new)) = entries.next_entry()? {
                    if renames.insert(old, new).is_some() {
                        return Err(de::Error::custom("duplicate rename key"));
                    }
                }
                Ok(Renames(renames))
            }
        }

        deserializer.deserialize_map(RenameMap)
    }
}

fn invalid_plugin(index: usize, name: Option<&str>, cause: impl Into<String>) -> PluginEntry {
    let headline = match name {
        Some(name) => format!("invalid marketplace plugin {name:?}"),
        None => "invalid marketplace plugin".to_owned(),
    };
    PluginEntry::Invalid {
        index,
        name: name.map(str::to_owned),
        diagnostic: Diagnostic::new(headline, ExitCode::Failure)
            .cause(format!(
                "check plugins[{index}] in the marketplace manifest"
            ))
            .cause(cause)
            .help("correct this plugin entry in the marketplace manifest"),
    }
}

fn validate_name(field: &str, name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.len() > MAX_NAME_BYTES
        || name.starts_with('-')
        || matches!(name, "." | "..")
        || name.contains(['/', '\\'])
        || name.chars().any(char::is_control)
    {
        return Err(format!(
            "{field} must be 1 to {MAX_NAME_BYTES} bytes, contain no slashes or control characters, and cannot be `.`, `..`, or start with a dash"
        ));
    }
    Ok(())
}

/// Reject control and Unicode format characters in marketplace source paths.
pub(crate) fn invalid_path_character(character: char) -> bool {
    character.is_control()
        || matches!(character as u32,
            0x00ad | 0x0600..=0x0605 | 0x061c | 0x06dd | 0x070f | 0x0890..=0x0891
            | 0x08e2 | 0x180e | 0x200b..=0x200f | 0x202a..=0x202e | 0x2060..=0x2064
            | 0x2066..=0x206f | 0xfeff | 0xfff9..=0xfffb | 0x110bd | 0x110cd
            | 0x13430..=0x1343f | 0x1bca0..=0x1bca3 | 0x1d173..=0x1d17a
            | 0xe0001 | 0xe0020..=0xe007f)
}

fn normalize_local_path(path: &str) -> Result<Option<String>, SourceError> {
    if path.chars().any(invalid_path_character) {
        return Err(SourceError::InvalidSubdir);
    }
    if path.starts_with('.') && path.split('/').all(|part| matches!(part, "" | ".")) {
        return Ok(None);
    }
    normalize_subdir(path).map(Some)
}

fn invalid_manifest(path: &str, cause: String, help: &str) -> MarketplaceError {
    MarketplaceError::new(
        Diagnostic::new(
            format!("invalid marketplace manifest {path}"),
            ExitCode::Failure,
        )
        .cause(cause)
        .help(help),
    )
}

fn validate_string(field: &str, value: &str) -> Result<(), String> {
    if value.len() > MAX_STRING_BYTES {
        return Err(format!("{field} exceeds {MAX_STRING_BYTES} bytes"));
    }
    Ok(())
}
