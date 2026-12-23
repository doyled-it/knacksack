//! Resolve a manifest and materialize a canonical lock.
//!
//! Approvals carry over for the same source while the part and powers digests
//! match. Per-agent trust data also requires the same tree checksum.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    path::Path,
};

use super::{
    composite::CompositeCatalog,
    directory::StaticDirectory,
    explain::{explain, explain_with},
    git_catalog::{GitCatalog, MarketplaceChange, MarketplaceRead},
    path_catalog::PathCatalog,
    registry::{RegistryProvider, RegistryProviderError},
    registry_catalog::RegistryCatalog,
    solve::{Locked, LockedChoice, Problem, SolveError, Upgrade, Warning, solve},
    version::CommitId,
    warning_diagnostic,
};
use crate::{
    ExitCode,
    fetch::{FetchError, FetchOptions},
    git::{Commit, Git},
    https_marketplace::{MarketplaceUrl, Reader, UreqTransport},
    lock::{Lock, LockedMarketplace, LockedPackage},
    manifest::{Manifest, MarketplaceLocation},
    output::diagnostic::Diagnostic,
    registry::{
        Disagreement, PackageFile, PackageKey, Timestamp, YankKind, compare_with_lock,
        malware_blocks_locked,
    },
    store::Store,
};

mod packages;
mod roots;
#[cfg(test)]
mod tests;

#[derive(Clone, Debug, Default)]
pub enum Mode {
    #[default]
    PreferLocked,
    CheckLocked,
    Upgrade(UpgradeSpec),
    Fresh,
}

#[derive(Clone, Debug)]
pub enum UpgradeSpec {
    All,
    Names(Vec<String>),
}

pub struct LockInput<'a> {
    pub manifest: &'a Manifest,
    pub manifest_dir: &'a Path,
    pub existing: Option<&'a Lock>,
    pub mode: Mode,
}

/// Extra checks and refresh policy for a command that will apply its lock.
pub struct LockOptions<'a> {
    /// Revalidate cached HTTPS marketplace bodies with the origin.
    pub refresh_marketplaces: bool,
    /// Suggest the explicit marketplace add command for an unqualified name.
    pub marketplace_add_help: bool,
    /// Allow an update command to replace a verified malware-flagged version.
    pub replace_locked_malware: bool,
    /// Validate the selected trees before materialising them.
    pub recheck: &'a dyn super::recheck::Recheck,
}

impl Default for LockOptions<'_> {
    fn default() -> Self {
        Self {
            refresh_marketplaces: false,
            marketplace_add_help: false,
            replace_locked_malware: false,
            recheck: &(),
        }
    }
}

#[derive(Debug)]
pub struct LockOutput {
    pub lock: Lock,
    pub warnings: Vec<Warning>,
    /// Warnings reported while checking selected trees.
    pub recheck_warnings: Vec<Diagnostic>,
    pub notes: Vec<String>,
    pub short_names: Vec<ShortNameResolution>,
    pub marketplaces: Vec<MarketplaceRead>,
    pub marketplace_changes: Vec<MarketplaceChange>,
    /// The canonical bytes are equal to the prior lock.
    pub unchanged: bool,
}

#[derive(Debug)]
pub struct ShortNameResolution {
    pub name: String,
    pub package: PackageKey,
    pub first_published: Timestamp,
    pub marketplaces_checked: usize,
}

pub enum LockError {
    Solve(SolveError),
    Fetch(FetchError),
    Root(Diagnostic),
    Mismatch(Diagnostic),
    MarketplaceDrift(Vec<MarketplaceChange>),
}

impl fmt::Debug for LockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Solve(error) => f.debug_tuple("Solve").field(error).finish(),
            Self::Fetch(error) => f.debug_tuple("Fetch").field(error).finish(),
            Self::Root(diagnostic) => f.debug_tuple("Root").field(&diagnostic.headline).finish(),
            Self::Mismatch(diagnostic) => f
                .debug_tuple("Mismatch")
                .field(&diagnostic.headline)
                .finish(),
            Self::MarketplaceDrift(changes) => {
                f.debug_tuple("MarketplaceDrift").field(changes).finish()
            }
        }
    }
}

