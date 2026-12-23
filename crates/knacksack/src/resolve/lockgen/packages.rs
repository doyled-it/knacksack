//! Convert the chosen graph and verified tree checksums into lock entries.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs::{self, File, ReadDir},
    io::Read,
    path::Path,
    time::Instant,
};

use super::{LockError, LockInput, Mode};
use crate::{
    ExitCode,
    checksum::{Checksum, Domain, Entry, EntryKind, checksum},
    executable::{EntryFiles, ExecutableParts, approval_parts, executable_parts},
    fetch::{FetchError, FetchOptions, FetchRequest, Target, fetch_all},
    git::{CacheRepo, Commit, FetchUrl, read_entries},
    lock::{Approval, ApprovalKind, DepRef, Lock, LockedPackage, approval_manifest},
    manifest::{self, Agent},
    output::diagnostic::Diagnostic,
    registry::{Fetched, Mismatch, PackageKey, PublishRecord, verify_record},
    resolve::{
        model::Origin,
        path_catalog::{path_package_diagnostic, source_directory},
        solve::{Chosen, Solution},
        version::V,
    },
    source::SourceId,
    store::{Limits, NamePolicy, Store, policy::check_entries},
};

/// Check the recorded checksums of all local path packages.
pub fn paths_match(existing: &Lock, manifest_dir: &Path) -> Result<bool, LockError> {
    for record in &existing.path_marketplaces {
        if crate::marketplace::folder::read(manifest_dir, &record.path)
            .map_err(LockError::Root)?
            .record
            != *record
        {
            return Ok(false);
        }
    }
    trees_match(existing, manifest_dir)
}

