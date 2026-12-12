use super::RegistryCatalog;
use crate::{
    registry::{PackageFile, PackageKey, YankKind},
    resolve::{
        catalog::{Catalog, CatalogError},
        model::{Edge, Origin, SourceRef},
        registry::{RegistryProvider, RegistryProviderError},
        solve::{Locked, LockedChoice, Problem, SolveError, Upgrade, solve},
        version::V,
    },
    source::SourceId,
};
use semver::{Version, VersionReq};

const FIXTURE: &str = include_str!("../../../tests/fixtures/registry/good.jsonl");
pub(in crate::resolve) const SOURCE: &str = "git+https://github.com/team/repo?subdir=plugin";

pub(in crate::resolve) struct FixtureProvider(pub Option<PackageFile>);

impl RegistryProvider for FixtureProvider {
    fn package(&self, key: &PackageKey) -> Result<Option<PackageFile>, RegistryProviderError> {
        Ok(self.0.as_ref().filter(|file| &file.key == key).cloned())
    }
}

pub(in crate::resolve) fn source() -> SourceRef {
    SourceRef {
        id: SOURCE.parse().unwrap(),
        registry: Some("team/alpha".parse().unwrap()),
        via_marketplace: None,
        marketplace_fetch: None,
        fetch: None,
    }
}

