//! Serde types for the owned manifest tables.

use std::collections::BTreeMap;

use semver::{Version, VersionReq};
use serde::{Deserialize, Deserializer, de};

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub package: Option<Package>,
    #[serde(default)]
    pub dependencies: BTreeMap<String, Dependency>,
    pub agents: Option<Vec<Agent>>,
    #[serde(default)]
    pub hooks: BTreeMap<String, Powers>,
    #[serde(default)]
    pub mcp: BTreeMap<String, Powers>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Agent {
    Claude,
    Codex,
}

impl Agent {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Package {
    pub name: String,
    pub version: Version,
    pub description: Option<String>,
    pub license: Option<String>,
    pub agents: Option<Vec<Agent>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Dependency {
    Version(VersionReq),
    Table(Box<DependencySpec>),
}

impl<'de> Deserialize<'de> for Dependency {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match toml::Value::deserialize(deserializer)? {
            toml::Value::String(version) => version
                .parse()
                .map(Self::Version)
                .map_err(de::Error::custom),
            table @ toml::Value::Table(_) => table
                .try_into::<Box<DependencySpec>>()
                .map(Self::Table)
                .map_err(de::Error::custom),
            _ => Err(de::Error::custom(
                "expected a version string or a dependency table",
            )),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct DependencySpec {
    pub version: Option<VersionReq>,
    pub git: Option<String>,
    pub subdir: Option<String>,
    pub marketplace: Option<String>,
    pub path: Option<String>,
    pub rev: Option<String>,
    pub branch: Option<String>,
    pub tag: Option<String>,
    #[serde(default)]
    pub without: Vec<String>,
    #[serde(default)]
    pub agents: Vec<Agent>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Powers {
    pub fs: FsPowers,
    pub net: Vec<String>,
    pub env: Vec<String>,
    pub exec: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct FsPowers {
    pub read: Vec<String>,
    pub write: Vec<String>,
}