pub(super) fn trees_match(existing: &Lock, manifest_dir: &Path) -> Result<bool, LockError> {
    for pkg in &existing.packages {
        if path_source(&pkg.source).is_some()
            && pkg.checksum
                != path_checksum(manifest_dir, &pkg.source, pkg.via.as_deref(), &pkg.name)?
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Snapshot a path package using the same exclusions and limits as lock generation.
pub(crate) fn store_path_package(
    package: &LockedPackage,
    manifest_dir: &Path,
    store: &Store,
) -> Result<(), LockError> {
    let relative = path_source(&package.source).expect("path package");
    let directory = source_directory(manifest_dir, &package.source, package.via.as_deref())
        .map_err(|message| LockError::Root(path_package_diagnostic(relative, &message)))?;
    let limits = Limits::default();
    let entries = path_entries(&directory, limits, package.via.is_some(), None)
        .map_err(|diagnostic| path_policy_error(&package.name, diagnostic))?;
    store
        .add_tree(&entries, &package.checksum, NamePolicy::Host, limits)
        .map_err(|error| path_policy_error(&package.name, error.into()))?;
    Ok(())
}

pub(super) fn build(
    solution: &Solution,
    input: &LockInput<'_>,
    existing: &BTreeMap<&SourceId, &LockedPackage>,
    cache_dir: &Path,
    store: &Store,
    fetch: &FetchOptions,
    recheck: &dyn crate::resolve::recheck::Recheck,
) -> Result<(Lock, Vec<Diagnostic>), LockError> {
    let names = lock_names(solution)?;
    let previous = |source| {
        existing
            .get(source)
            .copied()
            .filter(|_| !matches!(input.mode, Mode::Fresh))
    };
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
        if path_source(source).is_some() {
            let via = chosen
                .source
                .via_marketplace
                .as_deref()
                .filter(|via| via.starts_with("path+"));
            let entries = read_path_entries(input.manifest_dir, source, via, name)?;
            let checksum = hash_path_entries(name, &entries, Limits::default())?;
            let approvals = carry_approvals(
                name,
                &entries,
                existing.get(source).copied(),
                without.get(source),
            )?;
            materialized.insert(source, (None, via.map(str::to_owned), checksum, approvals));
        } else {
            let (request, via) = fetch_request(chosen, name, previous(source))?;
            git_packages.push((chosen, via));
            requests.push(request);
        }
    }

    let targets: Vec<_> = git_packages
        .iter()
        .zip(&requests)
        .map(|((chosen, via), request)| crate::resolve::recheck::Target {
            name: request.name.clone(),
            source: chosen.source.id.clone(),
            via: via.clone(),
            version: match &chosen.candidate.v {
                V::Tagged(version) => Some(version.clone()),
                V::Fixed(_) => None,
            },
            commit: Some(chosen.candidate.commit.as_str().to_owned()),
            checksum: request.expected.clone(),
        })
        .collect();
    let recheck_warnings = recheck
        .check(crate::resolve::recheck::Phase::ResolvedFetch, &targets)
        .map_err(LockError::Root)?;
    for ((_, via), request) in git_packages.iter().zip(&requests) {
        if via
            .as_deref()
            .is_some_and(|via| via.starts_with("registry:"))
            && let Some(checksum) = &request.expected
            && store.contains(checksum)
        {
            store
                .verify(checksum)
                .map_err(|error| named_fetch_error(&request.name, error.into()))?;
        }
    }
    let results = fetch_all(store, cache_dir, requests.clone(), fetch, &|_| {});
    for ((chosen, via), (request, result)) in git_packages
        .into_iter()
        .zip(requests.into_iter().zip(results))
    {
        let source = &chosen.source.id;
        let fetched = result.map_err(|error| named_fetch_error(&request.name, error))?;
        if let Origin::Registry(state) = &chosen.candidate.origin {
            verify_registry_tree(
                &request,
                &fetched.commit,
                chosen
                    .source
                    .registry
                    .as_ref()
                    .expect("registry source checked by fetch_request"),
                &state.record,
                cache_dir,
                fetch,
            )?;
        }
        let commit = fetched.commit.to_string();
        if let Some(previous) = previous(source)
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
        let entries = store
            .verified_entries(&fetched.checksum)
            .map_err(|error| named_fetch_error(&request.name, error.into()))?;
        let approvals = carry_approvals(
            &request.name,
            &entries,
            existing.get(source).copied(),
            without.get(source),
        )?;
        materialized.insert(source, (Some(commit), via, fetched.checksum, approvals));
    }

    let mut locked = Vec::with_capacity(solution.chosen.len());
    for chosen in &solution.chosen {
        let source = &chosen.source.id;
        let (commit, via, checksum, approvals) = materialized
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
            agents: Vec::new(),
            approvals,
            agent_trust: trusted.map_or_else(BTreeMap::new, |pkg| pkg.agent_trust.clone()),
        });
    }
    let mut agents = {
        let packages = locked.iter().map(|pkg| (&pkg.source, pkg)).collect();
        let roots = solution
            .root_edges
            .iter()
            .map(|edge| (&edge.source.id, edge.agents.clone()));
        requested_agents(&packages, roots)
            .expect("the solution includes every dependency")
            .into_iter()
            .map(|(source, agents)| (source.clone(), agents.into_values().collect()))
            .collect::<BTreeMap<_, _>>()
    };
    for pkg in &mut locked {
        pkg.agents = agents
            .remove(&pkg.source)
            .expect("package is reachable from a root");
    }
    locked.sort_unstable_by(|a, b| a.source.cmp(&b.source));
    Ok((Lock::new(locked), recheck_warnings))
}

