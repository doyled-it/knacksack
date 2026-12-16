//! Parse, validate, and migrate TOML lockfiles.

use std::{collections::BTreeSet, fmt};

use serde::{Deserialize, Deserializer, de};
use toml::de::{DeTable, ValueDeserializer};

use super::{DepRef, Lock, LockedMarketplace, LockedPackage, LockedPathMarketplace, VERSION};
use crate::{
    ExitCode,
    https_marketplace::MarketplaceUrl,
    manifest::valid_marketplace_path,
    marketplace::folder::plugin_subdir,
    names::validate_package_name,
    output::diagnostic::Diagnostic,
    registry::{PackageKey, github_source_owner},
    source::SourceId,
};

#[derive(Debug)]
pub enum LockError {
    Invalid(String),
    InvalidWithHelp { reason: String, help: String },
    NewerVersion(i64),
}

impl LockError {
    pub(super) fn invalid_with_help(reason: impl Into<String>, help: impl Into<String>) -> Self {
        Self::InvalidWithHelp {
            reason: reason.into(),
            help: help.into(),
        }
    }

    fn from_toml(error: toml::de::Error, input: &str) -> Self {
        let mut message = error.message().replace(['\r', '\n'], " ");
        if let Some(span) = error.span() {
            let prefix = &input.as_bytes()[..span.start.min(input.len())];
            let mut lines = prefix.rsplit(|&byte| byte == b'\n');
            let preceding = lines.next().unwrap_or_default();
            let line = lines.count() + 1;
            let column = String::from_utf8_lossy(preceding).chars().count() + 1;
            message.push_str(&format!(" (line {line}, column {column})"));
        }
        Self::Invalid(message)
    }
}

impl fmt::Display for LockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(reason) | Self::InvalidWithHelp { reason, .. } => f.write_str(reason),
            Self::NewerVersion(found) => {
                write!(
                    f,
                    "lockfile format {found} is newer than supported format {VERSION}"
                )
            }
        }
    }
}

impl std::error::Error for LockError {}

