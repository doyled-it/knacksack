//! Resolve Git refs and dependencies from cached commits.
//!
//! Read each marketplace at its current default branch HEAD once per run.
//! Marketplace entry dependencies of an older candidate can therefore change
//! across resolutions of the same package commit. Sync uses the lock and never
//! rereads the marketplace.

use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
    thread,
};

use semver::VersionReq;
use serde::Serialize;

use super::{
    catalog::{Catalog, CatalogError, FOLDER_ENTRY_CAUSE, diagnostic_text},
    directory::{DirectoryHit, DirectoryOrigin, HitKind, MarketplaceDirectory},
    model::{Candidate, Candidates, Edge, Origin, Pin, SourceRef},
    version::{CommitId, V, parse_tag},
};
use crate::{
    git::{CacheRepo, Commit, FetchUrl, Git, RefSpec, TagRef},
    https_marketplace::{
        ChangedBody, HttpsError, HttpsMarketplaceReader, MarketplaceUrl, Origin as ReadOrigin,
        PluginDiff, cache_changed_body, diff_plugins,
    },
    lock::LockedPathMarketplace,
    marketplace::{
        DeclaredDep, FolderPlugin, Marketplace, MarketplacePlugin, MarketplaceSource,
        Pin as MarketplacePin, PluginEntry, folder,
    },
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
    kind: ListingKind,
    marketplace: Marketplace,
}

#[derive(Default)]
pub(crate) struct GitMarketplaces(Mutex<BTreeMap<(SourceId, OsString), MarketplaceSlot>>);

type MarketplaceSlot = Arc<Mutex<Option<Arc<Listing>>>>;

impl GitMarketplaces {
    fn get_or_read(
        &self,
        key: (SourceId, OsString),
        read: impl FnOnce() -> Discovered<Arc<Listing>>,
    ) -> Discovered<Arc<Listing>> {
        let entry = self
            .0
            .lock()
            .expect("shared marketplace memo")
            .entry(key)
            .or_default()
            .clone();
        let mut listing = entry.lock().expect("shared marketplace listing");
        if let Some(listing) = &*listing {
            return Ok(Arc::clone(listing));
        }
        Ok(Arc::clone(listing.insert(read()?)))
    }
}

enum ListingKind {
    Git {
        identity: SourceId,
        fetch: FetchUrl,
        commit: CommitId,
    },
    Https {
        url: MarketplaceUrl,
    },
    Path {
        identity: SourceId,
        folder: String,
        file: &'static str,
    },
}

impl Listing {
    fn key(&self) -> &str {
        match &self.kind {
            ListingKind::Git { identity, .. } => identity.as_str(),
            ListingKind::Https { url } => url.key(),
            ListingKind::Path { identity, .. } => identity.as_str(),
        }
    }

    fn error(&self, message: impl Into<String>) -> CatalogError {
        match &self.kind {
            ListingKind::Git { identity, .. } => candidate_error(identity, message),
            ListingKind::Https { url } => https_error(url, message),
            ListingKind::Path { identity, .. } => candidate_error(identity, message),
        }
    }
}

#[derive(Debug)]
pub struct MarketplaceRead {
    pub url: String,
    pub checksum: String,
    pub plugins: usize,
    pub origin: ReadOrigin,
    pub first: bool,
    pub change: Option<MarketplaceChange>,
}

#[derive(Debug, Serialize)]
pub struct MarketplaceChange {
    pub url: String,
    pub previous_checksum: String,
    pub checksum: String,
    pub diff: Option<PluginDiff>,
}

impl MarketplaceChange {
    pub fn lines(&self) -> impl Iterator<Item = String> + '_ {
        let headline = format!(
            "marketplace content changed at {} from {} to {}",
            self.url, self.previous_checksum, self.checksum,
        );
        std::iter::once(headline).chain(self.diff.iter().flat_map(|diff| {
            diff.added
                .iter()
                .map(|plugin| format!("added marketplace plugin {:?}", plugin.name))
                .chain(
                    diff.removed
                        .iter()
                        .map(|plugin| format!("removed marketplace plugin {:?}", plugin.name)),
                )
                .chain(diff.changed.iter().map(|plugin| {
                    format!(
                        "changed source for marketplace plugin {:?} from {} to {}",
                        plugin.name, plugin.from, plugin.to,
                    )
                }))
        }))
    }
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
    reads: BTreeMap<String, MarketplaceRead>,
    changed_bodies: Vec<(MarketplaceUrl, ChangedBody)>,
}

