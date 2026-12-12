use std::{collections::BTreeMap, fs};

use semver::{Version, VersionReq};

use super::GitCatalog;
use crate::{
    git::{FetchUrl, Git, GitEnv, testutil::Fixture},
    resolve::{
        catalog::{Catalog, CatalogError},
        directory::{DirectoryOrigin, MarketplaceDirectory, StaticDirectory},
        model::{Candidate, Origin, Pin, SourceRef},
        solve::{Problem, solve},
        version::{CommitId, V},
    },
    source::SourceId,
};

const MARKETPLACE: &str = ".claude-plugin/marketplace.json";
const PLUGIN: &str = ".claude-plugin/plugin.json";
const OTHER_PLUGIN: &str = ".codex-plugin/plugin.json";
const URL: &str = "https://example.test/team/";

fn source(fixture: &Fixture, name: &str, subdir: Option<&str>) -> SourceRef {
    SourceRef {
        id: SourceId::parse_git(&format!("{URL}{name}"), subdir).unwrap(),
        fetch: Some(FetchUrl::Local(fixture.remote().to_owned())),
        via_marketplace: None,
        registry: None,
    }
}

fn directory(entries: &[(&str, &SourceRef)]) -> StaticDirectory {
    StaticDirectory {
        root: entries
            .iter()
            .map(|(name, source)| {
                (
                    (*name).to_owned(),
                    (source.id.clone(), source.fetch.clone().unwrap()),
                )
            })
            .collect(),
    }
}

fn catalog(directory: StaticDirectory) -> (tempfile::TempDir, GitCatalog) {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    fs::create_dir(&home).unwrap();
    let config = home.join("gitconfig");
    fs::write(&config, "").unwrap();
    let git = Git::default().with_env(GitEnv::isolated(home, config));
    let catalog = GitCatalog::new(temp.path().join("cache"), git, Box::new(directory));
    (temp, catalog)
}

fn fixed(commit: &crate::git::Commit) -> Candidate {
    let commit = CommitId::from(commit);
    Candidate {
        v: V::Fixed(commit.clone()),
        commit,
        origin: Origin::Default,
    }
}

fn candidate_error(error: CatalogError, text: &str) {
    assert!(matches!(&error, CatalogError::Candidate { .. }), "{error}");
    assert!(error.to_string().contains(text), "{error}");
}

#[test]
fn directory_orders_parent_url_root_and_builtin() {
    let fixture = Fixture::new();
    let local = source(&fixture, "local", None);
    let url = format!("{URL}explicit");
    let mut directory = directory(&[("local", &local), (&url, &local)]);
    let mut parent = source(&fixture, "local", Some("plugin"));
    parent.via_marketplace = Some(local.id.to_string());
    let hit = directory.resolve(local.id.as_str(), Some(&parent)).unwrap();
    assert_eq!(hit.identity, local.id);
    assert_eq!(hit.origin, DirectoryOrigin::ViaParent);

    let hit = directory.resolve(&url, None).unwrap();
    assert_eq!(hit.identity, SourceId::parse_git(&url, None).unwrap());
    assert_eq!(hit.origin, DirectoryOrigin::Url);
    assert_eq!(
        directory.resolve("local", None).unwrap().origin,
        DirectoryOrigin::Root
    );
    let official = "claude-plugins-official";
    let hit = directory.resolve(official, None).unwrap();
    assert_eq!(hit.origin, DirectoryOrigin::BuiltIn);
    assert_eq!(
        hit.identity.as_str(),
        "git+https://github.com/anthropics/claude-plugins-official"
    );

    directory.root.insert(
        official.to_owned(),
        (local.id.clone(), local.fetch.unwrap()),
    );
    let hit = directory.resolve(official, None).unwrap();
    assert_eq!(hit.origin, DirectoryOrigin::Root);
    assert_eq!(hit.identity, local.id);
    assert_eq!(hit.note, Some("shadows built-in"));

    let error = directory.resolve("unknown", None).unwrap_err();
    let diagnostic: crate::output::diagnostic::Diagnostic = error.into();
    assert!(
        diagnostic
            .help
            .iter()
            .any(|line| line.contains("add it under [marketplaces] in your ks.toml"))
    );
    assert!(
        diagnostic
            .help
            .iter()
            .any(|line| line.contains("unknown = \"https://"))
    );
}

