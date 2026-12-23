//! Translate catalog data to PubGrub constraints.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fmt,
    ops::Bound::Included,
    sync::Arc,
};

use pubgrub::{
    Dependencies, DependencyConstraints, DependencyProvider, DerivationTree, Derived, External,
    PackageResolutionStatistics, PubGrubError, SelectedDependencies, Term,
};
use semver::{BuildMetadata, Version};

use super::{
    catalog::{Catalog, CatalogError},
    model::{Candidate, Candidates, Edge, Origin, Pin, SourceRef},
    solve::{
        Chosen, EdgeFact, Facts, LockedChoice, NoSolution, PinFact, Problem, RequestedBy,
        RetryableSkip, Solution, SolveError, SourceFacts, Warning,
    },
    version::{CommitId, Set, V, range_for_candidates, singleton},
};
use crate::{registry::YankKind, source::SourceId};

pub use super::solve::{Pkg, Reason};

const MAX_UNAVAILABLE: usize = 20;

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
enum Key {
    Package(Pkg),
    Context(SourceId, Option<String>),
}

impl Key {
    fn public(&self) -> Pkg {
        match self {
            Self::Package(pkg) => pkg.clone(),
            Self::Context(source, _) => Pkg::Source(source.clone()),
        }
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.public().fmt(f)
    }
}

#[derive(Debug)]
enum ProviderError {
    Restart,
    Failed(SolveError),
}

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Restart => f.write_str("the candidate domain changed"),
            Self::Failed(error) => error.fmt(f),
        }
    }
}
impl std::error::Error for ProviderError {}

type Context = Option<String>;
type ManifestKey = (SourceId, Context, V, CommitId);
type ConstraintMap = DependencyConstraints<Key, Set>;
type DependencyResult = Dependencies<Key, Set, Reason>;

#[derive(Default)]
struct State {
    sources: BTreeMap<SourceId, SourceData>,
    names: BTreeMap<String, Vec<SourceId>>,
    display_names: BTreeMap<SourceId, String>,
    manifests: BTreeMap<ManifestKey, Result<Vec<Edge>, CatalogError>>,
    pins: BTreeMap<(SourceId, Context, Pin), Result<CommitId, CatalogError>>,
    moved_pins: BTreeMap<(SourceId, Context, String), CommitId>,
    unavailable: BTreeMap<SourceId, Vec<Reason>>,
    facts: Facts,
    recorded_edges: BTreeMap<(Option<SourceId>, Option<V>), Vec<usize>>,
}

struct SourceData {
    contexts: BTreeMap<Context, SourceRef>,
    versions: BTreeMap<V, Candidate>,
    tagged: Vec<Version>,
    preferred: Option<V>,
    default: Option<V>,
    tag_moved: Option<(String, CommitId)>,
    moved_tag: Option<(V, Candidate)>,
    excluded_commits: BTreeSet<CommitId>,
    queried: bool,
}

