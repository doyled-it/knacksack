//! Serde types for the owned manifest tables.

use std::{collections::BTreeMap, fmt};

use knacksack_index::{Agent, ApprovalKind};
use semver::{Version, VersionReq};
use serde::{Deserialize, Deserializer, de};

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub package: Option<Package>,
    pub marketplace: Option<Marketplace>,
    /// Read from project and global manifests only. The resolver ignores this
    /// table in a package folder's `ks.toml` so dependencies cannot add trusted marketplaces.
    #[serde(default)]
    pub marketplaces: BTreeMap<String, MarketplaceLocation>,
    #[serde(default)]
    pub dependencies: BTreeMap<String, Dependency>,
    pub agents: Option<Vec<Agent>>,
    #[serde(default)]
    pub hooks: BTreeMap<String, Powers>,
    #[serde(default)]
    pub mcp: BTreeMap<String, Powers>,
    #[serde(default)]
    pub lsp: BTreeMap<String, Powers>,
    #[serde(default)]
    pub monitor: BTreeMap<String, Powers>,
    #[serde(default)]
    pub module: BTreeMap<String, Powers>,
    #[serde(default)]
    pub setting: BTreeMap<String, Powers>,
}

impl Manifest {
    pub(super) fn powers_section(kind: ApprovalKind) -> &'static str {
        match kind {
            ApprovalKind::Hook => "hooks",
            kind => kind.as_str(),
        }
    }

    pub fn powers_table(&self, kind: ApprovalKind) -> &BTreeMap<String, Powers> {
        match kind {
            ApprovalKind::Hook => &self.hooks,
            ApprovalKind::Mcp => &self.mcp,
            ApprovalKind::Lsp => &self.lsp,
            ApprovalKind::Monitor => &self.monitor,
            ApprovalKind::Module => &self.module,
            ApprovalKind::Setting => &self.setting,
        }
    }

    pub(crate) fn powers_tables(
        &self,
    ) -> impl Iterator<Item = (ApprovalKind, &'static str, &BTreeMap<String, Powers>)> {
        ApprovalKind::ALL
            .into_iter()
            .map(|kind| (kind, Self::powers_section(kind), self.powers_table(kind)))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MarketplaceLocation {
    Git(String),
    Url(String),
    Path(String),
}

impl<'de> Deserialize<'de> for MarketplaceLocation {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct LocationVisitor;

        impl<'de> de::Visitor<'de> for LocationVisitor {
            type Value = MarketplaceLocation;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a Git URL string or a table with a `url` or `path` key")
            }

            fn visit_str<E: de::Error>(self, git: &str) -> Result<Self::Value, E> {
                Ok(MarketplaceLocation::Git(git.to_owned()))
            }

            fn visit_map<A: de::MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Location {
                    url: Option<String>,
                    path: Option<String>,
                }

                let entry = Location::deserialize(de::value::MapAccessDeserializer::new(map))?;
                match (entry.url, entry.path) {
                    (Some(url), None) => Ok(MarketplaceLocation::Url(url)),
                    (None, Some(path)) => Ok(MarketplaceLocation::Path(path)),
                    _ => Err(de::Error::custom("use exactly one of `url` and `path`")),
                }
            }
        }

        deserializer.deserialize_any(LocationVisitor)
    }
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

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MarketplacePlugin {
    Local { path: String },
    Remote(MarketplaceRemote),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MarketplaceRemote {
    pub name: String,
    pub git: String,
    pub subdir: Option<String>,
    pub rev: Option<String>,
    pub tag: Option<String>,
    pub description: Option<String>,
    pub unpinned: bool,
}

impl<'de> Deserialize<'de> for MarketplacePlugin {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Entry {
            path: Option<String>,
            name: Option<String>,
            git: Option<String>,
            subdir: Option<String>,
            rev: Option<String>,
            tag: Option<String>,
            description: Option<String>,
            unpinned: Option<bool>,
        }

        let entry = Entry::deserialize(deserializer)?;
        match (entry.path, entry.git) {
            (Some(path), None) => {
                if entry.name.is_some()
                    || entry.subdir.is_some()
                    || entry.rev.is_some()
                    || entry.tag.is_some()
                    || entry.description.is_some()
                    || entry.unpinned.is_some()
                {
                    return Err(de::Error::custom(
                        "local marketplace entries only accept `path`; other fields require a remote entry with `git`",
                    ));
                }
                Ok(Self::Local { path })
            }
            (None, Some(git)) => Ok(Self::Remote(MarketplaceRemote {
                name: entry.name.ok_or_else(|| de::Error::missing_field("name"))?,
                git,
                subdir: entry.subdir,
                rev: entry.rev,
                tag: entry.tag,
                description: entry.description,
                unpinned: entry.unpinned.unwrap_or_default(),
            })),
            _ => Err(de::Error::custom(
                "a marketplace plugin entry requires exactly one of `path` and `git`",
            )),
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
    /// A registry package in `owner/name` form, with the same name as the dependency.
    pub registry: Option<String>,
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

impl Powers {
    /// The canonical table the registry index records: sorted, without duplicates.
    pub fn table(&self) -> knacksack_index::powers::PowerTable {
        knacksack_index::powers::PowerTable::canonical(
            &self.fs.read,
            &self.fs.write,
            &self.net,
            &self.env,
            &self.exec,
        )
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct FsPowers {
    pub read: Vec<String>,
    pub write: Vec<String>,
}