#[test]
fn lists_semver_tags_and_prefers_package_tags_only_in_subdirectories() {
    let fixture = Fixture::new();
    let first = fixture.commit_index();
    for tag in [
        "1.0.0",
        "v2.0.0",
        "v3.0.0-beta.1",
        "junk",
        "v99.0.0+build",
        "other--v8.0.0",
        "sibling--9.0.0",
    ] {
        fixture.tag(tag, false);
    }
    let second = fixture.commit_index();
    fixture.tag("widget--v4.0.0", true);
    fixture.publish();
    let root = source(&fixture, "repo", None);
    let package = source(&fixture, "repo", Some("packages/widget"));
    let sibling = source(&fixture, "repo", Some("packages/sibling"));
    let (_temp, catalog) = catalog(StaticDirectory::default());
    catalog.register_name(&root.id, "widget");
    catalog.register_name(&package.id, "widget");
    catalog.register_name(&sibling.id, "sibling");

    for src in [&root, &sibling] {
        let candidates = catalog.candidates(src).unwrap();
        assert!(candidates.default.is_none());
        let versions = candidates
            .tagged
            .iter()
            .map(|tag| tag.v.to_string())
            .collect::<Vec<_>>();
        assert_eq!(versions, ["1.0.0", "2.0.0", "3.0.0-beta.1"]);
        assert!(
            candidates
                .tagged
                .iter()
                .all(|tag| tag.commit == CommitId::from(&first))
        );
    }
    let candidates = catalog.candidates(&package).unwrap();
    assert_eq!(candidates.tagged.len(), 1);
    assert_eq!(candidates.tagged[0].v, V::Tagged(Version::new(4, 0, 0)));
    assert_eq!(candidates.tagged[0].commit, CommitId::from(&second));
    assert!(matches!(&candidates.tagged[0].origin, Origin::Tag(tag) if tag == "widget--v4.0.0"));
}

#[test]
fn discovers_tagless_default_and_resolves_pin_types() {
    let fixture = Fixture::new();
    let older = fixture.commit_index();
    fixture.branch("stable");
    fixture.tag("snapshot", true);
    let latest = fixture.commit_index();
    fixture.publish();
    let src = source(&fixture, "repo", None);
    let (_temp, catalog) = catalog(StaticDirectory::default());

    let candidates = catalog.candidates(&src).unwrap();
    assert!(candidates.tagged.is_empty());
    let fallback = candidates.default.unwrap();
    assert_eq!(fallback.v, V::Fixed(CommitId::from(&latest)));
    assert_eq!(fallback.commit, CommitId::from(&latest));
    assert!(matches!(fallback.origin, Origin::Default));
    for pin in [
        Pin::Rev(CommitId::from(&older)),
        Pin::Branch("stable".into()),
        Pin::Tag("snapshot".into()),
    ] {
        assert_eq!(
            catalog.resolve_pin(&src, &pin).unwrap(),
            CommitId::from(&older)
        );
    }
}

