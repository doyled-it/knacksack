//! Convert the chosen graph and verified tree checksums into lock entries.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::{Path, PathBuf},
};

use super::{LockError, LockInput};
use crate::{
    ExitCode,
    checksum::{Checksum, Domain, checksum, entries_from_dir},
    fetch::{FetchError, FetchOptions, FetchRequest, Target, fetch_all},
    git::{CacheRepo, Commit, FetchUrl, read_entries},
    lock::{DepRef, Lock, LockedPackage},
    manifest::Agent,
    output::diagnostic::Diagnostic,
    resolve::{
        model::Origin,
        solve::{Chosen, Solution},
        version::V,
    },
    source::SourceId,
    store::Store,
};

pub(super) fn refresh_paths(existing: &Lock, manifest_dir: &Path) -> Result<Lock, LockError> {
    let mut lock = existing.clone();
    for pkg in &mut lock.packages {
        if let Some(relative) = path_source(&pkg.source) {
            let checksum = path_checksum(manifest_dir, relative, &pkg.name)?;
            if pkg.checksum != checksum {
                pkg.checksum = checksum;
                pkg.approvals.clear();
                pkg.agent_trust.clear();
            }
        }
    }
    Ok(lock)
}

pub(super) fn build(
    solution: &Solution,
    input: &LockInput<'_>,
    existing: &BTreeMap<&SourceId, &LockedPackage>,
    cache_dir: &Path,
    store: &Store,
    fetch: &FetchOptions,
) -> Result<Lock, LockError> {
    let names = lock_names(solution)?;
    let agents = requested_agents(
        solution,
        input.manifest.agents.as_deref().unwrap_or_default(),
    );
    let mut without = BTreeMap::<_, BTreeSet<_>>::new();
    for edge in &solution.root_edges {
        without
            .entry(&edge.source.id)
            .or_default()
            .extend(edge.without.iter().cloned());
    }
    let mut materialized = BTreeMap::new();
    let mut git_packages = Vec::new();
    let mut requests = Vec::new();
    for chosen in &solution.chosen {
        let source = &chosen.source.id;
        let name = names[source];
        if let Some(path) = path_source(source) {
            let checksum = path_checksum(input.manifest_dir, path, name)?;
            materialized.insert(source, (None, None, checksum));
        } else {
            let (request, via) = fetch_request(chosen, name, existing.get(source).copied())?;
            git_packages.push((source, via));
            requests.push(request);
        }
    }

    let results = fetch_all(store, cache_dir, requests.clone(), fetch, &|_| {});
    for ((source, via), (request, result)) in git_packages
        .into_iter()
        .zip(requests.into_iter().zip(results))
    {
        let fetched = result.map_err(|error| named_fetch_error(&request.name, error))?;
        if fetched.cached && via.is_some() {
            // A cached registry checksum proves the tree exists. Read the
            // Git tree to bind that checksum to this particular commit.
            verify_cached_registry(&request, &fetched.commit, cache_dir, fetch)?;
        }
        let commit = fetched.commit.to_string();
        if let Some(previous) = existing.get(source)
            && previous.commit.as_deref() == Some(commit.as_str())
            && previous.checksum != fetched.checksum
        {
            return Err(LockError::Fetch(FetchError::ChecksumMismatch {
                name: request.name,
                source: source.clone(),
                commit: Box::new(fetched.commit),
                expected: previous.checksum.clone(),
                actual: fetched.checksum,
            }));
        }
        materialized.insert(source, (Some(commit), via, fetched.checksum));
    }

    let mut locked = Vec::with_capacity(solution.chosen.len());
    for chosen in &solution.chosen {
        let source = &chosen.source.id;
        let (commit, via, checksum) = materialized
            .remove(source)
            .expect("selected tree was materialized");
        let trusted = existing.get(source).filter(|pkg| pkg.checksum == checksum);
        let version = match &chosen.candidate.v {
            V::Tagged(version) => Some(version.clone()),
            V::Fixed(_) => None,
        };
        let dependencies = chosen
            .edges
            .iter()
            .map(|edge| (&edge.name, &edge.source.id))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(|(name, source)| DepRef {
                name: name.clone(),
                source: source.clone(),
            })
            .collect();
        locked.push(LockedPackage {
            name: names[source].to_owned(),
            version,
            source: source.clone(),
            via,
            commit,
            checksum,
            dependencies,
            without: without.remove(source).into_iter().flatten().collect(),
            agents: agents[source].clone(),
            approvals: trusted.map_or_else(Vec::new, |pkg| pkg.approvals.clone()),
            agent_trust: trusted.map_or_else(BTreeMap::new, |pkg| pkg.agent_trust.clone()),
        });
    }
    locked.sort_unstable_by(|a, b| a.source.cmp(&b.source));
    Ok(Lock::new(locked))
}

