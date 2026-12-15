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
pub(crate) use validate::{normalize_plugin_path, valid_without};

/// Parse the manifest syntax and validate every declared dependency and power.
pub fn parse(text: &str) -> Result<Manifest, ManifestError> {
    let parsed = toml::from_str(text)
        .map_err(|error| ManifestError::toml(text, error.message(), error.span()))?;
    validate::check_unknown_keys(&parsed)?;
    let manifest: Manifest =
        toml::from_str(text).map_err(|error| ManifestError::deserialize(text, error))?;
    validate::check_url_marketplace_form(text, &manifest.marketplaces)?;
    manifest.validate()?;
    Ok(manifest)
}