impl SourceData {
    fn new(
        source: SourceRef,
        candidates: Candidates,
        locked: Option<&LockedChoice>,
        upgrade: bool,
    ) -> Result<Self, SolveError> {
        let mut versions = BTreeMap::new();
        let mut tagged = Vec::new();
        let mut preferred = None;
        let mut tag_moved = None;
        let mut moved_tag = None;
        let mut seen = BTreeSet::new();
        let mut excluded_commits = BTreeSet::new();
        for mut candidate in candidates.tagged {
            let V::Tagged(version) = &candidate.v else {
                continue;
            };
            let first = seen.insert(version.clone());
            debug_assert!(first, "catalog returned duplicate tagged version {version}");
            if !first {
                continue;
            }
            let matching_lock = locked.filter(|lock| lock.version.as_ref() == Some(version));
            if let Origin::Registry(state) = &candidate.origin {
                match state.yank {
                    Some(YankKind::Malware) if matching_lock.is_some() => {
                        return Err(SolveError::LockedMalware {
                            source: source.id,
                            version: version.clone(),
                        });
                    }
                    Some(YankKind::Malware) => {
                        excluded_commits.insert(candidate.commit);
                        continue;
                    }
                    Some(YankKind::Yank)
                        if !matching_lock.is_some_and(|lock| !upgrade || lock.allow_yanked) =>
                    {
                        excluded_commits.insert(candidate.commit);
                        continue;
                    }
                    _ => {}
                }
            }
            tagged.push(version.clone());
            if let Some(lock) = matching_lock.filter(|_| !upgrade) {
                preferred = Some(candidate.v.clone());
                if let Origin::Tag(tag) = &candidate.origin
                    && let Some(commit) = &lock.commit
                    && *commit != candidate.commit
                {
                    // Reserve a distinct key for an explicit pin to the
                    // current commit. An unpinned solve keeps the locked commit
                    // even if that commit turns out to be unreadable.
                    let mut key = version.clone();
                    key.build = BuildMetadata::new(&format!("moved.{}", candidate.commit.as_str()))
                        .expect("valid build metadata");
                    tagged.push(key.clone());
                    moved_tag = Some((V::Tagged(key), candidate.clone()));
                    tag_moved = Some((tag.clone(), candidate.commit.clone()));
                    candidate.commit = commit.clone();
                }
            }
            versions.insert(candidate.v.clone(), candidate);
        }
        let locked_commit = locked
            .filter(|lock| !upgrade && lock.version.is_none())
            .and_then(|lock| lock.commit.as_ref())
            .filter(|commit| !excluded_commits.contains(*commit));
        if let Some(commit) = locked_commit {
            if let Some(candidate) = versions
                .values()
                .rev()
                .find(|candidate| candidate.commit == *commit)
            {
                preferred = Some(candidate.v.clone());
            } else {
                let v = V::Fixed(commit.clone());
                preferred = Some(v.clone());
                versions.insert(
                    v.clone(),
                    Candidate {
                        v,
                        commit: commit.clone(),
                        origin: Origin::Default,
                    },
                );
            }
        }
        let default = candidates
            .default
            .filter(|candidate| {
                versions.is_empty() && !excluded_commits.contains(&candidate.commit)
            })
            .map(|candidate| {
                let key = candidate.v.clone();
                versions.insert(key.clone(), candidate);
                key
            });
        Ok(Self {
            contexts: BTreeMap::from([(source.via_marketplace.clone(), source)]),
            versions,
            tagged,
            preferred,
            default,
            tag_moved,
            moved_tag,
            excluded_commits,
            queried: false,
        })
    }

    fn choose(&self, range: &Set) -> Option<V> {
        self.preferred
            .iter()
            .chain(
                self.versions
                    .keys()
                    .rev()
                    .filter(|v| matches!(v, V::Tagged(_))),
            )
            .chain(self.default.iter())
            .chain(self.versions.keys().filter(|v| matches!(v, V::Fixed(_))))
            .find(|v| range.contains(v))
            .cloned()
    }

    fn pin_range(&mut self, commit: CommitId) -> Result<Set, ProviderError> {
        if self
            .moved_tag
            .as_ref()
            .is_some_and(|(_, candidate)| candidate.commit == commit)
        {
            let (key, candidate) = self.moved_tag.take().expect("moved tag was present");
            self.versions.insert(key, candidate);
            if self.queried {
                return Err(ProviderError::Restart);
            }
        }
        let matching: Set = self
            .versions
            .iter()
            .filter(|(_, candidate)| candidate.commit == commit)
            .map(|(v, _)| {
                (
                    std::ops::Bound::Included(v.clone()),
                    std::ops::Bound::Included(v.clone()),
                )
            })
            .collect();
        if !matching.is_empty() {
            return Ok(matching);
        }
        if self.excluded_commits.contains(&commit) {
            return Ok(Set::empty());
        }
        let v = V::Fixed(commit.clone());
        self.versions.insert(
            v.clone(),
            Candidate {
                v: v.clone(),
                commit,
                origin: Origin::Pin,
            },
        );
        if self.queried {
            // PubGrub may have learned that an earlier range had no versions.
            return Err(ProviderError::Restart);
        }
        Ok(singleton(v))
    }
}