impl LockError {
    /// Render the failure. Without `verbose`, a name conflict shows its
    /// requirement chains and leaves out the solver's derivation.
    pub fn diagnostic(self, verbose: bool) -> Diagnostic {
        match self {
            Self::Solve(error) => explain_with(&error, verbose),
            other => Diagnostic::from(other),
        }
    }
}

impl From<LockError> for Diagnostic {
    fn from(error: LockError) -> Self {
        match error {
            LockError::Solve(error) => explain(&error),
            LockError::Fetch(error @ FetchError::ChecksumMismatch { .. }) => Self::from(error)
                .cause("the expected checksum is from the lock or a verified registry record"),
            LockError::Fetch(error) => error.into(),
            LockError::Root(diagnostic) | LockError::Mismatch(diagnostic) => diagnostic,
            LockError::MarketplaceDrift(changes) => {
                let mut diagnostic =
                    Self::new("ks.lock is out of date", ExitCode::LockedWouldChange)
                        .help("run `ks lock`");
                diagnostic
                    .causes
                    .extend(changes.iter().flat_map(MarketplaceChange::lines).take(5));
                diagnostic
            }
        }
    }
}

pub use packages::paths_match;
pub(crate) use packages::{read_path_entries_until, store_path_package, verified_path_entries};
pub use roots::lock_satisfies;

/// Retain exactly the locked packages reachable from the remaining direct dependencies.
pub fn prune(manifest: &Manifest, lock: &Lock) -> Lock {
    let by_identity: BTreeMap<_, _> = lock
        .packages
        .iter()
        .map(|p| ((p.name.as_str(), &p.source), p))
        .collect();
    let mut pending: Vec<_> = lock
        .packages
        .iter()
        .filter(|p| manifest.dependencies.contains_key(&p.name))
        .collect();
    let mut keep = BTreeSet::new();
    while let Some(package) = pending.pop() {
        if keep.insert((package.name.as_str(), &package.source)) {
            pending.extend(
                package
                    .dependencies
                    .iter()
                    .filter_map(|dep| by_identity.get(&(dep.name.as_str(), &dep.source)).copied()),
            );
        }
    }
    let mut result = lock.clone();
    result
        .packages
        .retain(|p| keep.contains(&(p.name.as_str(), &p.source)));
    result
}

/// Discover the source of one direct dependency, independently of other roots.
pub fn inspect_root(
    input: &LockInput<'_>,
    catalog: &CompositeCatalog,
    name: &str,
    dependency: &crate::manifest::Dependency,
) -> Result<super::model::Edge, LockError> {
    roots::root_edge(input, catalog, name, dependency, false).map(|(edge, _, _)| edge)
}

/// Build a catalog with the scope's sources and locked snapshot hints.
pub fn catalog_for(
    manifest: &Manifest,
    cache_dir: &Path,
    git: Git,
    manifest_dir: &Path,
    registry: Box<dyn RegistryProvider>,
    existing: Option<&Lock>,
) -> CompositeCatalog {
    let mut locked = BTreeMap::<_, BTreeSet<_>>::new();
    for pkg in existing.into_iter().flat_map(|lock| &lock.packages) {
        if let (Some(key), Some(version)) = (roots::registry_key(pkg), &pkg.version) {
            locked.entry(key).or_default().insert(version.clone());
        }
    }
    CompositeCatalog {
        git: GitCatalog::new(
            cache_dir.to_owned(),
            git,
            Box::new(StaticDirectory::from(&manifest.marketplaces)),
            Box::new(Reader::new(cache_dir.to_owned(), UreqTransport::new())),
        )
        .with_marketplace_checksums(marketplace_checksums(existing))
        .with_manifest_dir(manifest_dir.to_owned()),
        registry: RegistryCatalog::new(registry, locked),
        path: PathCatalog::new(manifest_dir.to_owned()),
    }
}

