//! Translate manifest dependencies and validate an existing lock without I/O.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use semver::VersionReq;

use super::{LockError, LockInput};
use crate::{
    ExitCode,
    git::{Commit, FetchUrl},
    lock::{Lock, LockedPackage},
    manifest::{Agent, Dependency, DependencySpec, Manifest},
    output::diagnostic::Diagnostic,
    registry::{PackageKey, github_source_owner},
    resolve::{
        composite::CompositeCatalog,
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

pub(super) fn root_edges(
    input: &LockInput<'_>,
    catalog: &CompositeCatalog,
) -> Result<Vec<Edge>, LockError> {
    input
        .manifest
        .dependencies
        .iter()
        .map(|(name, dependency)| {
            let (req, spec) = dependency_parts(dependency);
            let (source, marketplace_pin) = if let Some(spec) = spec
                && let Some(marketplace) = &spec.marketplace
            {
                let edge = catalog
                    .git
                    .edge_for_marketplace(marketplace, name, req.clone(), None)
                    .map_err(|error| {
                        problem(name, "could not resolve its marketplace source", error)
                    })?;
                (edge.source, edge.pin)
            } else {
                (direct_source(name, spec, input.existing)?, None)
            };
            let pin = match spec {
                Some(spec) => explicit_pin(name, spec)?.or(marketplace_pin),
                None => marketplace_pin,
            };
            catalog.git.register_name(&source.id, name);
            Ok(Edge {
                name: name.clone(),
                req: req.clone(),
                source,
                pin,
                without: spec.map_or_else(Vec::new, |spec| spec.without.clone()),
                agents: root_agents(spec, input.manifest).to_vec(),
            })
        })
        .collect()
}

fn direct_source(
    name: &str,
    spec: Option<&DependencySpec>,
    existing: Option<&Lock>,
) -> Result<SourceRef, LockError> {
    let (id, fetch, registry) = if let Some(spec) = spec
        && let Some(url) = &spec.git
    {
        let id = SourceId::parse_git(url, spec.subdir.as_deref())
            .map_err(|error| problem(name, "has an invalid Git source", error))?;
        let fetch =
            FetchUrl::parse(url).map_err(|error| problem(name, "has an invalid Git URL", error))?;
        (id, Some(fetch), None)
    } else if let Some(path) = spec.and_then(|spec| spec.path.as_deref()) {
        let id = SourceId::path(path)
            .map_err(|error| problem(name, "has an invalid path source", error))?;
        (id, None, None)
    } else if let Some((pkg, key)) = locked_registry(name, existing) {
        (pkg.source.clone(), None, Some(key))
    } else {
        return Err(LockError::Root(
            Diagnostic::new(format!("`{name}` has no source"), ExitCode::Failure)
                .help("add `git =` or `marketplace =`")
                .help("registry short names arrive with `ks search`"),
        ));
    };
    Ok(SourceRef {
        id,
        fetch,
        registry,
        via_marketplace: None,
        marketplace_fetch: None,
    })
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
) -> Option<(&'a LockedPackage, PackageKey)> {
    let pkg = lock?.packages.iter().find(|pkg| pkg.name == name)?;
    Some((pkg, registry_key(pkg)?))
}

#[derive(Default)]
struct RootOptions<'a> {
    name: &'a str,
    without: BTreeSet<&'a str>,
    agents: BTreeSet<&'static str>,
}

/// Check whether all roots and the reachable graph agree with the lock.
///
/// Git revisions can be compared directly. Marketplace source mappings and
/// branch or tag pins require catalog discovery because the lock only stores
/// the selected source and commit. Path content is checked separately.
pub fn lock_satisfies(manifest: &Manifest, lock: &Lock) -> bool {
    let by_source: BTreeMap<_, _> = lock.packages.iter().map(|pkg| (&pkg.source, pkg)).collect();
    let names: BTreeSet<_> = lock.packages.iter().map(|pkg| &pkg.name).collect();
    if by_source.len() != lock.packages.len() || names.len() != lock.packages.len() {
        return false;
    }

    let mut roots = BTreeMap::<&SourceId, RootOptions<'_>>::new();
    for (name, dependency) in &manifest.dependencies {
        let (req, spec) = dependency_parts(dependency);
        let pkg = if let Some(spec) = spec {
            if spec.marketplace.is_some() || spec.branch.is_some() || spec.tag.is_some() {
                return false;
            }
            if let Some(url) = &spec.git {
                SourceId::parse_git(url, spec.subdir.as_deref())
                    .ok()
                    .and_then(|source| by_source.get(&source).copied())
            } else if let Some(path) = &spec.path {
                SourceId::path(path)
                    .ok()
                    .and_then(|source| by_source.get(&source).copied())
            } else {
                locked_registry(name, Some(lock)).map(|(pkg, _)| pkg)
            }
        } else {
            locked_registry(name, Some(lock)).map(|(pkg, _)| pkg)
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
        // The manifest iterates roots in name order, so the first alias wins.
        let options = roots.entry(&pkg.source).or_insert_with(|| RootOptions {
            name,
            ..RootOptions::default()
        });
        options.without.extend(
            spec.into_iter()
                .flat_map(|spec| spec.without.iter().map(String::as_str)),
        );
        options.agents.extend(
            root_agents(spec, manifest)
                .iter()
                .map(|agent| agent.as_str()),
        );
    }

    for (source, options) in &roots {
        let pkg = by_source[source];
        if options.name != pkg.name
            || options.without != pkg.without.iter().map(String::as_str).collect()
            || options.agents != pkg.agents.iter().map(|agent| agent.as_str()).collect()
        {
            return false;
        }
    }

    let mut visited = BTreeSet::new();
    let mut pending: VecDeque<_> = roots.into_keys().collect();
    while let Some(source) = pending.pop_front() {
        if !visited.insert(source) {
            continue;
        }
        let Some(pkg) = by_source.get(source) else {
            return false;
        };
        pending.extend(pkg.dependencies.iter().map(|dep| &dep.source));
    }
    visited.len() == by_source.len()
}