pub(super) fn resolve(catalog: &dyn Catalog, problem: &Problem) -> Result<Solution, SolveError> {
    Provider::new(catalog, problem).solve()
}

struct Provider<'a> {
    catalog: &'a dyn Catalog,
    problem: &'a Problem,
    roots: Vec<Edge>,
    state: RefCell<State>,
}

impl<'a> Provider<'a> {
    fn new(catalog: &'a dyn Catalog, problem: &'a Problem) -> Self {
        let mut roots = problem.roots.clone();
        sort_edges(&mut roots);
        Self {
            catalog,
            problem,
            roots,
            state: RefCell::default(),
        }
    }

    fn solve(mut self) -> Result<Solution, SolveError> {
        let selected = loop {
            match pubgrub::resolve(&self, Key::Package(Pkg::Root), root_version()) {
                Ok(selected) => break selected,
                Err(PubGrubError::NoSolution(tree)) => {
                    let state = self.state.into_inner();
                    return Err(SolveError::NoSolution(Box::new(NoSolution {
                        tree: public_tree(&tree, &mut BTreeMap::new()),
                        names: state.display_names,
                        facts: state.facts,
                    })));
                }
                Err(
                    PubGrubError::ErrorRetrievingDependencies { source, .. }
                    | PubGrubError::ErrorChoosingVersion { source, .. }
                    | PubGrubError::ErrorInShouldCancel(source),
                ) => match source {
                    ProviderError::Failed(error) => return Err(error),
                    ProviderError::Restart => {
                        let state = self.state.get_mut();
                        for source in state.sources.values_mut() {
                            source.queried = false;
                        }
                    }
                },
            }
        };
        self.solution(selected)
    }

