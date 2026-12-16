//! Translate manifest dependencies and validate an existing lock without I/O.

use std::collections::{BTreeMap, BTreeSet};

use semver::VersionReq;

use super::{LockError, LockInput, Mode, ShortNameResolution, packages::requested_agents};
use crate::{
    ExitCode,
    git::{Commit, FetchUrl},
    lock::{Lock, LockedPackage},
    manifest::{Agent, Dependency, DependencySpec, Manifest},
    output::diagnostic::Diagnostic,
    registry::{PackageFile, PackageKey, cooling_elapsed, github_source_owner},
    resolve::{
        composite::CompositeCatalog,
        directory::{BUILT_IN_NAME, BUILT_IN_URL},
        model::{Edge, Pin, SourceRef},
        version::CommitId,
    },
    source::SourceId,
};

pub(super) fn registry_key(pkg: &LockedPackage) -> Option<PackageKey> {
    let key = pkg
        .via
        .as_deref()?
        .strip_prefix("registry:")?
        .parse::<PackageKey>()
        .ok()?;
    (key.name == pkg.name && github_source_owner(&pkg.source) == Some(key.owner.as_str()))
        .then_some(key)
}

pub(super) struct RootEdges {
    pub edges: Vec<Edge>,
    pub short_names: Vec<ShortNameResolution>,
    /// Registry packages named in full that are delisted.
    pub delisted: Vec<PackageKey>,
}

pub(super) fn root_edges(
    input: &LockInput<'_>,
    catalog: &CompositeCatalog,
    marketplace_add_help: bool,
) -> Result<RootEdges, LockError> {
    let mut short_names = Vec::new();
    let mut delisted = Vec::new();
    let edges = input
        .manifest
        .dependencies
        .iter()
        .map(|(name, dependency)| {
            crate::progress::step(name);
            let (edge, resolution, gone) =
                root_edge(input, catalog, name, dependency, marketplace_add_help)?;
            short_names.extend(resolution);
            delisted.extend(gone);
            Ok(edge)
        })
        .collect::<Result<_, LockError>>()?;
    Ok(RootEdges {
        edges,
        short_names,
        delisted,
    })
}

pub(super) fn root_edge(
    input: &LockInput<'_>,
    catalog: &CompositeCatalog,
    name: &str,
    dependency: &Dependency,
    marketplace_add_help: bool,
) -> Result<(Edge, Option<ShortNameResolution>, Option<PackageKey>), LockError> {
    let (req, spec) = dependency_parts(dependency);
    let (source, marketplace_pin, resolution, gone) =
        if let Some(marketplace) = spec.and_then(|spec| spec.marketplace.as_deref()) {
            let edge = catalog
                .git
                .edge_for_marketplace(marketplace, name, req.clone(), None)
                .map_err(|error| match error {
                    crate::resolve::catalog::CatalogError::Diagnostic(diagnostic) => {
                        LockError::Root(diagnostic)
                    }
                    error => problem(name, "could not resolve its marketplace source", error),
                })?;
            (edge.source, edge.pin, None, None)
        } else {
            let existing = input
                .existing
                .filter(|_| !matches!(input.mode, Mode::Fresh));
            let (source, resolution, gone) = direct_source(
                name,
                spec,
                existing,
                input.manifest,
                catalog,
                marketplace_add_help,
            )?;
            (source, None, resolution, gone)
        };
    let pin = match spec {
        Some(spec) => explicit_pin(name, spec)?.or(marketplace_pin),
        None => marketplace_pin,
    };
    catalog.git.register_name(&source.id, name);
    Ok((
        Edge {
            name: name.to_owned(),
            req: req.clone(),
            source,
            pin,
            without: spec.map_or_else(Vec::new, |spec| spec.without.clone()),
            agents: root_agents(spec, input.manifest).to_vec(),
        },
        resolution,
        gone,
    ))
}

