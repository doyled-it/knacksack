//! Resolve an in-memory problem against a catalog.

use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    fmt,
};

use pubgrub::DerivationTree;
use semver::{Version, VersionReq};

use super::{
    catalog::{Catalog, CatalogError},
    model::{Candidate, Edge, Pin, SourceRef},
    provider,
    version::{CommitId, Set, V},
};
use crate::{git::FetchUrl, manifest::Agent, source::SourceId};

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Pkg {
    Root,
    Source(SourceId),
    Name(String),
}

impl fmt::Display for Pkg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Root => f.write_str("your requirements"),
            Self::Source(source) => source.fmt(f),
            Self::Name(name) => f.write_str(name),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Reason {
    Unavailable {
        source: SourceId,
        version: V,
        message: String,
    },
    NoCandidates(SourceId),
    NameConflict(String),
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable {
                source,
                version,
                message,
            } => write!(f, "{source} {version} is unavailable: {message}"),
            Self::NoCandidates(source) => write!(f, "{source} has no matching candidates"),
            Self::NameConflict(name) => write!(f, "{name} is required from different sources"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Problem {
    pub roots: Vec<Edge>,
    pub locked: Locked,
    pub upgrade: Upgrade,
}

#[derive(Clone, Debug, Default)]
pub struct Locked(pub BTreeMap<SourceId, LockedChoice>);

#[derive(Clone, Debug)]
pub struct LockedChoice {
    pub version: Option<Version>,
    pub commit: Option<CommitId>,
}

#[derive(Clone, Debug, Default)]
pub enum Upgrade {
    #[default]
    None,
    All,
    Sources(BTreeSet<SourceId>),
}

impl Upgrade {
    pub(super) fn includes(&self, source: &SourceId) -> bool {
        match self {
            Self::None => false,
            Self::All => true,
            Self::Sources(sources) => sources.contains(source),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Warning {
    TagMoved {
        source: SourceId,
        edge_name: String,
        version: Version,
        locked: CommitId,
        now: CommitId,
    },
}

#[derive(Clone, Debug)]
pub struct Solution {
    pub chosen: Vec<Chosen>,
    pub root_edges: Vec<Edge>,
    pub warnings: Vec<Warning>,
}

#[derive(Clone, Debug)]
pub struct Chosen {
    pub source: SourceRef,
    pub candidate: Candidate,
    pub edges: Vec<Edge>,
    pub required_by: Vec<RequestedBy>,
}

#[derive(Clone, Debug)]
pub struct RequestedBy {
    pub name: String,
    pub parent: Option<SourceId>,
    pub agents: Vec<Agent>,
}

#[derive(Clone, Debug)]
pub struct NoSolution {
    pub tree: DerivationTree<Pkg, Set, Reason>,
    pub names: BTreeMap<SourceId, String>,
    pub facts: Facts,
}

/// Catalog and edge information that is lost when constraints become sets.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub sources: BTreeMap<SourceId, SourceFacts>,
    pub name_sources: BTreeMap<(String, u32), SourceId>,
    pub edges: Vec<EdgeFact>,
}

#[derive(Clone)]
pub struct SourceFacts {
    pub tagged: Vec<Version>,
    pub has_default: bool,
    pub fetch: Option<FetchUrl>,
    pub pins: Vec<PinFact>,
}

impl fmt::Debug for SourceFacts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SourceFacts")
            .field("tagged", &self.tagged)
            .field("has_default", &self.has_default)
            .field("pins", &self.pins)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PinFact {
    pub requested: Pin,
    pub commit: CommitId,
    pub as_version: V,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EdgeFact {
    pub parent: Option<SourceId>,
    pub parent_version: Option<V>,
    pub name: String,
    pub source: SourceId,
    pub req: VersionReq,
    pub pin: Option<Pin>,
    pub range: Set,
}

#[derive(Clone)]
pub enum SolveError {
    NoSolution(Box<NoSolution>),
    Catalog {
        error: CatalogError,
        fetch: Option<FetchUrl>,
    },
    TooManyUnavailable {
        source: SourceId,
        reasons: Vec<Reason>,
    },
    SelfDependency {
        source: SourceId,
    },
}

impl fmt::Debug for SolveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSolution(details) => f.debug_tuple("NoSolution").field(details).finish(),
            Self::Catalog { error, .. } => f
                .debug_struct("Catalog")
                .field("error", error)
                .finish_non_exhaustive(),
            Self::TooManyUnavailable { source, reasons } => f
                .debug_struct("TooManyUnavailable")
                .field("source", source)
                .field("reasons", reasons)
                .finish(),
            Self::SelfDependency { source } => f
                .debug_struct("SelfDependency")
                .field("source", source)
                .finish(),
        }
    }
}

impl fmt::Display for SolveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSolution(_) => f.write_str("your requirements are unsatisfiable"),
            Self::Catalog { error, .. } => error.fmt(f),
            Self::TooManyUnavailable { source, reasons } => write!(
                f,
                "{source} has too many unavailable candidates ({})",
                reasons.len()
            ),
            Self::SelfDependency { source } => write!(f, "{source} depends on itself"),
        }
    }
}

impl Error for SolveError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Catalog { error, .. } => Some(error),
            _ => None,
        }
    }
}

pub fn solve(catalog: &dyn Catalog, problem: &Problem) -> Result<Solution, SolveError> {
    provider::resolve(catalog, problem)
}
