//! Look up the status of a locked version in a verified registry record.

use crate::{
    lock::LockedPackage,
    registry::{PackageFile, PackageKey, YankKind},
};

use super::{lockgen::locked_registry_key, registry::RegistryProviderError};

/// Status of the locked version.
pub(crate) enum RegistryStatus {
    /// The publisher yanked the version.
    Yanked,
    /// The version was taken down for malware.
    Malware,
    /// The version is active, or the package uses a different source.
    Clear,
    /// The lookup could not verify the status.
    Unavailable(Cause),
}

/// Reason a lookup could not verify the status.
pub(crate) enum Cause {
    /// The lock does not contain a valid registry locator.
    InvalidLocator(String),
    /// No registry is configured.
    NotConfigured,
    /// The registry lookup failed.
    LookupFailed(RegistryProviderError),
    /// The verified index does not contain the package or locked version.
    NotFound(String),
}

/// Look up the locked version, calling the verified provider at most once.
pub(crate) fn registry_status(
    package: &LockedPackage,
    get: impl FnOnce(&PackageKey) -> Result<Option<PackageFile>, RegistryProviderError>,
) -> RegistryStatus {
    match lookup(package, get) {
        Ok(Some(YankKind::Yank)) => RegistryStatus::Yanked,
        Ok(Some(YankKind::Malware)) => RegistryStatus::Malware,
        Ok(None) => RegistryStatus::Clear,
        Err(cause) => RegistryStatus::Unavailable(cause),
    }
}

fn lookup(
    package: &LockedPackage,
    get: impl FnOnce(&PackageKey) -> Result<Option<PackageFile>, RegistryProviderError>,
) -> Result<Option<YankKind>, Cause> {
    use RegistryProviderError as Failure;

    let Some(key) =
        locked_registry_key(package).map_err(|error| Cause::InvalidLocator(error.headline))?
    else {
        return Ok(None);
    };
    let file = get(&key)
        .map_err(|error| match error {
            Failure::NoRegistry(_) => Cause::NotConfigured,
            Failure::Configuration(diagnostic)
                if diagnostic.headline == "no registry is configured" =>
            {
                Cause::NotConfigured
            }
            other => Cause::LookupFailed(other),
        })?
        .ok_or_else(|| {
            Cause::NotFound(format!(
                "registry package {key} is absent from the verified index"
            ))
        })?;
    let record = package
        .version
        .as_ref()
        .and_then(|version| file.version(version))
        .ok_or_else(|| {
            Cause::NotFound(format!(
                "locked version of {key} is absent from the verified record"
            ))
        })?;
    Ok(record.yank)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_locked_versions_from_the_verified_package() {
        let key: PackageKey = "team/alpha".parse().unwrap();
        let mut file = PackageFile::parse(
            &key,
            include_str!("../../tests/fixtures/registry/good.jsonl"),
        )
        .unwrap();
        let version = "1.0.0".parse().unwrap();
        let record = &file.version(&version).unwrap().record;
        let package = LockedPackage {
            name: "alpha".into(),
            version: Some(version),
            source: record.source.clone(),
            via: Some("registry:team/alpha".into()),
            commit: Some(record.commit.clone()),
            checksum: record.checksum.clone(),
            dependencies: Vec::new(),
            without: Vec::new(),
            agents: Vec::new(),
            approvals: Vec::new(),
            agent_trust: Default::default(),
        };
        let status = |file| {
            registry_status(&package, |requested| {
                assert_eq!(requested, &key);
                Ok(Some(file))
            })
        };
        assert!(matches!(status(file.clone()), RegistryStatus::Clear));
        file.versions
            .get_mut(package.version.as_ref().unwrap())
            .unwrap()
            .yank = Some(YankKind::Yank);
        assert!(matches!(status(file.clone()), RegistryStatus::Yanked));
        file.versions
            .get_mut(package.version.as_ref().unwrap())
            .unwrap()
            .yank = Some(YankKind::Malware);
        assert!(matches!(status(file), RegistryStatus::Malware));
        assert!(matches!(
            registry_status(&package, |_| Err(RegistryProviderError::Unreachable("fixture offline".into()))),
            RegistryStatus::Unavailable(Cause::LookupFailed(RegistryProviderError::Unreachable(message)))
                if message == "fixture offline"
        ));
    }
}
