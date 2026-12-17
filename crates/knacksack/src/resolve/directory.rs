//! Resolve marketplace names and URLs to repository roots or HTTPS manifests.

use std::{collections::BTreeMap, fmt};

use super::model::SourceRef;
use crate::{
    ExitCode,
    git::FetchUrl,
    https_marketplace::MarketplaceUrl,
    manifest::MarketplaceLocation,
    names::validate_package_name,
    output::diagnostic::Diagnostic,
    source::{SourceId, public_url},
};

pub(crate) const BUILT_IN_NAME: &str = "claude-plugins-official";
pub(crate) const BUILT_IN_URL: &str = "https://github.com/anthropics/claude-plugins-official";

pub trait MarketplaceDirectory {
    fn resolve(&self, key: &str, via: Option<&SourceRef>) -> Result<DirectoryHit, DirectoryError>;
}

pub struct DirectoryHit {
    pub kind: HitKind,
    pub origin: DirectoryOrigin,
    pub note: Option<&'static str>,
}

pub enum HitKind {
    Git { identity: SourceId, fetch: FetchUrl },
    Https { url: MarketplaceUrl },
    Path { path: String, identity: SourceId },
}

impl fmt::Debug for DirectoryHit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let key = match &self.kind {
            HitKind::Git { identity, .. } => identity.as_str(),
            HitKind::Https { url } => url.key(),
            HitKind::Path { identity, .. } => identity.as_str(),
        };
        f.debug_struct("DirectoryHit")
            .field("key", &key)
            .field("origin", &self.origin)
            .field("note", &self.note)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DirectoryOrigin {
    ViaParent,
    Url,
    Https,
    Root,
    BuiltIn,
}

#[derive(Default)]
pub struct StaticDirectory {
    root: BTreeMap<String, MarketplaceLocation>,
    #[cfg(test)]
    pub fixtures: BTreeMap<String, (SourceId, FetchUrl)>,
}

impl From<&BTreeMap<String, MarketplaceLocation>> for StaticDirectory {
    fn from(locations: &BTreeMap<String, MarketplaceLocation>) -> Self {
        Self {
            root: locations.clone(),
            #[cfg(test)]
            fixtures: BTreeMap::new(),
        }
    }
}

impl StaticDirectory {
    #[cfg(test)]
    pub(crate) fn with_fixtures(fixtures: BTreeMap<String, (SourceId, FetchUrl)>) -> Self {
        Self {
            fixtures,
            ..Self::default()
        }
    }

    fn root_kind(&self, name: &str) -> Option<HitKind> {
        #[cfg(test)]
        if let Some((identity, fetch)) = self.fixtures.get(name) {
            return Some(HitKind::Git {
                identity: identity.clone(),
                fetch: fetch.clone(),
            });
        }
        match self.root.get(name)? {
            MarketplaceLocation::Git(git) => git_kind(git),
            MarketplaceLocation::Url(url) => Some(HitKind::Https {
                url: MarketplaceUrl::parse(url).ok()?,
            }),
            MarketplaceLocation::Path(path) => folder_kind(path),
        }
    }

    fn root_git_fetch(&self, identity: &SourceId) -> Option<FetchUrl> {
        #[cfg(test)]
        if let Some((_, fetch)) = self.fixtures.values().find(|(root, _)| root == identity) {
            return Some(fetch.clone());
        }
        self.root.values().find_map(|location| {
            let MarketplaceLocation::Git(git) = location else {
                return None;
            };
            let HitKind::Git {
                identity: root,
                fetch,
            } = git_kind(git)?
            else {
                return None;
            };
            (root == *identity).then_some(fetch)
        })
    }

    fn declares_url(&self, url: &MarketplaceUrl) -> bool {
        self.root.values().any(|location| {
            matches!(location, MarketplaceLocation::Url(root) if MarketplaceUrl::parse(root).is_ok_and(|root| root == *url))
        })
    }
}

