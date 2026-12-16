use std::{collections::BTreeSet, time::Instant};

use crate::{
    output::diagnostic::Diagnostic,
    resolve::{
        registry::{RegistryProvider, RegistryProviderError},
        registry_status::{Cause, RegistryStatus, registry_status},
    },
};

use super::{Finding, Selected, Severity, ks};

/// Check the lock against verified records, stopping after the first transport failure.
pub(crate) fn check_registry(
    selected: &Selected<'_>,
    provider: &dyn RegistryProvider,
    offline: bool,
    verbose: bool,
    deadline: Instant,
) -> Vec<Finding> {
    let scope = &selected.session.scope;
    let packages: Vec<_> = selected
        .lock
        .iter()
        .flat_map(|lock| &lock.packages)
        .filter(|package| {
            package
                .via
                .as_deref()
                .is_some_and(|via| via.starts_with("registry:"))
        })
        .collect();
    if packages.is_empty() {
        return Vec::new();
    }
    if offline {
        let names: BTreeSet<_> = packages
            .iter()
            .map(|package| package.name.as_str())
            .collect();
        return vec![Finding::new(
            "registry_offline",
            Severity::Note,
            None,
            Some(scope),
            Diagnostic::warning(format!(
                "not checked for yanks: {}",
                names.into_iter().collect::<Vec<_>>().join(", ")
            )),
        )];
    }
    let mut findings = Vec::new();
    let mut unchecked = BTreeSet::new();
    let mut causes = BTreeSet::new();
    crate::progress::phase("Checking registry records", Some(packages.len()));
    for package in packages {
        crate::progress::step(&package.name);
        let status = if Instant::now() >= deadline {
            RegistryStatus::Unavailable(Cause::LookupFailed(RegistryProviderError::Unreachable(
                "the 20-second registry deadline expired".into(),
            )))
        } else {
            registry_status(package, |key| provider.package(key))
        };
        let update = || ks(scope, "update", &format!(" {}", package.name));
        let (id, severity, diagnostic) = match status {
            RegistryStatus::Clear => continue,
            RegistryStatus::Yanked => (
                "yanked",
                Severity::Warning,
                Diagnostic::warning(format!("the locked version of {} was yanked", package.name))
                    .help(update()),
            ),
            RegistryStatus::Malware => (
                "malware",
                Severity::Problem,
                Diagnostic::problem(format!(
                    "the locked version of {} was taken down for malware",
                    package.name
                ))
                .help(format!(
                    "{} or {}",
                    update(),
                    ks(scope, "remove", &format!(" {}", package.name))
                )),
            ),
            RegistryStatus::Unavailable(Cause::NotConfigured) => {
                if verbose {
                    findings.push(Finding::new(
                        "registry_unconfigured",
                        Severity::Note,
                        None,
                        Some(scope),
                        Diagnostic::warning("no registry is configured"),
                    ));
                }
                break;
            }
            RegistryStatus::Unavailable(
                Cause::LookupFailed(RegistryProviderError::Unavailable(cause))
                | Cause::InvalidLocator(cause)
                | Cause::NotFound(cause),
            ) => {
                unchecked.insert(package.name.as_str());
                if verbose {
                    causes.insert(cause);
                }
                continue;
            }
            RegistryStatus::Unavailable(Cause::LookupFailed(error)) => {
                findings.push(Finding::warning(
                    "registry_unchecked",
                    Some(scope),
                    Diagnostic::warning("could not check the registry for yanked versions")
                        .cause(error.to_string())
                        .help(ks(scope, "doctor", " -v")),
                ));
                break;
            }
        };
        findings.push(Finding::new(id, severity, None, Some(scope), diagnostic));
    }
    if !unchecked.is_empty() {
        let mut diagnostic = Diagnostic::warning(format!(
            "not checked for yanks: {}",
            unchecked.into_iter().collect::<Vec<_>>().join(", ")
        ));
        diagnostic.causes.extend(causes);
        if !verbose {
            diagnostic.help.push(ks(scope, "doctor", " -v"));
        }
        findings.push(Finding::warning(
            "registry_unchecked",
            Some(scope),
            diagnostic,
        ));
    }
    findings
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, path::Path, time::Duration};

    use crate::{
        agents::ScopeId,
        lock::{Lock, LockedPackage},
        registry::{PackageFile, PackageKey, YankKind},
        scope::ScopePaths,
        sync::session::Session,
    };

    use super::*;

    struct FakeRegistry {
        result: Option<PackageFile>,
        calls: Cell<usize>,
    }

    impl RegistryProvider for FakeRegistry {
        fn package(&self, _: &PackageKey) -> Result<Option<PackageFile>, RegistryProviderError> {
            self.calls.set(self.calls.get() + 1);
            self.result.clone().map(Some).ok_or_else(|| {
                RegistryProviderError::Unreachable("fixture transport failed".into())
            })
        }
    }

    fn session(root: &Path) -> Session {
        Session::new(
            ScopePaths {
                manifest: root.join("ks.toml"),
                lock: root.join("ks.lock"),
            },
            ScopeId::global(),
            root,
        )
    }

    fn package_and_record() -> (LockedPackage, PackageFile) {
        let key = "team/alpha".parse().unwrap();
        let file = PackageFile::parse(
            &key,
            include_str!("../../tests/fixtures/registry/good.jsonl"),
        )
        .unwrap();
        let version = "1.0.0".parse().unwrap();
        let record = &file.version(&version).unwrap().record;
        (
            LockedPackage {
                name: "alpha".into(),
                source: record.source.clone(),
                via: Some("registry:team/alpha".into()),
                commit: Some(record.commit.clone()),
                version: Some(version),
                checksum: record.checksum.clone(),
                dependencies: Vec::new(),
                without: Vec::new(),
                agents: Vec::new(),
                approvals: Vec::new(),
                agent_trust: Default::default(),
            },
            file,
        )
    }

    #[test]
    fn registry_stops_at_the_first_transport_error() {
        let root = tempfile::tempdir().unwrap();
        let session = session(root.path());
        let (package, _) = package_and_record();
        let lock = Lock::new(
            (0..200)
                .map(|index| LockedPackage {
                    name: format!("fixture-{index}"),
                    via: Some(format!("registry:team/fixture-{index}")),
                    ..package.clone()
                })
                .collect(),
        );
        let selected = Selected {
            session: &session,
            lock: Some(&lock),
            stamp: None,
        };
        let registry = FakeRegistry {
            result: None,
            calls: Cell::new(0),
        };
        let start = Instant::now();
        let findings = check_registry(
            &selected,
            &registry,
            false,
            false,
            start + Duration::from_secs(20),
        );
        assert_eq!(registry.calls.get(), 1);
        assert!(start.elapsed() < Duration::from_secs(20));
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].id, "registry_unchecked");
        assert_eq!(findings[0].causes, ["fixture transport failed"]);
    }

    #[test]
    fn registry_reports_unchecked_packages_once_and_keeps_checking() {
        struct Unavailable(Cell<usize>);
        impl RegistryProvider for Unavailable {
            fn package(
                &self,
                key: &PackageKey,
            ) -> Result<Option<PackageFile>, RegistryProviderError> {
                self.0.set(self.0.get() + 1);
                match key.name.as_str() {
                    "missing" => Ok(None),
                    "alpha" => {
                        let (_, mut file) = package_and_record();
                        file.versions
                            .get_mut(&"1.0.0".parse().unwrap())
                            .unwrap()
                            .yank = Some(YankKind::Malware);
                        Ok(Some(file))
                    }
                    _ => Err(RegistryProviderError::Unavailable(
                        "fixture package failed verification".into(),
                    )),
                }
            }
        }
        let root = tempfile::tempdir().unwrap();
        let session = session(root.path());
        let (package, _) = package_and_record();
        let lock = Lock::new(
            ["broken", "missing", "broken", "alpha"]
                .into_iter()
                .map(|name| LockedPackage {
                    name: name.into(),
                    via: Some(format!("registry:team/{name}")),
                    ..package.clone()
                })
                .collect(),
        );
        let selected = Selected {
            session: &session,
            lock: Some(&lock),
            stamp: None,
        };
        let registry = Unavailable(Cell::new(0));
        let findings = check_registry(
            &selected,
            &registry,
            false,
            false,
            Instant::now() + Duration::from_secs(20),
        );
        assert_eq!(registry.0.get(), 4);
        assert_eq!(findings.len(), 2);
        assert_eq!(findings[0].id, "malware");
        assert_eq!(findings[1].id, "registry_unchecked");
        assert_eq!(
            findings[1].headline,
            "not checked for yanks: broken, missing"
        );
    }

    #[test]
    fn deadline_and_offline_mode_do_not_call_the_registry() {
        let root = tempfile::tempdir().unwrap();
        let session = session(root.path());
        let (package, _) = package_and_record();
        let lock = Lock::new(vec![package]);
        let selected = Selected {
            session: &session,
            lock: Some(&lock),
            stamp: None,
        };
        let registry = FakeRegistry {
            result: None,
            calls: Cell::new(0),
        };
        let findings = check_registry(&selected, &registry, false, false, Instant::now());
        assert_eq!(
            findings[0].causes,
            ["the 20-second registry deadline expired"]
        );
        let findings = check_registry(&selected, &registry, true, false, Instant::now());
        assert_eq!(findings[0].headline, "not checked for yanks: alpha");
        assert_eq!(registry.calls.get(), 0);
    }

    #[test]
    fn flags_locked_yanks_and_malware_with_scoped_commands() {
        let root = tempfile::tempdir().unwrap();
        let session = session(root.path());
        let (package, record) = package_and_record();
        let version = package.version.clone().unwrap();
        let lock = Lock::new(vec![package]);
        let selected = Selected {
            session: &session,
            lock: Some(&lock),
            stamp: None,
        };
        for (flag, expected, fixes) in [
            (YankKind::Yank, Severity::Warning, "`ks update -g alpha`"),
            (
                YankKind::Malware,
                Severity::Problem,
                "`ks update -g alpha` or `ks remove -g alpha`",
            ),
        ] {
            let mut record = record.clone();
            record.versions.get_mut(&version).unwrap().yank = Some(flag);
            let registry = FakeRegistry {
                result: Some(record),
                calls: Cell::new(0),
            };
            let findings = check_registry(
                &selected,
                &registry,
                false,
                false,
                Instant::now() + Duration::from_secs(20),
            );
            assert_eq!(findings.len(), 1);
            assert_eq!(findings[0].severity, expected);
            assert_eq!(findings[0].fix, [fixes]);
            assert_eq!(registry.calls.get(), 1);
        }
    }
}
