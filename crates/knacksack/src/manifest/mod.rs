//! ks.toml manifest: parse, validate and format-preserving edits.

mod edit;
mod schema;
mod validate;

pub use edit::ManifestDoc;
pub use schema::{Agent, Dependency, DependencySpec, FsPowers, Manifest, Package, Powers};
pub use validate::{ManifestError, ManifestProblem};

/// Parse the manifest syntax and validate every declared dependency and power.
pub fn parse(text: &str) -> Result<Manifest, ManifestError> {
    let parsed = toml::from_str(text)
        .map_err(|error| ManifestError::toml(text, error.message(), error.span()))?;
    validate::check_unknown_keys(&parsed)?;
    let manifest: Manifest = toml::from_str(text)
        .map_err(|error| ManifestError::toml(text, error.message(), error.span()))?;
    manifest.validate()?;
    Ok(manifest)
}