    fn solution(self, selected: SelectedDependencies<Self>) -> Result<Solution, SolveError> {
        let state = self.state.into_inner();
        let mut contexts = BTreeMap::<SourceId, Vec<Context>>::new();
        let mut chosen = BTreeMap::new();
        let mut warnings = Vec::new();
        for key in selected.keys() {
            if let Key::Context(source, context) = key {
                contexts
                    .entry(source.clone())
                    .or_default()
                    .push(context.clone());
            }
        }
        for (id, data) in &state.sources {
            let Some(version) = selected.get(&Key::Package(Pkg::Source(id.clone()))) else {
                continue;
            };
            let candidate = data.versions[version].clone();
            if let Some(preferred) = &data.preferred
                && preferred != version
                && let Some(Reason::Unavailable {
                    message,
                    commit,
                    retryable,
                    ..
                }) = state.unavailable.get(id).and_then(|reasons| {
                    reasons.iter().find(|reason| {
                        matches!(
                            reason, Reason::Unavailable { version, .. } if version == preferred
                        )
                    })
                })
            {
                warnings.push(Warning::LockedUnavailable {
                    source: id.clone(),
                    version: preferred.clone(),
                    message: message.clone(),
                    commit: commit.clone(),
                    retryable: *retryable,
                });
            }
            if let (V::Tagged(version), Origin::Registry(registry)) =
                (&candidate.v, &candidate.origin)
                && registry.yank == Some(YankKind::Yank)
            {
                warnings.push(Warning::LockedYanked {
                    source: id.clone(),
                    version: version.clone(),
                });
            }
            let mut active = contexts.remove(id).unwrap_or_else(|| {
                vec![
                    data.contexts
                        .first_key_value()
                        .expect("a source has a context")
                        .0
                        .clone(),
                ]
            });
            active.sort();
            let mut edges = Vec::new();
            for context in active {
                let key = (
                    id.clone(),
                    context,
                    candidate.v.clone(),
                    candidate.commit.clone(),
                );
                edges.extend(
                    state.manifests[&key]
                        .as_ref()
                        .expect("chosen candidate is available")
                        .iter()
                        .cloned(),
                );
            }
            sort_edges(&mut edges);
            chosen.insert(id.clone(), (candidate, edges));
        }
        let mut incoming = BTreeMap::<SourceId, Vec<(Option<&SourceId>, &Edge)>>::new();
        // Roots come first, then selected parents in source order. Each
        // parent's edges are sorted before we walk them.
        for (parent, edges) in std::iter::once((None, self.roots.as_slice())).chain(
            chosen
                .iter()
                .map(|(id, (_, edges))| (Some(id), edges.as_slice())),
        ) {
            for edge in edges {
                incoming
                    .entry(edge.source.id.clone())
                    .or_default()
                    .push((parent, edge));
            }
        }
        let mut requesters = BTreeMap::new();
        for (id, edges) in incoming {
            let source = edges[0].1.source.clone();
            let version = &selected[&Key::Package(Pkg::Source(id.clone()))];
            let data = &state.sources[&id];
            let candidate = &data.versions[version];
            let mut moved = BTreeMap::new();
            if data.preferred.as_ref() == Some(version) {
                if let Some((tag, now)) = &data.tag_moved {
                    moved.insert(tag.clone(), now.clone());
                }
            } else if let Some(warning) = skipped_warning(&state, &id, data, version, &edges) {
                if let Warning::CandidateSkipped {
                    source,
                    skipped,
                    chosen,
                    message,
                    commit,
                    retryable: true,
                } = warning
                {
                    return Err(SolveError::RetryableCandidate(Box::new(RetryableSkip {
                        source,
                        skipped,
                        chosen,
                        message,
                        commit,
                    })));
                }
                warnings.push(warning);
            }
            for (_, edge) in &edges {
                if let Some(Pin::Tag(tag)) = &edge.pin
                    && let Some(now) = state.moved_pins.get(&(
                        id.clone(),
                        edge.source.via_marketplace.clone(),
                        tag.clone(),
                    ))
                    && now != &candidate.commit
                {
                    moved.insert(tag.clone(), now.clone());
                }
            }
            for (tag, now) in moved {
                let names: BTreeSet<_> = edges.iter().map(|(_, edge)| edge.name.clone()).collect();
                warnings.push(Warning::TagMoved {
                    source: id.clone(),
                    edge_names: names.into_iter().collect(),
                    tag,
                    version: match version {
                        V::Tagged(version) => Some(version.clone()),
                        V::Fixed(_) => None,
                    },
                    locked: candidate.commit.clone(),
                    now,
                });
            }
            let required_by = edges
                .into_iter()
                .map(|(parent, edge)| RequestedBy {
                    name: edge.name.clone(),
                    parent: parent.cloned(),
                    agents: edge.agents.clone(),
                })
                .collect();
            requesters.insert(id, (source, required_by));
        }
        Ok(Solution {
            chosen: chosen
                .into_iter()
                .map(|(id, (candidate, edges))| {
                    let (source, required_by) = requesters
                        .remove(&id)
                        .expect("selected source has an active edge");
                    Chosen {
                        source,
                        candidate,
                        edges,
                        required_by,
                    }
                })
                .collect(),
            root_edges: self.roots,
            warnings,
        })
    }

