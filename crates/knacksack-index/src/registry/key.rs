use std::{fmt, str::FromStr};

use serde::{Deserialize, Deserializer, de};

use super::RegistryError;
use crate::{names::validate_package_name, source::SourceId};

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, serde::Serialize)]
pub struct PackageKey {
    pub owner: String,
    pub name: String,
}

impl PackageKey {
    pub fn name_skeleton(&self) -> String {
        self.name.replace(['-', '_', '.'], "")
    }

    fn validate(owner: &str, name: &str) -> Result<(), RegistryError> {
        if owner.len() > 39
            || !owner.split('-').all(|segment| {
                !segment.is_empty()
                    && segment
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            })
        {
            return Err(RegistryError::invalid(format!(
                "invalid registry owner {owner:?}"
            )));
        }
        if !validate_package_name(name) {
            return Err(RegistryError::invalid(format!(
                "invalid registry package name {name:?}"
            )));
        }
        Ok(())
    }
}

impl fmt::Display for PackageKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.owner, self.name)
    }
}

impl FromStr for PackageKey {
    type Err = RegistryError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (owner, name) = text.split_once('/').ok_or_else(|| {
            RegistryError::invalid("expected a registry key in the form <owner>/<name>")
        })?;
        Self::validate(owner, name)?;
        Ok(Self {
            owner: owner.into(),
            name: name.into(),
        })
    }
}

impl<'de> Deserialize<'de> for PackageKey {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Fields {
            owner: String,
            name: String,
        }
        let Fields { owner, name } = Fields::deserialize(deserializer)?;
        Self::validate(&owner, &name).map_err(de::Error::custom)?;
        Ok(Self { owner, name })
    }
}

const GITHUB_SOURCE: &str = "git+https://github.com";

/// The registry format requires the canonical GitHub URL without an explicit port.
pub(super) fn registry_source_owner(source: &SourceId) -> Option<&str> {
    let path = source
        .as_str()
        .strip_prefix(GITHUB_SOURCE)?
        .strip_prefix('/')?;
    path.split_once('/').map(|(owner, _)| owner)
}

/// Read the owner of a canonical GitHub Git source, including sources with an explicit port.
pub fn github_source_owner(source: &SourceId) -> Option<&str> {
    let rest = source.as_str().strip_prefix(GITHUB_SOURCE)?;
    if !rest.starts_with(':') {
        return registry_source_owner(source);
    }
    let (_, path) = rest.split_once('/')?;
    path.split_once('/').map(|(owner, _)| owner)
}