pub(super) fn lock_names(solution: &Solution) -> Result<BTreeMap<&SourceId, &str>, LockError> {
    let chosen: BTreeMap<_, _> = solution
        .chosen
        .iter()
        .map(|pkg| (&pkg.source.id, pkg))
        .collect();
    let mut names = BTreeMap::new();
    let mut sources = BTreeMap::new();
    let mut level: Vec<_> = solution.root_edges.iter().collect();
    while !level.is_empty() {
        level.sort_unstable_by_key(|edge| (&edge.name, &edge.source.id));
        let mut next = Vec::new();
        for edge in level {
            let source = &edge.source.id;
            if names.contains_key(source) {
                continue;
            }
            let name = edge.name.as_str();
            if let Some(other) = sources.insert(name, source) {
                return Err(LockError::Mismatch(
                    Diagnostic::new(
                        format!("two packages resolve to the name `{name}`"),
                        ExitCode::Failure,
                    )
                    .cause(format!("{other} and {source} are different sources")),
                ));
            }
            names.insert(source, name);
            next.extend(&chosen[source].edges);
        }
        level = next;
    }
    Ok(names)
}

fn requested_agents<'a>(
    solution: &'a Solution,
    default: &[Agent],
) -> BTreeMap<&'a SourceId, Vec<Agent>> {
    let mut agents = BTreeMap::<_, BTreeMap<_, _>>::new();
    let mut chosen = BTreeMap::new();
    let mut pending = VecDeque::new();
    for pkg in &solution.chosen {
        let source = &pkg.source.id;
        let requested: BTreeMap<_, _> = pkg
            .required_by
            .iter()
            .flat_map(|request| &request.agents)
            .map(|&agent| (agent.as_str(), agent))
            .collect();
        if !requested.is_empty() {
            pending.push_back(source);
        }
        agents.insert(source, requested);
        chosen.insert(source, pkg);
    }

    // Targets propagate until no edge can add a target, including in cycles.
    while let Some(parent) = pending.pop_front() {
        let inherited = agents[parent].clone();
        for edge in &chosen[parent].edges {
            let child = &edge.source.id;
            let targets = agents.get_mut(child).expect("selected dependency");
            let count = targets.len();
            targets.extend(inherited.iter().map(|(&key, &agent)| (key, agent)));
            if targets.len() != count {
                pending.push_back(child);
            }
        }
    }
    agents
        .into_iter()
        .map(|(source, requested)| {
            let targets = if requested.is_empty() {
                default.to_vec()
            } else {
                requested.into_values().collect()
            };
            (source, targets)
        })
        .collect()
}