    fn constraints(
        &self,
        edges: &[Edge],
        parent: Option<&SourceId>,
        version: &V,
        state: &mut State,
    ) -> Result<DependencyResult, ProviderError> {
        if let Some(source) = parent
            && edges.iter().any(|edge| edge.source.id == *source)
        {
            return Err(ProviderError::Failed(SolveError::SelfDependency {
                source: source.clone(),
            }));
        }
        let mut constraints = ConstraintMap::default();
        for edge in edges {
            let source = &edge.source.id;
            let context = &edge.source.via_marketplace;
            state
                .display_names
                .entry(source.clone())
                .or_insert_with(|| edge.name.clone());
            if !state.sources.contains_key(source) {
                let candidates = self
                    .catalog
                    .candidates(&edge.source)
                    .map_err(|error| catalog_failure(state, error, &edge.source))?;
                state.facts.sources.insert(
                    source.clone(),
                    SourceFacts {
                        tagged: candidates
                            .tagged
                            .iter()
                            .filter_map(|candidate| match &candidate.v {
                                V::Tagged(v) => Some(v.clone()),
                                V::Fixed(_) => None,
                            })
                            .collect(),
                        has_default: candidates.default.is_some(),
                        has_fixed: false,
                        fetch: edge.source.fetch.clone(),
                        pins: Vec::new(),
                    },
                );
                let locked = self.problem.locked.0.get(source);
                let data = SourceData::new(
                    edge.source.clone(),
                    candidates,
                    locked,
                    self.problem.upgrade.includes(source),
                )
                .map_err(ProviderError::Failed)?;
                if let Some(info) = state.facts.sources.get_mut(source) {
                    info.has_fixed = data.versions.keys().any(|v| matches!(v, V::Fixed(_)));
                }
                state.sources.insert(source.clone(), data);
            }
            let data = state
                .sources
                .get_mut(source)
                .expect("source was registered");
            if !data.contexts.contains_key(context) {
                data.contexts.insert(context.clone(), edge.source.clone());
                if data.contexts.len() == 2 {
                    // A source previously supplied its own edges. Give each
                    // marketplace context a separate activation in the next run.
                    return Err(ProviderError::Restart);
                }
            }
            let mut range = range_for_candidates(&edge.req, &data.tagged);
            if let Some(pin) = &edge.pin {
                let locked = self
                    .problem
                    .locked
                    .0
                    .get(source)
                    .filter(|_| !self.problem.upgrade.includes(source))
                    .and_then(|lock| lock.commit.as_ref())
                    .filter(|_| matches!(pin, Pin::Tag(_) | Pin::Branch(_)));
                let result = state
                    .pins
                    .entry((source.clone(), context.clone(), pin.clone()))
                    .or_insert_with(|| {
                        if let Some(locked) = locked {
                            if let Pin::Tag(tag) = pin
                                && let Ok(now) = self.catalog.resolve_pin(&edge.source, pin)
                                && now != *locked
                            {
                                state
                                    .moved_pins
                                    .insert((source.clone(), context.clone(), tag.clone()), now);
                            }
                            return Ok(locked.clone());
                        }
                        self.catalog.resolve_pin(&edge.source, pin)
                    })
                    .clone();
                let commit = match result {
                    Ok(commit) => commit,
                    Err(CatalogError::Candidate { message, .. }) => {
                        return Ok(Dependencies::Unavailable(Reason::PinUnresolved {
                            source: source.clone(),
                            pin: pin.clone(),
                            parent: parent.cloned(),
                            message,
                        }));
                    }
                    Err(error) => return Err(catalog_failure(state, error, &edge.source)),
                };
                let pinned = data.pin_range(commit.clone())?;
                let facts = &mut state
                    .facts
                    .sources
                    .get_mut(source)
                    .expect("source facts")
                    .pins;
                for (start, end) in pinned.iter() {
                    if let (Included(start), Included(end)) = (start, end)
                        && start == end
                    {
                        let fact = PinFact {
                            requested: pin.clone(),
                            commit: commit.clone(),
                            as_version: start.clone(),
                        };
                        if !facts.contains(&fact) {
                            facts.push(fact);
                        }
                    }
                }
                range = range.intersection(&pinned);
            }
            let fact = EdgeFact {
                parent: parent.cloned(),
                parent_version: parent.map(|_| version.clone()),
                name: edge.name.clone(),
                source: source.clone(),
                req: edge.req.clone(),
                pin: edge.pin.clone(),
                range: range.clone(),
            };
            let recorded = state
                .recorded_edges
                .entry((fact.parent.clone(), fact.parent_version.clone()))
                .or_default();
            if !recorded
                .iter()
                .any(|&index| state.facts.edges[index] == fact)
            {
                recorded.push(state.facts.edges.len());
                state.facts.edges.push(fact);
            }
            merge(
                &mut constraints,
                Key::Package(Pkg::Source(source.clone())),
                range.clone(),
            );
            if data.contexts.len() > 1 {
                merge(
                    &mut constraints,
                    Key::Context(source.clone(), context.clone()),
                    range,
                );
            }
            let names = state.names.entry(edge.name.clone()).or_default();
            let index = names.iter().position(|id| id == source).unwrap_or_else(|| {
                names.push(source.clone());
                let index = u32::try_from(names.len() - 1).expect("name source index fits in u32");
                state
                    .facts
                    .name_sources
                    .insert((edge.name.clone(), index), source.clone());
                names.len() - 1
            });
            merge(
                &mut constraints,
                Key::Package(Pkg::Name(edge.name.clone())),
                singleton(name_version(index)),
            );
        }
        Ok(Dependencies::Available(constraints))
    }
}

