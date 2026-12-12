//! Parallel fetch driver with checksum verification.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use crate::checksum::{self, Checksum, Domain};
use crate::git::{self, CacheRepo, Commit, FetchUrl, Git, RefSpec};
use crate::source::SourceId;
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
    pub cached: bool,
}

#[derive(Clone, Debug)]
pub struct FetchOptions {
    pub jobs: usize,
    pub limits: git::Limits,
    pub policy: NamePolicy,
    pub git: Git,
}

impl Default for FetchOptions {
    fn default() -> Self {
        Self {
            jobs: thread::available_parallelism().map_or(1, |count| count.get().min(8)),
            limits: git::Limits::default(),
            policy: NamePolicy::Host,
            git: Git::default(),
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
/// Requests with the same identity, subdirectory, target and expected checksum
/// share the first request's transport. Each request receives a start and a
/// terminal event under its own name. Callbacks can run on different threads.
/// A job count of zero uses one worker.
pub fn fetch_all(
    store: &Store,
    cache_dir: &Path,
    requests: Vec<FetchRequest>,
    options: &FetchOptions,
    on_event: &(dyn Fn(FetchEvent) + Sync),
) -> Vec<Result<Fetched, FetchError>> {
    let groups = group_requests(&requests);
    let jobs = groups.len().min(options.jobs.max(1));
    let queue = Mutex::new(groups.into_iter());
    let results: Vec<_> = requests.iter().map(|_| OnceLock::new()).collect();
    thread::scope(|scope| {
        for _ in 0..jobs {
            scope.spawn(|| {
                loop {
                    let group = queue.lock().expect("fetch queue poisoned").next();
                    let Some(indices) = group else { break };
                    let request = &requests[indices[0]];
                    let mut shared = None;
                    for index in indices {
                        let name = &requests[index].name;
                        let result = catch_request(name, || {
                            on_event(FetchEvent::Started { name: name.clone() });
                        })
                        .and_then(|()| {
                            let (result, duration) = shared.get_or_insert_with(|| {
                                let started = Instant::now();
                                let fetched = catch_request(&request.name, || {
                                    fetch_one(store, cache_dir, request, options)
                                })
                                .and_then(|result| result);
                                (fetched, started.elapsed())
                            });
                            named_result(result.clone(), name).map(|fetched| (fetched, *duration))
                        });
                        let event = match &result {
                            Err(_) => FetchEvent::Failed { name: name.clone() },
                            Ok((fetched, _)) if fetched.cached => {
                                FetchEvent::Cached { name: name.clone() }
                            }
                            Ok((_, elapsed)) => FetchEvent::Fetched {
                                name: name.clone(),
                                elapsed: *elapsed,
                            },
                        };
                        let notified = catch_request(name, || on_event(event));
                        results[index]
                            .get_or_init(|| notified.and(result.map(|(fetched, _)| fetched)));
                    }
                }
            });
        }
    });
    results
        .into_iter()
        .map(|result| result.into_inner().expect("each fetch request was handled"))
        .collect()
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
    catch_unwind(AssertUnwindSafe(task)).map_err(|_| FetchError::Internal {
        name: name.to_owned(),
    })
}

#[derive(Eq, Hash, PartialEq)]
enum TargetKey<'a> {
    Commit(&'a str),
    DefaultBranch,
    Branch(&'a str),
    Tag(&'a str),
    Rev(&'a str),
}

fn group_requests(requests: &[FetchRequest]) -> Vec<Vec<usize>> {
    let mut keys = HashMap::new();
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (index, request) in requests.iter().enumerate() {
        let target = match &request.target {
            Target::Commit(commit) => TargetKey::Commit(commit.as_str()),
            Target::Ref(RefSpec::DefaultBranch) => TargetKey::DefaultBranch,
            Target::Ref(RefSpec::Branch(name)) => TargetKey::Branch(name),
            Target::Ref(RefSpec::Tag(name)) => TargetKey::Tag(name),
            Target::Ref(RefSpec::Rev(oid)) => TargetKey::Rev(oid),
        };
        let key = (
            &request.identity,
            &request.subdir,
            target,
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

fn fetch_one(
    store: &Store,
    cache_dir: &Path,
    request: &FetchRequest,
    options: &FetchOptions,
) -> Result<Fetched, FetchError> {
    if let (Some(expected), Target::Commit(commit)) = (&request.expected, &request.target)
        && store.contains(expected)
    {
        return Ok(Fetched {
            name: request.name.clone(),
            identity: request.identity.clone(),
            commit: commit.clone(),
            tree_path: store.tree_path(expected),
            checksum: expected.clone(),
            cached: true,
        });
    }

    let repo = CacheRepo::new(cache_dir, &request.identity, options.git.clone());
    let commit = match &request.target {
        Target::Commit(commit) => commit.clone(),
        Target::Ref(reference) => repo.head_of(&request.fetch, reference.clone())?,
    };
    repo.ensure_commit(&request.fetch, &commit)?;
    let limits = &options.limits;
    let entries = git::read_entries(&repo, &commit, request.subdir.as_deref(), limits)?;
    let checksum = checksum::checksum(Domain::Tree, &entries)?;
    if let Some(expected) = &request.expected
        && *expected != checksum
    {
        return Err(FetchError::ChecksumMismatch {
            name: request.name.clone(),
            source: request.identity.clone(),
            commit: Box::new(commit),
            expected: expected.clone(),
            actual: checksum,
        });
    }
    let store_limits = store::Limits {
        max_entries: limits.max_entries,
        max_total_bytes: limits.max_total_bytes,
        max_file_bytes: limits.max_file_bytes,
    };
    let tree_path = store.add_tree(&entries, &checksum, options.policy, store_limits)?;
    Ok(Fetched {
        name: request.name.clone(),
        identity: request.identity.clone(),
        commit,
        checksum,
        tree_path,
        cached: false,
    })
}

#[cfg(test)]
mod tests;
