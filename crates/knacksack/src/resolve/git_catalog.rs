//! Resolve Git refs and dependencies from cached commits.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
    thread,
};

use semver::VersionReq;

use super::{
    catalog::{Catalog, CatalogError},
    directory::MarketplaceDirectory,
    model::{Candidate, Candidates, Edge, Origin, Pin, SourceRef},
    version::{CommitId, V, parse_tag},
};
use crate::{
    git::{CacheRepo, Commit, FetchUrl, Git, RefSpec, TagRef},
    marketplace::{Marketplace, MarketplacePlugin, Pin as MarketplacePin, PluginEntry},
    output::diagnostic::Diagnostic,
    source::SourceId,
};

mod dependencies;

#[cfg(test)]
mod tests;

type Discovered<T> = Result<T, CatalogError>;
type CommitKey = (SourceId, CommitId);
type ManifestKey = (SourceId, CommitId, Option<String>);

pub struct GitCatalog {
    cache_dir: PathBuf,
    git: Git,
    directory: Box<dyn MarketplaceDirectory>,
    names: Mutex<BTreeMap<SourceId, String>>,
    tags: Memo<SourceId, Discovered<Arc<[TagRef]>>>,
    heads: Memo<(SourceId, String), Discovered<Commit>>,
    marketplaces: Memo<SourceId, Discovered<Arc<Marketplace>>>,
    commits: Memo<CommitKey, Discovered<()>>,
    manifests: Memo<ManifestKey, Discovered<Vec<Edge>>>,
}

impl GitCatalog {
    pub fn new(cache_dir: PathBuf, git: Git, directory: Box<dyn MarketplaceDirectory>) -> Self {
        Self {
            cache_dir,
            git,
            directory,
            names: Mutex::default(),
            tags: Memo::default(),
            heads: Memo::default(),
            marketplaces: Memo::default(),
            commits: Memo::default(),
            manifests: Memo::default(),
        }
    }

    pub fn register_name(&self, source: &SourceId, name: &str) {
        self.names
            .lock()
            .expect("package name memo was interrupted")
            .entry(source.clone())
            .or_insert_with(|| name.to_owned());
    }

    /// Warm tag discovery for the distinct Git repositories.
    pub fn warm(&self, sources: &[SourceRef]) {
        let mut repos = BTreeMap::new();
        for source in sources {
            if let Ok(fetch) = git_transport(source) {
                repos.entry(source.id.repo()).or_insert(fetch);
            }
        }
        if repos.is_empty() {
            return;
        }
        let repos = repos.into_iter().collect::<Vec<_>>();
        let chunk_size = repos.len().div_ceil(8);
        let tags = &self.tags;
        let cache_dir = &self.cache_dir;
        let git = &self.git;
        thread::scope(|scope| {
            for chunk in repos.chunks(chunk_size) {
                scope.spawn(move || {
                    for (identity, fetch) in chunk {
                        let _ = list_tags(tags, cache_dir, git, identity, fetch);
                    }
                });
            }
        });
    }

    pub fn edge_for_marketplace(
        &self,
        marketplace: &str,
        name: &str,
        req: VersionReq,
        via: Option<&SourceRef>,
    ) -> Discovered<Edge> {
        let (key, listing) = self.marketplace(marketplace, via)?;
        let plugin = find_plugin(&listing, &key, name)?;
        let source = self.plugin_source(&key, plugin);
        let pin = match &plugin.pin {
            MarketplacePin::None => None,
            MarketplacePin::Rev(commit) => Some(Pin::Rev(CommitId::from(commit))),
            MarketplacePin::Branch(branch) => Some(Pin::Branch(branch.clone())),
            MarketplacePin::Tag(tag) => Some(Pin::Tag(tag.clone())),
            MarketplacePin::Ref(reference) => {
                let tags = self.tags(&plugin.repo, &plugin.fetch)?;
                Some(if tags.iter().any(|tag| &tag.name == reference) {
                    Pin::Tag(reference.clone())
                } else {
                    Pin::Branch(reference.clone())
                })
            }
        };
        Ok(Edge {
            name: name.to_owned(),
            req,
            source,
            pin,
            without: Vec::new(),
            agents: Vec::new(),
        })
    }

    fn plugin_source(&self, key: &SourceId, plugin: &MarketplacePlugin) -> SourceRef {
        self.register_name(&plugin.source, &plugin.name);
        SourceRef {
            id: plugin.source.clone(),
            fetch: Some(plugin.fetch.clone()),
            via_marketplace: Some(key.to_string()),
            registry: None,
        }
    }