impl DependencyProvider for Provider<'_> {
    type P = Key;
    type V = V;
    type VS = Set;
    type M = Reason;
    type Err = ProviderError;
    type Priority = (u32, bool, u8, std::cmp::Reverse<Key>);

    fn prioritize(
        &self,
        package: &Key,
        range: &Set,
        stats: &PackageResolutionStatistics,
    ) -> Self::Priority {
        let state = self.state.borrow();
        let (has_candidate, rank) = match package {
            Key::Package(Pkg::Root) => (true, 3),
            Key::Package(Pkg::Name(_)) => (true, 0),
            Key::Package(Pkg::Source(source)) => (state.sources[source].choose(range).is_some(), 2),
            Key::Context(source, _) => (state.sources[source].choose(range).is_some(), 1),
        };
        (
            stats.conflict_count(),
            has_candidate,
            rank,
            std::cmp::Reverse(package.clone()),
        )
    }

    fn choose_version(&self, package: &Key, range: &Set) -> Result<Option<V>, ProviderError> {
        let mut state = self.state.borrow_mut();
        Ok(match package {
            Key::Package(Pkg::Root) => Some(root_version()).filter(|v| range.contains(v)),
            Key::Package(Pkg::Name(name)) => (0..state.names[name].len())
                .map(name_version)
                .find(|v| range.contains(v)),
            Key::Package(Pkg::Source(id)) | Key::Context(id, _) => {
                let data = state.sources.get_mut(id).expect("source was registered");
                data.queried = true;
                data.choose(range)
            }
        })
    }

    fn get_dependencies(
        &self,
        package: &Key,
        version: &V,
    ) -> Result<DependencyResult, ProviderError> {
        let mut state = self.state.borrow_mut();
        let (source, context, load_manifest) = match package {
            Key::Package(Pkg::Root) => {
                return self.constraints(&self.roots, None, version, &mut state);
            }
            Key::Package(Pkg::Name(_)) => {
                return Ok(Dependencies::Available(ConstraintMap::default()));
            }
            Key::Package(Pkg::Source(source)) => {
                let data = &state.sources[source];
                (
                    source,
                    data.contexts
                        .first_key_value()
                        .expect("a source has a context")
                        .0,
                    data.contexts.len() == 1,
                )
            }
            Key::Context(source, context) => {
                (source, context, state.sources[source].contexts.len() > 1)
            }
        };
        let edges = if load_manifest {
            let data = &state.sources[source];
            let candidate = &data.versions[version];
            let key = (
                source.clone(),
                context.clone(),
                candidate.v.clone(),
                candidate.commit.clone(),
            );
            let reference = data.contexts[context].clone();
            let candidate = candidate.clone();
            match state
                .manifests
                .entry(key)
                .or_insert_with(|| self.catalog.dependencies(&reference, &candidate))
                .clone()
            {
                Ok(mut edges) => {
                    sort_edges(&mut edges);
                    edges
                }
                Err(error) => {
                    return unavailable(&mut state, source, &candidate, error, &reference);
                }
            }
        } else {
            Vec::new()
        };
        let mut result = self.constraints(&edges, Some(source), version, &mut state)?;
        if let Key::Context(_, _) = package
            && let Dependencies::Available(constraints) = &mut result
        {
            merge(
                constraints,
                Key::Package(Pkg::Source(source.clone())),
                singleton(version.clone()),
            );
        }
        Ok(result)
    }
}

