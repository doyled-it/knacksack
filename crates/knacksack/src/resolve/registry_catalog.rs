//! Resolve packages from verified registry records.

use std::collections::{BTreeMap, BTreeSet};

use semver::Version;

use super::{
    catalog::{Catalog, CatalogError, diagnostic_text},
    git_catalog::check_edge_count,
    model::{Candidate, Candidates, Edge, Origin, Pin, SourceRef},
    registry::{RegistryProvider, RegistryProviderError, ShortName},
    version::{CommitId, V},
};
use crate::{
    git::{Commit, FetchUrl},
    registry::{PackageFile, PackageKey},
    source::SourceId,
};

pub struct RegistryCatalog {
    provider: Box<dyn RegistryProvider>,
    locked: BTreeMap<PackageKey, BTreeSet<Version>>,
}

impl RegistryCatalog {
    pub fn new(
        provider: Box<dyn RegistryProvider>,
        locked: BTreeMap<PackageKey, BTreeSet<Version>>,
    ) -> Self {
        Self { provider, locked }
    }

    pub(super) fn package(
        &self,
        key: &PackageKey,
    ) -> Result<Option<PackageFile>, RegistryProviderError> {
        self.provider.package(key)
    }

    pub(super) fn short_name(
        &self,
        name: &str,
    ) -> Result<Option<ShortName>, RegistryProviderError> {
        self.provider.short_name(name)
    }
}

impl Catalog for RegistryCatalog {
    fn candidates(&self, src: &SourceRef) -> Result<Candidates, CatalogError> {
        let error = |message| CatalogError::Source {
            source: src.id.clone(),
            message,
        };
        let key = src
            .registry
            .as_ref()
            .ok_or_else(|| error("missing registry key".into()))?;
        let file = self
            .provider
            .package(key)
            .map_err(|err| error(diagnostic_text(&err.into())))?
            .ok_or_else(|| error(format!("registry package {key} was not found")))?;
        let locked = self
            .locked
            .get(key)
            .into_iter()
            .flatten()
            .filter_map(|version| file.version(version).map(|state| (version, state)))
            .collect::<Vec<_>>();
        if file.is_delisted() && locked.is_empty() {
            return Err(error(format!(
                "registry package {key} is delisted and has no locked version"
            )));
        }
        // Keep the full yank state on locked versions so the solver can reject malware.
        let mut tagged = file
            .resolvable_versions()
            .filter(|_| !file.is_delisted())
            .chain(
                locked
                    .into_iter()
                    .filter(|(_, state)| file.is_delisted() || state.yank.is_some()),
            )
            .map(|(version, state)| {
                let commit = state.record.commit.parse::<Commit>().map_err(|err| {
                    error(format!(
                        "registry package {key} version {version} has an invalid commit: {err}"
                    ))
                })?;
                Ok(Candidate {
                    v: V::Tagged(version.clone()),
                    commit: CommitId::from(&commit),
                    origin: Origin::Registry(Box::new(state.clone())),
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        tagged.sort_by(|a, b| a.v.cmp(&b.v));
        Ok(Candidates {
            tagged,
            default: None,
        })
    }

    fn resolve_pin(&self, src: &SourceRef, _pin: &Pin) -> Result<CommitId, CatalogError> {
        Err(CatalogError::Candidate {
            retryable: false,
            source: src.id.clone(),
            message: "Git pins are unsupported for registry packages".into(),
        })
    }

    fn dependencies(
        &self,
        src: &SourceRef,
        candidate: &Candidate,
    ) -> Result<Vec<Edge>, CatalogError> {
        let Origin::Registry(state) = &candidate.origin else {
            return Err(CatalogError::Candidate {
                retryable: false,
                source: src.id.clone(),
                message: "missing registry record for this candidate".into(),
            });
        };
        check_edge_count(&src.id, state.record.dependencies.len())?;
        state
            .record
            .dependencies
            .iter()
            .map(|dependency| {
                let repo = dependency.source.repo();
                let fetch = repo
                    .as_str()
                    .strip_prefix("git+")
                    .and_then(|url| FetchUrl::parse(url).ok())
                    .ok_or_else(|| CatalogError::Candidate {
                        retryable: false,
                        source: src.id.clone(),
                        message: format!(
                            "registry dependency {} must use a canonical Git source",
                            dependency.name
                        ),
                    })?;
                Ok(Edge {
                    name: dependency.name.clone(),
                    req: dependency.req.clone(),
                    source: SourceRef {
                        id: dependency.source.clone(),
                        fetch: Some(fetch),
                        via_marketplace: None,
                        marketplace_fetch: None,
                        registry: None,
                    },
                    pin: None,
                    without: Vec::new(),
                    agents: Vec::new(),
                })
            })
            .collect()
    }

    fn lookup(
        &self,
        _marketplace: &str,
        _name: &str,
        via: Option<&SourceRef>,
    ) -> Result<SourceRef, CatalogError> {
        Err(CatalogError::Candidate {
            retryable: false,
            source: via.map_or_else(
                || SourceId::path(".").expect("valid root path"),
                |src| src.id.clone(),
            ),
            message: "marketplace lookup requires the Git catalog".into(),
        })
    }
}

#[cfg(test)]
pub(super) mod tests;