impl MarketplaceDirectory for StaticDirectory {
    fn resolve(&self, key: &str, via: Option<&SourceRef>) -> Result<DirectoryHit, DirectoryError> {
        if let Some(parent) = via.filter(|parent| parent.via_marketplace.as_deref() == Some(key))
            && let Ok(identity) = key.parse::<SourceId>()
            && identity.as_str().starts_with("git+")
            && identity.subdir().is_none()
        {
            let parent_fetch = parent
                .fetch
                .as_ref()
                .filter(|_| parent.id.repo() == identity);
            let fetch = parent
                .marketplace_fetch
                .as_ref()
                .or(parent_fetch)
                .cloned()
                .or_else(|| self.root_git_fetch(&identity));
            if let Some(fetch) = fetch {
                return Ok(DirectoryHit {
                    kind: HitKind::Git { identity, fetch },
                    origin: DirectoryOrigin::ViaParent,
                    note: None,
                });
            }
            return Err(DirectoryError::unknown(key));
        }

        if let Ok(url) = MarketplaceUrl::parse(key)
            && self.declares_url(&url)
        {
            let via_parent =
                via.is_some_and(|parent| parent.via_marketplace.as_deref() == Some(url.key()));
            return Ok(DirectoryHit {
                kind: HitKind::Https { url },
                origin: if via_parent {
                    DirectoryOrigin::ViaParent
                } else {
                    DirectoryOrigin::Https
                },
                note: None,
            });
        }
        if via.is_some_and(|parent| parent.via_marketplace.as_deref() == Some(key))
            && key.starts_with("path+")
            && let Some(kind) = self.root.values().find_map(|location| {
                let MarketplaceLocation::Path(path) = location else {
                    return None;
                };
                let HitKind::Path { identity, .. } = folder_kind(path)? else {
                    return None;
                };
                (identity.as_str() == key).then(|| HitKind::Path {
                    path: path.clone(),
                    identity,
                })
            })
        {
            return Ok(DirectoryHit {
                kind,
                origin: DirectoryOrigin::ViaParent,
                note: None,
            });
        }
        if let Some(hit) = url_hit(key, DirectoryOrigin::Url) {
            return Ok(hit);
        }
        if let Some(kind) = self.root_kind(key) {
            if via.is_some() && matches!(kind, HitKind::Path { .. }) {
                return Err(DirectoryError {
                    folder_alias: true,
                    ..DirectoryError::unknown(key)
                });
            }
            return Ok(DirectoryHit {
                kind,
                origin: DirectoryOrigin::Root,
                note: (key == BUILT_IN_NAME)
                    .then_some("root table shadows the built-in `claude-plugins-official`"),
            });
        }
        if key == BUILT_IN_NAME
            && let Some(hit) = url_hit(BUILT_IN_URL, DirectoryOrigin::BuiltIn)
        {
            return Ok(hit);
        }
        Err(DirectoryError::unknown(key))
    }
}

fn folder_kind(path: &str) -> Option<HitKind> {
    Some(HitKind::Path {
        path: path.to_owned(),
        identity: SourceId::marketplace_path(path).ok()?,
    })
}

fn url_hit(key: &str, origin: DirectoryOrigin) -> Option<DirectoryHit> {
    let url = key.strip_prefix("git+").unwrap_or(key);
    Some(DirectoryHit {
        kind: git_kind(url)?,
        origin,
        note: None,
    })
}

fn git_kind(url: &str) -> Option<HitKind> {
    Some(HitKind::Git {
        identity: SourceId::parse_git_transport(url).ok()?,
        fetch: FetchUrl::parse(url).ok()?,
    })
}

#[derive(Debug)]
pub struct DirectoryError {
    key: String,
    pub(super) folder_alias: bool,
}

impl DirectoryError {
    pub fn unknown(key: &str) -> Self {
        Self {
            key: public_url(key).into_owned(),
            folder_alias: false,
        }
    }
}

impl fmt::Display for DirectoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown marketplace {:?}", self.key)
    }
}

impl std::error::Error for DirectoryError {}

impl From<DirectoryError> for Diagnostic {
    fn from(error: DirectoryError) -> Self {
        if error.folder_alias {
            return Self::new(error.to_string(), ExitCode::Failure)
                .cause("folder marketplace aliases are only available in the root manifest");
        }
        let example_key = if validate_package_name(&error.key) {
            &error.key
        } else {
            "example"
        };
        Self::new(error.to_string(), ExitCode::Failure)
            .help("add it under [marketplaces] in your ks.toml")
            .help(format!("{example_key} = \"https://host/owner/repo\""))
    }
}
