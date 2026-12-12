//! Resolve marketplace names and URLs to repository roots.

use std::{collections::BTreeMap, fmt};

use super::model::SourceRef;
use crate::{
    ExitCode,
    git::FetchUrl,
    names::validate_package_name,
    output::diagnostic::Diagnostic,
    source::{SourceId, public_url},
};

pub(super) const BUILT_IN_NAME: &str = "claude-plugins-official";
pub(super) const BUILT_IN_URL: &str = "https://github.com/anthropics/claude-plugins-official";

pub trait MarketplaceDirectory {
    fn resolve(&self, key: &str, via: Option<&SourceRef>) -> Result<DirectoryHit, DirectoryError>;
}

pub struct DirectoryHit {
    pub identity: SourceId,
    pub fetch: FetchUrl,
    pub origin: DirectoryOrigin,
    pub note: Option<&'static str>,
}

impl fmt::Debug for DirectoryHit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DirectoryHit")
            .field("identity", &self.identity)
            .field("origin", &self.origin)
            .field("note", &self.note)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DirectoryOrigin {
    ViaParent,
    Url,
    Root,
    BuiltIn,
}

#[derive(Default)]
pub struct StaticDirectory {
    pub root: BTreeMap<String, (SourceId, FetchUrl)>,
}

impl MarketplaceDirectory for StaticDirectory {
    fn resolve(&self, key: &str, via: Option<&SourceRef>) -> Result<DirectoryHit, DirectoryError> {
        if let Some(parent) = via.filter(|parent| parent.via_marketplace.as_deref() == Some(key))
            && let Ok(identity) = key.parse::<SourceId>()
            && identity.as_str().starts_with("git+")
            && identity.subdir().is_none()
        {
            let root_fetch = self
                .root
                .values()
                .find_map(|(root, fetch)| (root == &identity).then_some(fetch));
            let parent_fetch = parent
                .fetch
                .as_ref()
                .filter(|_| parent.id.repo() == identity);
            let fetch = parent_fetch.or(root_fetch);
            let fetch = parent.marketplace_fetch.as_ref().or(fetch).cloned();
            if let Some(fetch) = fetch {
                return Ok(DirectoryHit {
                    identity,
                    fetch,
                    origin: DirectoryOrigin::ViaParent,
                    note: None,
                });
            }
            return Err(DirectoryError::unknown(key));
        }

        if let Some(hit) = url_hit(key, DirectoryOrigin::Url) {
            return Ok(hit);
        }
        if let Some((identity, fetch)) = self.root.get(key) {
            return Ok(DirectoryHit {
                identity: identity.clone(),
                fetch: fetch.clone(),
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

fn url_hit(key: &str, origin: DirectoryOrigin) -> Option<DirectoryHit> {
    let url = key.strip_prefix("git+").unwrap_or(key);
    let fetch = FetchUrl::parse(url).ok()?;
    let identity = SourceId::parse_git_transport(url).ok()?;
    Some(DirectoryHit {
        identity,
        fetch,
        origin,
        note: None,
    })
}

#[derive(Debug)]
pub struct DirectoryError {
    key: String,
}

impl DirectoryError {
    pub fn unknown(key: &str) -> Self {
        Self {
            key: public_url(key).into_owned(),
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
