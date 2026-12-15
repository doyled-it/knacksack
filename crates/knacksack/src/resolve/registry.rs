//! Access to verified registry records.

use std::{error::Error, fmt};

use crate::{
    ExitCode,
    output::diagnostic::Diagnostic,
    registry::{PackageFile, PackageKey, Timestamp},
};

/// Supplies records that have already passed registry verification.
pub trait RegistryProvider {
    /// Select a fresh verified snapshot for subsequent package reads.
    fn refresh(&self) -> Result<(), RegistryProviderError> {
        Ok(())
    }

    fn package(&self, key: &PackageKey) -> Result<Option<PackageFile>, RegistryProviderError>;

    /// Return the verified short-name candidates and cooling policy, if supported.
    fn short_name(&self, _name: &str) -> Result<Option<ShortName>, RegistryProviderError> {
        Ok(None)
    }
}

pub struct ShortName {
    pub candidates: Vec<PackageKey>,
    pub effective_now: Timestamp,
    pub cooling_days: u32,
}

/// Shared with the registry commands so every read failure gives the same advice.
pub(crate) const UNREACHABLE_HELP: &str =
    "check the registry URL in registry.toml, your network and proxy settings, then retry";

#[derive(Debug)]
pub enum RegistryProviderError {
    NoRegistry(PackageKey),
    Configuration(Diagnostic),
    /// The registry could not be reached over the network.
    Unreachable(String),
    Unavailable(String),
}

impl fmt::Display for RegistryProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoRegistry(_) => f.write_str("no registry configured"),
            Self::Configuration(diagnostic) => f.write_str(&diagnostic.headline),
            Self::Unreachable(message) | Self::Unavailable(message) => f.write_str(message),
        }
    }
}

impl Error for RegistryProviderError {}

impl From<RegistryProviderError> for Diagnostic {
    fn from(error: RegistryProviderError) -> Self {
        let diagnostic = Diagnostic::new(error.to_string(), ExitCode::Failure);
        match error {
            RegistryProviderError::NoRegistry(key) => diagnostic
                .cause(format!("cannot look up {key}"))
                .help("add `git =` or `marketplace =` to the dependency"),
            RegistryProviderError::Configuration(diagnostic) => diagnostic,
            RegistryProviderError::Unreachable(message) => {
                Diagnostic::new("could not reach the registry", ExitCode::Failure)
                    .cause(message)
                    .help(UNREACHABLE_HELP)
            }
            RegistryProviderError::Unavailable(_) => diagnostic,
        }
    }
}

pub struct NoRegistry;

impl RegistryProvider for NoRegistry {
    fn package(&self, key: &PackageKey) -> Result<Option<PackageFile>, RegistryProviderError> {
        Err(RegistryProviderError::NoRegistry(key.clone()))
    }
}
