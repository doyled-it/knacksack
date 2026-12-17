//! ks.toml manifest: parse, validate and format-preserving edits.

mod edit;
mod schema;
mod validate;

#[cfg(test)]
mod tests;

pub use knacksack_index::Agent;

pub use edit::{EditError, ManifestDoc};
pub use schema::{
    Dependency, DependencySpec, FsPowers, Manifest, Marketplace, MarketplaceLocation,
    MarketplacePlugin, MarketplaceRemote, Package, Powers,
};
pub use validate::{ManifestError, ManifestProblem};
pub(crate) use validate::{
    absolute_marketplace_path, normalize_plugin_path, valid_marketplace_path, valid_without,
};

/// Parse the manifest syntax and validate every declared dependency and power.
pub fn parse(text: &str) -> Result<Manifest, ManifestError> {
    let parsed = toml::from_str(text)
        .map_err(|error| ManifestError::toml(text, error.message(), error.span()))?;
    validate::check_unknown_keys(&parsed)?;
    let manifest: Manifest =
        toml::from_str(text).map_err(|error| ManifestError::deserialize(text, error))?;
    validate::check_marketplace_form(text, &manifest.marketplaces)?;
    manifest.validate()?;
    Ok(manifest)
}

impl Manifest {
    pub(crate) fn check_marketplace_scope(
        &self,
        global: bool,
    ) -> Result<(), crate::output::diagnostic::Diagnostic> {
        if global
            && let Some((name, path)) =
                self.marketplaces
                    .iter()
                    .find_map(|(name, location)| match location {
                        MarketplaceLocation::Path(path) if !absolute_marketplace_path(path) => {
                            Some((name, path))
                        }
                        _ => None,
                    })
        {
            return Err(crate::output::diagnostic::Diagnostic::problem(
                "a global folder marketplace requires an absolute path",
            )
            .cause(format!("marketplace {name:?} declares {path:?}"))
            .help("use an absolute path with forward slashes in the global ks.toml"));
        }
        Ok(())
    }
}
