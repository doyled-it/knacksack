//! Parallel fetch driver with checksum verification.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use crate::checksum::{self, Checksum, Domain};
use crate::git::{self, CacheRepo, Commit, FetchUrl, Git, RefSpec};
use crate::source::{SourceId, normalize_subdir};
use crate::store::{self, NamePolicy, Store};

mod error;
pub use error::{FetchDiagnostic, FetchError};

#[derive(Clone)]
pub struct FetchRequest {
    pub name: String,
    pub identity: SourceId,
    pub fetch: FetchUrl,
    pub subdir: Option<String>,
    pub target: Target,
    pub expected: Option<Checksum>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Target {
    Commit(Commit),
    Ref(RefSpec),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Fetched {
    pub name: String,
    pub identity: SourceId,
    pub commit: Commit,
    pub checksum: Checksum,
    pub tree_path: PathBuf,
    /// The expected tree was already present and Git did not supply its contents.
    /// Directory presence is trusted unless [FetchOptions::verify_cached] is set.
    pub cached: bool,
}

#[derive(Clone, Debug)]
pub struct FetchOptions {
    pub jobs: usize,
    pub limits: git::Limits,
    /// Override the store caps. By default the store uses the same caps as Git.
    pub store_limits: Option<store::Limits>,
    pub policy: NamePolicy,
    pub git: Git,
    /// Verify an existing tree's contents before reusing it. Defaults to false.
    pub verify_cached: bool,
    /// Maximum wait for another operation holding a repository's cache lock.
    pub lock_timeout: Duration,
}

impl Default for FetchOptions {
    fn default() -> Self {
        Self {
            jobs: thread::available_parallelism().map_or(1, |count| count.get().min(8)),
            limits: git::Limits::default(),
            store_limits: None,
            policy: NamePolicy::Host,
            git: Git::default(),
            verify_cached: false,
            lock_timeout: git::cache::DEFAULT_LOCK_TIMEOUT,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FetchEvent {
    Started { name: String },
    Cached { name: String },
    Fetched { name: String, elapsed: Duration },
    Failed { name: String },
}

/// Fetch distinct requests concurrently and return one result per input in input order.
///
/// Each ref is resolved once per source identity using the first request's
/// transport. Fetches sharing an identity, normalized subdirectory, commit and
/// expected checksum use the first request's transport. All group members
/// receive a start event before the shared fetch, then one terminal event per
/// request. Callbacks can run on different threads and their panics are ignored.
/// A job count of zero uses one worker.
///
/// An existing directory at the expected tree path is trusted by default.
/// Enable [FetchOptions::verify_cached] to require matching cached contents
/// and report verification failures without refetching the tree. A request
/// naming a ref still checks that the resolved commit supplies the expected tree.
pub fn fetch_all(
    store: &Store,
    cache_dir: &Path,
    requests: Vec<FetchRequest>,
    options: &FetchOptions,
    on_event: &(dyn Fn(FetchEvent) + Sync),
) -> Vec<Result<Fetched, FetchError>> {
    if !requests.is_empty() {
        crate::progress::phase("Fetching packages", Some(requests.len()));
    }
    fetch_all_impl(
        store,
        cache_dir,
        requests,
        options,
        on_event,
        #[cfg(test)]
        &|_| {},
    )
}

#[cfg(test)]
enum TestPoint {
    AfterResolution,
    FetchOne,
}

fn fetch_all_impl(
    store: &Store,
    cache_dir: &Path,
    requests: Vec<FetchRequest>,
    options: &FetchOptions,
    on_event: &(dyn Fn(FetchEvent) + Sync),
    #[cfg(test)] hook: &(dyn Fn(TestPoint) + Sync),
) -> Vec<Result<Fetched, FetchError>> {
    let resolved = resolve_requests(
        &requests,
        cache_dir,
        options,
        #[cfg(test)]
        hook,
    );
    let groups = group_requests(&requests, &resolved);
    let results: Vec<_> = requests.iter().map(|_| OnceLock::new()).collect();
    parallel_for(groups, options.jobs, |indices| {
        for &index in &indices {
            notify(
                on_event,
                FetchEvent::Started {
                    name: requests[index].name.clone(),
                },
            );
        }
        let first = indices[0];
        let request = &requests[first];
        crate::progress::current(&request.name);
        let ref_member = indices
            .iter()
            .copied()
            .find(|&index| matches!(requests[index].target, Target::Ref(_)));
        // Keep a ref to fall back to when Git cannot fetch by SHA.
        let hinted_member = ref_member.or_else(|| {
            indices.iter().copied().find(|&index| {
                matches!(&requests[index].target, Target::Commit(commit) if commit.has_ref_hint())
            })
        });
        let target = &resolved[hinted_member.unwrap_or(first)];
        let started = Instant::now();
        let shared = match target {
            Ok(target) => catch_request(&request.name, || {
                fetch_one(
                    store,
                    cache_dir,
                    request,
                    target,
                    ref_member.is_some(),
                    options,
                    #[cfg(test)]
                    hook,
                )
            })
            .and_then(|result| result),
            Err(error) => Err(error.clone()),
        };
        let elapsed = started.elapsed();
        for index in indices {
            let name = &requests[index].name;
            crate::progress::step(name);
            let result = named_result(shared.clone(), name);
            let event = match &result {
                Err(_) => FetchEvent::Failed { name: name.clone() },
                Ok(fetched) if fetched.cached => FetchEvent::Cached { name: name.clone() },
                Ok(_) => FetchEvent::Fetched {
                    name: name.clone(),
                    elapsed,
                },
            };
            notify(on_event, event);
            results[index].get_or_init(|| result);
        }
    });
    results
        .into_iter()
        .map(|result| result.into_inner().expect("each fetch request was handled"))
        .collect()
}

fn parallel_for<T: Send>(work: Vec<T>, jobs: usize, run: impl Fn(T) + Sync) {
    let jobs = work.len().min(jobs.max(1));
    let queue = Mutex::new(work.into_iter());
    thread::scope(|scope| {
        for _ in 0..jobs {
            scope.spawn(|| {
                loop {
                    let item = queue.lock().expect("fetch queue poisoned").next();
                    let Some(item) = item else { break };
                    run(item);
                }
            });
        }
    });
}

fn notify(on_event: &(dyn Fn(FetchEvent) + Sync), event: FetchEvent) {
    let _ = catch_unwind(AssertUnwindSafe(|| on_event(event)));
}

fn named_result(
    mut result: Result<Fetched, FetchError>,
    name: &str,
) -> Result<Fetched, FetchError> {
    match &mut result {
        Ok(fetched) => name.clone_into(&mut fetched.name),
        Err(error) => error.set_name(name),
    }
    result
}

fn catch_request<T>(name: &str, task: impl FnOnce() -> T) -> Result<T, FetchError> {
    catch_unwind(AssertUnwindSafe(task)).map_err(|panic| {
        let cause = panic.downcast_ref::<String>().cloned().or_else(|| {
            panic
                .downcast_ref::<&str>()
                .map(|message| (*message).into())
        });
        FetchError::Internal {
            name: name.into(),
            cause,
        }
    })
}

#[derive(Eq, Hash, PartialEq)]
enum RefKey<'a> {
    DefaultBranch,
    Branch(&'a str),
    Tag(&'a str),
    Rev(&'a str),
}

impl<'a> From<&'a RefSpec> for RefKey<'a> {
    fn from(spec: &'a RefSpec) -> Self {
        match spec {
            RefSpec::DefaultBranch => Self::DefaultBranch,
            RefSpec::Branch(name) => Self::Branch(name),
            RefSpec::Tag(name) => Self::Tag(name),
            RefSpec::Rev(oid) => Self::Rev(oid),
        }
    }
}

struct ResolvedTarget {
    commit: Commit,
    subdir: Option<String>,
}

fn resolve_requests(
    requests: &[FetchRequest],
    cache_dir: &Path,
    options: &FetchOptions,
    #[cfg(test)] hook: &(dyn Fn(TestPoint) + Sync),
) -> Vec<Result<ResolvedTarget, FetchError>> {
    let mut keys = HashMap::new();
    let mut refs = Vec::new();
    let lookup: Vec<_> = requests
        .iter()
        .map(|request| {
            let Target::Ref(spec) = &request.target else {
                return None;
            };
            Some(
                *keys
                    .entry((&request.identity, RefKey::from(spec)))
                    .or_insert_with(|| {
                        let index = refs.len();
                        refs.push((index, (request, spec)));
                        index
                    }),
            )
        })
        .collect();
    let commits: Vec<_> = refs.iter().map(|_| OnceLock::new()).collect();
    parallel_for(refs, options.jobs, |(index, (request, spec))| {
        commits[index].get_or_init(|| {
            catch_request(&request.name, || {
                let commit = cache_repo(cache_dir, request, options)
                    .head_of(&request.fetch, spec.clone())?;
                #[cfg(test)]
                hook(TestPoint::AfterResolution);
                Ok(commit)
            })
            .and_then(|result| result)
        });
    });
    requests
        .iter()
        .zip(lookup)
        .map(|(request, lookup)| {
            let commit = match &request.target {
                Target::Commit(commit) => commit.clone(),
                Target::Ref(_) => commits[lookup.expect("ref has a lookup")]
                    .get()
                    .expect("each ref was resolved")
                    .clone()?,
            };
            let subdir = request
                .subdir
                .as_deref()
                .map(normalize_subdir)
                .transpose()?;
            Ok(ResolvedTarget { commit, subdir })
        })
        .collect()
}

fn group_requests(
    requests: &[FetchRequest],
    resolved: &[Result<ResolvedTarget, FetchError>],
) -> Vec<Vec<usize>> {
    let mut keys = HashMap::new();
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (index, (request, target)) in requests.iter().zip(resolved).enumerate() {
        let Ok(target) = target else {
            groups.push(vec![index]);
            continue;
        };
        let key = (
            &request.identity,
            &target.subdir,
            target.commit.as_str(),
            &request.expected,
        );
        let group = *keys.entry(key).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[group].push(index);
    }
    groups
}

fn cache_repo(cache_dir: &Path, request: &FetchRequest, options: &FetchOptions) -> CacheRepo {
    CacheRepo::new(cache_dir, &request.identity, options.git.clone())
        .with_lock_timeout(options.lock_timeout)
}

fn fetch_one(
    store: &Store,
    cache_dir: &Path,
    request: &FetchRequest,
    target: &ResolvedTarget,
    check_ref_contents: bool,
    options: &FetchOptions,
    #[cfg(test)] hook: &(dyn Fn(TestPoint) + Sync),
) -> Result<Fetched, FetchError> {
    #[cfg(test)]
    hook(TestPoint::FetchOne);
    let commit = &target.commit;
    if !check_ref_contents
        && let Some(expected) = &request.expected
        && store.contains(expected)
    {
        if options.verify_cached {
            store.verify(expected)?;
        }
        return Ok(Fetched {
            name: request.name.clone(),
            identity: request.identity.clone(),
            commit: commit.clone(),
            tree_path: store.tree_path(expected),
            checksum: expected.clone(),
            cached: true,
        });
    }

    let repo = cache_repo(cache_dir, request, options);
    repo.ensure_commit(&request.fetch, commit)?;
    let limits = &options.limits;
    let entries = git::read_entries(&repo, commit, target.subdir.as_deref(), limits)?;
    let checksum = checksum::checksum(Domain::Tree, &entries)?;
    if let Some(expected) = &request.expected
        && *expected != checksum
    {
        return Err(FetchError::ChecksumMismatch {
            name: request.name.clone(),
            source: request.identity.clone(),
            commit: Box::new(commit.clone()),
            expected: expected.clone(),
            actual: checksum,
        });
    }
    let store_limits = options.store_limits.unwrap_or(store::Limits {
        max_entries: limits.max_entries,
        max_total_bytes: limits.max_total_bytes,
        max_file_bytes: limits.max_file_bytes,
    });
    let tree_path = store.add_tree(&entries, &checksum, options.policy, store_limits)?;
    if options.verify_cached {
        store.verify(&checksum)?;
    }
    Ok(Fetched {
        name: request.name.clone(),
        identity: request.identity.clone(),
        commit: commit.clone(),
        checksum,
        tree_path,
        cached: false,
    })
}

#[cfg(test)]
mod tests;
