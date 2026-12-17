//! Dispatch source discovery to the catalog that owns each source.

use super::{
    catalog::{Catalog, CatalogError},
    git_catalog::GitCatalog,
    model::{Candidate, Candidates, Edge, Pin, SourceRef},
    path_catalog::PathCatalog,
    registry_catalog::RegistryCatalog,
    version::CommitId,
};

pub struct CompositeCatalog {
    pub git: GitCatalog,
    pub registry: RegistryCatalog,
    pub path: PathCatalog,
}

impl CompositeCatalog {
    pub(crate) fn with_global_scope(mut self, global: bool) -> Self {
        self.git.global_scope = global;
        self
    }

    pub fn warm(&self, sources: &[SourceRef]) {
        self.git.warm(sources);
    }

    fn catalog(&self, src: &SourceRef) -> Option<&dyn Catalog> {
        if src.registry.is_some() {
            Some(&self.registry)
        } else if src.id.as_str().starts_with("path+") {
            None
        } else {
            Some(&self.git)
        }
    }
}

impl Catalog for CompositeCatalog {
    fn candidates(&self, src: &SourceRef) -> Result<Candidates, CatalogError> {
        match self.catalog(src) {
            Some(catalog) => catalog.candidates(src),
            None => self.path.candidates(src),
        }
    }

    fn resolve_pin(&self, src: &SourceRef, pin: &Pin) -> Result<CommitId, CatalogError> {
        match self.catalog(src) {
            Some(catalog) => catalog.resolve_pin(src, pin),
            None => Err(CatalogError::Candidate {
                retryable: false,
                source: src.id.clone(),
                message: "Git pins are unsupported for path packages".into(),
            }),
        }
    }

    fn dependencies(
        &self,
        src: &SourceRef,
        candidate: &Candidate,
    ) -> Result<Vec<Edge>, CatalogError> {
        match self.catalog(src) {
            Some(catalog) => {
                let edges = catalog.dependencies(src, candidate)?;
                if src.registry.is_some() {
                    for edge in &edges {
                        self.git.register_name(&edge.source.id, &edge.name);
                    }
                }
                Ok(edges)
            }
            None => self.path.dependencies(src, &self.git),
        }
    }

    fn lookup(
        &self,
        marketplace: &str,
        name: &str,
        via: Option<&SourceRef>,
    ) -> Result<SourceRef, CatalogError> {
        self.git.lookup(marketplace, name, via)
    }
}

#[cfg(test)]
mod tests;
