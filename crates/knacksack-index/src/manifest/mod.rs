//! Parse and validate ks.toml manifests.

mod schema;
mod validate;

#[cfg(test)]
mod tests;

pub use crate::Agent;

pub use schema::{
    Dependency, DependencySpec, FsPowers, Manifest, Marketplace, MarketplaceLocation,
    MarketplacePlugin, MarketplaceRemote, Package, Powers,
};
pub use validate::{ManifestError, ManifestProblem};
pub use validate::{
    absolute_marketplace_path, invalid_path_character, normalize_plugin_path,
    valid_marketplace_path, valid_without,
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