    fn repo(&self, identity: &SourceId) -> CacheRepo {
        CacheRepo::new(&self.cache_dir, identity, self.git.clone())
    }

    fn tags(&self, identity: &SourceId, fetch: &FetchUrl) -> Discovered<Arc<[TagRef]>> {
        list_tags(&self.tags, &self.cache_dir, &self.git, identity, fetch)
    }

    fn head(
        &self,
        identity: &SourceId,
        fetch: &FetchUrl,
        reference: RefSpec,
    ) -> Discovered<Commit> {
        let reference_key = match &reference {
            RefSpec::DefaultBranch => "HEAD".to_owned(),
            RefSpec::Branch(branch) => format!("refs/heads/{branch}"),
            RefSpec::Tag(tag) => format!("refs/tags/{tag}"),
            RefSpec::Rev(rev) => rev.clone(),
        };
        self.heads
            .get_or_init((identity.clone(), reference_key), || {
                self.repo(identity)
                    .head_of(fetch, reference)
                    .map_err(|error| source_error(identity, error.into()))
            })
    }

    fn ensure_commit(
        &self,
        identity: &SourceId,
        fetch: &FetchUrl,
        commit: &Commit,
    ) -> Discovered<()> {
        self.commits
            .get_or_init((identity.clone(), CommitId::from(commit)), || {
                self.repo(identity)
                    .ensure_commit(fetch, commit)
                    .map_err(|error| candidate_error(identity, diagnostic_text(&error.into())))
            })
    }

    fn marketplace(
        &self,
        key: &str,
        via: Option<&SourceRef>,
    ) -> Discovered<(SourceId, Arc<Marketplace>)> {
        let hit = self.directory.resolve(key, via).map_err(|error| {
            let source = via.map_or_else(
                || SourceId::path(".").expect("valid root path"),
                |parent| parent.id.clone(),
            );
            candidate_error(&source, diagnostic_text(&error.into()))
        })?;
        let listing = self.marketplaces.get_or_init(hit.identity.clone(), || {
            let commit = self.head(&hit.identity, &hit.fetch, RefSpec::DefaultBranch)?;
            self.ensure_commit(&hit.identity, &hit.fetch, &commit)?;
            Marketplace::read(
                &self.repo(&hit.identity),
                &commit,
                &hit.identity,
                &hit.fetch,
            )
            .map(Arc::new)
            .map_err(|error| candidate_error(&hit.identity, diagnostic_text(&error.into())))
        })?;
        Ok((hit.identity, listing))
    }
}

impl Catalog for GitCatalog {
    fn candidates(&self, src: &SourceRef) -> Discovered<Candidates> {
        let fetch = git_transport(src)?;
        let identity = src.id.repo();
        let tags = self.tags(&identity, fetch)?;
        let package_name = src.id.subdir().and_then(|_| {
            self.names
                .lock()
                .expect("package name memo was interrupted")
                .get(&src.id)
                .cloned()
        });
        let collect = |name: Option<&str>| {
            let prefix = name.map(|name| format!("{name}--v"));
            tags.iter()
                .filter(|tag| {
                    prefix
                        .as_ref()
                        .is_none_or(|prefix| tag.name.starts_with(prefix))
                })
                .filter_map(|tag| {
                    let version = parse_tag(&tag.name, name)?;
                    Some(Candidate {
                        v: V::Tagged(version),
                        commit: CommitId::from(&tag.commit),
                        origin: Origin::Tag(tag.name.clone()),
                    })
                })
                .collect::<Vec<_>>()
        };
        let tagged = package_name
            .as_deref()
            .map(|name| collect(Some(name)))
            .filter(|tags| !tags.is_empty())
            .unwrap_or_else(|| collect(None));
        let default = if tagged.is_empty() {
            let commit = self.head(&identity, fetch, RefSpec::DefaultBranch)?;
            let commit = CommitId::from(&commit);
            Some(Candidate {
                v: V::Fixed(commit.clone()),
                commit,
                origin: Origin::Default,
            })
        } else {
            None
        };
        Ok(Candidates { tagged, default })
    }

    fn resolve_pin(&self, src: &SourceRef, pin: &Pin) -> Discovered<CommitId> {
        let fetch = git_transport(src)?;
        let reference = match pin {
            Pin::Rev(commit) => return Ok(commit.clone()),
            Pin::Branch(branch) => RefSpec::Branch(branch.clone()),
            Pin::Tag(tag) => RefSpec::Tag(tag.clone()),
        };
        self.head(&src.id.repo(), fetch, reference)
            .map(|commit| CommitId::from(&commit))
    }