fn carry_approvals(
    name: &str,
    entries: &[Entry],
    old: Option<&LockedPackage>,
    without: Option<&BTreeSet<String>>,
) -> Result<Vec<Approval>, LockError> {
    let Some(old) = old else {
        return Ok(Vec::new());
    };
    if old.approvals.is_empty() {
        return Ok(Vec::new());
    }
    let executable = executable_parts(entries, &EntryFiles::new(entries))
        .map_err(|error| executable_error(name, error))?;
    let manifest = approval_manifest(entries).map_err(|error| executable_error(name, error))?;
    let computed: BTreeSet<_> = approval_parts(&executable)
        .filter(|part| {
            let identity = crate::agents::PartId::from(*part);
            !without
                .into_iter()
                .flatten()
                .any(|exclusion| identity.excluded_by(exclusion))
        })
        .map(|part| Approval::for_part(part, &manifest).0)
        .collect();
    Ok(old
        .approvals
        .iter()
        .filter(|approval| computed.contains(*approval))
        .cloned()
        .collect())
}

fn executable_error(name: &str, error: impl std::fmt::Display) -> LockError {
    LockError::Mismatch(Diagnostic::from(
        crate::agents::AdapterError::invalid_package(name, error),
    ))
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

type Targets = BTreeMap<&'static str, Agent>;

pub(super) fn requested_agents<'a>(
    packages: &BTreeMap<&'a SourceId, &'a LockedPackage>,
    roots: impl IntoIterator<Item = (&'a SourceId, Vec<Agent>)>,
) -> Option<BTreeMap<&'a SourceId, Targets>> {
    let mut agents = BTreeMap::<_, Targets>::new();
    let mut pending: VecDeque<_> = roots
        .into_iter()
        .map(|(source, targets)| {
            (
                source,
                targets
                    .into_iter()
                    .map(|agent| (agent.as_str(), agent))
                    .collect::<Targets>(),
            )
        })
        .collect();
    // Visit even an empty target set once, then revisit only when new
    // targets arrive. This also terminates when the graph contains cycles.
    while let Some((source, inherited)) = pending.pop_front() {
        let first_visit = !agents.contains_key(source);
        let targets = agents.entry(source).or_default();
        let count = targets.len();
        targets.extend(inherited);
        if first_visit || targets.len() != count {
            for dep in &packages.get(source)?.dependencies {
                pending.push_back((&dep.source, targets.clone()));
            }
        }
    }
    Some(agents)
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

fn verify_registry_tree(
    request: &FetchRequest,
    commit: &Commit,
    key: &PackageKey,
    record: &PublishRecord,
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
    let failure = || {
        Diagnostic::new(
            format!("the verified Git tree does not match registry package {key}"),
            ExitCode::Failure,
        )
    };
    let manifest_error = |message: &str| LockError::Mismatch(failure().cause(message));
    let manifest_entry = entries
        .iter()
        .find(|entry| entry.path == "ks.toml")
        .filter(|entry| entry.kind != EntryKind::Symlink)
        .ok_or_else(|| manifest_error("the package requires a regular ks.toml"))?;
    let manifest_text = std::str::from_utf8(&manifest_entry.bytes)
        .map_err(|_| manifest_error("ks.toml is not valid UTF-8"))?;
    let manifest = manifest::parse(manifest_text).map_err(|error| {
        let mut diagnostic = failure().cause("the package has an invalid ks.toml");
        diagnostic.causes.extend(Diagnostic::from(error).causes);
        LockError::Mismatch(diagnostic)
    })?;
    let executable = executable_parts(&entries, &EntryFiles::new(&entries))
        .map_err(|error| executable_error(&request.name, error))?;
    let executables = registry_approvals(&executable, &manifest)
        .map_err(|reason| manifest_error(&reason))?
        .into_iter()
        .map(|approval| (approval.kind, approval.id, approval.digest, approval.powers))
        .collect();
    let fetched = Fetched {
        commit: commit.to_string(),
        tree_checksum: actual,
        manifest_name: manifest
            .package
            .map(|package| package.name)
            .ok_or_else(|| manifest_error("ks.toml has no package name"))?,
        executables,
    };
    verify_record(key, record, &fetched).map_err(|mismatches| {
        let mut diagnostic = failure();
        diagnostic
            .causes
            .extend(mismatches.into_iter().map(registry_mismatch_message));
        LockError::Mismatch(diagnostic)
    })
}

fn registry_approvals(
    executable: &ExecutableParts,
    manifest: &manifest::Manifest,
) -> Result<Vec<Approval>, String> {
    let approvals: Vec<_> = approval_parts(executable)
        .filter_map(|part| {
            let (approval, declared) = Approval::for_part(part, manifest);
            declared.map(|_| approval)
        })
        .collect();
    for (kind, _, declarations) in manifest.powers_tables() {
        if let Some(id) = declarations.keys().find(|id| {
            !approvals
                .iter()
                .any(|approval| kind == approval.kind && *id == &approval.id)
        }) {
            let reason = if executable
                .parts
                .iter()
                .any(|part| ApprovalKind::from(part.kind) == kind && part.id == *id)
            {
                "no supported agent runs this part"
            } else {
                "no such part was found"
            };
            return Err(format!(
                "ks.toml declares {} {id:?} but {reason}",
                kind.as_str()
            ));
        }
    }
    Ok(approvals)
}

fn registry_mismatch_message(mismatch: Mismatch) -> String {
    match mismatch {
        Mismatch::Commit => "the Git commit differs from the registry record".into(),
        Mismatch::Checksum => "the tree checksum differs from the registry record".into(),
        Mismatch::Name => "the package name in ks.toml differs from the registry name".into(),
        Mismatch::SourceOwner => "the GitHub source owner differs from the registry owner".into(),
        Mismatch::MissingExecutable(kind, id) => {
            format!("ks.toml is missing recorded {} {id:?}", kind.as_str())
        }
        Mismatch::UnexpectedExecutable(kind, id) => {
            format!("ks.toml declares unrecorded {} {id:?}", kind.as_str())
        }
        Mismatch::DuplicateExecutable(kind, id) => {
            format!("ks.toml declares duplicate {} {id:?}", kind.as_str())
        }
        Mismatch::ExecutableDigest(kind, id) => {
            format!("executable digest differs for {} {id:?}", kind.as_str())
        }
        Mismatch::ExecutablePowers(kind, id) => {
            format!("powers digest differs for {} {id:?}", kind.as_str())
        }
    }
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

fn path_checksum(
    base: &Path,
    source: &SourceId,
    via: Option<&str>,
    name: &str,
) -> Result<Checksum, LockError> {
    let entries = read_path_entries(base, source, via, name)?;
    hash_path_entries(name, &entries, Limits::default())
}

/// Read a path package only when its contents still match the lock.
pub(crate) fn verified_path_entries(base: &Path, package: &LockedPackage) -> Option<Vec<Entry>> {
    path_source(&package.source)?;
    let entries =
        read_path_entries(base, &package.source, package.via.as_deref(), &package.name).ok()?;
    let checksum = hash_path_entries(&package.name, &entries, Limits::default()).ok()?;
    (checksum == package.checksum).then_some(entries)
}

fn read_path_entries(
    base: &Path,
    source: &SourceId,
    via: Option<&str>,
    name: &str,
) -> Result<Vec<Entry>, LockError> {
    let relative = path_source(source).expect("path package");
    let directory = source_directory(base, source, via)
        .map_err(|message| LockError::Root(path_package_diagnostic(relative, &message)))?;
    path_entries(&directory, Limits::default(), via.is_some(), None)
        .map_err(|diagnostic| path_policy_error(name, diagnostic))
}

pub(super) fn hash_path_entries(
    name: &str,
    entries: &[Entry],
    limits: Limits,
) -> Result<Checksum, LockError> {
    check_entries(entries, NamePolicy::Host, limits)
        .map_err(|err| path_policy_error(name, err.into()))?;
    checksum(Domain::Tree, entries)
        .map_err(|err| path_policy_error(name, Diagnostic::new(err.to_string(), ExitCode::Failure)))
}

fn path_policy_error(name: &str, mut diagnostic: Diagnostic) -> LockError {
    let headline = std::mem::replace(
        &mut diagnostic.headline,
        format!("cannot read path package `{name}`"),
    );
    diagnostic.causes.insert(0, headline);
    LockError::Root(diagnostic)
}

/// Read a tree within the package limits and a caller's diagnostic deadline.
pub(crate) fn read_path_entries_until(
    directory: &Path,
    deadline: Instant,
) -> Result<Vec<Entry>, Diagnostic> {
    path_entries(directory, Limits::default(), false, Some(deadline))
}

fn path_entries(
    directory: &Path,
    limits: Limits,
    refuse_symlinks: bool,
    deadline: Option<Instant>,
) -> Result<Vec<Entry>, Diagnostic> {
    let io_error = |err: std::io::Error| Diagnostic::new(err.to_string(), ExitCode::Failure);
    let mut directories: Vec<(String, ReadDir)> =
        vec![(String::new(), fs::read_dir(directory).map_err(io_error)?)];
    let mut entries = Vec::new();
    let mut visited = 0;
    let mut total = 0;
    while let Some((prefix, children)) = directories.last_mut() {
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            return Err(Diagnostic::problem("the tree read exceeded its time limit"));
        }
        let Some(child) = children.next() else {
            directories.pop();
            continue;
        };
        let child = child.map_err(io_error)?;
        if deadline.is_some() {
            visited += 1;
            if visited > limits.max_entries {
                return Err(Diagnostic::problem(format!(
                    "the tree exceeds the limit of {} entries",
                    limits.max_entries
                )));
            }
        }
        let name = child.file_name().into_string().map_err(|name| {
            Diagnostic::new(format!("non-UTF-8 name {name:?}"), ExitCode::Failure)
        })?;
        if name == ".git" || (deadline.is_none() && prefix.is_empty() && name == "ks.lock") {
            continue;
        }
        let path = format!("{prefix}{name}");
        let kind = child.file_type().map_err(io_error)?;
        if kind.is_dir() {
            directories.push((
                format!("{path}/"),
                fs::read_dir(child.path()).map_err(io_error)?,
            ));
            continue;
        }
        if entries.len() == limits.max_entries {
            return Err(Diagnostic::new(
                format!(
                    "package exceeds the limit of {} entries",
                    limits.max_entries
                ),
                ExitCode::Failure,
            )
            .cause(format!("encountered another entry at {path}"))
            .help("reduce the package entry count"));
        }
        let (kind, bytes) = if kind.is_symlink() {
            if refuse_symlinks {
                return Err(Diagnostic::problem(format!(
                    "symlink at {path:?} is not allowed in a folder marketplace plugin"
                )));
            }
            let target = fs::read_link(child.path()).map_err(io_error)?;
            (
                EntryKind::Symlink,
                target.as_os_str().as_encoded_bytes().to_vec(),
            )
        } else if kind.is_file() {
            let metadata = child.metadata().map_err(io_error)?;
            check_path_size(&path, metadata.len(), total, limits)?;
            let max = limits.max_file_bytes.min(limits.max_total_bytes - total);
            let mut bytes = Vec::new();
            File::open(child.path())
                .map_err(io_error)?
                .take(max as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(io_error)?;
            #[cfg(unix)]
            let kind = {
                use std::os::unix::fs::PermissionsExt;
                if metadata.permissions().mode() & 0o100 == 0 {
                    EntryKind::File
                } else {
                    EntryKind::Executable
                }
            };
            #[cfg(not(unix))]
            let kind = EntryKind::File;
            (kind, bytes)
        } else {
            return Err(Diagnostic::new(
                format!("unsupported file type at {path:?}"),
                ExitCode::Failure,
            ));
        };
        check_path_size(&path, bytes.len() as u64, total, limits)?;
        total += bytes.len();
        entries.push(Entry { path, kind, bytes });
    }
    Ok(entries)
}

fn check_path_size(path: &str, size: u64, total: usize, limits: Limits) -> Result<(), Diagnostic> {
    if size > limits.max_file_bytes as u64 {
        return Err(Diagnostic::new(
            format!(
                "package entry {path} exceeds the size limit of {} bytes",
                limits.max_file_bytes
            ),
            ExitCode::Failure,
        )
        .cause(format!("the entry is {size} bytes"))
        .help("reduce the file or symlink target size"));
    }
    if size > (limits.max_total_bytes - total) as u64 {
        return Err(Diagnostic::new(
            format!(
                "package exceeds the total size limit of {} bytes at {path}",
                limits.max_total_bytes
            ),
            ExitCode::Failure,
        )
        .cause(format!(
            "the package already uses {total} bytes and this entry adds {size} bytes"
        ))
        .help("reduce the package size"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carry_over_respects_source_specific_skips_and_changes_only_the_edited_lsp() {
        let mut entries: Vec<_> = [
            (
                ".lsp.json",
                r#"{"one":{"command":"fixture"},"two":{"command":"fixture"}}"#,
            ),
            (
                "skills/fixture/SKILL.md",
                "---\nhooks: {Stop: [{hooks: [{command: fixture}]}]}\n---\n",
            ),
            (
                "agents/fixture.md",
                "---\nhooks: {Stop: [{hooks: [{command: fixture}]}]}\n---\n",
            ),
            ("README.md", "original"),
        ]
        .into_iter()
        .map(|(path, content)| Entry {
            path: path.into(),
            kind: EntryKind::File,
            bytes: content.as_bytes().into(),
        })
        .collect();
        let parts = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
        let mut lock = LockedPackage {
            name: "demo".into(),
            version: None,
            source: crate::source::SourceId::path("demo").unwrap(),
            via: None,
            commit: None,
            dependencies: vec![],
            without: vec![],
            agents: vec![],
            agent_trust: Default::default(),
            checksum: checksum(Domain::Tree, &entries).unwrap(),
            approvals: parts
                .parts
                .iter()
                .map(|part| Approval::for_part(part, &Default::default()).0)
                .collect(),
        };
        entries[3].bytes = b"unrelated documentation edit".to_vec();
        let without = BTreeSet::from(["hook:stop".into()]);
        let carried = carry_approvals("demo", &entries, Some(&lock), Some(&without)).unwrap();
        assert_eq!(carried.len(), 3);
        assert!(
            carried
                .iter()
                .any(|part| part.id == "skills/fixture/SKILL.md:stop:0:0")
        );
        lock.approvals = carried;
        entries[0].bytes = br#"{"one":{"command":"changed"},"two":{"command":"fixture"}}"#.to_vec();
        let carried = carry_approvals("demo", &entries, Some(&lock), None).unwrap();
        assert_eq!(carried.len(), 2);
        assert!(carried.iter().any(|part| part.id == "two"));
        assert!(!carried.iter().any(|part| part.id == "one"));
        let without = BTreeSet::from(["lsp:two".into(), "skills/fixture".into()]);
        assert!(
            carry_approvals("demo", &entries, Some(&lock), Some(&without))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn registry_verification_rejects_a_declaration_for_a_part_no_supported_agent_runs() {
        let entries = [Entry {
            path: "agents/fixture.md".into(),
            kind: EntryKind::File,
            bytes: b"---\nhooks: {PreToolUse: [{hooks: [{command: fixture}]}]}\n---\n".to_vec(),
        }];
        let selection = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
        let manifest = manifest::parse("[hooks.\"agents/fixture.md:pre_tool_use:0:0\"]").unwrap();

        assert_eq!(
            registry_approvals(&selection, &manifest).unwrap_err(),
            "ks.toml declares hook \"agents/fixture.md:pre_tool_use:0:0\" but no supported agent runs this part"
        );
        assert!(
            registry_approvals(&selection, &manifest::Manifest::default())
                .unwrap()
                .is_empty()
        );
    }
}