fn direct_source(
    name: &str,
    spec: Option<&DependencySpec>,
    existing: Option<&Lock>,
    manifest: &Manifest,
    catalog: &CompositeCatalog,
    marketplace_add_help: bool,
) -> Result<(SourceRef, Option<ShortNameResolution>, Option<PackageKey>), LockError> {
    let requested = spec.and_then(|spec| spec.registry.as_deref());
    let (id, fetch, registry) = if let Some(spec) = spec
        && let Some(url) = &spec.git
    {
        let id = SourceId::parse_git(url, spec.subdir.as_deref())
            .map_err(|error| problem(name, "has an invalid Git source", error))?;
        let fetch =
            FetchUrl::parse(url).map_err(|error| problem(name, "has an invalid Git URL", error))?;
        (id, Some(fetch), None)
    } else if let Some(path) = spec.and_then(|spec| spec.path.as_deref()) {
        let id = SourceId::path(path).map_err(|error| {
            LockError::Root(
                Diagnostic::new(
                    format!("`{name}` has an invalid path source"),
                    ExitCode::Failure,
                )
                .cause(error.to_string())
                .help("set `path` to a directory inside the manifest directory"),
            )
        })?;
        (id, None, None)
    } else if let Some((pkg, key)) = locked_registry(name, existing, requested) {
        (pkg.source.clone(), None, Some(key))
    } else if let Some(requested) = requested {
        let key = requested
            .parse::<PackageKey>()
            .map_err(|error| problem(name, "has an invalid registry source", error))?;
        let file = registry_package(catalog, &key)?;
        let delisted = file.is_delisted().then(|| file.key.clone());
        return registry_source(file).map(|source| (source, None, delisted));
    } else {
        let (file, resolution) = short_source(name, manifest, catalog, marketplace_add_help)?;
        return registry_source(file).map(|source| (source, Some(resolution), None));
    };
    Ok((
        SourceRef {
            id,
            fetch,
            registry,
            via_marketplace: None,
            marketplace_fetch: None,
        },
        None,
        None,
    ))
}

pub(super) fn registry_package(
    catalog: &CompositeCatalog,
    key: &PackageKey,
) -> Result<PackageFile, LockError> {
    catalog
        .registry
        .package(key)
        .map_err(|error| LockError::Root(error.into()))?
        .ok_or_else(|| {
            LockError::Root(Diagnostic::new(
                format!("registry package {key} was not found"),
                ExitCode::Failure,
            ))
        })
}

fn registry_source(file: PackageFile) -> Result<SourceRef, LockError> {
    let (_, latest) = file.resolvable_versions().next_back().ok_or_else(|| {
        LockError::Root(Diagnostic::new(
            format!("registry package {} has no available release", file.key),
            ExitCode::Failure,
        ))
    })?;
    Ok(SourceRef {
        id: latest.record.source.clone(),
        registry: Some(file.key),
        fetch: None,
        via_marketplace: None,
        marketplace_fetch: None,
    })
}