    fn dependencies(&self, src: &SourceRef, candidate: &Candidate) -> Discovered<Vec<Edge>> {
        let fetch = git_transport(src)?;
        let key = (
            src.id.clone(),
            candidate.commit.clone(),
            src.via_marketplace.clone(),
        );
        self.manifests.get_or_init(key, || {
            let identity = src.id.repo();
            let commit = candidate_commit(candidate)
                .map_err(|error| candidate_error(&src.id, diagnostic_text(&error.into())))?;
            self.ensure_commit(&identity, fetch, &commit)?;
            self.read_dependencies(src, &self.repo(&identity), &commit)
        })
    }

    fn lookup(
        &self,
        marketplace: &str,
        name: &str,
        via: Option<&SourceRef>,
    ) -> Discovered<SourceRef> {
        let (key, listing) = self.marketplace(marketplace, via)?;
        let plugin = find_plugin(&listing, &key, name)?;
        Ok(self.plugin_source(&key, plugin))
    }
}

fn git_transport(src: &SourceRef) -> Discovered<&FetchUrl> {
    src.fetch
        .as_ref()
        .filter(|_| src.registry.is_none() && src.id.as_str().starts_with("git+"))
        .ok_or_else(|| candidate_error(&src.id, "Git resolution requires a transport URL, and registry and path sources use a separate catalog"))
}

fn candidate_commit(candidate: &Candidate) -> Result<Commit, crate::git::GitError> {
    let commit = candidate.commit.as_str().parse::<Commit>()?;
    match &candidate.origin {
        Origin::Tag(tag) => commit.with_ref_hint(&format!("refs/tags/{tag}")),
        _ => Ok(commit),
    }
}

fn list_tags(
    tags: &Memo<SourceId, Discovered<Arc<[TagRef]>>>,
    cache_dir: &std::path::Path,
    git: &Git,
    identity: &SourceId,
    fetch: &FetchUrl,
) -> Discovered<Arc<[TagRef]>> {
    tags.get_or_init(identity.clone(), || {
        CacheRepo::new(cache_dir, identity, git.clone())
            .list_tags(fetch)
            .map(Arc::from)
            .map_err(|error| source_error(identity, error.into()))
    })
}

fn find_plugin<'a>(
    listing: &'a Marketplace,
    key: &SourceId,
    name: &str,
) -> Discovered<&'a MarketplacePlugin> {
    let missing = || candidate_error(key, format!("marketplace has no plugin named {name:?}"));
    let resolved = match listing.renames.get(name) {
        Some(Some(renamed)) => renamed,
        Some(None) => return Err(missing()),
        None => name,
    };
    for entry in &listing.plugins {
        match entry {
            PluginEntry::Supported(plugin) if plugin.name == resolved => return Ok(plugin),
            PluginEntry::Unsupported { name, reason, .. } if name == resolved => {
                return Err(candidate_error(key, diagnostic_text(reason)));
            }
            PluginEntry::Invalid {
                name: Some(name),
                diagnostic,
                ..
            } if name == resolved => {
                return Err(candidate_error(key, diagnostic_text(diagnostic)));
            }
            _ => {}
        }
    }
    Err(missing())
}

fn source_error(source: &SourceId, diagnostic: Diagnostic) -> CatalogError {
    CatalogError::Source {
        source: source.clone(),
        message: diagnostic_text(&diagnostic),
    }
}

fn candidate_error(source: &SourceId, message: impl Into<String>) -> CatalogError {
    CatalogError::Candidate {
        source: source.clone(),
        message: message.into(),
    }
}

fn diagnostic_text(diagnostic: &Diagnostic) -> String {
    let mut message = diagnostic.headline.clone();
    for cause in &diagnostic.causes {
        message.push_str("\n  cause: ");
        message.push_str(cause);
    }
    for help in &diagnostic.help {
        message.push_str("\n  help: ");
        message.push_str(help);
    }
    message
}

struct Memo<K, V>(Mutex<BTreeMap<K, Arc<OnceLock<V>>>>);

impl<K, V> Default for Memo<K, V> {
    fn default() -> Self {
        Self(Mutex::default())
    }
}

impl<K: Ord, V: Clone> Memo<K, V> {
    fn get_or_init(&self, key: K, init: impl FnOnce() -> V) -> V {
        let entry = self
            .0
            .lock()
            .expect("catalog memo was interrupted")
            .entry(key)
            .or_default()
            .clone();
        entry.get_or_init(init).clone()
    }
}