pub(in crate::resolve) fn fixture(delist: bool, dependencies: bool) -> PackageFile {
    let text = FIXTURE
        .lines()
        .filter(|line| delist || !line.contains(r#""type":"delist""#))
        .collect::<Vec<_>>()
        .join("\n");
    let text = if dependencies {
        text.replace(
            "git+https://github.com/other/repo",
            "git+https://github.com/other/repo?subdir=nested",
        )
    } else {
        text.replace(
            r#"[{"name":"beta","req":"^2","source":"git+https://github.com/other/repo"}]"#,
            "[]",
        )
    };
    PackageFile::parse(source().registry.as_ref().unwrap(), &text).unwrap()
}

fn catalog(file: Option<PackageFile>, locked: &[&str]) -> RegistryCatalog {
    let versions = locked
        .iter()
        .map(|version| version.parse().unwrap())
        .collect();
    RegistryCatalog::new(
        Box::new(FixtureProvider(file)),
        [(source().registry.unwrap(), versions)].into(),
    )
}

#[test]
fn registry_offers_normal_and_exact_locked_yanks_only() {
    let file = fixture(false, true);
    let unyanked = "1.0.0".parse().unwrap();
    let malware = Version::new(1, 1, 0);
    let tagged = catalog(Some(file.clone()), &[])
        .candidates(&source())
        .unwrap()
        .tagged;
    assert_eq!(tagged.len(), 1);
    assert_eq!(tagged[0].v, V::Tagged(unyanked));
    assert_eq!(tagged[0].commit.as_str(), "a".repeat(40));

    let tagged = catalog(Some(file.clone()), &["1.1.0"])
        .candidates(&source())
        .unwrap()
        .tagged;
    let candidate = tagged
        .iter()
        .find(|c| c.v == V::Tagged(malware.clone()))
        .unwrap();
    let Origin::Registry(state) = &candidate.origin else {
        panic!("expected registry record")
    };
    assert_eq!(state.as_ref(), file.version(&malware).unwrap());
    assert_eq!(state.yank, Some(YankKind::Malware));

    let plain_yank = FIXTURE
        .lines()
        .filter(|line| !line.contains(r#""type":"unyank""#) && !line.contains(r#""type":"delist""#))
        .collect::<Vec<_>>()
        .join("\n");
    let plain_yank = PackageFile::parse(&file.key, &plain_yank).unwrap();
    assert!(
        catalog(Some(plain_yank.clone()), &["1.0.1"])
            .candidates(&source())
            .unwrap()
            .tagged
            .is_empty()
    );
    let tagged = catalog(Some(plain_yank), &["1.0.0"])
        .candidates(&source())
        .unwrap()
        .tagged;
    assert_eq!(tagged.len(), 1);
    assert!(
        matches!(&tagged[0].origin, Origin::Registry(state) if state.yank == Some(YankKind::Yank))
    );
}

#[test]
fn locked_registry_malware_reaches_the_solver_as_a_hard_error() {
    let src = source();
    let version = Version::new(1, 1, 0);
    let problem = Problem {
        roots: vec![Edge {
            name: "alpha".into(),
            req: VersionReq::STAR,
            source: src.clone(),
            pin: None,
            without: Vec::new(),
            agents: Vec::new(),
        }],
        locked: Locked(
            [(
                src.id.clone(),
                LockedChoice {
                    version: Some(version.clone()),
                    ..Default::default()
                },
            )]
            .into(),
        ),
        upgrade: Upgrade::All,
    };
    let catalog = catalog(Some(fixture(true, false)), &["1.1.0"]);
    assert!(matches!(
        solve(&catalog, &problem),
        Err(SolveError::LockedMalware { source, version: locked })
            if source == src.id && locked == version
    ));
}

#[test]
fn registry_reports_missing_and_delisted_sources() {
    let src = source();
    let missing = catalog(None, &[]).candidates(&src).unwrap_err();
    assert!(matches!(missing, CatalogError::Source { .. }));
    assert!(missing.to_string().contains("team/alpha"));

    let file = fixture(true, true);
    for locks in [&[][..], &["9.0.0"]] {
        let delisted = catalog(Some(file.clone()), locks)
            .candidates(&src)
            .unwrap_err();
        assert!(matches!(delisted, CatalogError::Source { .. }));
        assert!(delisted.to_string().contains("delisted"));
    }
    assert_eq!(
        catalog(Some(file), &["1.0.0"])
            .candidates(&src)
            .unwrap()
            .tagged
            .len(),
        1
    );
}

#[test]
fn registry_edges_keep_identity_and_use_the_repository_https_url() {
    let src = source();
    let catalog = catalog(Some(fixture(false, true)), &[]);
    let candidate = catalog.candidates(&src).unwrap().tagged.pop().unwrap();
    let edges = catalog.dependencies(&src, &candidate).unwrap();
    assert_eq!(edges.len(), 1);
    let edge = &edges[0];
    assert_eq!(edge.name, "beta");
    assert_eq!(edge.req, "^2".parse().unwrap());
    assert_eq!(
        edge.source.id,
        "git+https://github.com/other/repo?subdir=nested"
            .parse::<SourceId>()
            .unwrap()
    );
    assert_eq!(
        edge.source
            .fetch
            .as_ref()
            .unwrap()
            .ls_remote_command()
            .unwrap(),
        "git ls-remote https://github.com/other/repo"
    );
    assert!(edge.source.registry.is_none());
    assert!(edge.source.via_marketplace.is_none());
    assert!(matches!(
        catalog.lookup("market", "name", None),
        Err(CatalogError::Candidate { .. })
    ));
}

#[test]
fn registry_git_dependencies_can_target_a_different_host() {
    let text = FIXTURE
        .lines()
        .filter(|line| !line.contains(r#""type":"delist""#))
        .collect::<Vec<_>>()
        .join("\n")
        .replace(
            "git+https://github.com/other/repo",
            "git+https://gitlab.com/other/repo",
        );
    let src = source();
    let file = PackageFile::parse(src.registry.as_ref().unwrap(), &text).unwrap();
    let catalog = catalog(Some(file), &[]);
    let candidate = catalog.candidates(&src).unwrap().tagged.pop().unwrap();
    let edges = catalog.dependencies(&src, &candidate).unwrap();
    assert_eq!(
        edges[0]
            .source
            .fetch
            .as_ref()
            .unwrap()
            .ls_remote_command()
            .unwrap(),
        "git ls-remote https://gitlab.com/other/repo"
    );
}

#[test]
fn delisted_registry_package_only_offers_locked_versions() {
    let mut file = fixture(true, false);
    let old = Version::new(1, 0, 0);
    let mut newer = file.versions[&old].clone();
    newer.yank = None;
    file.versions.insert(Version::new(2, 0, 0), newer);
    let candidates = catalog(Some(file), &["1.0.0"])
        .candidates(&source())
        .unwrap();
    assert_eq!(
        candidates
            .tagged
            .into_iter()
            .map(|candidate| candidate.v)
            .collect::<Vec<_>>(),
        [V::Tagged(old)]
    );
}
