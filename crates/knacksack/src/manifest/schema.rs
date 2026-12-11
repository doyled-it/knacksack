//! Serde types for the owned manifest tables.

use std::{collections::BTreeMap, fmt};

use semver::{Version, VersionReq};
use serde::{Deserialize, Deserializer, de};

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub package: Option<Package>,
    pub marketplace: Option<Marketplace>,
    #[serde(default)]
    pub dependencies: BTreeMap<String, Dependency>,
    pub agents: Option<Vec<Agent>>,
    #[serde(default)]
    pub hooks: BTreeMap<String, Powers>,
    #[serde(default)]
    pub mcp: BTreeMap<String, Powers>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Marketplace {
    pub name: String,
    pub owner: String,
    pub description: Option<String>,
    #[serde(default)]
    pub plugin: Vec<MarketplacePlugin>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MarketplacePlugin {
    pub path: String,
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
        deserializer.deserialize_any(DependencyVisitor)
    }
}

struct DependencyVisitor;

impl<'de> de::Visitor<'de> for DependencyVisitor {
    type Value = Dependency;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a version requirement string or a dependency table")
    }

    fn visit_str<E: de::Error>(self, version: &str) -> Result<Self::Value, E> {
        version.parse().map(Dependency::Version).map_err(E::custom)
    }

    fn visit_map<A: de::MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
        Box::<DependencySpec>::deserialize(de::value::MapAccessDeserializer::new(map))
            .map(Dependency::Table)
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
