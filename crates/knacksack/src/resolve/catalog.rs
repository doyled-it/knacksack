//! The solver's data access interface.

use std::{error::Error, fmt};

use super::{
    model::{Candidate, Candidates, Edge, Pin, SourceRef},
    version::CommitId,
};
use crate::{output::diagnostic::Diagnostic, source::SourceId};

pub(super) const FOLDER_ENTRY_CAUSE: &str = "folder catalog entry";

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
    Diagnostic(Diagnostic),
    Source {
        source: SourceId,
        message: String,
    },
    Candidate {
        source: SourceId,
        message: String,
        retryable: bool,
    },
}

impl fmt::Display for CatalogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Diagnostic(diagnostic) => f.write_str(&diagnostic.headline),
            Self::Source { source, message }
            | Self::Candidate {
                source, message, ..
            } => {
                write!(f, "{source}: {message}")
            }
        }
    }
}

impl Error for CatalogError {}

pub(super) fn diagnostic_text(diagnostic: &Diagnostic) -> String {
    std::iter::once(&diagnostic.headline)
        .chain(&diagnostic.causes)
        .chain(&diagnostic.help)
        .flat_map(|text| text.lines())
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("; ")
}

#[cfg(test)]
mod fake;
#[cfg(test)]
pub(crate) use fake::FakeCatalog;