fn fetch_request(
    chosen: &Chosen,
    name: &str,
    previous: Option<&LockedPackage>,
) -> Result<(FetchRequest, Option<String>), LockError> {
    let source = &chosen.source;
    let candidate = &chosen.candidate;
    let commit = candidate
        .commit
        .as_str()
        .parse::<Commit>()
        .map_err(|error| named_fetch_error(name, error.into()))?;
    let mut expected = previous
        .filter(|pkg| pkg.commit.as_deref() == Some(commit.as_str()))
        .map(|pkg| pkg.checksum.clone());
    let mut via = None;
    let mut fetch = source.fetch.clone();
    let tag = match &candidate.origin {
        Origin::Tag(tag) => Some(tag.as_str()),
        Origin::Registry(state) => {
            let key = source.registry.as_ref().filter(|key| key.name == name);
            let record = &state.record;
            let Some(key) = key.filter(|_| source.id == record.source) else {
                return Err(LockError::Mismatch(
                    Diagnostic::new(
                        format!("the registry record does not match `{name}`"),
                        ExitCode::Failure,
                    )
                    .cause(format!(
                        "resolved source {} and registry source {}",
                        source.id, record.source
                    )),
                ));
            };
            expected = Some(record.checksum.clone());
            via = Some(format!("registry:{key}"));
            let repo = source.id.repo();
            let url = repo.as_str().strip_prefix("git+").unwrap_or(repo.as_str());
            fetch =
                Some(FetchUrl::parse(url).map_err(|error| named_fetch_error(name, error.into()))?);
            Some(record.tag.as_str())
        }
        Origin::Default | Origin::Pin => None,
    };
    let commit = if let Some(tag) = tag {
        commit
            .with_ref_hint(&format!("refs/tags/{tag}"))
            .map_err(|error| named_fetch_error(name, error.into()))?
    } else {
        commit
    };
    let fetch = fetch.ok_or_else(|| {
        LockError::Mismatch(Diagnostic::new(
            format!("no Git transport for `{name}`"),
            ExitCode::Failure,
        ))
    })?;
    Ok((
        FetchRequest {
            name: name.to_owned(),
            identity: source.id.repo(),
            fetch,
            subdir: source.id.subdir().map(str::to_owned),
            target: Target::Commit(commit),
            expected,
        },
        via,
    ))
}

fn verify_cached_registry(
    request: &FetchRequest,
    commit: &Commit,
    cache_dir: &Path,
    fetch: &FetchOptions,
) -> Result<(), LockError> {
    let Target::Commit(target) = &request.target else {
        unreachable!("lock requests are commit-pinned")
    };
    let repo = CacheRepo::new(cache_dir, &request.identity, fetch.git.clone())
        .with_lock_timeout(fetch.lock_timeout);
    let error = |error| named_fetch_error(&request.name, error);
    repo.ensure_commit(&request.fetch, target)
        .map_err(|err| error(err.into()))?;
    let entries = read_entries(&repo, commit, request.subdir.as_deref(), &fetch.limits)
        .map_err(|err| error(err.into()))?;
    let actual = checksum(Domain::Tree, &entries).map_err(|err| error(err.into()))?;
    let expected = request.expected.as_ref().expect("registry checksum");
    if &actual != expected {
        return Err(LockError::Fetch(FetchError::ChecksumMismatch {
            name: request.name.clone(),
            source: request.identity.clone(),
            commit: Box::new(commit.clone()),
            expected: expected.clone(),
            actual,
        }));
    }
    Ok(())
}

fn named_fetch_error(name: &str, error: FetchError) -> LockError {
    match error {
        FetchError::ChecksumMismatch { .. } | FetchError::Internal { .. } => {
            LockError::Fetch(error)
        }
        // Fetch I/O and store diagnostics lack the input package's name.
        _ => {
            let mut diagnostic = Diagnostic::from(error);
            let headline = std::mem::replace(
                &mut diagnostic.headline,
                format!("could not fetch `{name}`"),
            );
            diagnostic.causes.insert(0, headline);
            LockError::Mismatch(diagnostic)
        }
    }
}

fn path_source(source: &SourceId) -> Option<&str> {
    source.as_str().strip_prefix("path+")
}

fn path_checksum(base: &Path, relative: &str, name: &str) -> Result<Checksum, LockError> {
    let error = |cause: String| {
        LockError::Root(
            Diagnostic::new(
                format!("cannot read path package `{name}`"),
                ExitCode::Failure,
            )
            .cause(cause),
        )
    };
    let directory = path_directory(base, relative).map_err(error)?;
    let entries = entries_from_dir(&directory).map_err(|err| error(err.to_string()))?;
    checksum(Domain::Tree, &entries).map_err(|err| error(err.to_string()))
}

fn path_directory(base: &Path, relative: &str) -> Result<PathBuf, String> {
    let base = base.canonicalize().map_err(|err| err.to_string())?;
    let path = base
        .join(relative)
        .canonicalize()
        .map_err(|err| err.to_string())?;
    if !path.starts_with(&base) {
        return Err("the package directory escapes the manifest directory".into());
    }
    if !path.is_dir() {
        return Err("the package path must be a directory".into());
    }
    Ok(path)
}
