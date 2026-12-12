//! Resolve Git refs and dependencies from cached commits.
//!
//! Read each marketplace at its current default branch HEAD once per run.
//! Marketplace entry dependencies of an older candidate can therefore change
//! across resolutions of the same package commit. Sync uses the lock and never
//! rereads the marketplace.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
    thread,
};

use semver::VersionReq;

use super::{
    catalog::{Catalog, CatalogError, diagnostic_text},
    directory::{DirectoryOrigin, MarketplaceDirectory},
    model::{Candidate, Candidates, Edge, Origin, Pin, SourceRef},
    version::{CommitId, V, parse_tag},
};
use crate::{
    git::{CacheRepo, Commit, FetchUrl, Git, RefSpec, TagRef},
    marketplace::{Marketplace, MarketplacePlugin, Pin as MarketplacePin, PluginEntry},
    output::diagnostic::Diagnostic,
    source::{SourceId, public_url},
};

mod dependencies;

#[cfg(test)]
mod tests;

type Discovered<T> = Result<T, CatalogError>;
type CommitKey = (SourceId, CommitId);
type ManifestKey = (SourceId, CommitId, Option<String>);

struct Listing {
    fetch: FetchUrl,
    commit: CommitId,
    marketplace: Marketplace,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct CatalogWarning {
    pub source: SourceId,
    pub message: String,
}

impl std::fmt::Display for CatalogWarning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.source, self.message)
    }
}

#[derive(Default)]
struct Observations {
    warnings: BTreeSet<CatalogWarning>,
    notes: BTreeSet<String>,
    origins: BTreeMap<String, DirectoryOrigin>,
}

