//! Resolve a manifest and materialize a canonical lock.
//!
//! Trust data carries over only for the same source and tree checksum. This is
//! stricter than the resolver design's R4 rule, which compares executable and
//! powers digests. Any tree change drops approvals so installers can request
//! them again.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    path::Path,
};

use super::{
    composite::CompositeCatalog,
    directory::StaticDirectory,
    explain::{explain, explain_with},
    git_catalog::GitCatalog,
    path_catalog::PathCatalog,
    registry::RegistryProvider,
    registry_catalog::RegistryCatalog,
    solve::{Locked, LockedChoice, Problem, SolveError, Upgrade, Warning, solve},
    version::CommitId,
};
use crate::{
    ExitCode,
    fetch::{FetchError, FetchOptions},
    git::{Commit, FetchUrl, Git},
    lock::{Lock, LockedPackage},
    manifest::Manifest,
    output::diagnostic::Diagnostic,
    registry::{Disagreement, PackageKey, Timestamp, compare_with_lock, malware_blocks_locked},
    source::SourceId,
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

#[derive(Debug)]
pub struct LockOutput {
    pub lock: Lock,
    pub warnings: Vec<Warning>,
    pub notes: Vec<String>,
    pub short_names: Vec<ShortNameResolution>,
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
        }
    }
}

pub use roots::lock_satisfies;

pub fn catalog_for(
    manifest: &Manifest,
    cache_dir: &Path,
    git: Git,
    manifest_dir: &Path,
    registry: Box<dyn RegistryProvider>,
    existing: Option<&Lock>,
) -> CompositeCatalog {
    let root = manifest
        .marketplaces
        .iter()
        .filter_map(|(name, url)| {
            let identity = SourceId::parse_git_transport(url).ok()?;
            let fetch = FetchUrl::parse(url).ok()?;
            Some((name.clone(), (identity, fetch)))
        })
        .collect();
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
            Box::new(StaticDirectory { root }),
        ),
        registry: RegistryCatalog::new(registry, locked),
        path: PathCatalog::new(manifest_dir.to_owned()),
    }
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
    if matches!(input.mode, Mode::PreferLocked)
        && let Some(existing) = input.existing
        && lock_satisfies(input.manifest, existing)
        && packages::paths_match(existing, input.manifest_dir)?
    {
        return Ok(LockOutput {
            unchanged: true,
            lock: existing.clone(),
            warnings: Vec::new(),
            notes: Vec::new(),
            short_names: Vec::new(),
        });
    }

    let upgrade = upgrade(input)?;
    let existing: BTreeMap<_, _> = input
        .existing
        .into_iter()
        .flat_map(|lock| &lock.packages)
        .map(|pkg| (&pkg.source, pkg))
        .collect();
    let locked = if matches!(input.mode, Mode::Fresh) {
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
    let (roots, short_names) = roots::root_edges(input, catalog)?;
    if !matches!(input.mode, Mode::Fresh) {
        for edge in &roots {
            if let Some(key) = &edge.source.registry
                && let Some(previous) = existing.get(&edge.source.id)
                && roots::registry_key(previous).as_ref() == Some(key)
            {
                verify_locked_registry(catalog, key, previous)?;
            }
        }
    }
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
    .map_err(LockError::Solve)?;
    let lock = packages::build(&solution, input, &existing, cache_dir, store, fetch)?;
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
    Ok(LockOutput {
        lock,
        warnings: solution.warnings,
        notes,
        short_names,
        unchanged,
    })
}

fn verify_locked_registry(
    catalog: &CompositeCatalog,
    key: &PackageKey,
    previous: &LockedPackage,
) -> Result<(), LockError> {
    let file = roots::registry_package(catalog, key)?;
    let diagnostic = || {
        Diagnostic::new(
            format!("registry package {key} does not match the lock"),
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
    if malware_blocks_locked(&file, version) {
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
        Mode::PreferLocked | Mode::Fresh => Ok(Upgrade::None),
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