fn marketplace_checksums(existing: Option<&Lock>) -> BTreeMap<String, String> {
    existing
        .into_iter()
        .flat_map(|lock| &lock.marketplaces)
        .map(|marketplace| (marketplace.url.clone(), marketplace.checksum.to_string()))
        .collect()
}

fn read_marketplaces(
    input: &LockInput<'_>,
    catalog: &GitCatalog,
    refresh: bool,
) -> Result<Vec<MarketplaceRead>, LockError> {
    let urls: BTreeSet<_> = input
        .manifest
        .marketplaces
        .values()
        .filter_map(|location| match location {
            MarketplaceLocation::Url(url) => Some(url),
            MarketplaceLocation::Git(_) | MarketplaceLocation::Path(_) => None,
        })
        .collect();
    let mut failure = None;
    for url in urls {
        let url = MarketplaceUrl::parse(url).map_err(|error| LockError::Root(error.into()))?;
        if let Err(error) =
            catalog.prepare_https_marketplace(&url, !matches!(input.mode, Mode::Fresh), refresh)
        {
            failure.get_or_insert(error);
        }
    }
    let reads = catalog.take_marketplace_reads();
    if matches!(input.mode, Mode::CheckLocked) && reads.iter().any(|read| read.change.is_some()) {
        return Err(LockError::MarketplaceDrift(
            reads.into_iter().filter_map(|read| read.change).collect(),
        ));
    }
    if let Some(error) = failure {
        return Err(LockError::Root(
            Diagnostic::new("could not read the HTTPS marketplace", ExitCode::Failure)
                .cause(error.to_string())
                .help("check the marketplace URL and retry"),
        ));
    }
    Ok(reads)
}

/// Use the same cache directory for catalog discovery and fetching package trees.
/// The offline fast path checks the lock and path contents. It cannot see
/// new registry yanks or malware flags.
pub fn resolve_and_lock(
    input: &LockInput<'_>,
    catalog: &CompositeCatalog,
    cache_dir: &Path,
    store: &Store,
    fetch: &FetchOptions,
) -> Result<LockOutput, LockError> {
    resolve_and_lock_with(
        input,
        catalog,
        cache_dir,
        store,
        fetch,
        &LockOptions::default(),
    )
}