fn short_source(
    name: &str,
    manifest: &Manifest,
    catalog: &CompositeCatalog,
    marketplace_add_help: bool,
) -> Result<(PackageFile, ShortNameResolution), LockError> {
    let policy = catalog
        .registry
        .short_name(name)
        .map_err(|error| LockError::Root(error.into()))?
        .ok_or_else(|| {
            LockError::Root(
                Diagnostic::new(format!("`{name}` has no source"), ExitCode::Failure)
                    .cause("no registry is configured to look up bare dependency names")
                    .help("add `git =` or `marketplace =`")
                    .help("registry short names arrive with `ks search`"),
            )
        })?;
    let mut files = Vec::new();
    for key in policy.candidates {
        let file = registry_package(catalog, &key)?;
        if key.name == name {
            files.push(file);
        }
    }
    let marketplaces = manifest
        .marketplaces
        .keys()
        .map(|key| (key.as_str(), key.as_str()))
        .chain(std::iter::once((BUILT_IN_NAME, BUILT_IN_URL)));
    let mut marketplace_hits = Vec::new();
    for (label, marketplace) in marketplaces {
        if catalog
            .git
            .marketplace_contains(marketplace, name)
            .map_err(|error| {
                problem(
                    name,
                    &format!("could not check marketplace `{label}` for short-name resolution"),
                    error,
                )
            })?
        {
            marketplace_hits.push(label);
        }
    }
    let mut diagnostic = Diagnostic::new(
        format!("cannot resolve registry short name `{name}`"),
        ExitCode::Failure,
    );
    for file in &files {
        let status = if file.is_delisted() {
            " (delisted)"
        } else {
            ""
        };
        diagnostic = diagnostic
            .cause(format!("registry candidate {}{status}", file.key))
            .help(format!(
                "pin this source with `registry = \"{}\"`",
                file.key
            ));
    }
    if files.is_empty() {
        diagnostic = diagnostic.help(
            "specify a full package with `registry = \"owner/name\"` or add an explicit source",
        );
    }
    for label in &marketplace_hits {
        diagnostic = diagnostic.cause(format!("marketplace `{label}` also lists `{name}`"));
    }
    if files.len() + marketplace_hits.len() > 1 {
        return Err(LockError::Root(
            diagnostic.cause("more than one candidate matches this short name"),
        ));
    }
    let Some(file) = files.pop() else {
        if marketplace_add_help {
            for label in &marketplace_hits {
                diagnostic = diagnostic.help(format!("ks add {name} --marketplace {label}"));
            }
        }
        return Err(LockError::Root(
            diagnostic.cause("no registry candidate matched"),
        ));
    };
    if file.is_delisted() {
        return Err(LockError::Root(
            diagnostic.cause("the only candidate is delisted"),
        ));
    }
    if !cooling_elapsed(file.created_at, policy.effective_now, policy.cooling_days) {
        return Err(LockError::Root(diagnostic.cause(format!(
            "the package is still in its {}-day cooling period as of registry snapshot {}",
            policy.cooling_days, policy.effective_now
        ))));
    }
    let resolution = ShortNameResolution {
        name: name.into(),
        package: file.key.clone(),
        first_published: file.created_at,
        marketplaces_checked: manifest.marketplaces.len() + 1,
    };
    Ok((file, resolution))
}

fn explicit_pin(name: &str, spec: &DependencySpec) -> Result<Option<Pin>, LockError> {
    if let Some(rev) = &spec.rev {
        let commit = rev
            .parse::<Commit>()
            .map_err(|error| problem(name, "has an invalid revision", error))?;
        Ok(Some(Pin::Rev(CommitId::from(&commit))))
    } else if let Some(branch) = &spec.branch {
        Ok(Some(Pin::Branch(branch.clone())))
    } else {
        Ok(spec.tag.clone().map(Pin::Tag))
    }
}

fn problem(name: &str, summary: &str, error: impl std::fmt::Display) -> LockError {
    LockError::Root(
        Diagnostic::new(format!("`{name}` {summary}"), ExitCode::Failure).cause(error.to_string()),
    )
}

static ANY_VERSION: VersionReq = VersionReq::STAR;

fn dependency_parts(dependency: &Dependency) -> (&VersionReq, Option<&DependencySpec>) {
    match dependency {
        Dependency::Version(req) => (req, None),
        Dependency::Table(spec) => (spec.version.as_ref().unwrap_or(&ANY_VERSION), Some(spec)),
    }
}

fn root_agents<'a>(spec: Option<&'a DependencySpec>, manifest: &'a Manifest) -> &'a [Agent] {
    spec.map(|spec| spec.agents.as_slice())
        .filter(|agents| !agents.is_empty())
        .or(manifest.agents.as_deref())
        .unwrap_or_default()
}

fn locked_registry<'a>(
    name: &str,
    lock: Option<&'a Lock>,
    requested: Option<&str>,
) -> Option<(&'a LockedPackage, PackageKey)> {
    let pkg = lock?.packages.iter().find(|pkg| pkg.name == name)?;
    let key = registry_key(pkg)?;
    if let Some(requested) = requested
        && pkg
            .via
            .as_deref()
            .and_then(|via| via.strip_prefix("registry:"))
            != Some(requested)
    {
        return None;
    }
    Some((pkg, key))
}

#[derive(Default)]
struct RootOptions<'a> {
    name: &'a str,
    without: BTreeSet<&'a str>,
    agents: Vec<Agent>,
}