pub struct GitCatalog {
    cache_dir: PathBuf,
    pub(super) global_scope: bool,
    git: Git,
    directory: Box<dyn MarketplaceDirectory>,
    https_reader: Box<dyn HttpsMarketplaceReader>,
    marketplace_checksums: BTreeMap<String, String>,
    names: Mutex<BTreeMap<SourceId, String>>,
    tags: Memo<SourceId, Discovered<Arc<[TagRef]>>>,
    heads: Memo<(SourceId, String), Discovered<Commit>>,
    marketplaces: Memo<SourceId, Discovered<Arc<Listing>>>,
    shared_marketplaces: Option<Arc<GitMarketplaces>>,
    https_marketplaces: Memo<String, Discovered<Arc<Listing>>>,
    manifest_dir: Option<PathBuf>,
    folder_manifests: Memo<String, Result<Arc<folder::FolderManifest>, Diagnostic>>,
    commits: Memo<CommitKey, Discovered<()>>,
    manifests: Memo<ManifestKey, Discovered<Vec<Edge>>>,
    observations: Mutex<Observations>,
}

impl GitCatalog {
    pub fn new(
        cache_dir: PathBuf,
        git: Git,
        directory: Box<dyn MarketplaceDirectory>,
        https_reader: Box<dyn HttpsMarketplaceReader>,
    ) -> Self {
        Self {
            cache_dir,
            global_scope: false,
            git,
            directory,
            https_reader,
            marketplace_checksums: BTreeMap::new(),
            names: Mutex::default(),
            tags: Memo::default(),
            heads: Memo::default(),
            marketplaces: Memo::default(),
            shared_marketplaces: None,
            https_marketplaces: Memo::default(),
            manifest_dir: None,
            folder_manifests: Memo::default(),
            commits: Memo::default(),
            manifests: Memo::default(),
            observations: Mutex::default(),
        }
    }

    pub fn with_marketplace_checksums(mut self, checksums: BTreeMap<String, String>) -> Self {
        self.marketplace_checksums = checksums;
        self
    }

    pub(crate) fn share_git_marketplaces(&mut self, marketplaces: Arc<GitMarketplaces>) {
        self.shared_marketplaces = Some(marketplaces);
    }

    pub(super) fn with_manifest_dir(mut self, dir: PathBuf) -> Self {
        self.manifest_dir = Some(dir);
        self
    }

    fn folder_manifest(&self, path: &str) -> Result<Arc<folder::FolderManifest>, Diagnostic> {
        self.folder_manifests.get_or_init(path.to_owned(), || {
            let base = self
                .manifest_dir
                .as_deref()
                .ok_or_else(|| Diagnostic::problem("a folder marketplace needs a root manifest"))?;
            folder::read(base, path).map(Arc::new)
        })
    }

    pub(super) fn folder_record(&self, path: &str) -> Result<LockedPathMarketplace, Diagnostic> {
        self.folder_manifest(path)
            .map(|manifest| manifest.record.clone())
    }

    pub fn take_marketplace_reads(&self) -> Vec<MarketplaceRead> {
        std::mem::take(
            &mut self
                .observations
                .lock()
                .expect("catalog observations")
                .reads,
        )
        .into_values()
        .collect()
    }

    pub(super) fn cache_marketplace_changes(&self) -> Result<(), HttpsError> {
        let bodies = std::mem::take(
            &mut self
                .observations
                .lock()
                .expect("catalog observations")
                .changed_bodies,
        );
        for (url, body) in bodies {
            cache_changed_body(&self.cache_dir, &url, body)?;
        }
        Ok(())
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
        let chunk_size = repos.len().div_ceil(self.git.remote_probe_parallelism());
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
        let hit = self.directory.resolve(marketplace, via).map_err(|error| {
            if !error.folder_alias
                && crate::names::validate_package_name(marketplace)
                && via.is_none_or(|parent| parent.id.as_str().starts_with("path+"))
            {
                CatalogError::Diagnostic(
                    Diagnostic::problem(format!("{marketplace} is not declared")).help(
                        crate::sync::edit::marketplace_add_help(
                            [name],
                            Some(marketplace),
                            self.global_scope,
                        ),
                    ),
                )
            } else {
                unresolved_marketplace(via, error)
            }
        })?;
        let listing = self.marketplace_listing(marketplace, hit)?;
        if matches!(listing.kind, ListingKind::Path { .. })
            && via.is_some_and(|parent| !parent.id.as_str().starts_with("path+"))
        {
            return Err(listing.error("a Git package cannot depend on a folder marketplace"));
        }
        self.edge_from_listing(&listing, name, req)
    }