impl From<LockError> for Diagnostic {
    fn from(error: LockError) -> Self {
        let (headline, help) = match &error {
            LockError::Invalid(_) => (
                "invalid ks.lock",
                "run `ks lock` to regenerate the lockfile",
            ),
            LockError::InvalidWithHelp { help, .. } => ("invalid ks.lock", help.as_str()),
            LockError::NewerVersion(_) => ("unsupported ks.lock format", "run `ks self update`"),
        };
        Self::new(headline, ExitCode::Failure)
            .cause(error.to_string())
            .help(help)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LockFile {
    version: u32,
    #[serde(default, rename = "marketplace")]
    marketplaces: Vec<LockedMarketplace>,
    #[serde(default, rename = "path-marketplace")]
    path_marketplaces: Vec<LockedPathMarketplace>,
    #[serde(default, rename = "package")]
    packages: Vec<LockedPackage>,
}

impl Lock {
    /// Read a supported lockfile and migrate it to the current format.
    pub fn parse(text: &str) -> Result<Self, LockError> {
        let toml_error = |error| LockError::from_toml(error, text);
        let table = DeTable::parse(text).map_err(toml_error)?;
        let version_value = table.get_ref().get("version").ok_or_else(|| {
            LockError::invalid_with_help(
                "missing the version field",
                format!("add `version = {VERSION}`"),
            )
        })?;
        let invalid_version = || LockError::Invalid("version must be a nonnegative integer".into());
        if !version_value.get_ref().is_integer() {
            return Err(invalid_version());
        }
        let version =
            i64::deserialize(ValueDeserializer::from(version_value.clone())).map_err(toml_error)?;
        if version < 0 {
            return Err(invalid_version());
        }
        if version > i64::from(VERSION) {
            return Err(LockError::NewerVersion(version));
        }

        let LockFile {
            version,
            marketplaces,
            path_marketplaces,
            packages,
        } = LockFile::deserialize(toml::de::Deserializer::from(table)).map_err(toml_error)?;
        let mut lock = Self {
            version,
            marketplaces,
            path_marketplaces,
            packages,
        };
        lock.validate()?;
        if lock.version < VERSION {
            migrate(&mut lock);
        }
        Ok(lock)
    }

    fn validate(&self) -> Result<(), LockError> {
        let mut urls = BTreeSet::new();
        for entry in &self.marketplaces {
            let url = MarketplaceUrl::parse(&entry.url)
                .map_err(|_| LockError::Invalid("invalid marketplace URL".into()))?;
            if url.key() != entry.url {
                return Err(LockError::Invalid(
                    "marketplace URL must use its canonical form".into(),
                ));
            }
            if !urls.insert(&entry.url) {
                return Err(LockError::Invalid(format!(
                    "duplicate marketplace URL {:?}",
                    entry.url
                )));
            }
        }
        let mut paths = BTreeSet::new();
        let mut folders = BTreeSet::new();
        for entry in &self.path_marketplaces {
            if !valid_marketplace_path(&entry.path) {
                return Err(LockError::Invalid("invalid marketplace folder path".into()));
            }
            if !paths.insert(&entry.path) {
                return Err(LockError::Invalid(format!(
                    "duplicate marketplace folder {:?}",
                    entry.path
                )));
            }
            folders.insert(
                SourceId::marketplace_path(&entry.path)
                    .map_err(|_| LockError::Invalid("invalid marketplace folder source".into()))?,
            );
        }
        let mut seen = BTreeSet::new();
        for pkg in &self.packages {
            if !validate_package_name(&pkg.name) {
                return Err(LockError::Invalid(format!(
                    "invalid package name {:?}",
                    pkg.name
                )));
            }
            if !seen.insert((&pkg.name, &pkg.source)) {
                return Err(LockError::Invalid(format!(
                    "duplicate package {:?} from {}",
                    pkg.name, pkg.source
                )));
            }
            validate_commit(pkg)?;
            validate_locator(pkg, &folders)?;
            validate_package_lists(pkg)?;
        }
        Ok(())
    }
}

fn validate_commit(pkg: &LockedPackage) -> Result<(), LockError> {
    let name = &pkg.name;
    let is_git = pkg.source.as_str().starts_with("git+");
    match (is_git, pkg.commit.as_deref()) {
        (false, None) => Ok(()),
        (false, Some(_)) => Err(LockError::invalid_with_help(
            format!("path package {name:?} must omit the commit"),
            "remove `commit` from path packages",
        )),
        (true, None) => Err(LockError::invalid_with_help(
            format!("Git package {name:?} requires a commit"),
            "run `ks lock` to resolve the Git commit",
        )),
        (true, Some(commit))
            if commit.len() != 40 || !commit.bytes().all(|byte| byte.is_ascii_hexdigit()) =>
        {
            Err(LockError::invalid_with_help(
                format!("package {name:?} commit must contain 40 hex digits"),
                "run `ks lock` to resolve the Git commit",
            ))
        }
        (true, Some(commit)) if commit.bytes().any(|byte| byte.is_ascii_uppercase()) => {
            Err(LockError::invalid_with_help(
                format!("package {name:?} commit must use lowercase hex digits"),
                "use lowercase hex digits in `commit`",
            ))
        }
        (true, Some(_)) => Ok(()),
    }
}

fn validate_package_lists(pkg: &LockedPackage) -> Result<(), LockError> {
    if pkg.without.iter().any(String::is_empty) {
        return Err(LockError::invalid_with_help(
            format!("package {:?} has an empty without entry", pkg.name),
            "remove empty strings from `without`",
        ));
    }
    for (field, duplicated) in [
        ("without", has_duplicates(pkg.without.iter())),
        (
            "agents",
            has_duplicates(pkg.agents.iter().map(|agent| agent.as_str())),
        ),
        (
            "dependencies",
            has_duplicates(pkg.dependencies.iter().map(|dep| (&dep.name, &dep.source))),
        ),
    ] {
        if duplicated {
            return Err(LockError::invalid_with_help(
                format!("package {:?} has a duplicate {field} entry", pkg.name),
                format!("remove duplicate entries from `{field}`"),
            ));
        }
    }
    if pkg.approvals.iter().any(|approval| approval.id.is_empty()) {
        return Err(LockError::invalid_with_help(
            format!("package {:?} has an empty approval ID", pkg.name),
            "use a nonempty `id` in each approval",
        ));
    }
    if has_duplicates(
        pkg.approvals
            .iter()
            .map(|approval| (approval.kind, &approval.id)),
    ) {
        return Err(LockError::invalid_with_help(
            format!("package {:?} has a duplicate approval", pkg.name),
            "keep one approval per kind and ID",
        ));
    }
    Ok(())
}

fn has_duplicates<T: Ord>(mut entries: impl Iterator<Item = T>) -> bool {
    let mut seen = BTreeSet::new();
    entries.any(|entry| !seen.insert(entry))
}

fn migrate(lock: &mut Lock) {
    if lock.version == 0 {
        for pkg in &mut lock.packages {
            pkg.agents.clear();
        }
        lock.version = 1;
    }
}

fn validate_locator(pkg: &LockedPackage, folders: &BTreeSet<SourceId>) -> Result<(), LockError> {
    let Some(via) = &pkg.via else {
        if let Some(path) = pkg.source.as_str().strip_prefix("path+")
            && SourceId::path(path).is_err()
        {
            return Err(LockError::Invalid(format!(
                "path package {:?} requires a folder marketplace locator",
                pkg.name
            )));
        }
        return Ok(());
    };
    let name = &pkg.name;
    if via.starts_with("path+") {
        let folder = via
            .parse::<SourceId>()
            .ok()
            .filter(|source| folders.contains(source));
        if folder.is_some_and(|folder| plugin_subdir(&folder, &pkg.source).is_some()) {
            return Ok(());
        }
        return Err(LockError::Invalid(format!(
            "package {name:?} must belong to the recorded folder marketplace"
        )));
    }
    let key = via
        .strip_prefix("registry:")
        .and_then(|path| path.parse::<PackageKey>().ok())
        .ok_or_else(|| {
            LockError::Invalid(format!(
                "package {name:?} via must have the form registry:<owner>/<name>",
            ))
        })?;
    if key.name != *name {
        return Err(LockError::Invalid(format!(
            "package {name:?} via name {:?} must match the package name",
            key.name
        )));
    }
    let owner = github_source_owner(&pkg.source).ok_or_else(|| {
        LockError::Invalid(format!(
            "package {name:?} via requires a github.com Git source"
        ))
    })?;
    if key.owner != owner {
        return Err(LockError::Invalid(format!(
            "package {name:?} via owner {:?} must match GitHub source owner {owner:?}",
            key.owner
        )));
    }
    Ok(())
}

pub(super) fn source_id<'de, D: Deserializer<'de>>(de: D) -> Result<SourceId, D::Error> {
    String::deserialize(de)?.parse().map_err(de::Error::custom)
}

pub(super) fn dependencies<'de, D: Deserializer<'de>>(de: D) -> Result<Vec<DepRef>, D::Error> {
    Vec::<String>::deserialize(de)?
        .into_iter()
        .map(|text| {
            let (name, source) = text.split_once(' ').ok_or_else(|| {
                de::Error::custom("expected a dependency reference as \"name source\"")
            })?;
            if !validate_package_name(name) {
                return Err(de::Error::custom(format!(
                    "invalid dependency name {name:?}"
                )));
            }
            let source = source.parse().map_err(de::Error::custom)?;
            Ok(DepRef {
                name: name.into(),
                source,
            })
        })
        .collect()
}
