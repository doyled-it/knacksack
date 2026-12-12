use std::{collections::BTreeMap, fs};

use semver::{Version, VersionReq};

use super::GitCatalog;
use crate::{
    git::{FetchUrl, Git, GitEnv, testutil::Fixture},
    https_marketplace::{HttpsError, MarketplaceUrl, Reader, Response, Transport, prime_cache},
    resolve::{
        catalog::{Catalog, CatalogError},
        directory::{
            DirectoryHit, DirectoryOrigin, HitKind, MarketplaceDirectory, StaticDirectory,
        },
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

const WEB: &str = "https://example.test/catalog.json";
const WEB_LISTING: &[u8] = br#"{"name":"web","plugins":[
    {"name":"tool","source":{"source":"url","url":"https://example.test/team/tool"}}
]}"#;
const WEB_CHANGED: &[u8] = br#"{"name":"web","plugins":[
    {"name":"tool","source":{"source":"url","url":"https://example.test/team/new"}},
    {"name":"extra","source":{"source":"url","url":"https://example.test/team/extra"}}
]}"#;

struct MarketplaceTransport(Option<&'static [u8]>);

impl Transport for MarketplaceTransport {
    fn get(&self, _: &MarketplaceUrl, _: Option<&str>) -> Result<Response, HttpsError> {
        Ok(Response::Body {
            bytes: self.0.expect("unexpected marketplace request").to_vec(),
            etag: None,
        })
    }
}

fn web_catalog(
    cache: &std::path::Path,
    body: Option<&'static [u8]>,
    expected: Option<String>,
) -> GitCatalog {
    let manifest =
        crate::manifest::parse(&format!("[marketplaces]\nweb = {{ url = '{WEB}' }}")).unwrap();
    let catalog = GitCatalog::new(
        cache.to_owned(),
        Git::default(),
        Box::new(StaticDirectory::from(&manifest.marketplaces)),
        Box::new(Reader::new(cache.to_owned(), MarketplaceTransport(body))),
    );
    catalog.with_marketplace_checksums(
        expected
            .map(|checksum| (WEB.to_owned(), checksum))
            .into_iter()
            .collect(),
    )
}

#[test]
fn https_marketplace_catalog_uses_the_verified_cache() {
    let cache = tempfile::tempdir().unwrap();
    let url = MarketplaceUrl::parse(WEB).unwrap();
    let checksum = prime_cache(cache.path(), &url, WEB_LISTING).unwrap();
    let catalog = web_catalog(cache.path(), None, Some(checksum.clone()));
    let plugin = catalog.lookup("web", "tool", None).unwrap();
    assert_eq!(plugin.via_marketplace.as_deref(), Some(WEB));
    assert!(plugin.marketplace_fetch.is_none());
    assert_eq!(
        catalog
            .lookup(WEB, "tool", Some(&plugin))
            .unwrap()
            .id
            .as_str(),
        "git+https://example.test/team/tool",
    );
    let reads = catalog.take_marketplace_reads();
    assert_eq!(reads.len(), 1);
    assert_eq!(reads[0].checksum, checksum);
    assert_eq!(reads[0].origin, crate::https_marketplace::Origin::Cache);
    assert!(!reads[0].first);
}

#[test]
fn https_marketplace_catalog_records_its_first_download() {
    let cache = tempfile::tempdir().unwrap();
    let catalog = web_catalog(cache.path(), Some(WEB_LISTING), None);
    catalog.lookup("web", "tool", None).unwrap();
    let reads = catalog.take_marketplace_reads();
    assert_eq!(reads.len(), 1);
    assert_eq!(reads[0].url, WEB);
    assert_eq!(reads[0].plugins, 1);
    assert_eq!(reads[0].origin, crate::https_marketplace::Origin::Network);
    assert!(reads[0].first);
}

#[test]
fn https_marketplace_catalog_diffs_the_previous_locked_snapshot() {
    let cache = tempfile::tempdir().unwrap();
    let url = MarketplaceUrl::parse(WEB).unwrap();
    let expected = prime_cache(cache.path(), &url, WEB_LISTING).unwrap();
    let current = prime_cache(cache.path(), &url, WEB_CHANGED).unwrap();
    let catalog = web_catalog(cache.path(), Some(WEB_CHANGED), Some(expected.clone()));
    assert_eq!(
        catalog.lookup("web", "tool", None).unwrap().id.as_str(),
        "git+https://example.test/team/new"
    );
    let reads = catalog.take_marketplace_reads();
    assert_eq!(reads.len(), 1);
    assert_eq!(reads[0].checksum, current);
    let change = reads[0].change.as_ref().unwrap();
    assert_eq!(change.previous_checksum, expected);
    let diff = change.diff.as_ref().unwrap();
    assert_eq!(diff.added[0].name, "extra");
    assert_eq!(diff.changed[0].from, "git+https://example.test/team/tool");
    assert_eq!(diff.changed[0].to, "git+https://example.test/team/new");
}

#[test]
fn https_marketplace_catalog_reports_drift_without_an_unverified_diff() {
    let cache = tempfile::tempdir().unwrap();
    let url = MarketplaceUrl::parse(WEB).unwrap();
    prime_cache(cache.path(), &url, WEB_LISTING).unwrap();
    let catalog = web_catalog(
        cache.path(),
        Some(WEB_CHANGED),
        Some(format!("sha256:{}", "0".repeat(64))),
    );
    catalog.lookup("web", "tool", None).unwrap();
    let reads = catalog.take_marketplace_reads();
    let change = reads[0].change.as_ref().unwrap();
    assert!(change.diff.is_none());
    assert_eq!(change.lines().count(), 1);
}

#[test]
fn directory_resolves_a_declared_https_marketplace_by_name_and_key() {
    let manifest = crate::manifest::parse(
        "[marketplaces]\nweb = { url = 'https://EXAMPLE.test:443/catalog.json' }",
    )
    .unwrap();
    let directory = StaticDirectory::from(&manifest.marketplaces);
    let key = "https://example.test/catalog.json";
    let mut parent = source(&Fixture::new(), "parent", None);
    parent.via_marketplace = Some(key.to_owned());
    for (lookup, via, origin) in [
        ("web", None, DirectoryOrigin::Root),
        (key, None, DirectoryOrigin::Https),
        (key, Some(&parent), DirectoryOrigin::ViaParent),
    ] {
        let hit = directory.resolve(lookup, via).unwrap();
        assert_eq!(hit.origin, origin);
        assert!(matches!(hit.kind, HitKind::Https { url } if url.key() == key));
    }
}

fn source(fixture: &Fixture, name: &str, subdir: Option<&str>) -> SourceRef {
    SourceRef {
        id: SourceId::parse_git(&format!("{URL}{name}"), subdir).unwrap(),
        fetch: Some(FetchUrl::Local(fixture.remote().to_owned())),
        via_marketplace: None,
        marketplace_fetch: None,
        registry: None,
    }
}

fn directory(entries: &[(&str, &SourceRef)]) -> StaticDirectory {
    StaticDirectory::with_fixtures(
        entries
            .iter()
            .map(|(name, source)| {
                (
                    (*name).to_owned(),
                    (source.id.clone(), source.fetch.clone().unwrap()),
                )
            })
            .collect(),
    )
}

fn git_hit(hit: &DirectoryHit) -> (&SourceId, &FetchUrl) {
    let HitKind::Git { identity, fetch } = &hit.kind else {
        panic!("expected a Git marketplace");
    };
    (identity, fetch)
}

fn catalog(directory: StaticDirectory) -> (tempfile::TempDir, GitCatalog) {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    fs::create_dir(&home).unwrap();
    let config = home.join("gitconfig");
    fs::write(&config, "").unwrap();
    let git = Git::default().with_env(GitEnv::isolated(home, config));
    let cache = temp.path().join("cache");
    let catalog = GitCatalog::new(
        cache.clone(),
        git,
        Box::new(directory),
        Box::new(Reader::new(cache, MarketplaceTransport(None))),
    );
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
    let remote = source(&Fixture::new(), "remote", Some("plugin"));
    let mut parent = remote;
    parent.via_marketplace = Some(local.id.to_string());
    let hit = directory.resolve(local.id.as_str(), Some(&parent)).unwrap();
    assert_eq!(git_hit(&hit).0, &local.id);
    assert_eq!(hit.origin, DirectoryOrigin::ViaParent);
    assert!(matches!(git_hit(&hit).1, FetchUrl::Local(path) if path == fixture.remote()));
    parent.id = SourceId::parse_git(&format!("{URL}local"), Some("plugin")).unwrap();
    parent.fetch = Some(FetchUrl::parse("https://example.test/team/local.git").unwrap());
    let hit = directory.resolve(local.id.as_str(), Some(&parent)).unwrap();
    assert_eq!(
        git_hit(&hit).1.ls_remote_command(),
        Some("git ls-remote https://example.test/team/local.git".into())
    );

    let hit = directory.resolve(&url, None).unwrap();
    assert_eq!(git_hit(&hit).0, &SourceId::parse_git(&url, None).unwrap());
    assert_eq!(hit.origin, DirectoryOrigin::Url);
    assert_eq!(
        directory.resolve("local", None).unwrap().origin,
        DirectoryOrigin::Root
    );
    let official = "claude-plugins-official";
    let hit = directory.resolve(official, None).unwrap();
    assert_eq!(hit.origin, DirectoryOrigin::BuiltIn);
    assert_eq!(
        git_hit(&hit).0.as_str(),
        "git+https://github.com/anthropics/claude-plugins-official"
    );

    directory.fixtures.insert(
        official.to_owned(),
        (local.id.clone(), local.fetch.unwrap()),
    );
    let hit = directory.resolve(official, None).unwrap();
    assert_eq!(hit.origin, DirectoryOrigin::Root);
    assert_eq!(git_hit(&hit).0, &local.id);
    assert_eq!(
        hit.note,
        Some("root table shadows the built-in `claude-plugins-official`")
    );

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
            {"name": "pinned-sha", "source": {"source": "url", "url": "https://example.test/team/other", "sha": "abcdef0123456789abcdef0123456789abcdef01"}},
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
    assert_eq!(edge.pin, None);
    let tagless = catalog.candidates(&edge.source).unwrap().default.unwrap();
    assert_eq!(tagless.commit, CommitId::from(&commit));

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
    let edge = catalog
        .edge_for_marketplace("test", "pinned-sha", VersionReq::STAR, None)
        .unwrap();
    let pin = edge.pin.unwrap();
    let explicit = "abcdef0123456789abcdef0123456789abcdef01"
        .parse::<crate::git::Commit>()
        .unwrap();
    assert_eq!(pin, Pin::Rev(CommitId::from(&explicit)));
    assert_eq!(
        catalog.resolve_pin(&edge.source, &pin).unwrap(),
        CommitId::from(&explicit)
    );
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
        ("older", "renamed from older to old"),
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
    use std::ffi::OsStr;

    let fixture = Fixture::new();
    fixture.commit_index();
    fixture.tag("v1.0.0", false);
    fixture.publish();
    let mut remotes = vec![fixture.remote().to_owned()];
    let mut sources = vec![source(&fixture, "repo-0", None)];
    for index in 1..9 {
        let name = format!("repo-{index}");
        let remote = fixture.remote().with_file_name(&name);
        fixture.run_at(
            fixture.work(),
            [
                OsStr::new("clone"),
                OsStr::new("--bare"),
                OsStr::new("--"),
                fixture.remote().as_os_str(),
                remote.as_os_str(),
            ],
        );
        sources.push(SourceRef {
            fetch: Some(FetchUrl::Local(remote.clone())),
            ..source(&fixture, &name, None)
        });
        remotes.push(remote);
    }
    let unavailable = SourceRef {
        fetch: Some(FetchUrl::Local(fixture.remote().join("nonexistent"))),
        ..source(&fixture, "unavailable", None)
    };
    sources.push(SourceRef {
        fetch: unavailable.fetch.clone(),
        ..source(&fixture, "repo-0", Some("pkg"))
    });
    sources.push(unavailable.clone());
    let (_temp, catalog) = catalog(StaticDirectory::default());
    catalog.warm(&sources);
    for remote in remotes {
        fs::rename(&remote, remote.with_extension("offline")).unwrap();
    }
    for src in &sources[..sources.len() - 1] {
        assert_eq!(catalog.candidates(src).unwrap().tagged.len(), 1);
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
fn tagless_local_default_is_the_marketplace_snapshot() {
    let fixture = Fixture::new();
    let original = fixture.commit_index();
    fixture.publish();
    let src = source(&fixture, "market", None);
    let (_temp, catalog) = catalog(directory(&[("test", &src)]));
    let direct = catalog.candidates(&src).unwrap().default.unwrap();
    assert_eq!(direct.commit, CommitId::from(&original));

    let listing = fixture.commit_files(&[(
        MARKETPLACE,
        br#"{"name":"test","plugins":[{"name":"pkg","source":"./pkg"}]}"#,
        false,
    )]);
    fixture.publish();
    let package = catalog.lookup("test", "pkg", None).unwrap();
    let fallback = catalog.candidates(&package).unwrap().default.unwrap();
    assert_eq!(fallback.commit, CommitId::from(&listing));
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
    assert_ne!(b.commit_index(), b_commit);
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

#[test]
fn duplicate_semver_tags_choose_v_spelling() {
    let fixture = Fixture::new();
    fixture.commit_index();
    fixture.tag("1.0.0", false);
    let preferred = fixture.commit_index();
    fixture.tag("v1.0.0", false);
    fixture.commit_index();
    fixture.tag("pkg--v1.0.0", false);
    fixture.publish();
    let (_temp, catalog) = catalog(StaticDirectory::default());
    let src = source(&fixture, "repo", None);
    let candidates = catalog.candidates(&src).unwrap();
    assert_eq!(candidates.tagged.len(), 1);
    assert_eq!(candidates.tagged[0].commit, CommitId::from(&preferred));
    let warnings = catalog.take_warnings();
    assert_eq!(warnings.len(), 1);
    assert!(
        warnings[0]
            .message
            .contains("ignored duplicate tag \"1.0.0\"")
    );
    let scoped = source(&fixture, "repo", Some("pkg"));
    catalog.register_name(&scoped.id, "pkg");
    let tagged = catalog.candidates(&scoped).unwrap().tagged;
    assert_eq!(tagged.len(), 1);
    assert!(matches!(&tagged[0].origin, Origin::Tag(tag) if tag == "pkg--v1.0.0"));
    let warnings = catalog.take_warnings();
    assert!(
        warnings
            .iter()
            .any(|warning| warning.message.contains("ignored duplicate tag \"v1.0.0\""))
    );
    assert!(catalog.take_warnings().is_empty());

    let low = "a".repeat(40).parse::<crate::git::Commit>().unwrap();
    let high = "b".repeat(40).parse::<crate::git::Commit>().unwrap();
    let same_spelling = |commit| crate::git::TagRef {
        name: "v1.0.0".to_owned(),
        commit,
        annotated: false,
    };
    for tags in [
        [same_spelling(high.clone()), same_spelling(low.clone())],
        [same_spelling(low.clone()), same_spelling(high)],
    ] {
        let tagged = catalog.tagged_candidates(&src, &tags, None);
        assert_eq!(tagged.len(), 1);
        assert_eq!(tagged[0].commit, CommitId::from(&low));
    }
}

#[cfg(unix)]
#[test]
fn marketplace_memo_preserves_first_transport_and_redacts_credentials() {
    let fixture = Fixture::new();
    fixture.commit_files(&[(
        MARKETPLACE,
        br#"{"name":"test","plugins":[
            {"name":"remote","source":{"source":"url","url":"https://example.test/remote"},"dependencies":["local"]},
            {"name":"local","source":"./local"}
        ]}"#,
        false,
    )]);
    fixture.publish();
    let dotted = "ssh://private-user@example.test/team/private.git";
    let plain = "ssh://example.test/team/private";
    for (first, second) in [(dotted, plain), (plain, dotted)] {
        let (temp, catalog) = catalog(StaticDirectory::default());
        let script = temp.path().join("fixture-ssh");
        fs::write(
            &script,
            format!("exec git upload-pack '{}'\n", fixture.remote().display()),
        )
        .unwrap();
        fs::write(
            temp.path().join("home/gitconfig"),
            format!(
                "[core]\n\tsshCommand = sh '{}'\n[ssh]\n\tvariant = simple\n",
                script.display()
            ),
        )
        .unwrap();
        let external = catalog.lookup(first, "remote", None).unwrap();
        let key = external.via_marketplace.as_deref().unwrap();
        let from_parent = catalog.directory.resolve(key, Some(&external)).unwrap();
        assert_eq!(from_parent.origin, DirectoryOrigin::ViaParent);
        let expected_command = FetchUrl::parse(first).unwrap().ls_remote_command();
        assert_eq!(
            git_hit(&from_parent).1.ls_remote_command(),
            expected_command
        );
        let local = catalog.lookup(second, "local", None).unwrap();
        assert_eq!(local.fetch.unwrap().ls_remote_command(), expected_command);
        let error = catalog.lookup(dotted, "missing", None).unwrap_err();
        assert!(!error.to_string().contains("private-user"));
        assert!(!format!("{external:?}").contains("private-user"));
    }
}

#[test]
fn url_marketplace_errors_redact_credentials() {
    let fixture = Fixture::new();
    let url = "https://user:fake-password@example.test/team/private.git";
    let (temp, catalog) = catalog(StaticDirectory::default());
    fs::write(
        temp.path().join("home/gitconfig"),
        format!(
            "[url \"{}\"]\n\tinsteadOf = {url}\n",
            fixture.remote().join("missing").display()
        ),
    )
    .unwrap();
    let error = catalog.lookup(url, "local", None).unwrap_err();
    assert!(error.to_string().contains("git ls-remote"), "{error}");
    assert!(!format!("{error:?}").contains("fake-password"), "{error}");
    assert_eq!(
        catalog.marketplace_origins(),
        BTreeMap::from([(
            "https://example.test/team/private.git".into(),
            DirectoryOrigin::Url
        )])
    );
}

#[test]
fn marketplace_notes_are_drained_and_origins_survive() {
    let fixture = Fixture::new();
    fixture.commit_files(&[(
        MARKETPLACE,
        br#"{"name":"test","plugins":[{"name":"local","source":"./local"}]}"#,
        false,
    )]);
    fixture.publish();
    let src = source(&fixture, "market", None);
    let official = "claude-plugins-official";
    let (_temp, catalog) = catalog(directory(&[(official, &src)]));
    let parent = catalog.lookup(official, "local", None).unwrap();
    catalog.lookup(official, "local", None).unwrap();
    catalog
        .lookup(src.id.as_str(), "local", Some(&parent))
        .unwrap();
    assert_eq!(
        catalog.take_notes(),
        ["root table shadows the built-in `claude-plugins-official`"]
    );
    assert!(catalog.take_notes().is_empty());
    assert_eq!(
        catalog.marketplace_origins(),
        BTreeMap::from([
            (official.to_owned(), DirectoryOrigin::Root),
            (src.id.to_string(), DirectoryOrigin::ViaParent),
        ])
    );
}

#[test]
fn invalid_dependency_names_are_escaped_and_bounded() {
    let fixture = Fixture::new();
    let oversized = format!("{}SECRET-SUFFIX", "a".repeat(900 * 1024));
    let long_json = serde_json::json!({"dependencies": [oversized]}).to_string();
    let commit = fixture.commit_files(&[
        (
            &format!("json/{PLUGIN}"),
            br#"{"dependencies":["bad\u001b[31m"]}"#,
            false,
        ),
        (&format!("long/{PLUGIN}"), long_json.as_bytes(), false),
        (
            "toml/ks.toml",
            br#"[dependencies]
"bad\u001b[31m" = "*"
"#,
            false,
        ),
        (
            MARKETPLACE,
            br#"{"name":"test","plugins":[
            {"name":"market","source":"./market","dependencies":["bad\u001b[31m"]}
        ]}"#,
            false,
        ),
    ]);
    fixture.publish();
    let market = source(&fixture, "repo", None);
    let (_temp, catalog) = catalog(directory(&[("test", &market)]));
    for (src, expected) in [
        (
            source(&fixture, "repo", Some("json")),
            "bad\\u{1b}[31m".to_owned(),
        ),
        (
            source(&fixture, "repo", Some("toml")),
            "bad\\u{1b}[31m".to_owned(),
        ),
        (source(&fixture, "repo", Some("long")), "a".repeat(64)),
        (
            catalog.lookup("test", "market", None).unwrap(),
            "bad\\u{1b}[31m".to_owned(),
        ),
    ] {
        let error = catalog.dependencies(&src, &fixed(&commit)).unwrap_err();
        let message = error.to_string();
        candidate_error(error, "invalid dependency name");
        assert!(message.contains(&expected), "{message:.200}");
        assert!(!message.contains('\u{1b}'));
        assert!(!message.contains(&"a".repeat(65)));
        assert!(message.len() < 256);
    }
}

