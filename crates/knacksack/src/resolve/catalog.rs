//! The solver's data access interface.

use std::{error::Error, fmt};

use super::{
    model::{Candidate, Candidates, Edge, Pin, SourceRef},
    version::CommitId,
};
use crate::source::SourceId;

pub trait Catalog {
    fn candidates(&self, src: &SourceRef) -> Result<Candidates, CatalogError>;
    fn resolve_pin(&self, src: &SourceRef, pin: &Pin) -> Result<CommitId, CatalogError>;
    fn dependencies(
        &self,
        src: &SourceRef,
        candidate: &Candidate,
    ) -> Result<Vec<Edge>, CatalogError>;
    fn lookup(
        &self,
        marketplace: &str,
        name: &str,
        via: Option<&SourceRef>,
    ) -> Result<SourceRef, CatalogError>;
}

#[derive(Clone, Debug)]
pub enum CatalogError {
    Source { source: SourceId, message: String },
    Candidate { source: SourceId, message: String },
}

impl fmt::Display for CatalogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Source { source, message } | Self::Candidate { source, message } => {
                write!(f, "{source}: {message}")
            }
        }
    }
}

impl Error for CatalogError {}

#[cfg(test)]
mod fake;
#[cfg(test)]
pub(crate) use fake::FakeCatalog;