pub struct GitCatalog {
    cache_dir: PathBuf,
    git: Git,
    directory: Box<dyn MarketplaceDirectory>,
    names: Mutex<BTreeMap<SourceId, String>>,
    tags: Memo<SourceId, Discovered<Arc<[TagRef]>>>,
    heads: Memo<(SourceId, String), Discovered<Commit>>,
    marketplaces: Memo<SourceId, Discovered<Arc<Listing>>>,
    commits: Memo<CommitKey, Discovered<()>>,
    manifests: Memo<ManifestKey, Discovered<Vec<Edge>>>,
    observations: Mutex<Observations>,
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
            observations: Mutex::default(),
        }
    }

    pub fn take_warnings(&self) -> Vec<CatalogWarning> {
        std::mem::take(
            &mut self
                .observations
                .lock()
                .expect("catalog observations")
                .warnings,
        )
        .into_iter()
        .collect()
    }

    pub fn take_notes(&self) -> Vec<String> {
        std::mem::take(
            &mut self
                .observations
                .lock()
                .expect("catalog observations")
                .notes,
        )
        .into_iter()
        .collect()
    }

    /// Report the origin first used for each marketplace key, with credentials removed.
    pub fn marketplace_origins(&self) -> BTreeMap<String, DirectoryOrigin> {
        self.observations
            .lock()
            .expect("catalog observations")
            .origins
            .clone()
    }

    pub(super) fn warn(&self, source: &SourceId, message: String) {
        self.observations
            .lock()
            .expect("catalog observations")
            .warnings
            .insert(CatalogWarning {
                source: source.clone(),
                message,
            });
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
        let plugin = find_plugin(&listing.marketplace, &key, name)?;
        let source = self.plugin_source(&key, &listing.fetch, plugin);
        let pin = match &plugin.pin {
            _ if plugin.is_local => None,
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

    pub(super) fn marketplace_contains(&self, marketplace: &str, name: &str) -> Discovered<bool> {
        let (key, listing) = self.marketplace(marketplace, None)?;
        probe_plugin(&listing.marketplace, &key, name).map(|plugin| plugin.is_some())
    }

    fn plugin_source(
        &self,
        key: &SourceId,
        marketplace_fetch: &FetchUrl,
        plugin: &MarketplacePlugin,
    ) -> SourceRef {
        self.register_name(&plugin.source, &plugin.name);
        SourceRef {
            id: plugin.source.clone(),
            fetch: Some(plugin.fetch.clone()),
            via_marketplace: Some(key.to_string()),
            marketplace_fetch: Some(marketplace_fetch.clone()),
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
                    .map_err(|error| fetch_error(identity, error.into()))
            })
    }

    fn marketplace(
        &self,
        key: &str,
        via: Option<&SourceRef>,
    ) -> Discovered<(SourceId, Arc<Listing>)> {
        let hit = self.directory.resolve(key, via).map_err(|error| {
            let source = via.map_or_else(
                || SourceId::path(".").expect("valid root path"),
                |parent| parent.id.clone(),
            );
            candidate_error(&source, diagnostic_text(&error.into()))
        })?;
        {
            let mut observations = self.observations.lock().expect("catalog observations");
            if let std::collections::btree_map::Entry::Vacant(entry) =
                observations.origins.entry(public_url(key).into_owned())
            {
                entry.insert(hit.origin);
                if let Some(note) = hit.note {
                    observations.notes.insert(note.to_owned());
                }
            }
        }
        // Aliases share a listing and its transport. The first lookup chooses the
        // fetch URL, and later lookups never change the transport carried by edges.
        let listing = self.marketplaces.get_or_init(hit.identity.clone(), || {
            let repo = self.repo(&hit.identity);
            let commit = repo
                .head_of(&hit.fetch, RefSpec::DefaultBranch)
                .map_err(|error| source_error(&hit.identity, error.into()))?;
            repo.ensure_commit(&hit.fetch, &commit)
                .map_err(|error| fetch_error(&hit.identity, error.into()))?;
            let marketplace = Marketplace::read(&repo, &commit, &hit.identity, &hit.fetch)
                .map_err(|error| candidate_error(&hit.identity, diagnostic_text(&error.into())))?;
            Ok(Arc::new(Listing {
                fetch: hit.fetch,
                commit: CommitId::from(&commit),
                marketplace,
            }))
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
        let tagged = self.tagged_candidates(src, &tags, package_name.as_deref());
        let default = if tagged.is_empty() {
            let commit = if src.via_marketplace.as_deref() == Some(identity.as_str()) {
                self.marketplace(identity.as_str(), Some(src))?
                    .1
                    .commit
                    .clone()
            } else {
                CommitId::from(&self.head(&identity, fetch, RefSpec::DefaultBranch)?)
            };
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
        let plugin = find_plugin(&listing.marketplace, &key, name)?;
        Ok(self.plugin_source(&key, &listing.fetch, plugin))
    }
}

impl GitCatalog {
    fn tagged_candidates(
        &self,
        src: &SourceRef,
        tags: &[TagRef],
        package_name: Option<&str>,
    ) -> Vec<Candidate> {
        let prefix = package_name.map(|name| format!("{name}--v"));
        let mut versions = tags
            .iter()
            .filter_map(|tag| {
                let scoped = prefix
                    .as_ref()
                    .is_some_and(|prefix| tag.name.starts_with(prefix));
                let name = package_name.filter(|_| scoped);
                let version = parse_tag(&tag.name, name)?;
                let v_prefixed = scoped || tag.name.starts_with('v');
                Some((version, !scoped, !v_prefixed, &tag.commit, &tag.name))
            })
            .collect::<Vec<_>>();
        // Prefer package tags first, then the v spelling, then the lowest commit.
        let has_scoped = versions.iter().any(|(_, unscoped, ..)| !unscoped);
        versions.sort_unstable_by(
            |(a, a_scope, a_spelling, a_commit, a_name),
             (b, b_scope, b_spelling, b_commit, b_name)| {
                (a, a_scope, a_spelling, a_commit.as_str(), a_name).cmp(&(
                    b,
                    b_scope,
                    b_spelling,
                    b_commit.as_str(),
                    b_name,
                ))
            },
        );
        let mut chosen = Vec::new();
        for group in versions.chunk_by(|a, b| a.0 == b.0) {
            let (version, unscoped, _, commit, name) = &group[0];
            if has_scoped && *unscoped {
                continue;
            }
            for (_, _, _, _, dropped) in &group[1..] {
                self.warn(
                    &src.id,
                    format!(
                        "ignored duplicate tag {dropped:?} for version {version}; using {name:?}"
                    ),
                );
            }
            chosen.push(Candidate {
                v: V::Tagged(version.clone()),
                commit: CommitId::from(*commit),
                origin: Origin::Tag((*name).clone()),
            });
        }
        chosen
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
    probe_plugin(listing, key, name)?
        .ok_or_else(|| candidate_error(key, format!("marketplace has no plugin named {name:?}")))
}

fn probe_plugin<'a>(
    listing: &'a Marketplace,
    key: &SourceId,
    name: &str,
) -> Discovered<Option<&'a MarketplacePlugin>> {
    let resolved = match listing.renames.get(name) {
        Some(Some(renamed)) => renamed,
        Some(None) => return Ok(None),
        None => name,
    };
    for entry in &listing.plugins {
        match entry {
            PluginEntry::Supported(plugin) if plugin.name == resolved => return Ok(Some(plugin)),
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
    if name != resolved {
        return Err(candidate_error(
            key,
            format!(
                "marketplace has no plugin named {resolved:?} (renamed from {} to {})",
                name.escape_debug(),
                resolved.escape_debug()
            ),
        ));
    }
    Ok(None)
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
        retryable: false,
    }
}

fn fetch_error(source: &SourceId, diagnostic: Diagnostic) -> CatalogError {
    CatalogError::Candidate {
        source: source.clone(),
        message: diagnostic_text(&diagnostic),
        retryable: true,
    }
}

pub(super) fn check_edge_count(source: &SourceId, count: usize) -> Discovered<()> {
    const MAX_EDGES: usize = 256;
    if count > MAX_EDGES {
        return Err(candidate_error(
            source,
            format!(
                "a candidate can declare at most {MAX_EDGES} dependencies. Split the package into smaller packages."
            ),
        ));
    }
    Ok(())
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
