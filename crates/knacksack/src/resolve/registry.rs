//! Access to verified registry records.

use std::{error::Error, fmt};

use crate::{
    ExitCode,
    output::diagnostic::Diagnostic,
    registry::{PackageFile, PackageKey},
};

/// Supplies records that have already passed registry verification.
pub trait RegistryProvider {
    fn package(&self, key: &PackageKey) -> Result<Option<PackageFile>, RegistryProviderError>;
}

#[derive(Debug)]
pub enum RegistryProviderError {
    NoRegistry(PackageKey),
    Unavailable(String),
}

impl fmt::Display for RegistryProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoRegistry(_) => f.write_str("no registry configured"),
            Self::Unavailable(message) => f.write_str(message),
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