#[test]
fn caps_edges_before_resolving_dependencies() {
    let fixture = Fixture::new();
    let json = serde_json::json!({"dependencies": vec!["child"; 300]}).to_string();
    let commit = fixture.commit_files(&[(PLUGIN, json.as_bytes(), false)]);
    fixture.publish();
    let (_temp, catalog) = catalog(StaticDirectory::default());
    let error = catalog
        .dependencies(&source(&fixture, "repo", None), &fixed(&commit))
        .unwrap_err();
    candidate_error(error, "256 dependencies. Split the package");
}

#[test]
fn empty_dependency_values_and_non_regular_manifests_are_ignored() {
    let fixture = Fixture::new();
    fixture.add_symlink(&format!("link/{PLUGIN}"), b"missing");
    let commit = fixture.commit_files(&[
        (&format!("absent/{PLUGIN}"), b"{}", false),
        (
            &format!("null/{PLUGIN}"),
            br#"{"dependencies":null}"#,
            false,
        ),
        (&format!("empty/{PLUGIN}"), br#"{"dependencies":{}}"#, false),
        (&format!("dir/{PLUGIN}/child"), b"", false),
        (
            &format!("shape/{PLUGIN}"),
            br#"{"dependencies":["ok",false]}"#,
            false,
        ),
        ("bad-toml/ks.toml", b"[dependencies", false),
    ]);
    fixture.publish();
    let (_temp, catalog) = catalog(StaticDirectory::default());
    for dir in ["absent", "null", "empty", "dir", "link"] {
        assert!(
            catalog
                .dependencies(&source(&fixture, "repo", Some(dir)), &fixed(&commit))
                .unwrap()
                .is_empty(),
            "{dir}"
        );
    }
    let warnings = catalog.take_warnings();
    assert_eq!(warnings.len(), 2);
    for dir in ["dir", "link"] {
        assert!(
            warnings
                .iter()
                .any(|warning| warning.message.contains(&format!("{dir}/{PLUGIN}")))
        );
    }
    for (dir, expected) in [("shape", "dependencies[1]"), ("bad-toml", "ks.toml")] {
        let error = catalog
            .dependencies(&source(&fixture, "repo", Some(dir)), &fixed(&commit))
            .unwrap_err();
        candidate_error(error, expected);
    }
}

#[cfg(unix)]
#[test]
fn path_catalog_ignores_non_regular_manifests() {
    use crate::resolve::path_catalog::PathCatalog;
    let directory = tempfile::tempdir().unwrap();
    let pkg = directory.path().join("pkg");
    fs::create_dir_all(pkg.join(PLUGIN)).unwrap();
    fs::write(pkg.join("actual.toml"), "[dependencies]\nchild = '*'").unwrap();
    std::os::unix::fs::symlink("actual.toml", pkg.join("ks.toml")).unwrap();
    let path = PathCatalog::new(directory.path().to_owned());
    let (_temp, git) = catalog(StaticDirectory::default());
    let src = SourceRef {
        id: SourceId::path("pkg").unwrap(),
        fetch: None,
        marketplace_fetch: None,
        via_marketplace: None,
        registry: None,
    };
    assert!(path.dependencies(&src, &git).unwrap().is_empty());
    assert_eq!(git.take_warnings().len(), 2);
}
