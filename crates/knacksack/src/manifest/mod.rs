//! ks.toml manifest editing and CLI diagnostics.

mod edit;

#[cfg(test)]
mod tests;

use crate::{ExitCode, output::diagnostic::Diagnostic};

pub use edit::{EditError, ManifestDoc};
pub use knacksack_index::manifest::{
    Agent, Dependency, DependencySpec, FsPowers, Manifest, ManifestError, ManifestProblem,
    Marketplace, MarketplaceLocation, MarketplacePlugin, MarketplaceRemote, Package, Powers, parse,
};
pub(crate) use knacksack_index::manifest::{
    absolute_marketplace_path, normalize_plugin_path, valid_marketplace_path, valid_without,
};

impl From<ManifestError> for Diagnostic {
    fn from(error: ManifestError) -> Self {
        let mut diagnostic = Self::new("invalid ks.toml manifest", ExitCode::Failure);
        for problem in error.problems {
            diagnostic = diagnostic
                .cause(format!(
                    "{}: {}: {}",
                    problem.table, problem.headline, problem.cause
                ))
                .help(problem.help);
        }
        diagnostic
    }
}

pub(crate) trait ManifestScope {
    fn check_marketplace_scope(&self, global: bool) -> Result<(), Diagnostic>;
}

impl ManifestScope for Manifest {
    fn check_marketplace_scope(&self, global: bool) -> Result<(), Diagnostic> {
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
            return Err(Diagnostic::problem(
                "a global folder marketplace requires an absolute path",
            )
            .cause(format!("marketplace {name:?} declares {path:?}"))
            .help("use an absolute path with forward slashes in the global ks.toml"));
        }
        Ok(())
    }
}