#[test]
fn marketplace_looks_up_local_remote_renamed_and_rejected_entries() {
    let fixture = Fixture::new();
    let remote_fixture = Fixture::new();
    remote_fixture.commit_index();
    remote_fixture.branch("snapshot");
    remote_fixture.tag("snapshot", true);
    remote_fixture.branch("mainline");
    remote_fixture.publish();
    let commit = fixture.commit_files(&[(MARKETPLACE, br#"{
        "name": "test",
        "renames": {"old": "local", "older": "old", "deleted": null},
        "plugins": [
            {"name": "local", "source": "./plugins/local"},
            {"name": "remote", "source": {"source": "url", "url": "https://example.test/team/other", "ref": "refs/heads/main"}},
            {"name": "tagged", "source": {"source": "url", "url": "https://example.test/team/other", "ref": "refs/tags/pinned"}},
            {"name": "unqualified-tag", "source": {"source": "url", "url": "https://example.test/team/other", "ref": "snapshot"}},
            {"name": "unqualified-branch", "source": {"source": "url", "url": "https://example.test/team/other", "ref": "mainline"}},
            {"name": "invalid", "source": 0},
            {"name": "unsupported", "source": {"source": "npm"}}
        ]
    }"#, false)]);
    fixture.publish();
    let src = source(&fixture, "market", None);
    let (_temp, catalog) = catalog(directory(&[("test", &src)]));
    catalog.warm(&[source(&remote_fixture, "other", None)]);

    let local = catalog.lookup("test", "local", None).unwrap();
    assert_eq!(local.id.repo(), src.id);
    assert_eq!(local.id.subdir(), Some("plugins/local"));
    assert_eq!(local.via_marketplace, Some(src.id.to_string()));
    assert_eq!(catalog.lookup("test", "old", None).unwrap().id, local.id);
    let edge = catalog
        .edge_for_marketplace("test", "local", VersionReq::STAR, None)
        .unwrap();
    assert_eq!(edge.pin, Some(Pin::Rev(CommitId::from(&commit))));

    let edge = catalog
        .edge_for_marketplace("test", "remote", VersionReq::STAR, None)
        .unwrap();
    assert_eq!(
        edge.source.id,
        SourceId::parse_git("https://example.test/team/other", None).unwrap()
    );
    assert!(edge.source.fetch.is_some());
    assert_eq!(edge.pin, Some(Pin::Branch("main".into())));
    let edge = catalog
        .edge_for_marketplace("test", "tagged", VersionReq::STAR, None)
        .unwrap();
    assert_eq!(edge.pin, Some(Pin::Tag("pinned".into())));
    for (name, pin) in [
        ("unqualified-tag", Pin::Tag("snapshot".into())),
        ("unqualified-branch", Pin::Branch("mainline".into())),
    ] {
        let edge = catalog
            .edge_for_marketplace("test", name, VersionReq::STAR, None)
            .unwrap();
        assert_eq!(edge.pin, Some(pin));
    }

    for (name, message) in [
        ("invalid", "invalid marketplace plugin"),
        ("unsupported", "unsupported source kind"),
        ("missing", "missing"),
        ("older", "older"),
        ("deleted", "deleted"),
    ] {
        let error = catalog.lookup("test", name, None).unwrap_err();
        assert!(error.to_string().contains(name), "{error}");
        candidate_error(error, message);
    }
}

#[test]
fn discovers_git_dependencies_only_under_the_package_subdirectory() {
    let fixture = Fixture::new();
    let commit = fixture.commit_files(&[
        ("ks.toml", b"[dependencies]\nignored = '*'\n", false),
        ("packages/a/ks.toml", br#"
[dependencies]
child = { git = "https://example.test/team/dependency", subdir = "./part", branch = "feature", without = ["hooks"], agents = ["claude"] }
versioned = { git = "https://example.test/team/versioned", version = "~1.2" }
[marketplaces]
ignore = 1
"#, false),
    ]);
    fixture.publish();
    let src = source(&fixture, "repo", Some("packages/a"));
    let (_temp, catalog) = catalog(StaticDirectory::default());
    let edges = catalog.dependencies(&src, &fixed(&commit)).unwrap();
    assert_eq!(edges.len(), 2);
    assert_eq!(edges[0].name, "child");
    assert_eq!(
        edges[0].source.id.as_str(),
        "git+https://example.test/team/dependency?subdir=part"
    );
    assert_eq!(edges[0].pin, Some(Pin::Branch("feature".into())));
    assert_eq!(edges[0].without, ["hooks"]);
    assert_eq!(edges[0].agents, [crate::manifest::Agent::Claude]);
    assert_eq!(edges[1].req, VersionReq::parse("~1.2").unwrap());
}

#[test]
fn unions_every_declaration_and_resolves_bare_and_cross_marketplace_names() {
    let market = Fixture::new();
    let second = Fixture::new();
    let commit = market.commit_files(&[
        (MARKETPLACE, br#"{
            "name": "test", "plugins": [
                {"name": "all", "source": "all", "dependencies": [{"name": "shared", "version": ">=1.0.0"}]},
                {"name": "only-json", "source": "only-json"},
                {"name": "only-marketplace", "source": "only-marketplace", "dependencies": ["shared"]},
                {"name": "shared", "source": "shared"}
            ]
        }"#, false),
        ("all/ks.toml", b"[dependencies]\nshared = '^1'\n", false),
        (&format!("all/{PLUGIN}"), br#"{"dependencies":[{"name":"shared", "version":"<2.0", "unknown":true}]}"#, false),
        (&format!("only-json/{OTHER_PLUGIN}"), br#"{"dependencies":["shared",{"name":"elsewhere", "marketplace":"second", "version":"~1.5"}]}"#, false),
    ]);
    second.commit_files(&[(
        MARKETPLACE,
        br#"{"name":"second", "plugins":[{"name":"elsewhere", "source":"./elsewhere"}]}"#,
        false,
    )]);
    market.publish();
    second.publish();
    let src = source(&market, "market", None);
    let other = source(&second, "other", None);
    let (_temp, catalog) = catalog(directory(&[("test", &src), ("second", &other)]));

    let all = catalog.lookup("test", "all", None).unwrap();
    let edges = catalog.dependencies(&all, &fixed(&commit)).unwrap();
    assert_eq!(edges.len(), 3);
    assert!(
        edges
            .iter()
            .all(|edge| edge.name == "shared" && edge.source.id.subdir() == Some("shared"))
    );
    for expected in ["^1", "<2.0", ">=1.0.0"] {
        assert!(
            edges
                .iter()
                .any(|edge| edge.req == VersionReq::parse(expected).unwrap())
        );
    }
    let json = catalog.lookup("test", "only-json", None).unwrap();
    let edges = catalog.dependencies(&json, &fixed(&commit)).unwrap();
    assert_eq!(edges.len(), 2);
    assert_eq!(edges[0].source.via_marketplace, Some(src.id.to_string()));
    assert_eq!(edges[0].req, VersionReq::STAR);
    assert_eq!(edges[1].source.id.repo(), other.id);
    assert_eq!(edges[1].req, VersionReq::parse("~1.5").unwrap());

    let entry = catalog.lookup("test", "only-marketplace", None).unwrap();
    let edges = catalog.dependencies(&entry, &fixed(&commit)).unwrap();
    assert_eq!(edges.len(), 1);
    assert_eq!(edges[0].name, "shared");
}

#[test]
fn reports_candidate_files_and_missing_sources() {
    let fixture = Fixture::new();
    let commit = fixture.commit_files(&[
        (
            "path/ks.toml",
            b"[dependencies]\nchild = { path = './somewhere' }\n",
            false,
        ),
        (&format!("bad/{PLUGIN}"), b"{ invalid", false),
        (&format!("array/{PLUGIN}"), b"[]", false),
        (
            &format!("bare/{PLUGIN}"),
            br#"{"dependencies":["child"]}"#,
            false,
        ),
        (
            &format!("invalid-version/{PLUGIN}"),
            br#"{"dependencies":[{"name":"child","version":"really any"}]}"#,
            false,
        ),
        ("too-large/ks.toml", &vec![b' '; 1024 * 1024 + 1], false),
    ]);
    fixture.publish();
    let (_temp, catalog) = catalog(StaticDirectory::default());
    for (subdir, message) in [
        (
            "path",
            "path dependencies are only allowed in root manifests and path packages",
        ),
        ("bad", PLUGIN),
        ("array", PLUGIN),
        (
            "bare",
            "dependency child has no source; add git or marketplace to it",
        ),
        ("invalid-version", "really any"),
        ("too-large", "exceeded the maximum size"),
    ] {
        let src = source(&fixture, "repo", Some(subdir));
        let error = catalog.dependencies(&src, &fixed(&commit)).unwrap_err();
        candidate_error(error, message);
    }
    let src = source(&fixture, "repo", Some("empty"));
    assert!(
        catalog
            .dependencies(&src, &fixed(&commit))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn reports_git_source_errors_and_warms_distinct_repositories() {
    let first = Fixture::new();
    let second = Fixture::new();
    for fixture in [&first, &second] {
        fixture.commit_index();
        fixture.tag("v1.0.0", false);
        fixture.publish();
    }
    let a = source(&first, "first", None);
    let b = source(&second, "second", None);
    let b_subdir = source(&second, "second", Some("pkg"));
    let unavailable = SourceRef {
        fetch: Some(FetchUrl::Local(first.remote().join("nonexistent"))),
        ..source(&first, "unavailable", None)
    };
    let (_temp, catalog) = catalog(StaticDirectory::default());
    catalog.warm(&[a.clone(), b.clone(), b_subdir.clone(), unavailable.clone()]);
    fs::rename(first.remote(), first.remote().with_extension("offline")).unwrap();
    fs::rename(second.remote(), second.remote().with_extension("offline")).unwrap();
    for src in [a, b, b_subdir] {
        assert_eq!(catalog.candidates(&src).unwrap().tagged.len(), 1);
        assert_eq!(catalog.candidates(&src).unwrap().tagged.len(), 1);
    }
    let error = catalog.candidates(&unavailable).unwrap_err();
    assert!(matches!(&error, CatalogError::Source { .. }));
    assert!(error.to_string().contains("git ls-remote"), "{error}");
}

#[test]
fn memoizes_marketplace_heads_and_candidate_files_after_git_becomes_unavailable() {
    let fixture = Fixture::new();
    let commit = fixture.commit_files(&[(
        MARKETPLACE,
        br#"{"name":"test","plugins":[{"name":"pkg","source":"./pkg"}]}"#,
        false,
    )]);
    fixture.publish();
    let src = source(&fixture, "market", None);
    let (temp, mut catalog) = catalog(directory(&[("test", &src)]));
    let package = catalog.lookup("test", "pkg", None).unwrap();
    assert!(
        catalog
            .dependencies(&package, &fixed(&commit))
            .unwrap()
            .is_empty()
    );
    assert!(catalog.candidates(&package).unwrap().default.is_some());

    fs::rename(fixture.remote(), fixture.remote().with_extension("offline")).unwrap();
    fs::remove_dir_all(temp.path().join("cache")).unwrap();
    catalog.git = catalog.git.clone().with_timeout(std::time::Duration::ZERO);
    assert_eq!(catalog.lookup("test", "pkg", None).unwrap().id, package.id);
    assert!(
        catalog
            .dependencies(&package, &fixed(&commit))
            .unwrap()
            .is_empty()
    );
    assert!(catalog.candidates(&package).unwrap().default.is_some());
}

#[test]
fn solves_across_three_hermetic_repositories() {
    let a = Fixture::new();
    let b = Fixture::new();
    let c = Fixture::new();
    let a_commit = a.commit_files(&[(MARKETPLACE, br#"{
        "name":"a", "plugins":[{"name":"a","source":"./a","dependencies":[{"name":"b","marketplace":"b","version":"^1"}]}]
    }"#, false)]);
    let b_commit = b.commit_files(&[(MARKETPLACE, br#"{
        "name":"b", "plugins":[{"name":"b","source":"./b","dependencies":[{"name":"c","marketplace":"c","version":"~2.1"}]}]
    }"#, false)]);
    let c_commit = c.commit_files(&[(
        MARKETPLACE,
        br#"{"name":"c","plugins":[{"name":"c","source":"./c"}]}"#,
        false,
    )]);
    b.tag("b--v1.5.0", false);
    c.tag("c--v2.1.3", true);
    for fixture in [&a, &b, &c] {
        fixture.publish();
    }
    let entries = [
        ("a", &source(&a, "a", None)),
        ("b", &source(&b, "b", None)),
        ("c", &source(&c, "c", None)),
    ];
    let (_temp, catalog) = catalog(directory(&entries));
    let root = catalog
        .edge_for_marketplace("a", "a", VersionReq::STAR, None)
        .unwrap();
    let solution = solve(
        &catalog,
        &Problem {
            roots: vec![root],
            locked: Default::default(),
            upgrade: Default::default(),
        },
    )
    .unwrap();
    let chosen = solution
        .chosen
        .iter()
        .map(|package| (package.source.id.subdir().unwrap(), &package.candidate))
        .collect::<BTreeMap<_, _>>();
    assert_eq!(chosen.len(), 3);
    for (name, commit, version) in [
        ("a", a_commit.clone(), V::Fixed(CommitId::from(&a_commit))),
        ("b", b_commit, V::Tagged(Version::new(1, 5, 0))),
        ("c", c_commit, V::Tagged(Version::new(2, 1, 3))),
    ] {
        assert_eq!(chosen[name].commit, CommitId::from(&commit));
        assert_eq!(chosen[name].v, version);
    }
}
