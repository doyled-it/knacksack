use std::{collections::BTreeSet, fmt};

use serde::{Deserialize, Deserializer, de};

use super::{DepRef, Lock, LockedPackage, VERSION};
use crate::{ExitCode, output::diagnostic::Diagnostic, source::SourceId};

#[derive(Debug)]
pub enum LockError {
    Invalid(String),
    NewerVersion(i64),
}

impl fmt::Display for LockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(reason) => f.write_str(reason),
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

impl From<toml::de::Error> for LockError {
    fn from(error: toml::de::Error) -> Self {
        Self::Invalid(error.to_string())
    }
}

impl From<LockError> for Diagnostic {
    fn from(error: LockError) -> Self {
        let (headline, help) = match error {
            LockError::Invalid(_) => (
                "invalid ks.lock",
                "run `ks lock` to regenerate the lockfile",
            ),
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
    #[serde(default, rename = "package")]
    packages: Vec<LockedPackage>,
}

impl Lock {
    /// Read a supported lockfile and migrate it to the current format.
    pub fn parse(text: &str) -> Result<Self, LockError> {
        let table = text.parse::<toml::Table>()?;
        let version = table
            .get("version")
            .and_then(toml::Value::as_integer)
            .filter(|&version| version >= 0)
            .ok_or_else(|| LockError::Invalid("version must be a nonnegative integer".into()))?;
        if version > i64::from(VERSION) {
            return Err(LockError::NewerVersion(version));
        }

        let LockFile { version, packages } = table.try_into()?;
        let mut lock = Self { version, packages };
        lock.validate()?;
        if lock.version < VERSION {
            migrate(&mut lock);
        }
        Ok(lock)
    }

    fn validate(&self) -> Result<(), LockError> {
        let mut seen = BTreeSet::new();
        for pkg in &self.packages {
            if !valid_package_name(&pkg.name) {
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
            if pkg.commit.len() != 40 || !pkg.commit.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return Err(LockError::Invalid(format!(
                    "package {:?} commit must contain 40 hex digits",
                    pkg.name
                )));
            }
            if pkg.via.as_deref().is_some_and(|via| !valid_locator(via)) {
                return Err(LockError::Invalid(format!(
                    "package {:?} via must have the form registry:<owner>/<name>",
                    pkg.name
                )));
            }
        }
        Ok(())
    }
}

fn migrate(lock: &mut Lock) {
    if lock.version == 0 {
        for pkg in &mut lock.packages {
            pkg.agents.clear();
        }
        lock.version = 1;
    }
}

fn valid_package_name(name: &str) -> bool {
    let alphanumeric = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    let mut bytes = name.bytes();
    bytes.next().is_some_and(alphanumeric)
        && bytes.all(|byte| alphanumeric(byte) || matches!(byte, b'.' | b'_' | b'-'))
}

fn valid_locator(via: &str) -> bool {
    via.strip_prefix("registry:")
        .and_then(|path| path.split_once('/'))
        .is_some_and(|(owner, name)| !owner.is_empty() && !name.is_empty() && !name.contains('/'))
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
            if !valid_package_name(name) {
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
