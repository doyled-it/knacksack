use std::fs;

use semver::{Version, VersionReq};

use super::CompositeCatalog;
use crate::{
    git::{FetchUrl, Git, GitEnv, testutil::Fixture},
    resolve::{
        catalog::Catalog,
        directory::StaticDirectory,
        git_catalog::GitCatalog,
        model::{Edge, Origin, SourceRef},
        path_catalog::PathCatalog,
        registry_catalog::{RegistryCatalog, tests as registry},
        solve::{Problem, solve},
        version::V,
    },
    source::SourceId,
};

fn root(name: &str, source: SourceRef) -> Edge {
    Edge {
        name: name.to_owned(),
        req: VersionReq::STAR,
        source,
        pin: None,
        without: vec![],
        agents: vec![],
    }
}

#[test]
fn registry_edges_use_name_scoped_git_tags_for_subdirectories() {
    let git_repo = Fixture::new();
    git_repo.commit_index();
    git_repo.tag("beta--v2.0.0", false);
    git_repo.tag("v9.0.0", false);
    git_repo.publish();

    let temp = tempfile::tempdir().unwrap();
    let catalog = CompositeCatalog {
        git: git_catalog(temp.path(), StaticDirectory::default()),
        registry: RegistryCatalog::new(
            Box::new(registry::FixtureProvider(Some(registry::fixture(
                false, true,
            )))),
            Default::default(),
        ),
        path: PathCatalog::new(temp.path().to_owned()),
    };
    let registry_source = registry::source();
    let version = catalog
        .candidates(&registry_source)
        .unwrap()
        .tagged
        .pop()
        .unwrap();
    let mut git_source = catalog
        .dependencies(&registry_source, &version)
        .unwrap()
        .pop()
        .unwrap()
        .source;
    git_source.fetch = Some(FetchUrl::Local(git_repo.remote().to_owned()));
    let candidates = catalog.candidates(&git_source).unwrap();
    assert_eq!(candidates.tagged.len(), 1);
    assert_eq!(candidates.tagged[0].v, V::Tagged(Version::new(2, 0, 0)));
}

fn git_catalog(base: &std::path::Path, directory: StaticDirectory) -> GitCatalog {
    let home = base.join("home");
    fs::create_dir(&home).unwrap();
    let config = home.join("gitconfig");
    fs::write(&config, "").unwrap();
    GitCatalog::new(
        base.join("cache"),
        Git::default().with_env(GitEnv::isolated(home, config)),
        Box::new(directory),
        Box::new(crate::https_marketplace::Reader::new(
            base.join("cache"),
            crate::https_marketplace::UreqTransport::new(),
        )),
    )
}

#[test]
fn solves_using_registry_records_local_path_chain_and_hermetic_git() {
    let git_repo = Fixture::new();
    let commit = git_repo.commit_files(&[(
        ".claude-plugin/marketplace.json",
        br#"{"name":"private","plugins":[{"name":"git-tool","source":"./plugin"}]}"#,
        false,
    )]);
    git_repo.tag("git-tool--v1.2.0", false);
    git_repo.tag("git-tool--v2.0.0", false);
    git_repo.publish();

    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().join("project");
    let parent = base.join("packages/outer");
    let child = parent.join("inner");
    fs::create_dir_all(child.join(".claude-plugin")).unwrap();
    fs::create_dir_all(child.join(".codex-plugin")).unwrap();
    fs::write(
        parent.join("ks.toml"),
        "[dependencies]\ninner = { path = \"./inner\" }\n",
    )
    .unwrap();
    fs::write(
        child.join(".claude-plugin/plugin.json"),
        r#"{"dependencies":[{"name":"git-tool","marketplace":"private","version":"^1"}]}"#,
    )
    .unwrap();
    fs::write(
        child.join(".codex-plugin/plugin.json"),
        r#"{"dependencies":[{"name":"git-tool","marketplace":"private","version":">=1.2"}]}"#,
    )
    .unwrap();
    let directory = StaticDirectory::with_fixtures(
        [(
            "private".to_owned(),
            (
                "git+https://example.test/org/test".parse().unwrap(),
                FetchUrl::Local(git_repo.remote().to_owned()),
            ),
        )]
        .into(),
    );
    let catalog = CompositeCatalog {
        git: git_catalog(temp.path(), directory),
        registry: RegistryCatalog::new(
            Box::new(registry::FixtureProvider(Some(registry::fixture(
                false, false,
            )))),
            Default::default(),
        ),
        path: PathCatalog::new(base),
    };
    let git_source = catalog.lookup("private", "git-tool", None).unwrap();
    let path_source = SourceRef {
        id: SourceId::path("packages/outer").unwrap(),
        fetch: None,
        registry: None,
        via_marketplace: None,
        marketplace_fetch: None,
    };
    let registry_source = registry::source();
    catalog.warm(&[
        git_source.clone(),
        path_source.clone(),
        registry_source.clone(),
    ]);

    let solution = solve(
        &catalog,
        &Problem {
            roots: vec![root("alpha", registry_source), root("outer", path_source)],
            locked: Default::default(),
            upgrade: Default::default(),
        },
    )
    .unwrap();

    let package = |id: &str| {
        solution
            .chosen
            .iter()
            .find(|item| item.source.id.as_str() == id)
            .unwrap()
    };
    assert_eq!(solution.chosen.len(), 4);
    assert!(matches!(
        package(registry::SOURCE).candidate.origin,
        Origin::Registry(_)
    ));
    assert!(
        package("path+packages/outer")
            .candidate
            .commit
            .is_path_placeholder()
    );
    assert_eq!(package("path+packages/outer/inner").edges.len(), 2);
    let candidate = &package(git_source.id.as_str()).candidate;
    assert_eq!(candidate.v, V::Tagged(Version::new(1, 2, 0)));
    assert_eq!(candidate.commit.as_str(), commit.as_str());
}
