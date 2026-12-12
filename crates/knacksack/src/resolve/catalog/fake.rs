//! In-memory fixtures for exercising the catalog boundary.

use std::collections::{BTreeMap, BTreeSet};

use super::{Catalog, CatalogError};
use crate::resolve::{
    model::{Candidate, Candidates, Edge, Origin, Pin, SourceRef},
    solver_tests::commit,
    version::{CommitId, V},
};
use crate::{
    registry::{PublishChecks, PublishRecord, Publisher, VersionState, YankKind},
    source::SourceId,
};

type TestDep<'a> = (&'a str, &'a str, &'a SourceRef, Option<Pin>);
type Context = (SourceId, Option<String>);

#[derive(Default)]
pub(crate) struct FakeCatalog {
    candidates: BTreeMap<SourceId, Candidates>,
    edges: BTreeMap<(Context, CommitId), Vec<Edge>>,
    unavailable: BTreeSet<(SourceId, V)>,
    permanent: BTreeSet<(SourceId, V)>,
    source_errors: BTreeSet<SourceId>,
    unavailable_commits: BTreeSet<(SourceId, CommitId)>,
    pins: BTreeMap<(SourceId, Pin), CommitId>,
}

fn context(source: &SourceRef) -> Context {
    (source.id.clone(), source.via_marketplace.clone())
}

fn edges(deps: Vec<TestDep<'_>>) -> Vec<Edge> {
    deps.into_iter()
        .map(|(name, req, source, pin)| Edge {
            name: name.into(),
            req: req.parse().unwrap(),
            source: source.clone(),
            pin,
            without: Vec::new(),
            agents: Vec::new(),
        })
        .collect()
}

impl FakeCatalog {
    pub(crate) fn package<'a>(
        mut self,
        src: &SourceRef,
        versions: impl IntoIterator<Item = (&'a str, Vec<TestDep<'a>>)>,
    ) -> Self {
        let tagged = versions
            .into_iter()
            .enumerate()
            .map(|(index, (tag, deps))| {
                let commit = commit(index + 1);
                self.edges
                    .insert((context(src), commit.clone()), edges(deps));
                self.pins
                    .insert((src.id.clone(), Pin::Tag(tag.into())), commit.clone());
                Candidate {
                    v: V::Tagged(tag.parse().unwrap()),
                    commit,
                    origin: Origin::Tag(tag.into()),
                }
            })
            .collect();
        self.candidates.insert(
            src.id.clone(),
            Candidates {
                tagged,
                default: None,
            },
        );
        self
    }

    pub(crate) fn yank_registry_release(
        mut self,
        src: &SourceRef,
        version: &str,
        kind: YankKind,
    ) -> Self {
        let version = version.parse::<semver::Version>().unwrap();
        let candidate = self
            .candidates
            .get_mut(&src.id)
            .unwrap()
            .tagged
            .iter_mut()
            .find(|candidate| candidate.v == V::Tagged(version.clone()))
            .unwrap();
        candidate.origin = Origin::Registry(Box::new(VersionState {
            record: PublishRecord {
                version,
                source: src.id.clone(),
                commit: candidate.commit.as_str().into(),
                tag: candidate.v.to_string(),
                checksum: format!("sha256:{}", "0".repeat(64)).parse().unwrap(),
                dependencies: Vec::new(),
                executables: Vec::new(),
                agents: Vec::new(),
                description: None,
                checks: PublishChecks {
                    manifest_valid: true,
                    flagged: Vec::new(),
                },
                publisher: Publisher::Oidc,
                published_at: "2026-01-01T00:00:00Z".parse().unwrap(),
            },
            yank: Some(kind),
            yank_reason: Some("withdrawn".into()),
        }));
        self
    }

    pub(crate) fn tagless(
        mut self,
        src: &SourceRef,
        commit: CommitId,
        deps: Vec<TestDep<'_>>,
    ) -> Self {
        self.edges
            .insert((context(src), commit.clone()), edges(deps));
        self.candidates.insert(
            src.id.clone(),
            Candidates {
                tagged: Vec::new(),
                default: Some(Candidate {
                    v: V::Fixed(commit.clone()),
                    commit,
                    origin: Origin::Default,
                }),
            },
        );
        self
    }

    pub(crate) fn unavailable(mut self, src: &SourceRef, version: &str) -> Self {
        self.unavailable
            .insert((src.id.clone(), V::Tagged(version.parse().unwrap())));
        self
    }

    /// A candidate whose manifest is invalid: the failure is not worth retrying.
    pub(crate) fn invalid(mut self, src: &SourceRef, version: &str) -> Self {
        self.permanent
            .insert((src.id.clone(), V::Tagged(version.parse().unwrap())));
        self
    }

    pub(crate) fn unavailable_commit(mut self, src: &SourceRef, commit: CommitId) -> Self {
        self.unavailable_commits.insert((src.id.clone(), commit));
        self
    }

    pub(crate) fn source_error(mut self, src: &SourceRef) -> Self {
        self.source_errors.insert(src.id.clone());
        self
    }

    pub(crate) fn pin_commit(mut self, src: &SourceRef, pin: Pin, commit: CommitId) -> Self {
        self.pins.insert((src.id.clone(), pin), commit);
        self
    }
}

impl Catalog for FakeCatalog {
    fn candidates(&self, src: &SourceRef) -> Result<Candidates, CatalogError> {
        if self.source_errors.contains(&src.id) {
            return Err(CatalogError::Source {
                source: src.id.clone(),
                message: "repository unreachable".into(),
            });
        }
        Ok(self.candidates.get(&src.id).cloned().unwrap_or_default())
    }

    fn resolve_pin(&self, src: &SourceRef, pin: &Pin) -> Result<CommitId, CatalogError> {
        if let Pin::Rev(commit) = pin {
            return Ok(commit.clone());
        }
        self.pins
            .get(&(src.id.clone(), pin.clone()))
            .cloned()
            .ok_or_else(|| CatalogError::Candidate {
                retryable: false,
                source: src.id.clone(),
                message: "unknown pin".into(),
            })
    }

    fn dependencies(
        &self,
        src: &SourceRef,
        candidate: &Candidate,
    ) -> Result<Vec<Edge>, CatalogError> {
        if self
            .permanent
            .contains(&(src.id.clone(), candidate.v.clone()))
        {
            return Err(CatalogError::Candidate {
                retryable: false,
                source: src.id.clone(),
                message: "manifest unreadable".into(),
            });
        }
        if self
            .unavailable_commits
            .contains(&(src.id.clone(), candidate.commit.clone()))
        {
            // A commit that cannot be read is a permanent failure.
            return Err(CatalogError::Candidate {
                retryable: false,
                source: src.id.clone(),
                message: "manifest unreadable".into(),
            });
        }
        if self
            .unavailable
            .contains(&(src.id.clone(), candidate.v.clone()))
        {
            return Err(CatalogError::Candidate {
                retryable: true,
                source: src.id.clone(),
                message: "manifest unreadable".into(),
            });
        }
        Ok(self
            .edges
            .get(&(context(src), candidate.commit.clone()))
            .cloned()
            .unwrap_or_default())
    }

    fn lookup(
        &self,
        marketplace: &str,
        name: &str,
        via: Option<&SourceRef>,
    ) -> Result<SourceRef, CatalogError> {
        Err(CatalogError::Source {
            source: via
                .map(|source| source.id.clone())
                .unwrap_or_else(|| SourceId::path(".").expect("valid fixture source")),
            message: format!("unknown marketplace package {marketplace}/{name}"),
        })
    }
}
