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

use super::{
    lockgen::{recheck_registry_for, registry_check_error},
    registry::RegistryProvider,
};
use std::collections::BTreeSet;

const SKIPPED: &str = "registry recheck skipped";

/// Check each registry-backed candidate against a fresh verified snapshot.
pub struct RegistryCheck<'a> {
    /// The verified registry client for the current command.
    pub provider: &'a dyn RegistryProvider,
    /// Opt out of network checks for the selected packages.
    pub skip: bool,
    /// The command to retry if the registry is unreachable.
    pub command: &'a str,
}

impl Recheck for RegistryCheck<'_> {
    fn check(&self, _: Phase, targets: &[Target]) -> Result<Vec<Diagnostic>, Diagnostic> {
        let registered: Vec<_> = targets
            .iter()
            .filter(|target| {
                target
                    .via
                    .as_deref()
                    .is_some_and(|via| via.starts_with("registry:"))
            })
            .collect();
        if registered.is_empty() {
            return Ok(Vec::new());
        }
        if self.skip {
            let names = registered.iter().map(|target| target.name.clone());
            return Ok(vec![skipped(names)]);
        }
        self.provider
            .refresh()
            .map_err(|error| registry_check_error(error, self.command))?;
        let mut warnings = Vec::new();
        for target in registered {
            let checksum = target.checksum.clone().ok_or_else(|| {
                Diagnostic::new(
                    format!("registry package `{}` has no tree checksum", target.name),
                    crate::ExitCode::Failure,
                )
                .help("run `ks lock` to resolve the dependency again")
            })?;
            warnings.extend(recheck_registry_for(
                self.provider,
                &LockedPackage {
                    name: target.name.clone(),
                    source: target.source.clone(),
                    via: target.via.clone(),
                    version: target.version.clone(),
                    commit: target.commit.clone(),
                    checksum,
                    dependencies: Vec::new(),
                    without: Vec::new(),
                    agents: Vec::new(),
                    approvals: Vec::new(),
                    agent_trust: Default::default(),
                },
                self.command,
            )?);
        }
        Ok(warnings)
    }
}

/// Keep one opt-out warning across all phases and deduplicate repeated policy warnings.
const NOT_CHECKED: &str = "not checked for yanks: ";

fn skipped(names: impl IntoIterator<Item = String>) -> Diagnostic {
    let names: BTreeSet<String> = names.into_iter().collect();
    Diagnostic::warning(SKIPPED).cause(format!(
        "{NOT_CHECKED}{}",
        names.into_iter().collect::<Vec<_>>().join(", ")
    ))
}

fn skipped_names(warning: &Diagnostic) -> impl Iterator<Item = String> + '_ {
    warning
        .causes
        .iter()
        .filter_map(|cause| cause.strip_prefix(NOT_CHECKED))
        .flat_map(|names| names.split(", ").map(str::to_owned))
}

pub(crate) fn merge_warnings(
    output: &mut Vec<Diagnostic>,
    warnings: impl IntoIterator<Item = Diagnostic>,
) {
    for warning in warnings {
        if warning.headline == SKIPPED
            && let Some(previous) = output.iter_mut().find(|old| old.headline == SKIPPED)
        {
            let names: Vec<_> = skipped_names(previous)
                .chain(skipped_names(&warning))
                .collect();
            *previous = skipped(names);
        } else if !output.contains(&warning) {
            output.push(warning);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolve::registry::RegistryProviderError;

    struct Offline;

    impl RegistryProvider for Offline {
        fn refresh(&self) -> Result<(), RegistryProviderError> {
            Err(RegistryProviderError::Unreachable("fixture".into()))
        }

        fn package(
            &self,
            _: &crate::registry::PackageKey,
        ) -> Result<Option<crate::registry::PackageFile>, RegistryProviderError> {
            panic!("refresh failed")
        }
    }

    #[test]
    fn offline_help_names_the_invocation() {
        let target = Target {
            name: "alpha".into(),
            source: "git+https://github.com/team/alpha".parse().unwrap(),
            via: Some("registry:team/alpha".into()),
            version: None,
            commit: None,
            checksum: None,
        };
        for command in ["ks update alpha", "ks sync", "ks remove beta"] {
            let check = RegistryCheck {
                provider: &Offline,
                skip: false,
                command,
            };
            let diagnostic = check
                .check(Phase::BeforeApply, std::slice::from_ref(&target))
                .unwrap_err();
            assert_eq!(
                diagnostic.help,
                [format!(
                    "reconnect, or run `{command} --skip-registry-check` to install from the lock without the check"
                )]
            );
        }
    }
}