fn merge(constraints: &mut ConstraintMap, key: Key, range: Set) {
    constraints
        .entry(key)
        .and_modify(|prior| *prior = prior.intersection(&range))
        .or_insert(range);
}

fn skipped_warning(
    state: &State,
    id: &SourceId,
    data: &SourceData,
    chosen: &V,
    edges: &[(Option<&SourceId>, &Edge)],
) -> Option<Warning> {
    let V::Tagged(chosen_version) = chosen else {
        return None;
    };
    let unavailable = state.unavailable.get(id)?;
    let contexts: BTreeSet<_> = edges
        .iter()
        .map(|(_, edge)| &edge.source.via_marketplace)
        .collect();
    // A rejected parent or marketplace context may have tried a higher
    // version that the final set of edges could never have selected.
    let found = unavailable
        .iter()
        .filter_map(|reason| {
            let Reason::Unavailable {
                version: skipped @ V::Tagged(version),
                ..
            } = reason
            else {
                return None;
            };
            let candidate = data.versions.get(skipped)?;
            if !version.cmp_precedence(chosen_version).is_gt()
                || !edges.iter().all(|(_, edge)| {
                    edge.req.matches(version)
                        && edge.pin.as_ref().is_none_or(|pin| {
                            state
                                .pins
                                .get(&(
                                    id.clone(),
                                    edge.source.via_marketplace.clone(),
                                    pin.clone(),
                                ))
                                .and_then(|result| result.as_ref().ok())
                                == Some(&candidate.commit)
                        })
                })
            {
                return None;
            }
            contexts.iter().find_map(|context| {
                let key = (
                    id.clone(),
                    (*context).clone(),
                    candidate.v.clone(),
                    candidate.commit.clone(),
                );
                let Err(CatalogError::Candidate {
                    message, retryable, ..
                }) = state.manifests.get(&key)?
                else {
                    return None;
                };
                Some((skipped, message, &candidate.commit, *retryable))
            })
        })
        .collect::<Vec<_>>();
    // A transient failure anywhere above the chosen version outranks a
    // permanent one, so the silent-downgrade check cannot be hidden behind it.
    let (skipped, message, commit, retryable) = *found
        .iter()
        .filter(|candidate| candidate.3)
        .max_by_key(|candidate| candidate.0)
        .or_else(|| found.iter().max_by_key(|candidate| candidate.0))?;
    Some(Warning::CandidateSkipped {
        source: id.clone(),
        skipped: skipped.clone(),
        chosen: chosen.clone(),
        message: message.clone(),
        commit: commit.clone(),
        retryable,
    })
}

fn unavailable(
    state: &mut State,
    source: &SourceId,
    candidate: &Candidate,
    error: CatalogError,
    reference: &SourceRef,
) -> Result<DependencyResult, ProviderError> {
    if source.as_str().starts_with("path+") {
        return Err(catalog_failure(state, error, reference));
    }
    let CatalogError::Candidate {
        message, retryable, ..
    } = error
    else {
        return Err(catalog_failure(state, error, reference));
    };
    let reason = Reason::Unavailable {
        source: source.clone(),
        version: candidate.v.clone(),
        commit: candidate.commit.clone(),
        retryable,
        message,
    };
    let reasons = state.unavailable.entry(source.clone()).or_default();
    if !reasons.contains(&reason) {
        reasons.push(reason.clone());
    }
    if reasons.len() > MAX_UNAVAILABLE {
        return Err(ProviderError::Failed(SolveError::TooManyUnavailable {
            source: source.clone(),
            reasons: reasons.clone(),
        }));
    }
    Ok(Dependencies::Unavailable(reason))
}