/// Check offline whether all roots and the reachable graph agree with the lock.
/// A revision must equal the locked commit. Branch and tag pins accept the
/// locked commit without consulting the remote. Marketplace source mappings
/// need catalog discovery. Path content is checked separately. The offline
/// check cannot see new registry yanks or malware flags.
pub fn lock_satisfies(manifest: &Manifest, lock: &Lock) -> bool {
    lock_satisfies_with(manifest, lock, |_, _| None)
}

pub(super) fn lock_satisfies_with(
    manifest: &Manifest,
    lock: &Lock,
    marketplace_plugin: impl Fn(&str, &str) -> Option<(SourceId, Option<Commit>)>,
) -> bool {
    let by_source: BTreeMap<_, _> = lock.packages.iter().map(|pkg| (&pkg.source, pkg)).collect();
    let names: BTreeSet<_> = lock.packages.iter().map(|pkg| &pkg.name).collect();
    if by_source.len() != lock.packages.len() || names.len() != lock.packages.len() {
        return false;
    }

    let mut roots = BTreeMap::<&SourceId, RootOptions<'_>>::new();
    for (name, dependency) in &manifest.dependencies {
        let (req, spec) = dependency_parts(dependency);
        let mut marketplace_rev = None;
        let pkg = if let Some(spec) = spec {
            if let Some(marketplace) = &spec.marketplace {
                let Some((source, rev)) = marketplace_plugin(marketplace, name) else {
                    return false;
                };
                marketplace_rev = rev;
                by_source.get(&source).copied()
            } else if let Some(url) = &spec.git {
                SourceId::parse_git(url, spec.subdir.as_deref())
                    .ok()
                    .and_then(|source| by_source.get(&source).copied())
            } else if let Some(path) = &spec.path {
                SourceId::path(path)
                    .ok()
                    .and_then(|source| by_source.get(&source).copied())
            } else {
                locked_registry(name, Some(lock), spec.registry.as_deref()).map(|(pkg, _)| pkg)
            }
        } else {
            locked_registry(name, Some(lock), None).map(|(pkg, _)| pkg)
        };
        let Some(pkg) = pkg else { return false };
        if !pkg
            .version
            .as_ref()
            .map_or(req == &VersionReq::STAR, |version| req.matches(version))
        {
            return false;
        }
        if let Some(rev) = spec.and_then(|spec| spec.rev.as_deref())
            && !pkg
                .commit
                .as_deref()
                .is_some_and(|commit| commit.eq_ignore_ascii_case(rev))
        {
            return false;
        }
        if let Some(rev) = marketplace_rev
            && spec.is_some_and(|spec| {
                spec.rev.is_none() && spec.branch.is_none() && spec.tag.is_none()
            })
            && pkg.commit.as_deref() != Some(rev.as_str())
        {
            return false;
        }
        if spec.is_some_and(|spec| spec.branch.is_some() || spec.tag.is_some())
            && !pkg
                .commit
                .as_ref()
                .is_some_and(|commit| commit.parse::<Commit>().is_ok())
        {
            return false;
        }
        // The manifest iterates roots in name order, so the first alias wins.
        let options = roots.entry(&pkg.source).or_insert_with(|| RootOptions {
            name,
            ..RootOptions::default()
        });
        options.without.extend(
            spec.into_iter()
                .flat_map(|spec| spec.without.iter().map(String::as_str)),
        );
        options
            .agents
            .extend_from_slice(root_agents(spec, manifest));
    }

    for (source, options) in &roots {
        let pkg = by_source[source];
        if options.name != pkg.name
            || options.without != pkg.without.iter().map(String::as_str).collect()
        {
            return false;
        }
    }

    let expected = requested_agents(
        &by_source,
        roots
            .into_iter()
            .map(|(source, options)| (source, options.agents)),
    );
    expected.is_some_and(|expected| {
        expected.len() == by_source.len()
            && expected.into_iter().all(|(source, agents)| {
                agents.keys().copied().collect::<BTreeSet<_>>()
                    == by_source[source]
                        .agents
                        .iter()
                        .map(|agent| agent.as_str())
                        .collect()
            })
    })
}
