//! Source identities, dependency edges, and catalog candidates.

use std::fmt;

use semver::VersionReq;

use super::version::{CommitId, V};
use crate::{git::FetchUrl, manifest::Agent, registry, source::SourceId};

/// Package identity is the source ID. The remaining fields describe access.
#[derive(Clone)]
pub struct SourceRef {
    pub id: SourceId,
    pub fetch: Option<FetchUrl>,
    pub via_marketplace: Option<String>,
    pub registry: Option<registry::PackageKey>,
}

impl fmt::Debug for SourceRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Fetch URLs may contain credentials.
        f.debug_struct("SourceRef")
            .field("id", &self.id)
            .field("via_marketplace", &self.via_marketplace)
            .field("registry", &self.registry)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Pin {
    Rev(CommitId),
    Branch(String),
    Tag(String),
}

#[derive(Clone, Debug)]
pub struct Edge {
    pub name: String,
    pub req: VersionReq,
    pub source: SourceRef,
    pub pin: Option<Pin>,
    pub without: Vec<String>,
    pub agents: Vec<Agent>,
}

#[derive(Clone, Debug)]
pub enum Origin {
    Tag(String),
    Pin,
    Default,
    Registry(Box<registry::VersionState>),
}

#[derive(Clone, Debug)]
pub struct Candidate {
    pub v: V,
    pub commit: CommitId,
    pub origin: Origin,
}

#[derive(Clone, Debug, Default)]
pub struct Candidates {
    /// All eligible semver tags, including prereleases.
    pub tagged: Vec<Candidate>,
    /// The unpinned fallback for a source without semver tags.
    pub default: Option<Candidate>,
}