fn catalog_failure(state: &State, error: CatalogError, reference: &SourceRef) -> ProviderError {
    let source = match &error {
        CatalogError::Diagnostic(_) => {
            return ProviderError::Failed(SolveError::Catalog {
                error: Box::new(error),
                fetch: None,
            });
        }
        CatalogError::Source { source, .. } | CatalogError::Candidate { source, .. } => source,
    };
    let fetch = if *source == reference.id {
        reference.fetch.clone()
    } else {
        state
            .facts
            .sources
            .get(source)
            .and_then(|facts| facts.fetch.clone())
    };
    ProviderError::Failed(SolveError::Catalog {
        error: Box::new(error),
        fetch,
    })
}

fn name_version(index: usize) -> V {
    V::Tagged(Version::new(0, 0, index as u64))
}

fn root_version() -> V {
    name_version(0)
}

fn sort_edges(edges: &mut [Edge]) {
    edges.sort_by(|a, b| {
        a.name
            .cmp(&b.name)
            .then_with(|| a.source.id.cmp(&b.source.id))
            .then_with(|| a.source.via_marketplace.cmp(&b.source.via_marketplace))
            .then_with(|| a.source.registry.cmp(&b.source.registry))
            .then_with(|| a.req.to_string().cmp(&b.req.to_string()))
            .then_with(|| a.pin.cmp(&b.pin))
            .then_with(|| a.without.cmp(&b.without))
            .then_with(|| {
                a.agents
                    .iter()
                    .map(|a| a.as_str())
                    .cmp(b.agents.iter().map(|a| a.as_str()))
            })
    });
}

type PublicTree = DerivationTree<Pkg, Set, Reason>;
type InternalTree = DerivationTree<Key, Set, Reason>;

fn public_tree(tree: &InternalTree, shared: &mut BTreeMap<usize, Arc<PublicTree>>) -> PublicTree {
    match tree {
        DerivationTree::External(external) => DerivationTree::External(match external {
            External::NotRoot(pkg, version) => External::NotRoot(pkg.public(), version.clone()),
            External::NoVersions(pkg, range) => External::NoVersions(pkg.public(), range.clone()),
            External::FromDependencyOf(parent, a, child, b) => {
                External::FromDependencyOf(parent.public(), a.clone(), child.public(), b.clone())
            }
            External::Custom(pkg, range, reason) => {
                External::Custom(pkg.public(), range.clone(), reason.clone())
            }
        }),
        DerivationTree::Derived(derived) => {
            let mut terms = pubgrub::Map::default();
            for (key, term) in &derived.terms {
                terms
                    .entry(key.public())
                    .and_modify(|previous| *previous = intersect_terms(previous, term))
                    .or_insert_with(|| term.clone());
            }
            DerivationTree::Derived(Derived {
                terms,
                shared_id: derived.shared_id,
                cause1: public_cause(&derived.cause1, shared),
                cause2: public_cause(&derived.cause2, shared),
            })
        }
    }
}

fn public_cause(
    tree: &InternalTree,
    shared: &mut BTreeMap<usize, Arc<PublicTree>>,
) -> Arc<PublicTree> {
    if let DerivationTree::Derived(derived) = tree
        && let Some(id) = derived.shared_id
    {
        if let Some(cached) = shared.get(&id) {
            return Arc::clone(cached);
        }
        let cause = Arc::new(public_tree(tree, shared));
        shared.insert(id, Arc::clone(&cause));
        return cause;
    }
    Arc::new(public_tree(tree, shared))
}

fn intersect_terms(left: &Term<Set>, right: &Term<Set>) -> Term<Set> {
    match (left, right) {
        (Term::Positive(left), Term::Positive(right)) => Term::Positive(left.intersection(right)),
        (Term::Positive(p), Term::Negative(n)) | (Term::Negative(n), Term::Positive(p)) => {
            Term::Positive(p.intersection(&n.complement()))
        }
        (Term::Negative(left), Term::Negative(right)) => Term::Negative(left.union(right)),
    }
}
