//! Install-time recheck boundary shared by resolution and scope sync.

use semver::Version;

use crate::{
    checksum::Checksum, lock::LockedPackage, output::diagnostic::Diagnostic, source::SourceId,
};

/// Point at which selected package identities are checked before effects.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    /// Resolution selected these Git or registry trees.
    ResolvedFetch,
    /// The lock supplied these missing trees.
    LockedFetch,
    /// The prospective lock is ready to publish and apply.
    BeforeApply,
}

/// Package identity available at the corresponding recheck boundary.
#[derive(Clone, Debug)]
pub struct Target {
    /// Dependency name.
    pub name: String,
    /// Canonical package source.
    pub source: SourceId,
    /// Registry locator, when the package came from the registry.
    pub via: Option<String>,
    /// Selected semantic version, when available.
    pub version: Option<Version>,
    /// Selected commit, when applicable.
    pub commit: Option<String>,
    /// Expected tree checksum, when known.
    pub checksum: Option<Checksum>,
}

impl From<&LockedPackage> for Target {
    fn from(package: &LockedPackage) -> Self {
        Self {
            name: package.name.clone(),
            source: package.source.clone(),
            via: package.via.clone(),
            version: package.version.clone(),
            commit: package.commit.clone(),
            checksum: Some(package.checksum.clone()),
        }
    }
}

/// Validate selected packages before fetching or applying them.
pub trait Recheck {
    /// Check the package set and return warnings for the command to render.
    fn check(&self, phase: Phase, targets: &[Target]) -> Result<Vec<Diagnostic>, Diagnostic>;
}

impl Recheck for () {
    fn check(&self, _: Phase, _: &[Target]) -> Result<Vec<Diagnostic>, Diagnostic> {
        Ok(Vec::new())
    }
}