/// Resolve a lock with an explicit refresh and install-time recheck policy.
pub fn resolve_and_lock_with(
    input: &LockInput<'_>,
    catalog: &CompositeCatalog,
    cache_dir: &Path,
    store: &Store,
    fetch: &FetchOptions,
    options: &LockOptions<'_>,
) -> Result<LockOutput, LockError> {
    crate::progress::phase("Checking the lock", None);
    let path_records = input
        .manifest
        .marketplaces
        .values()
        .filter_map(|location| match location {
            MarketplaceLocation::Path(path) => Some(path),
            _ => None,
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|path| catalog.git.folder_record(path).map_err(LockError::Root))
        .collect::<Result<Vec<_>, _>>()?;
    let matching_folders = input.existing.is_some_and(|existing| {
        existing.path_marketplaces.len() == path_records.len()
            && path_records
                .iter()
                .all(|record| existing.path_marketplaces.contains(record))
    });
    if matches!(input.mode, Mode::CheckLocked)
        && let Some(existing) = input.existing
        && (!existing.path_marketplaces.is_empty() || !path_records.is_empty())
        && (!matching_folders || !packages::trees_match(existing, input.manifest_dir)?)
    {
        return Err(LockError::Mismatch(
            Diagnostic::new("ks.lock is out of date", ExitCode::LockedWouldChange)
                .cause("a folder marketplace or path package changed")
                .help("run `ks lock`"),
        ));
    }
    let reads = read_marketplaces(input, &catalog.git, options.refresh_marketplaces)?;
    let records: Vec<_> = reads
        .iter()
        .map(|read| {
            let checksum =
                read.checksum
                    .parse()
                    .map_err(|error: crate::checksum::ChecksumError| {
                        LockError::Root(
                            Diagnostic::new(
                                "invalid HTTPS marketplace checksum",
                                ExitCode::Failure,
                            )
                            .cause(format!("{}: {error}", read.url))
                            .help("retry fetching the marketplace"),
                        )
                    })?;
            Ok(LockedMarketplace {
                url: read.url.clone(),
                checksum,
            })
        })
        .collect::<Result<_, LockError>>()?;
    if matches!(input.mode, Mode::PreferLocked | Mode::CheckLocked)
        && let Some(existing) = input.existing
        && matching_folders
        && existing.marketplaces.len() == records.len()
        && records
            .iter()
            .all(|record| existing.marketplaces.contains(record))
        && roots::lock_satisfies_with(input.manifest, existing, |marketplace, name| {
            catalog.git.locked_manifest_plugin(marketplace, name)
        })
        && (matches!(input.mode, Mode::CheckLocked) && !path_records.is_empty()
            || packages::trees_match(existing, input.manifest_dir)?)
    {
        return Ok(LockOutput {
            unchanged: true,
            lock: existing.clone(),
            warnings: Vec::new(),
            recheck_warnings: Vec::new(),
            notes: Vec::new(),
            short_names: Vec::new(),
            marketplaces: Vec::new(),
            marketplace_changes: Vec::new(),
        });
    }

    let upgrade = upgrade(input)?;
    let existing: BTreeMap<_, _> = input
        .existing
        .into_iter()
        .flat_map(|lock| &lock.packages)
        .map(|pkg| (&pkg.source, pkg))
        .collect();
    let mut locked = if matches!(input.mode, Mode::Fresh) {
        Locked::default()
    } else {
        Locked(
            existing
                .values()
                .map(|pkg| {
                    let commit = pkg
                        .commit
                        .as_ref()
                        .and_then(|commit| commit.parse::<Commit>().ok());
                    (
                        pkg.source.clone(),
                        LockedChoice {
                            version: pkg.version.clone(),
                            commit: commit.as_ref().map(CommitId::from),
                            allow_yanked: roots::registry_key(pkg).is_some(),
                        },
                    )
                })
                .collect(),
        )
    };
    crate::progress::phase(
        "Resolving dependencies",
        Some(input.manifest.dependencies.len()),
    );
    let roots::RootEdges {
        edges: roots,
        short_names,
        mut delisted,
    } = roots::root_edges(input, catalog, options.marketplace_add_help)?;
    let mut flagged = Vec::new();
    if !matches!(input.mode, Mode::Fresh) {
        for edge in &roots {
            if let Some(key) = &edge.source.registry
                && let Some(previous) = existing.get(&edge.source.id)
                && roots::registry_key(previous).as_ref() == Some(key)
            {
                let file = roots::registry_package(catalog, key)?;
                let upgrading =
                    options.replace_locked_malware && upgrade.includes(&previous.source);
                verify_locked_record(&file, previous, upgrading)?;
                if upgrading
                    && previous
                        .version
                        .as_ref()
                        .is_some_and(|v| malware_blocks_locked(&file, v))
                {
                    // The resolver still sees the verified malware record, but
                    // the flagged version can no longer satisfy the upgrade.
                    locked.0.remove(&previous.source);
                    flagged.push(previous);
                }
                if file.is_delisted() {
                    delisted.push(file.key);
                }
            }
        }
    }
    crate::progress::phase("Solving dependency constraints", None);
    catalog.warm(
        &roots
            .iter()
            .map(|edge| edge.source.clone())
            .collect::<Vec<_>>(),
    );

    let solution = solve(
        catalog,
        &Problem {
            roots,
            locked,
            upgrade,
        },
    )
    .map_err(|error| {
        if matches!(error, SolveError::NoSolution(_)) && !flagged.is_empty() {
            let mut diagnostic = Diagnostic::new(
                "could not select a clean compatible version",
                ExitCode::Failure,
            )
            .help("remove the dependency, or pin another source");
            for package in flagged {
                let version = package
                    .version
                    .as_ref()
                    .expect("flagged package has a version");
                diagnostic
                    .causes
                    .push(format!("{} {version} is flagged as malware", package.name));
            }
            LockError::Root(diagnostic)
        } else {
            LockError::Solve(error)
        }
    })?;
    let (mut lock, recheck_warnings) = packages::build(
        &solution,
        input,
        &existing,
        cache_dir,
        store,
        fetch,
        options.recheck,
    )?;
    lock.marketplaces = records;
    lock.path_marketplaces = path_records;
    catalog
        .git
        .cache_marketplace_changes()
        .map_err(|error| LockError::Root(error.into()))?;
    let unchanged = input
        .existing
        .is_some_and(|existing| !existing.would_change(&lock));
    let mut notes = catalog.git.take_notes();
    notes.extend(short_names.iter().map(|resolution| format!(
        "`{}` resolved to registry package {}: the only candidate across the registry and {} marketplaces, first published {}",
        resolution.name, resolution.package, resolution.marketplaces_checked, resolution.first_published
    )));
    notes.extend(
        catalog
            .git
            .take_warnings()
            .into_iter()
            .map(|warning| warning.to_string()),
    );
    let mut marketplace_changes = Vec::new();
    let mut marketplaces = Vec::new();
    for mut read in reads {
        if let Some(change) = read.change.take() {
            notes.extend(change.lines());
            marketplace_changes.push(change);
        }
        if read.first {
            notes.push(format!(
                "Fetched marketplace {} {}, {} plugins",
                read.url, read.checksum, read.plugins
            ));
            marketplaces.push(read);
        }
    }
    Ok(LockOutput {
        lock,
        warnings: {
            let mut warnings = solution.warnings;
            delisted.sort();
            delisted.dedup();
            warnings.extend(delisted.into_iter().map(|key| Warning::Delisted { key }));
            warnings
        },
        recheck_warnings,
        notes,
        short_names,
        marketplace_changes,
        marketplaces,
        unchanged,
    })
}

/// Check a locked registry entry against a freshly verified package record.
pub fn recheck_registry(
    provider: &dyn RegistryProvider,
    previous: &LockedPackage,
) -> Result<Vec<Diagnostic>, Diagnostic> {
    recheck_registry_for(provider, previous, "ks sync")
}

pub(super) fn recheck_registry_for(
    provider: &dyn RegistryProvider,
    previous: &LockedPackage,
    command: &str,
) -> Result<Vec<Diagnostic>, Diagnostic> {
    let Some(key) = locked_registry_key(previous)? else {
        return Ok(Vec::new());
    };
    let file = provider
        .package(&key)
        .map_err(|error| registry_check_error(error, command))?
        .ok_or_else(|| {
            Diagnostic::new(
                format!("registry package {key} was not found in the verified index"),
                ExitCode::Failure,
            )
            .help(format!(
                "run `ks update {}` or pin another source",
                previous.name
            ))
        })?;
    verify_locked_record(&file, previous, false).map_err(|error| {
        if matches!(error, LockError::Solve(SolveError::LockedMalware { .. })) {
            Diagnostic::new(
                format!(
                    "locked version {} of {} is flagged as malware",
                    previous.version.as_ref().expect("malware has a version"),
                    previous.name
                ),
                ExitCode::Failure,
            )
            .cause("the registry yanked this version as malware")
            .help(format!(
                "run `ks update {}` once the owner publishes a clean version",
                previous.name
            ))
        } else {
            let mut error = error.diagnostic(false);
            error.help.push(format!(
                "review the source of `{}` in ks.toml and run `ks lock`",
                previous.name
            ));
            error
        }
    })?;
    let version = previous.version.as_ref().expect("the version was checked");
    let mut warnings = Vec::new();
    if file
        .version(version)
        .is_some_and(|record| record.yank == Some(YankKind::Yank))
    {
        warnings.push(Diagnostic::warning(format!(
            "locked version {version} of {} is yanked",
            previous.name
        )));
    }
    if file.is_delisted() {
        warnings.push(warning_diagnostic(&Warning::Delisted { key }));
    }
    Ok(warnings)
}

/// Return the verified form of a registry locator, if the lock uses one.
pub(crate) fn locked_registry_key(
    package: &LockedPackage,
) -> Result<Option<PackageKey>, Diagnostic> {
    if package
        .via
        .as_deref()
        .is_some_and(|via| via.starts_with("registry:"))
    {
        return roots::registry_key(package).map(Some).ok_or_else(|| {
            Diagnostic::new(
                format!("invalid registry locator for `{}`", package.name),
                ExitCode::Failure,
            )
            .help("review the dependency source in ks.toml and run `ks lock`")
        });
    }
    Ok(None)
}

pub(super) fn registry_check_error(error: RegistryProviderError, command: &str) -> Diagnostic {
    let RegistryProviderError::Unreachable(message) = error else {
        return error.into();
    };
    Diagnostic::new("could not reach the registry", ExitCode::Failure)
        .cause("could not check the registry for yanks")
        .cause(message)
        .help(format!("reconnect, or run `{command} --skip-registry-check` to install from the lock without the check"))
}

fn verify_locked_record(
    file: &PackageFile,
    previous: &LockedPackage,
    upgrading: bool,
) -> Result<(), LockError> {
    let diagnostic = || {
        Diagnostic::new(
            format!("registry package {} does not match the lock", file.key),
            ExitCode::Failure,
        )
    };
    let version = previous.version.as_ref().ok_or_else(|| {
        LockError::Mismatch(diagnostic().cause("the locked registry package has no version"))
    })?;
    let record = file.version(version).ok_or_else(|| {
        LockError::Mismatch(diagnostic().cause(format!(
            "the registry record for locked version {version} is missing"
        )))
    })?;
    if !upgrading && malware_blocks_locked(file, version) {
        return Err(LockError::Solve(SolveError::LockedMalware {
            source: previous.source.clone(),
            version: version.clone(),
        }));
    }
    let disagreements = compare_with_lock(&record.record, previous);
    if disagreements.is_empty() {
        return Ok(());
    }
    let fields = disagreements
        .iter()
        .map(|field| match field {
            Disagreement::Source => "source",
            Disagreement::Commit => "commit",
            Disagreement::Checksum => "checksum",
        })
        .collect::<Vec<_>>();
    Err(LockError::Mismatch(diagnostic().cause(format!(
        "the verified registry record for version {version} differs in {}",
        fields.join(", ")
    ))))
}

fn upgrade(input: &LockInput<'_>) -> Result<Upgrade, LockError> {
    match &input.mode {
        Mode::PreferLocked | Mode::CheckLocked | Mode::Fresh => Ok(Upgrade::None),
        Mode::Upgrade(UpgradeSpec::All) => Ok(Upgrade::All),
        Mode::Upgrade(UpgradeSpec::Names(names)) => {
            let sources = names
                .iter()
                .map(|name| {
                    input
                        .existing
                        .and_then(|lock| lock.packages.iter().find(|pkg| &pkg.name == name))
                        .map(|pkg| pkg.source.clone())
                        .ok_or_else(|| {
                            LockError::Root(
                                Diagnostic::new(
                                    format!("no locked package named {name:?}"),
                                    ExitCode::Failure,
                                )
                                .help("use a package name from ks.lock"),
                            )
                        })
                })
                .collect::<Result<_, _>>()?;
            Ok(Upgrade::Sources(sources))
        }
    }
}