    fn edge_from_listing(
        &self,
        listing: &Listing,
        name: &str,
        req: VersionReq,
    ) -> Discovered<Edge> {
        let plugin = find_plugin(listing, name)?;
        let source = self.plugin_source(listing, plugin);
        let pin = if let ListedPlugin::Git(plugin) = plugin {
            match &plugin.pin {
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
            }
        } else {
            None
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
        let listing = self.marketplace(marketplace, None)?;
        probe_plugin(&listing, name).map(|plugin| plugin.is_some())
    }

    fn plugin_source(&self, listing: &Listing, plugin: ListedPlugin<'_>) -> SourceRef {
        let (id, name, fetch) = match plugin {
            ListedPlugin::Git(plugin) => (&plugin.source, &plugin.name, Some(plugin.fetch.clone())),
            ListedPlugin::Folder(plugin) => (&plugin.source, &plugin.name, None),
        };
        self.register_name(id, name);
        SourceRef {
            id: id.clone(),
            fetch,
            via_marketplace: Some(listing.key().to_owned()),
            marketplace_fetch: match &listing.kind {
                ListingKind::Git { fetch, .. } => Some(fetch.clone()),
                ListingKind::Https { .. } | ListingKind::Path { .. } => None,
            },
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

    fn marketplace(&self, key: &str, via: Option<&SourceRef>) -> Discovered<Arc<Listing>> {
        let hit = self
            .directory
            .resolve(key, via)
            .map_err(|error| unresolved_marketplace(via, error))?;
        self.marketplace_listing(key, hit)
    }

    fn marketplace_listing(&self, key: &str, hit: DirectoryHit) -> Discovered<Arc<Listing>> {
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
        match hit.kind {
            HitKind::Git { identity, fetch } => self.git_marketplace(identity, fetch),
            HitKind::Https { url } => self.https_marketplace(&url, true, false),
            HitKind::Path { path, identity } => self.path_marketplace(&path, identity),
        }
    }

    fn path_marketplace(&self, folder: &str, identity: SourceId) -> Discovered<Arc<Listing>> {
        self.marketplaces.get_or_init(identity.clone(), || {
            let manifest = self
                .folder_manifest(folder)
                .map_err(|error| candidate_error(&identity, diagnostic_text(&error)))?;
            let marketplace = Marketplace::parse_bytes(
                &manifest.bytes,
                MarketplaceSource::Folder {
                    path: manifest.file,
                    identity: &identity,
                },
            )
            .map_err(|error| candidate_error(&identity, diagnostic_text(&error.into())))?;
            Ok(Arc::new(Listing {
                kind: ListingKind::Path {
                    identity,
                    folder: folder.to_owned(),
                    file: manifest.file,
                },
                marketplace,
            }))
        })
    }

    pub(super) fn entry_dependencies(
        &self,
        src: &SourceRef,
        edges: &mut Vec<Edge>,
    ) -> Discovered<()> {
        if let Some(key) = &src.via_marketplace {
            let listing = self.marketplace(key, Some(src))?;
            for entry in &listing.marketplace.plugins {
                let (plugin, dependencies): (&str, &[DeclaredDep]) = match entry {
                    PluginEntry::Supported(plugin) if plugin.source == src.id => {
                        (&plugin.name, &plugin.declared_dependencies)
                    }
                    PluginEntry::Folder(plugin) if plugin.source == src.id => {
                        (&plugin.name, &plugin.declared_dependencies)
                    }
                    _ => continue,
                };
                check_edge_count(&src.id, edges.len() + dependencies.len())?;
                for dependency in dependencies {
                    let edge = match &listing.kind {
                        ListingKind::Path { folder, file, .. } => {
                            self.declared_edge(src, dependency, Some(&listing)).map_err(|error| {
                                let (message, retryable) = match error {
                                    CatalogError::Diagnostic(diagnostic) => (diagnostic_text(&diagnostic), false),
                                    CatalogError::Source { message, .. } => (message, true),
                                    CatalogError::Candidate { message, retryable, .. } => (message, retryable),
                                };
                                CatalogError::Candidate {
                                    source: src.id.clone(),
                                    message: format!("{FOLDER_ENTRY_CAUSE} `{plugin}` in `{folder}/{file}` declares a dependency that could not be resolved: {message}"),
                                    retryable,
                                }
                            })
                        }
                        _ => self.declared_edge(src, dependency, None),
                    };
                    edges.push(edge?);
                }
            }
        }
        Ok(())
    }

    fn git_marketplace(&self, identity: SourceId, fetch: FetchUrl) -> Discovered<Arc<Listing>> {
        self.marketplaces.get_or_init(identity.clone(), || {
            let key = (identity.clone(), fetch.as_arg().to_owned());
            let read = || self.read_git_marketplace(identity, fetch);
            match &self.shared_marketplaces {
                Some(marketplaces) => marketplaces.get_or_read(key, read),
                None => read(),
            }
        })
    }

    fn read_git_marketplace(
        &self,
        identity: SourceId,
        fetch: FetchUrl,
    ) -> Discovered<Arc<Listing>> {
        let repo = self.repo(&identity);
        let commit = repo
            .head_of(&fetch, RefSpec::DefaultBranch)
            .map_err(|error| source_error(&identity, error.into()))?;
        repo.ensure_commit(&fetch, &commit)
            .map_err(|error| fetch_error(&identity, error.into()))?;
        let marketplace =
            Marketplace::read(&repo, &commit, &identity, &fetch).map_err(|error| {
                if error.cache_changed() {
                    CatalogError::Diagnostic(error.into())
                } else {
                    candidate_error(&identity, diagnostic_text(&error.into()))
                }
            })?;
        Ok(Arc::new(Listing {
            kind: ListingKind::Git {
                identity,
                fetch,
                commit: CommitId::from(&commit),
            },
            marketplace,
        }))
    }

    pub(super) fn prepare_https_marketplace(
        &self,
        url: &MarketplaceUrl,
        prefer_locked: bool,
        refresh: bool,
    ) -> Discovered<()> {
        self.https_marketplace(url, prefer_locked, refresh)
            .map(|_| ())
    }

    pub(super) fn locked_manifest_plugin(
        &self,
        key: &str,
        name: &str,
    ) -> Option<(SourceId, Option<Commit>)> {
        let listing = match self.directory.resolve(key, None).ok()?.kind {
            HitKind::Https { url } => self.https_marketplace(&url, true, false).ok()?,
            HitKind::Path { path, identity } => self.path_marketplace(&path, identity).ok()?,
            HitKind::Git { .. } => return None,
        };
        match find_plugin(&listing, name).ok()? {
            ListedPlugin::Folder(plugin) => Some((plugin.source.clone(), None)),
            ListedPlugin::Git(plugin) => {
                let rev = match &plugin.pin {
                    MarketplacePin::Rev(rev) => Some(rev.clone()),
                    _ => None,
                };
                Some((plugin.source.clone(), rev))
            }
        }
    }

    fn https_marketplace(
        &self,
        url: &MarketplaceUrl,
        prefer_locked: bool,
        refresh: bool,
    ) -> Discovered<Arc<Listing>> {
        self.https_marketplaces
            .get_or_init(url.key().to_owned(), || {
                let expected = self
                    .marketplace_checksums
                    .get(url.key())
                    .filter(|_| prefer_locked);
                let response = if refresh {
                    self.https_reader.refresh(url, expected.map(String::as_str))
                } else {
                    self.https_reader.read(url, expected.map(String::as_str))
                };
                let (fetched, changed) = match response {
                    Ok(fetched) => (fetched, None),
                    Err(HttpsError::Changed { expected, body, .. }) => {
                        let ChangedBody {
                            fetched,
                            previous,
                            etag,
                        } = *body;
                        (fetched, Some((expected, previous, etag)))
                    }
                    Err(error) => return Err(https_error(url, diagnostic_text(&error.into()))),
                };
                let source = MarketplaceSource::Url { key: url.key() };
                let parsed = Marketplace::parse_bytes(&fetched.bytes, source);
                let checksum = fetched.sha256.clone();
                let origin = fetched.origin;
                let mut observations = self.observations.lock().expect("catalog observations");
                let change = changed.map(|(previous_checksum, previous, etag)| {
                    let diff = previous
                        .and_then(|bytes| Marketplace::parse_bytes(&bytes, source).ok())
                        .zip(parsed.as_ref().ok())
                        .map(|(old, new)| {
                            diff_plugins(&plugin_sources(&old), &plugin_sources(new))
                        });
                    let change = MarketplaceChange {
                        url: url.key().to_owned(),
                        previous_checksum,
                        checksum: checksum.clone(),
                        diff,
                    };
                    if parsed.is_ok() {
                        observations.changed_bodies.push((
                            url.clone(),
                            ChangedBody {
                                fetched,
                                previous: None,
                                etag,
                            },
                        ));
                    }
                    change
                });
                observations.reads.insert(
                    url.key().to_owned(),
                    MarketplaceRead {
                        url: url.key().to_owned(),
                        checksum,
                        plugins: parsed
                            .as_ref()
                            .map_or(0, |marketplace| marketplace.plugins.len()),
                        origin,
                        first: expected.is_none(),
                        change,
                    },
                );
                Ok(Arc::new(Listing {
                    kind: ListingKind::Https { url: url.clone() },
                    marketplace: parsed
                        .map_err(|error| https_error(url, diagnostic_text(&error.into())))?,
                }))
            })
    }
}

fn unresolved_marketplace(
    via: Option<&SourceRef>,
    error: super::directory::DirectoryError,
) -> CatalogError {
    let source = via.map_or_else(
        || SourceId::path(".").expect("valid root path"),
        |parent| parent.id.clone(),
    );
    candidate_error(&source, diagnostic_text(&error.into()))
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
            let commit = self.default_head(src)?;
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
        let listing = self.marketplace(marketplace, via)?;
        let plugin = find_plugin(&listing, name)?;
        Ok(self.plugin_source(&listing, plugin))
    }
}

impl GitCatalog {
    /// Resolve the default branch independently of whether the repository has tags.
    pub(crate) fn default_head(&self, src: &SourceRef) -> Discovered<CommitId> {
        let identity = src.id.repo();
        if src.via_marketplace.as_deref() == Some(identity.as_str()) {
            let listing = self.marketplace(identity.as_str(), Some(src))?;
            let ListingKind::Git { commit, .. } = &listing.kind else {
                unreachable!("a Git identity selects a Git marketplace");
            };
            return Ok(commit.clone());
        }
        self.head(&identity, git_transport(src)?, RefSpec::DefaultBranch)
            .map(|commit| CommitId::from(&commit))
    }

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

fn plugin_sources(listing: &Marketplace) -> Vec<(String, String)> {
    listing
        .plugins
        .iter()
        .filter_map(|entry| match entry {
            PluginEntry::Supported(plugin) => {
                Some((plugin.name.clone(), plugin.source.to_string()))
            }
            _ => None,
        })
        .collect()
}

#[derive(Clone, Copy)]
enum ListedPlugin<'a> {
    Git(&'a MarketplacePlugin),
    Folder(&'a FolderPlugin),
}

fn find_plugin<'a>(listing: &'a Listing, name: &str) -> Discovered<ListedPlugin<'a>> {
    probe_plugin(listing, name)?
        .ok_or_else(|| listing.error(format!("marketplace has no plugin named {name:?}")))
}

fn probe_plugin<'a>(listing: &'a Listing, name: &str) -> Discovered<Option<ListedPlugin<'a>>> {
    let resolved = match listing.marketplace.renames.get(name) {
        Some(Some(renamed)) => renamed,
        Some(None) => return Ok(None),
        None => name,
    };
    for entry in &listing.marketplace.plugins {
        match entry {
            PluginEntry::Supported(plugin) if plugin.name == resolved => {
                return Ok(Some(ListedPlugin::Git(plugin)));
            }
            PluginEntry::Folder(plugin) if plugin.name == resolved => {
                return Ok(Some(ListedPlugin::Folder(plugin)));
            }
            PluginEntry::Unsupported { name, reason, .. } if name == resolved => {
                return Err(listing.error(diagnostic_text(reason)));
            }
            PluginEntry::Invalid {
                name: Some(name),
                diagnostic,
                ..
            } if name == resolved => {
                return Err(listing.error(diagnostic_text(diagnostic)));
            }
            _ => {}
        }
    }
    if name != resolved {
        return Err(listing.error(format!(
            "marketplace has no plugin named {resolved:?} (renamed from {} to {})",
            name.escape_debug(),
            resolved.escape_debug()
        )));
    }
    Ok(None)
}

fn https_error(url: &MarketplaceUrl, message: impl Into<String>) -> CatalogError {
    candidate_error(
        &SourceId::path(".").expect("valid root path"),
        format!("{}: {}", url.key(), message.into()),
    )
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
