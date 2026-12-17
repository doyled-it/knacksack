use std::{fs, path::Path};

use semver::Version;

use super::*;
use crate::{
    checksum::{Checksum, Domain, checksum, entries_from_dir},
    git::{GitEnv, testutil::Fixture},
    lock::{Approval, ApprovalKind, DepRef, LockedPackage},
    manifest::{self, Agent},
    registry::PackageFile,
    resolve::{
        registry::{NoRegistry, RegistryProvider},
        registry_catalog::tests as registry_tests,
    },
    source::SourceId,
};

const ONE: &str = "https://example.test/team/one";
const TWO: &str = "https://example.test/team/two";
const MARKET: &str = "https://example.test/team/market";

struct ShortRegistry {
    files: Vec<PackageFile>,
    now: crate::registry::Timestamp,
}

impl RegistryProvider for ShortRegistry {
    fn package(
        &self,
        key: &crate::registry::PackageKey,
    ) -> Result<Option<PackageFile>, super::super::registry::RegistryProviderError> {
        Ok(self.files.iter().find(|file| &file.key == key).cloned())
    }

    fn short_name(
        &self,
        name: &str,
    ) -> Result<
        Option<super::super::registry::ShortName>,
        super::super::registry::RegistryProviderError,
    > {
        Ok(Some(super::super::registry::ShortName {
            candidates: self
                .files
                .iter()
                .filter(|file| file.key.name == name)
                .map(|file| file.key.clone())
                .collect(),
            effective_now: self.now,
            cooling_days: 7,
        }))
    }
}

#[test]
fn short_names_fail_closed_on_marketplace_collisions_and_lookup_failures() {
    let builtin = "https://github.com/anthropics/claude-plugins-official";
    let listing = Fixture::new();
    listing.commit_files(&[
        (
            ".claude-plugin/marketplace.json",
            br#"{"name":"official","plugins":[{"name":"alpha","source":"./plugin"}]}"#,
            false,
        ),
        ("plugin/SKILL.md", b"fixture", false),
    ]);
    listing.publish();
    let manifest = manifest::parse("[dependencies]\nalpha = '^1'").unwrap();
    let provider = || {
        Box::new(ShortRegistry {
            files: vec![registry_tests::fixture(false, false)],
            now: "2024-03-10T00:00:00Z".parse().unwrap(),
        })
    };
    let project = Project::new(&[(builtin, listing.remote())]);
    let collision = project
        .resolve(&manifest, None, Mode::PreferLocked, provider(), 1)
        .unwrap_err();
    let diagnostic = Diagnostic::from(collision);
    assert!(
        diagnostic
            .causes
            .join(" ")
            .contains("more than one candidate")
    );
    assert!(
        diagnostic
            .causes
            .join(" ")
            .contains("claude-plugins-official")
    );
    let offline = Project::new(&[]);
    let missing = offline
        .resolve(&manifest, None, Mode::PreferLocked, provider(), 1)
        .unwrap_err();
    let diagnostic = Diagnostic::from(missing);
    assert!(diagnostic.headline.contains("could not check marketplace"));
    assert!(diagnostic.headline.contains("claude-plugins-official"));
}

#[test]
fn fetched_git_dependencies_do_not_use_registry_name_resolution() {
    struct UnexpectedRegistry;
    impl RegistryProvider for UnexpectedRegistry {
        fn short_name(
            &self,
            _name: &str,
        ) -> Result<
            Option<super::super::registry::ShortName>,
            super::super::registry::RegistryProviderError,
        > {
            panic!("short-name lookup is for root dependencies")
        }
        fn package(
            &self,
            _key: &crate::registry::PackageKey,
        ) -> Result<Option<PackageFile>, super::super::registry::RegistryProviderError> {
            panic!("registry lookup is for root dependencies")
        }
    }
    for dependency in ["'^1'", "{ registry = 'team/alpha' }"] {
        let repo = Fixture::new();
        repo.commit_files(&[(
            "ks.toml",
            format!("[dependencies]\nalpha = {dependency}\n").as_bytes(),
            false,
        )]);
        repo.publish();
        let project = Project::new(&[(ONE, repo.remote())]);
        let manifest =
            manifest::parse(&format!("[dependencies]\none = {{git = '{ONE}'}}")).unwrap();
        let error = project
            .resolve(
                &manifest,
                None,
                Mode::PreferLocked,
                Box::new(UnexpectedRegistry),
                1,
            )
            .unwrap_err();
        let diagnostic = Diagnostic::from(error);
        assert!(
            diagnostic.causes.join(" ").contains("dependency alpha"),
            "{:?}",
            diagnostic.causes
        );
    }
}

#[test]
fn root_registry_short_names_check_all_marketplaces_and_report_the_choice() {
    let builtin = "https://github.com/anthropics/claude-plugins-official";
    let url = "https://github.com/team/repo";
    let repo = Fixture::new();
    let commit = repo.commit_files(&[(
        "plugin/ks.toml",
        b"[package]\nname = 'alpha'\nversion = '1.0.0'\n",
        false,
    )]);
    repo.tag("v1.0.0", false);
    repo.publish();
    let listing = Fixture::new();
    listing.commit_files(&[(
        ".claude-plugin/marketplace.json",
        br#"{"name":"official","plugins":[]}"#,
        false,
    )]);
    listing.publish();
    let project = Project::new(&[
        (url, repo.remote()),
        (builtin, listing.remote()),
        (MARKET, listing.remote()),
    ]);
    let manifest = manifest::parse(&format!(
        "[dependencies]\nalpha = '^1'\n[marketplaces]\ntools = '{MARKET}'"
    ))
    .unwrap();
    let mut file = registry_tests::fixture(false, false);
    let state = file.versions.get_mut(&Version::new(1, 0, 0)).unwrap();
    state.record.commit = commit.to_string();
    state.record.checksum = tree(&repo.work().join("plugin"));
    state.record.executables.clear();
    let now = "2024-03-10T00:00:00Z".parse().unwrap();
    let old = Box::new(ShortRegistry {
        files: vec![file.clone()],
        now,
    });
    let output = project
        .resolve(&manifest, None, Mode::PreferLocked, old, 1)
        .unwrap();
    assert_eq!(
        output.lock.packages[0].via.as_deref(),
        Some("registry:team/alpha")
    );
    let note = &output.short_names[0];
    assert_eq!(note.name, "alpha");
    assert_eq!(note.package.to_string(), "team/alpha");
    assert_eq!(note.first_published.to_string(), "2024-02-29T00:00:00Z");
    assert_eq!(note.marketplaces_checked, 2);
    assert!(
        output
            .notes
            .iter()
            .any(|note| note.contains("only candidate across the registry and 2 marketplaces"))
    );
    assert!(
        project
            .run(&manifest, Some(&output.lock), Mode::PreferLocked)
            .unwrap()
            .unchanged
    );
    let cooling = Box::new(ShortRegistry {
        files: vec![file.clone()],
        now: "2024-03-01T00:00:00Z".parse().unwrap(),
    });
    let diagnostic = Diagnostic::from(
        project
            .resolve(&manifest, None, Mode::PreferLocked, cooling, 1)
            .unwrap_err(),
    );
    assert!(diagnostic.causes.join(" ").contains("cooling"));

    let mut competitor = file.clone();
    competitor.key = "second/alpha".parse().unwrap();
    for delisted in [false, true] {
        competitor.delisted = delisted;
        let provider = Box::new(ShortRegistry {
            files: vec![file.clone(), competitor.clone()],
            now,
        });
        let diagnostic = Diagnostic::from(
            project
                .resolve(&manifest, None, Mode::PreferLocked, provider, 1)
                .unwrap_err(),
        );
        assert!(diagnostic.causes.join(" ").contains("second/alpha"));
        assert!(diagnostic.causes.join(" ").contains("team/alpha"));
    }
    let pins =
        manifest::parse("[dependencies]\nalpha = { registry = 'team/alpha', version = '^1' }")
            .unwrap();
    let provider = Box::new(ShortRegistry {
        files: vec![file.clone(), competitor],
        now: "2024-03-01T00:00:00Z".parse().unwrap(),
    });
    let output = project
        .resolve(&pins, None, Mode::PreferLocked, provider, 1)
        .unwrap();
    assert!(
        output
            .warnings
            .iter()
            .all(|warning| !matches!(warning, Warning::Delisted { .. }))
    );
    assert!(output.short_names.is_empty());
    assert_eq!(
        output.lock.packages[0].via.as_deref(),
        Some("registry:team/alpha")
    );
    assert!(lock_satisfies(&pins, &output.lock));
    let other =
        manifest::parse("[dependencies]\nalpha = { registry = 'second/alpha', version = '^1' }")
            .unwrap();
    assert!(!lock_satisfies(&other, &output.lock));

    // A delisted package still resolves by its full name, with a warning, and
    // never through a short name.
    let mut gone = file;
    gone.delisted = true;
    let provider = || {
        Box::new(ShortRegistry {
            files: vec![gone.clone()],
            now,
        })
    };
    let output = project
        .resolve(&pins, None, Mode::PreferLocked, provider(), 1)
        .unwrap();
    assert!(output.warnings.iter().any(
        |warning| matches!(warning, Warning::Delisted { key } if key.to_string() == "team/alpha")
    ));
    let diagnostic = Diagnostic::from(
        project
            .resolve(&manifest, None, Mode::PreferLocked, provider(), 1)
            .unwrap_err(),
    );
    assert!(diagnostic.causes.join(" ").contains("delisted"));
}

#[test]
fn a_declared_url_without_a_lock_record_is_resolved() {
    use crate::https_marketplace::{
        Fetched, HttpsError, HttpsMarketplaceReader, MarketplaceUrl, Origin,
    };

    struct Listing;
    impl HttpsMarketplaceReader for Listing {
        fn read(
            &self,
            url: &MarketplaceUrl,
            expected: Option<&str>,
        ) -> Result<Fetched, HttpsError> {
            assert!(expected.is_none());
            Ok(Fetched {
                key: url.key().to_owned(),
                bytes: br#"{"name":"web","plugins":[]}"#.to_vec(),
                sha256: format!("sha256:{}", "a".repeat(64)),
                origin: Origin::Network,
            })
        }
    }

    let project = Project::new(&[]);
    let dir = project.dir();
    let cache = project.temp.path().join("cache");
    let manifest = manifest::parse(
        "[marketplaces]\nweb = { url = 'https://example.test/catalog.json' }\n[dependencies]\n",
    )
    .unwrap();
    let catalog = CompositeCatalog {
        git: GitCatalog::new(
            cache.clone(),
            project.git.clone(),
            Box::new(StaticDirectory::from(&manifest.marketplaces)),
            Box::new(Listing),
        ),
        path: PathCatalog::new(dir.clone()),
        registry: RegistryCatalog::new(Box::new(NoRegistry), Default::default()),
    };
    let existing = Lock::new(vec![]);
    let output = resolve_and_lock(
        &LockInput {
            manifest: &manifest,
            manifest_dir: &dir,
            existing: Some(&existing),
            mode: Mode::PreferLocked,
        },
        &catalog,
        &cache,
        &project.store,
        &FetchOptions::default(),
    )
    .unwrap();
    assert!(!output.unchanged);
    assert_eq!(
        output.lock.marketplaces[0].url,
        "https://example.test/catalog.json"
    );
    assert_eq!(
        output.notes,
        [format!(
            "Fetched marketplace https://example.test/catalog.json sha256:{}, 0 plugins",
            "a".repeat(64)
        )]
    );
}

#[cfg(unix)]
#[test]
fn changing_a_url_marketplace_requires_an_unlocked_resolution() {
    use crate::https_marketplace::{
        HttpsError, MarketplaceUrl, Reader, Response, Transport, prime_cache,
    };
    use sha2::{Digest, Sha256};

    struct NetworkBody(std::cell::Cell<Option<&'static [u8]>>);
    impl Transport for NetworkBody {
        fn get(&self, _: &MarketplaceUrl, _: Option<&str>) -> Result<Response, HttpsError> {
            Ok(Response::Body {
                bytes: self
                    .0
                    .take()
                    .expect("unexpected marketplace download")
                    .to_vec(),
                etag: None,
            })
        }
    }

    const WEB: &str = "https://example.test/catalog.json";
    const BEFORE: &[u8] = br#"{"name":"web","plugins":[
        {"name":"tool","source":{"source":"url","url":"https://example.test/team/one"}},
        {"name":"gone","source":{"source":"url","url":"https://example.test/team/gone"}},
        {"name":"moved","source":{"source":"url","url":"https://example.test/team/old"}}
    ]}"#;
    const AFTER: &[u8] = br#"{"name":"web","plugins":[
        {"name":"tool","source":{"source":"url","url":"https://example.test/team/one"}},
        {"name":"extra","source":{"source":"url","url":"https://example.test/team/extra"}},
        {"name":"moved","source":{"source":"url","url":"https://example.test/team/new"}}
    ]}"#;
    const OTHER: &[u8] = br#"{"name":"web","plugins":[]}"#;

    let repository = Fixture::new();
    repository.commit_index();
    repository.publish();
    let project = Project::new(&[(ONE, repository.remote())]);
    let dir = project.dir();
    let cache = project.temp.path().join("cache");
    let manifest = manifest::parse(&format!(
        "[marketplaces]\nweb = {{ url = '{WEB}' }}\n[dependencies]\ntool = {{ marketplace = 'web' }}\n",
    ))
    .unwrap();
    let run = |existing: Option<&Lock>, mode, body| {
        let catalog = CompositeCatalog {
            git: GitCatalog::new(
                cache.clone(),
                project.git.clone(),
                Box::new(StaticDirectory::from(&manifest.marketplaces)),
                Box::new(Reader::new(
                    cache.clone(),
                    NetworkBody(std::cell::Cell::new(body)),
                )),
            )
            .with_marketplace_checksums(marketplace_checksums(existing)),
            path: PathCatalog::new(dir.clone()),
            registry: RegistryCatalog::new(Box::new(NoRegistry), Default::default()),
        };
        resolve_and_lock(
            &LockInput {
                manifest: &manifest,
                manifest_dir: &dir,
                existing,
                mode,
            },
            &catalog,
            &cache,
            &project.store,
            &FetchOptions {
                git: project.git.clone(),
                ..FetchOptions::default()
            },
        )
    };

    let initial = run(None, Mode::PreferLocked, Some(BEFORE)).unwrap();
    let old_record = &initial.lock.marketplaces[0];
    assert_eq!(old_record.url, WEB);
    assert_eq!(
        old_record.checksum.to_string(),
        format!("sha256:{:x}", Sha256::digest(BEFORE))
    );
    assert_eq!(initial.marketplaces[0].plugins, 3);
    assert!(initial.notes[0].contains("Fetched marketplace https://example.test/catalog.json"));
    assert!(
        run(Some(&initial.lock), Mode::CheckLocked, None)
            .unwrap()
            .unchanged
    );
    let url = MarketplaceUrl::parse(WEB).unwrap();
    prime_cache(&cache, &url, OTHER).unwrap();
    let cached = cache
        .join("marketplaces/v1")
        .join(url.cache_name())
        .join("manifest.json");
    let error = run(Some(&initial.lock), Mode::CheckLocked, Some(AFTER)).unwrap_err();
    let diagnostic = Diagnostic::from(error);
    assert_eq!(diagnostic.code, ExitCode::LockedWouldChange);
    assert!(
        diagnostic
            .causes
            .iter()
            .any(|line| line.contains("added marketplace plugin \"extra\""))
    );
    assert!(
        diagnostic
            .causes
            .iter()
            .any(|line| line.contains("removed marketplace plugin \"gone\""))
    );
    assert!(
        diagnostic
            .causes
            .iter()
            .any(|line| line.contains("changed source for marketplace plugin \"moved\""))
    );
    assert_eq!(fs::read(&cached).unwrap(), OTHER);

    let accepted = run(Some(&initial.lock), Mode::PreferLocked, Some(AFTER)).unwrap();
    assert!(!accepted.unchanged);
    assert_eq!(accepted.lock.packages, initial.lock.packages);
    assert_eq!(accepted.marketplace_changes.len(), 1);
    assert_eq!(
        accepted.marketplace_changes[0]
            .diff
            .as_ref()
            .unwrap()
            .removed[0]
            .name,
        "gone"
    );
    assert!(
        accepted
            .notes
            .iter()
            .any(|line| line.contains("removed marketplace plugin \"gone\""))
    );
    assert_eq!(
        accepted.lock.marketplaces[0].checksum.to_string(),
        format!("sha256:{:x}", Sha256::digest(AFTER))
    );
    assert_eq!(fs::read(&cached).unwrap(), AFTER);
    assert!(
        run(Some(&accepted.lock), Mode::CheckLocked, None)
            .unwrap()
            .unchanged
    );
}

struct Project {
    temp: tempfile::TempDir,
    git: Git,
    store: Store,
}

impl Project {
    fn new(repos: &[(&str, &Path)]) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        fs::create_dir(&home).unwrap();
        fs::create_dir(temp.path().join("project")).unwrap();
        let config = home.join("gitconfig");
        // The Git runner permits SSH for manifest URLs. Route it to local
        // upload-pack processes, with a catch-all that never opens a socket.
        let mut text = String::from(
            "[ssh]\nvariant = simple\n[url \"ssh://blocked/\"]\ninsteadOf = https://\n",
        );
        let mut ssh = String::from("serve() { case \"$1\" in ");
        for (index, (url, path)) in repos.iter().enumerate() {
            let path = path
                .to_string_lossy()
                .replace('\\', "/")
                .replace('\'', "'\\''");
            ssh.push_str(&format!(
                "fixture{index}) exec git upload-pack '{path}' ;; "
            ));
            text.push_str(&format!(
                "[url \"ssh://fixture{index}/repo\"]\ninsteadOf = {url}\n"
            ));
        }
        ssh.push_str("*) echo 'repository fixture not found' >&2; exit 1 ;; esac; }; serve");
        let ssh = ssh.replace('\\', "\\\\").replace('"', r#"\""#);
        text.push_str(&format!("[core]\nsshCommand = \"{ssh}\"\n"));
        fs::write(&config, text).unwrap();
        let git = Git::default().with_env(GitEnv::isolated(home, config));
        let store = Store::open(temp.path().join("cache")).unwrap();
        Self { temp, git, store }
    }

    fn dir(&self) -> std::path::PathBuf {
        self.temp.path().join("project")
    }

    fn run(
        &self,
        manifest: &Manifest,
        existing: Option<&Lock>,
        mode: Mode,
    ) -> Result<LockOutput, LockError> {
        self.resolve(manifest, existing, mode, Box::new(NoRegistry), 1)
    }

    fn resolve(
        &self,
        manifest: &Manifest,
        existing: Option<&Lock>,
        mode: Mode,
        provider: Box<dyn RegistryProvider>,
        jobs: usize,
    ) -> Result<LockOutput, LockError> {
        let dir = self.dir();
        let cache = self.temp.path().join("cache");
        let catalog = catalog_for(manifest, &cache, self.git.clone(), &dir, provider, existing);
        resolve_and_lock(
            &LockInput {
                manifest,
                manifest_dir: &dir,
                existing,
                mode,
            },
            &catalog,
            &cache,
            &self.store,
            &FetchOptions {
                jobs,
                git: self.git.clone(),
                ..FetchOptions::default()
            },
        )
    }
}

fn tree(path: &Path) -> Checksum {
    checksum(Domain::Tree, &entries_from_dir(path).unwrap()).unwrap()
}

fn package<'a>(lock: &'a Lock, name: &str) -> &'a LockedPackage {
    lock.packages.iter().find(|pkg| pkg.name == name).unwrap()
}

fn tagged(repo: &Fixture, tag: &str) -> String {
    let commit = repo.commit_files(&[("data", tag.as_bytes(), false)]);
    repo.tag(tag, false);
    repo.publish();
    commit.to_string()
}

#[test]
fn git_tagged_lock_is_deterministic_and_round_trips() {
    let one = Fixture::new();
    let two = Fixture::new();
    tagged(&one, "v1.0.0");
    let newest = tagged(&one, "v1.3.0");
    tagged(&one, "v2.0.0");
    tagged(&two, "v1.0.0");
    let project = Project::new(&[(ONE, one.remote()), (TWO, two.remote())]);
    let manifest = manifest::parse(&format!(
        "[dependencies]\none = {{git = \"{ONE}\", version = \"^1\"}}\ntwo = {{git = \"{TWO}\"}}"
    ))
    .unwrap();
    let first = project.run(&manifest, None, Mode::Fresh).unwrap();
    let parallel = Project::new(&[(ONE, one.remote()), (TWO, two.remote())]);
    let second = parallel
        .resolve(&manifest, None, Mode::Fresh, Box::new(NoRegistry), 4)
        .unwrap();
    let pkg = package(&first.lock, "one");
    assert_eq!(pkg.version, Some(Version::new(1, 3, 0)));
    assert_eq!(pkg.commit.as_deref(), Some(newest.as_str()));
    assert_eq!(pkg.checksum, tree(&project.store.tree_path(&pkg.checksum)));
    let bytes = first.lock.write().unwrap();
    assert_eq!(bytes, second.lock.write().unwrap());
    assert_eq!(bytes, Lock::parse(&bytes).unwrap().write().unwrap());
}

#[test]
fn catalog_warnings_are_returned_as_notes() {
    let repo = Fixture::new();
    tagged(&repo, "v1.0.0");
    repo.tag("1.0.0", false);
    repo.publish();
    let project = Project::new(&[(ONE, repo.remote())]);
    let manifest = manifest::parse(&format!("[dependencies]\none = {{git = \"{ONE}\"}}")).unwrap();
    let output = project.run(&manifest, None, Mode::Fresh).unwrap();
    assert!(output.warnings.is_empty());
    assert!(
        output
            .notes
            .iter()
            .any(|note| note.contains("ignored duplicate tag"))
    );
}

#[test]
fn fixed_default_and_revision_omit_the_version() {
    let repo = Fixture::new();
    let old = repo.commit_files(&[("data", b"old", false)]).to_string();
    let newest = repo.commit_files(&[("data", b"new", false)]).to_string();
    repo.publish();
    let project = Project::new(&[(ONE, repo.remote())]);
    for (pin, expected) in [(String::new(), newest), (format!(", rev = \"{old}\""), old)] {
        let manifest =
            manifest::parse(&format!("[dependencies]\none = {{git = \"{ONE}\"{pin}}}")).unwrap();
        let output = project.run(&manifest, None, Mode::PreferLocked).unwrap();
        let pkg = package(&output.lock, "one");
        assert_eq!(pkg.version, None);
        assert_eq!(pkg.commit.as_ref(), Some(&expected));
    }
}

#[test]
fn marketplace_local_and_remote_sources_deduplicate() {
    let listing = Fixture::new();
    let second = Fixture::new();
    let remote = Fixture::new();
    let remote_commit = remote.commit_files(&[("data", b"remote", false)]);
    remote.publish();
    let local_commit = listing.commit_files(&[
        (".claude-plugin/marketplace.json", br#"{"name":"market","plugins":[{"name":"local","source":"./plugins/local"},{"name":"one","source":{"source":"url","url":"https://example.test/team/one"}}]}"#, false),
        ("plugins/local/data", b"local", false),
    ]);
    second.commit_files(&[
        (".claude-plugin/marketplace.json", br#"{"name":"second","plugins":[{"name":"alias","source":{"source":"url","url":"https://example.test/team/one"}}]}"#, false),
    ]);
    listing.publish();
    second.publish();
    let project = Project::new(&[
        (MARKET, listing.remote()),
        (TWO, second.remote()),
        (ONE, remote.remote()),
    ]);
    let manifest = manifest::parse(&format!(
        r#"
[marketplaces]
first = "{MARKET}"
second = "{TWO}"
[dependencies]
local = {{ marketplace = "first" }}
one = {{ marketplace = "first" }}
alias = {{ marketplace = "second" }}
"#
    ))
    .unwrap();
    let output = project.run(&manifest, None, Mode::PreferLocked).unwrap();
    assert_eq!(output.lock.packages.len(), 2);
    assert_eq!(
        package(&output.lock, "local").source,
        SourceId::parse_git(MARKET, Some("plugins/local")).unwrap()
    );
    assert_eq!(
        package(&output.lock, "local").commit.as_deref(),
        Some(local_commit.as_str())
    );
    assert_eq!(
        package(&output.lock, "alias").commit.as_deref(),
        Some(remote_commit.as_str())
    );
}

#[test]
fn path_checksums_refresh_offline_and_drop_stale_approval() {
    let project = Project::new(&[]);
    let path = project.dir().join("pkg");
    fs::create_dir(&path).unwrap();
    fs::write(path.join("data"), b"original").unwrap();
    let manifest =
        manifest::parse("[dependencies]\nlocal = {path = \"./pkg\", without = [\"hooks\"]}")
            .unwrap();
    let mut first = project
        .run(&manifest, None, Mode::PreferLocked)
        .unwrap()
        .lock;
    let pkg = &mut first.packages[0];
    assert!(pkg.commit.is_none());
    assert!(pkg.version.is_none());
    assert_eq!(pkg.checksum, tree(&path));
    assert_eq!(pkg.without, ["hooks"]);
    assert!(!project.store.contains(&pkg.checksum));
    pkg.approvals.push(Approval {
        kind: ApprovalKind::Hook,
        id: "setup".into(),
        digest: pkg.checksum.clone(),
        powers: pkg.checksum.clone(),
    });
    pkg.agent_trust.insert(
        Agent::Claude.as_str().into(),
        [("approved".into(), "yes".into())].into(),
    );
    let again = project
        .run(&manifest, Some(&first), Mode::PreferLocked)
        .unwrap();
    assert!(again.unchanged);
    assert_eq!(again.lock, first);
    fs::write(path.join("data"), b"updated").unwrap();
    let refreshed = project
        .run(&manifest, Some(&first), Mode::PreferLocked)
        .unwrap();
    assert!(!refreshed.unchanged);
    let pkg = &refreshed.lock.packages[0];
    assert_eq!(pkg.checksum, tree(&path));
    assert!(pkg.approvals.is_empty());
    assert!(pkg.agent_trust.is_empty());
}

fn approval_upgrade(edit: &str, without: &[&str], expected: &[&str]) {
    use crate::executable::{EntryFiles, executable_parts};

    let source = "https://example.org/team/demo";
    let repo = Fixture::new();
    let hooks = br#"{"hooks":{"SessionStart":[{"hooks":[{"command":"original"}]}]}}"#;
    let changed_hook = br#"{"hooks":{"SessionStart":[{"hooks":[{"command":"changed"}]}]}}"#;
    let mcp = br#"{"server":{"command":"serve"}}"#;
    repo.commit_files(&[
        ("hooks/hooks.json", hooks, false),
        (".mcp.json", mcp, false),
        ("skills/demo/SKILL.md", b"original", false),
        ("helper.py", b"original", false),
    ]);
    repo.tag("v1.0.0", false);
    repo.publish();
    let project = Project::new(&[(source, repo.remote())]);
    let manifest =
        manifest::parse(&format!("[dependencies]\ndemo = {{git = '{source}'}}")).unwrap();
    let mut old = project
        .run(&manifest, None, Mode::PreferLocked)
        .unwrap()
        .lock;
    let package = &mut old.packages[0];
    let entries = entries_from_dir(&project.store.tree_path(&package.checksum)).unwrap();
    package.approvals = executable_parts(&entries, &EntryFiles::new(&entries))
        .unwrap()
        .parts
        .into_iter()
        .map(|part| Approval {
            kind: part.kind.into(),
            id: part.id,
            digest: Checksum::from_digest(part.digest),
            powers: crate::lock::powers_digest(&manifest::Powers::default()),
        })
        .collect();

    let (path, bytes): (&str, &[u8]) = match edit {
        "skill" => ("skills/demo/SKILL.md", b"updated"),
        "hook" => ("hooks/hooks.json", changed_hook),
        "code" => ("helper.py", b"updated"),
        "mcp" => (".mcp.json", br#"{"server":{"command":"changed"}}"#),
        "powers" => (
            "ks.toml",
            b"[hooks.\"hooks/hooks.json:session_start:0:0\"]\nenv = ['HOME']\n",
        ),
        _ => unreachable!(),
    };
    repo.commit_files(&[(path, bytes, false)]);
    repo.tag("v1.1.0", false);
    repo.publish();
    let mut manifest = manifest;
    let manifest::Dependency::Table(spec) = manifest.dependencies.get_mut("demo").unwrap() else {
        panic!("expected dependency options");
    };
    spec.without = without.iter().map(|entry| (*entry).to_owned()).collect();
    let updated = project
        .run(&manifest, Some(&old), Mode::Upgrade(UpgradeSpec::All))
        .unwrap()
        .lock;
    assert_eq!(updated.packages[0].version, Some(Version::new(1, 1, 0)));
    assert_eq!(
        updated.packages[0].approvals,
        old.packages[0]
            .approvals
            .iter()
            .filter(|approval| expected.contains(&approval.id.as_str()))
            .cloned()
            .collect::<Vec<_>>()
    );
    let checked = project
        .run(&manifest, Some(&updated), Mode::CheckLocked)
        .unwrap();
    assert!(checked.unchanged);
    assert_eq!(checked.lock.write().unwrap(), updated.write().unwrap());
}

#[test]
fn approval_carry_over_survives_a_skill_edit_and_locked_recheck() {
    approval_upgrade(
        "skill",
        &[],
        &["hooks/hooks.json:session_start:0:0", "server"],
    );
}

#[test]
fn approval_carry_over_keeps_only_the_part_with_the_same_definition() {
    approval_upgrade("hook", &[], &["server"]);
}

#[test]
fn approval_carry_over_drops_every_part_when_shared_code_changes() {
    approval_upgrade("code", &[], &[]);
}

#[test]
fn approval_carry_over_drops_hooks_excluded_by_without_on_a_skill_only_update() {
    approval_upgrade("skill", &["hooks"], &["server"]);
}

#[test]
fn approval_carry_over_drops_only_the_named_mcp_exclusion() {
    approval_upgrade(
        "skill",
        &["mcp:server"],
        &["hooks/hooks.json:session_start:0:0"],
    );
}

#[test]
fn approval_carry_over_drops_only_the_edited_mcp_server() {
    approval_upgrade("mcp", &[], &["hooks/hooks.json:session_start:0:0"]);
}

#[test]
fn approval_carry_over_drops_only_the_part_whose_powers_changed() {
    approval_upgrade("powers", &[], &["server"]);
}

#[test]
fn approval_carry_over_requires_the_same_source_even_for_identical_trees() {
    use crate::executable::{EntryFiles, executable_parts};
    let project = Project::new(&[]);
    let file = br#"{"demo":{"command":"serve"}}"#;
    for dir in ["original", "replacement"] {
        let dir = project.dir().join(dir);
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join(".mcp.json"), file).unwrap();
    }
    let before = manifest::parse("[dependencies]\ndemo = {path = 'original'}").unwrap();
    let after = manifest::parse("[dependencies]\ndemo = {path = 'replacement'}").unwrap();
    let mut old = project.run(&before, None, Mode::PreferLocked).unwrap().lock;
    let entries = entries_from_dir(&project.dir().join("original")).unwrap();
    let parts = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
    old.packages[0].approvals = vec![Approval::for_part(&parts.parts[0], &Default::default()).0];

    let new = project
        .run(&after, Some(&old), Mode::PreferLocked)
        .unwrap()
        .lock;
    assert_eq!(old.packages[0].name, new.packages[0].name);
    assert_eq!(old.packages[0].checksum, new.packages[0].checksum);
    assert_ne!(old.packages[0].source, new.packages[0].source);
    assert!(new.packages[0].approvals.is_empty());
}

#[test]
fn lexical_path_escape_is_rejected() {
    let project = Project::new(&[]);
    let mut manifest = manifest::parse("[dependencies]\nlocal = {path = \"./pkg\"}").unwrap();
    let manifest::Dependency::Table(spec) = manifest.dependencies.get_mut("local").unwrap() else {
        panic!()
    };
    spec.path = Some("../outside".into());
    let error = project.run(&manifest, None, Mode::Fresh).unwrap_err();
    assert!(matches!(error, LockError::Root(_)));
    let diagnostic = Diagnostic::from(error);
    assert_eq!(diagnostic.headline, "`local` has an invalid path source");
    assert_eq!(
        diagnostic.causes,
        ["the dependency path must be relative and use `/` with no `..` segments"]
    );
    assert_eq!(
        diagnostic.help,
        ["set `path` to a directory inside the manifest directory"]
    );
}

#[cfg(unix)]
#[test]
fn symlinked_path_root_cannot_escape_on_fast_path() {
    let project = Project::new(&[]);
    let path = project.dir().join("pkg");
    fs::create_dir(&path).unwrap();
    let manifest = manifest::parse("[dependencies]\nlocal = {path = \"./pkg\"}").unwrap();
    let existing = project.run(&manifest, None, Mode::Fresh).unwrap().lock;
    let outside = project.temp.path().join("outside");
    fs::rename(&path, &outside).unwrap();
    std::os::unix::fs::symlink(outside, path).unwrap();
    let diagnostic = Diagnostic::from(
        project
            .run(&manifest, Some(&existing), Mode::PreferLocked)
            .unwrap_err(),
    );
    assert!(
        diagnostic
            .causes
            .iter()
            .any(|cause| cause.contains("escape"))
    );
}

#[test]
fn transitive_references_receive_the_union_of_requesting_agents() {
    let repo = Fixture::new();
    repo.commit_files(&[("data", b"leaf", false)]);
    repo.publish();
    let project = Project::new(&[(ONE, repo.remote())]);
    for parent in ["alpha", "zeta"] {
        let path = project.dir().join(parent);
        fs::create_dir(&path).unwrap();
        let child = if parent == "alpha" { "widget" } else { "tool" };
        fs::write(
            path.join("ks.toml"),
            format!("[dependencies]\n{child} = {{git = \"{ONE}\"}}"),
        )
        .unwrap();
    }
    let manifest = manifest::parse(&format!(
        r#"
agents = ["{}"]
[dependencies]
alpha = {{path = "./alpha"}}
zeta = {{path = "./zeta", agents = ["{}"]}}
"#,
        Agent::Claude.as_str(),
        Agent::Codex.as_str()
    ))
    .unwrap();
    let output = project.run(&manifest, None, Mode::Fresh).unwrap();
    let leaf = package(&output.lock, "tool");
    assert_eq!(leaf.agents, [Agent::Claude, Agent::Codex]);
    assert_eq!(
        package(&output.lock, "alpha").dependencies,
        [DepRef {
            name: "widget".into(),
            source: leaf.source.clone()
        }]
    );
    assert!(lock_satisfies(&manifest, &output.lock));
}

#[test]
fn satisfied_lock_never_opens_the_catalog_or_fetch_cache() {
    let repo = Fixture::new();
    tagged(&repo, "v1.0.0");
    let first = Project::new(&[(ONE, repo.remote())]);
    let manifest = manifest::parse(&format!("[dependencies]\none = {{git = \"{ONE}\"}}")).unwrap();
    let lock = first.run(&manifest, None, Mode::PreferLocked).unwrap().lock;
    let mut offline = Project::new(&[]);
    offline.git = offline.git.with_timeout(std::time::Duration::ZERO);
    let output = offline
        .run(&manifest, Some(&lock), Mode::PreferLocked)
        .unwrap();
    assert_eq!(output.lock, lock);
    assert!(output.unchanged);
    assert!(!offline.temp.path().join("cache").exists());
}

#[test]
fn upgrades_select_only_requested_sources_and_fresh_discards_preferences() {
    let one = Fixture::new();
    let two = Fixture::new();
    tagged(&one, "v1.0.0");
    tagged(&two, "v1.0.0");
    let project = Project::new(&[(ONE, one.remote()), (TWO, two.remote())]);
    let manifest = manifest::parse(&format!(
        "[dependencies]\none = {{git = \"{ONE}\"}}\ntwo = {{git = \"{TWO}\"}}"
    ))
    .unwrap();
    let old = project
        .run(&manifest, None, Mode::PreferLocked)
        .unwrap()
        .lock;
    tagged(&one, "v2.0.0");
    tagged(&two, "v2.0.0");
    let named = project
        .run(
            &manifest,
            Some(&old),
            Mode::Upgrade(UpgradeSpec::Names(vec!["one".into()])),
        )
        .unwrap()
        .lock;
    assert_eq!(package(&named, "one").version, Some(Version::new(2, 0, 0)));
    assert_eq!(package(&named, "two").version, Some(Version::new(1, 0, 0)));
    let all = project
        .run(&manifest, Some(&old), Mode::Upgrade(UpgradeSpec::All))
        .unwrap()
        .lock;
    let fresh = project
        .run(&manifest, Some(&old), Mode::Fresh)
        .unwrap()
        .lock;
    assert_eq!(package(&all, "two").version, Some(Version::new(2, 0, 0)));
    assert_eq!(all, fresh);
    let err = project
        .run(
            &manifest,
            Some(&old),
            Mode::Upgrade(UpgradeSpec::Names(vec!["missing".into()])),
        )
        .unwrap_err();
    assert!(matches!(err, LockError::Root(_)));
    assert!(Diagnostic::from(err).headline.contains("missing"));
}

#[test]
fn moved_tag_warns_and_retains_the_commit_when_resolution_is_needed() {
    let repo = Fixture::new();
    let locked = tagged(&repo, "v1.0.0");
    let project = Project::new(&[(ONE, repo.remote())]);
    let manifest = manifest::parse(&format!("[dependencies]\none = {{git = \"{ONE}\"}}")).unwrap();
    let old = project.run(&manifest, None, Mode::Fresh).unwrap().lock;
    repo.commit_files(&[("data", b"moved", false)]);
    repo.tag("v1.0.0", false);
    repo.publish();
    let changed = manifest::parse(&format!(
        "[dependencies]\none = {{git = \"{ONE}\", without = [\"hooks\"]}}"
    ))
    .unwrap();
    let output = project
        .run(&changed, Some(&old), Mode::PreferLocked)
        .unwrap();
    assert_eq!(
        package(&output.lock, "one").commit.as_deref(),
        Some(locked.as_str())
    );
    assert!(matches!(
        output.warnings.as_slice(),
        [Warning::TagMoved { .. }]
    ));
}

#[test]
fn unreachable_repository_surfaces_the_solver_diagnostic() {
    let project = Project::new(&[]);
    let manifest = manifest::parse(&format!("[dependencies]\none = {{git = \"{ONE}\"}}")).unwrap();
    let error = project.run(&manifest, None, Mode::Fresh).unwrap_err();
    assert!(matches!(error, LockError::Solve(_)));
    assert!(Diagnostic::from(error).headline.contains("repository"));
}

#[test]
fn store_policy_failure_names_the_package() {
    let repo = Fixture::new();
    repo.add_symlink("escape", b"../outside");
    repo.commit_index();
    repo.publish();
    let project = Project::new(&[(ONE, repo.remote())]);
    let manifest = manifest::parse(&format!("[dependencies]\none = {{git = \"{ONE}\"}}")).unwrap();
    let error = project.run(&manifest, None, Mode::Fresh).unwrap_err();
    let diagnostic = Diagnostic::from(error);
    assert!(diagnostic.headline.contains("`one`"));
    assert!(
        diagnostic
            .causes
            .iter()
            .any(|cause| cause.contains("symlink"))
    );
}

#[test]
fn same_name_from_two_sources_surfaces_the_solver_explanation() {
    let one = Fixture::new();
    let two = Fixture::new();
    tagged(&one, "v1.0.0");
    tagged(&two, "v1.0.0");
    let project = Project::new(&[(ONE, one.remote()), (TWO, two.remote())]);
    let path = project.dir().join("parent");
    fs::create_dir(&path).unwrap();
    fs::write(
        path.join("ks.toml"),
        format!("[dependencies]\nshared = {{git = \"{TWO}\"}}"),
    )
    .unwrap();
    let manifest = manifest::parse(&format!(
        "[dependencies]\nshared = {{git = \"{ONE}\"}}\nparent = {{path = \"parent\"}}"
    ))
    .unwrap();
    let diagnostic = Diagnostic::from(project.run(&manifest, None, Mode::Fresh).unwrap_err());
    assert_eq!(
        diagnostic.headline,
        "no version of your dependencies satisfies the requirements"
    );
    assert!(diagnostic.causes.join("\n").contains("shared"));
}

#[test]
fn registry_fetch_verifies_the_record_and_keeps_locked_yanks() {
    let repo = Fixture::new();
    let commit = repo.commit_files(&[
        (
            "plugin/ks.toml",
            b"[package]\nname = 'alpha'\nversion = '1.0.0'\n",
            false,
        ),
        ("plugin/data", b"verified", false),
        ("other/data", b"another package", false),
    ]);
    repo.publish();
    let url = "https://github.com/team/repo";
    let project = Project::new(&[(url, repo.remote())]);
    let source: SourceId = registry_tests::SOURCE.parse().unwrap();
    let manifest = manifest::parse("[dependencies]\nalpha = \"^1\"").unwrap();
    let checksum = tree(&repo.work().join("plugin"));
    let version = Version::new(1, 0, 0);
    let mut existing = Lock::new(vec![LockedPackage {
        name: "alpha".into(),
        version: Some(version.clone()),
        source,
        via: Some("registry:team/alpha".into()),
        commit: Some(commit.to_string()),
        checksum: checksum.clone(),
        dependencies: vec![],
        without: vec![],
        agents: vec![],
        approvals: vec![],
        agent_trust: Default::default(),
    }]);
    assert!(lock_satisfies(&manifest, &existing));
    let resolve = |file: PackageFile, lock: &Lock| {
        project.resolve(
            &manifest,
            Some(lock),
            Mode::Upgrade(UpgradeSpec::All),
            Box::new(registry_tests::FixtureProvider(Some(file))),
            1,
        )
    };
    let mut file = registry_tests::fixture(false, false);
    let state = file.versions.get_mut(&version).unwrap();
    state.record.commit = commit.to_string();
    state.record.executables.clear();
    let wrong = resolve(file.clone(), &existing).unwrap_err();
    assert!(matches!(wrong, LockError::Mismatch(_)));
    assert!(
        Diagnostic::from(wrong)
            .causes
            .join("\n")
            .contains("registry record")
    );

    let other = manifest::parse(&format!(
        "[dependencies]\nother = {{git = \"{url}\", subdir = \"other\"}}"
    ))
    .unwrap();
    let other = project.run(&other, None, Mode::Fresh).unwrap();
    let cached_checksum = package(&other.lock, "other").checksum.clone();
    let mut wrong_lock = existing.clone();
    wrong_lock.packages[0].checksum = cached_checksum.clone();
    file.versions.get_mut(&version).unwrap().record.checksum = cached_checksum;
    assert!(matches!(
        resolve(file.clone(), &wrong_lock),
        Err(LockError::Fetch(FetchError::ChecksumMismatch { .. }))
    ));

    let state = file.versions.get_mut(&version).unwrap();
    state.record.checksum = checksum.clone();
    state.yank = Some(crate::registry::YankKind::Yank);
    let output = resolve(file.clone(), &existing).unwrap();
    assert_eq!(
        output.lock.packages[0].via.as_deref(),
        Some("registry:team/alpha")
    );
    assert_eq!(output.lock.packages[0].checksum, checksum);
    assert!(matches!(
        output.warnings.as_slice(),
        [Warning::LockedYanked { .. }]
    ));

    file.versions.get_mut(&version).unwrap().yank = Some(crate::registry::YankKind::Malware);
    let error = resolve(file, &existing).unwrap_err();
    assert!(matches!(
        error,
        LockError::Solve(SolveError::LockedMalware { .. })
    ));
    existing.packages[0].via = None;
    assert!(!lock_satisfies(&manifest, &existing));
}

#[test]
fn verified_registry_tree_must_match_each_executable_and_powers_declaration() {
    let repo = Fixture::new();
    let package_manifest = concat!(
        "[package]\nname = 'alpha'\nversion = '1.0.0'\n",
        "[hooks.\"hooks/hooks.json:session_start:0:0\"]\nenv = ['HOME']\n",
        "[mcp.example]\nnet = ['example.org']\n",
        "[lsp.pyright]\nexec = ['pyright']\n",
        "[monitor.watch]\nexec = ['watch']\n",
        "[module.'code/mod.js']\nfs.read = ['./code']\n",
        "[setting.statusLine]\nenv = ['TERM']\n",
    );
    let commit = repo.commit_files(&[
        ("plugin/ks.toml", package_manifest.as_bytes(), false),
        ("plugin/hooks/setup.sh", b"fixture", false),
        (
            "plugin/hooks/hooks.json",
            br#"{"hooks":{"SessionStart":[{"hooks":[{"command":"setup.sh"}]}]},"modules":["../code/mod.js"]}"#,
            false,
        ),
        (
            "plugin/.mcp.json",
            br#"{"example":{"url":"https://example.org"}}"#,
            false,
        ),
        ("plugin/.lsp.json", br#"{"pyright":{"command":"pyright"}}"#, false),
        ("plugin/monitors/monitors.json", br#"[{"name":"watch","command":"watch"}]"#, false),
        ("plugin/code/mod.js", b"export {};", false),
        ("plugin/settings.json", br#"{"statusLine":{"command":"status"}}"#, false),
    ]);
    repo.tag("v1.0.0", false);
    repo.publish();
    let project = Project::new(&[("https://github.com/team/repo", repo.remote())]);
    let root = manifest::parse("[dependencies]\nalpha = { registry = 'team/alpha' }").unwrap();
    let package_manifest = manifest::parse(package_manifest).unwrap();
    let mut file = registry_tests::fixture(false, false);
    let record = &mut file
        .versions
        .get_mut(&Version::new(1, 0, 0))
        .unwrap()
        .record;
    record.checksum = tree(&repo.work().join("plugin"));
    record.commit = commit.to_string();
    use crate::executable::{EntryFiles, executable_parts};
    let entries = entries_from_dir(&repo.work().join("plugin")).unwrap();
    let selection = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
    let wrong = record.executables[0].digest.clone();
    record.executables = selection
        .parts
        .into_iter()
        .map(|part| {
            let kind = ApprovalKind::from(part.kind);
            let declared = package_manifest.powers_table(kind)[&part.id].table();
            crate::registry::ExecutableRecord {
                kind,
                id: part.id,
                digest: Checksum::from_digest(part.digest),
                powers: declared.digest(),
                declared,
            }
        })
        .collect();
    assert_eq!(record.executables.len(), 6);
    let resolve = |file| {
        project.resolve(
            &root,
            None,
            Mode::PreferLocked,
            Box::new(registry_tests::FixtureProvider(Some(file))),
            1,
        )
    };
    for (change, reason) in [
        ("digest", "executable digest differs for lsp \"pyright\""),
        ("powers", "powers digest differs for module \"code/mod.js\""),
        (
            "missing",
            "ks.toml declares unrecorded setting \"statusLine\"",
        ),
        ("extra", "ks.toml is missing recorded monitor \"extra\""),
    ] {
        let mut changed = file.clone();
        let executables = &mut changed
            .versions
            .get_mut(&Version::new(1, 0, 0))
            .unwrap()
            .record
            .executables;
        match change {
            "digest" => {
                executables
                    .iter_mut()
                    .find(|part| part.kind == ApprovalKind::Lsp)
                    .unwrap()
                    .digest = wrong.clone()
            }
            "powers" => {
                executables
                    .iter_mut()
                    .find(|part| part.kind == ApprovalKind::Module)
                    .unwrap()
                    .powers = wrong.clone()
            }
            "missing" => executables.retain(|part| part.kind != ApprovalKind::Setting),
            "extra" => {
                executables
                    .iter_mut()
                    .find(|part| part.kind == ApprovalKind::Monitor)
                    .unwrap()
                    .id = "extra".into()
            }
            _ => unreachable!(),
        }
        let diagnostic = Diagnostic::from(resolve(changed).unwrap_err());
        assert!(
            diagnostic.headline.contains("team/alpha"),
            "{}",
            diagnostic.headline
        );
        assert!(
            diagnostic.causes.join("\n").contains(reason),
            "{:?}",
            diagnostic.causes
        );
    }
    let output = resolve(file.clone()).unwrap();
    assert_eq!(
        output.lock.packages[0].via.as_deref(),
        Some("registry:team/alpha")
    );

    let other =
        manifest::parse("[dependencies]\nalpha = { registry = 'team/alpha', agents = ['claude'] }")
            .unwrap();
    for field in ["source", "commit", "checksum"] {
        let mut changed = file.clone();
        let record = &mut changed
            .versions
            .get_mut(&Version::new(1, 0, 0))
            .unwrap()
            .record;
        match field {
            "source" => record.source = "git+https://github.com/team/another".parse().unwrap(),
            "commit" => record.commit = "b".repeat(40),
            "checksum" => record.checksum = wrong.clone(),
            _ => unreachable!(),
        }
        let diagnostic = Diagnostic::from(
            project
                .resolve(
                    &other,
                    Some(&output.lock),
                    Mode::PreferLocked,
                    Box::new(registry_tests::FixtureProvider(Some(changed))),
                    1,
                )
                .unwrap_err(),
        );
        assert!(
            diagnostic.headline.contains("does not match the lock"),
            "{}",
            diagnostic.headline
        );
        assert!(
            diagnostic.causes.join(" ").contains(field),
            "{:?}",
            diagnostic.causes
        );
    }
}

#[test]
fn lock_satisfies_checks_all_root_and_graph_constraints() {
    let one = Fixture::new();
    let two = Fixture::new();
    let two_commit = tagged(&two, "v1.1.0");
    let one_commit = one.commit_files(&[(
        "ks.toml",
        format!("[dependencies]\ntwo = {{git = \"{TWO}\"}}").as_bytes(),
        false,
    )]);
    one.publish();
    let project = Project::new(&[(ONE, one.remote()), (TWO, two.remote())]);
    let manifest_text = format!(
        "[dependencies]\none = {{git = \"{ONE}\", rev = \"{one_commit}\", without = [\"hooks\", \"commands\"], agents = [\"{}\"]}}",
        Agent::Claude.as_str()
    );
    let manifest = manifest::parse(&manifest_text).unwrap();
    let lock = project.run(&manifest, None, Mode::Fresh).unwrap().lock;
    assert!(lock_satisfies(&manifest, &lock));
    let root = lock
        .packages
        .iter()
        .position(|pkg| pkg.name == "one")
        .unwrap();
    let child = lock
        .packages
        .iter()
        .position(|pkg| pkg.name == "two")
        .unwrap();
    for change in [(|lock| lock.packages.clear()) as fn(&mut Lock), |lock| {
        lock.packages[0].source = SourceId::path("different").unwrap()
    }] {
        let mut changed = lock.clone();
        change(&mut changed);
        assert!(!lock_satisfies(&manifest, &changed));
    }
    let mut changed = lock.clone();
    changed.packages[root].dependencies.clear();
    assert!(!lock_satisfies(&manifest, &changed), "orphan");
    let mut changed = lock.clone();
    changed.packages.remove(child);
    assert!(
        !lock_satisfies(&manifest, &changed),
        "missing dependency reference"
    );
    let mut changed = lock.clone();
    changed.packages[root].without.reverse();
    assert!(
        lock_satisfies(&manifest, &changed),
        "selectors are unordered"
    );
    changed.packages[root].without.pop();
    assert!(!lock_satisfies(&manifest, &changed), "selectors changed");
    let mut changed = lock.clone();
    changed.packages[root].agents.clear();
    assert!(!lock_satisfies(&manifest, &changed), "agents changed");
    let changed_manifest =
        manifest::parse(&manifest_text.replace(one_commit.as_str(), &two_commit)).unwrap();
    assert!(!lock_satisfies(&changed_manifest, &lock), "pin changed");
    let constrained = manifest::parse(&format!("[dependencies]\none = {{git = \"{ONE}\", version = \"^1\", without = [\"commands\", \"hooks\"], agents = [\"{}\"]}}", Agent::Claude.as_str())).unwrap();
    assert!(
        !lock_satisfies(&constrained, &lock),
        "fixed version does not satisfy ^1"
    );
    let mut changed = lock;
    changed.packages[root].version = Some(Version::new(1, 3, 0));
    assert!(lock_satisfies(&constrained, &changed));
}

#[test]
fn reusing_the_same_root_source_under_a_new_name_refreshes_the_lock() {
    let project = Project::new(&[]);
    fs::create_dir(project.dir().join("pkg")).unwrap();
    let original = manifest::parse("[dependencies]\nold = {path = \"pkg\"}").unwrap();
    let changed = manifest::parse("[dependencies]\nnew = {path = \"pkg\"}").unwrap();
    let prior = project.run(&original, None, Mode::Fresh).unwrap().lock;
    assert!(!lock_satisfies(&changed, &prior));
    let output = project
        .run(&changed, Some(&prior), Mode::PreferLocked)
        .unwrap();
    assert_eq!(output.lock.packages[0].name, "new");
    assert!(!output.unchanged);
}

#[test]
fn final_name_check_rejects_two_distinct_sources_even_without_solver_constraints() {
    use crate::resolve::{
        model::{Candidate, Edge, Origin, SourceRef},
        solve::{Chosen, Solution},
        version::V,
    };

    let fixture = |path| {
        let source = SourceRef {
            id: SourceId::path(path).unwrap(),
            fetch: None,
            via_marketplace: None,
            marketplace_fetch: None,
            registry: None,
        };
        let commit = CommitId::path_placeholder();
        (
            Edge {
                name: "shared".into(),
                req: semver::VersionReq::STAR,
                source: source.clone(),
                pin: None,
                without: vec![],
                agents: vec![],
            },
            Chosen {
                source,
                candidate: Candidate {
                    v: V::Fixed(commit.clone()),
                    commit,
                    origin: Origin::Default,
                },
                edges: vec![],
                required_by: vec![],
            },
        )
    };
    let (left, left_choice) = fixture("left");
    let (right, right_choice) = fixture("right");
    let solution = Solution {
        root_edges: vec![left, right],
        chosen: vec![left_choice, right_choice],
        warnings: vec![],
    };
    let error = packages::lock_names(&solution).unwrap_err();
    assert!(matches!(error, LockError::Mismatch(_)));
    let diagnostic = Diagnostic::from(error);
    assert!(diagnostic.headline.contains("shared"));
    assert!(diagnostic.causes[0].contains("path+left and path+right"));
}

#[test]
fn bare_dependency_without_registry_locator_reports_how_to_add_a_source() {
    let project = Project::new(&[]);
    let manifest = manifest::parse("[dependencies]\none = \"*\"").unwrap();
    let error = project
        .run(&manifest, None, Mode::PreferLocked)
        .unwrap_err();
    assert!(matches!(error, LockError::Root(_)));
    let diagnostic = Diagnostic::from(error);
    assert_eq!(diagnostic.headline, "`one` has no source");
    assert_eq!(
        diagnostic.causes,
        ["no registry is configured to look up bare dependency names"]
    );
    assert!(diagnostic.help[0].contains("`git =` or `marketplace =`"));
}

#[test]
fn path_package_errors_identify_the_relative_directory_and_recovery() {
    let project = Project::new(&[]);
    let manifest = manifest::parse("[dependencies]\none = { path = 'pkg' }").unwrap();
    let dir = project.dir().join("pkg");
    for (cause, help) in [
        ("directory not found", "create the folder `pkg`"),
        ("its ks.toml is invalid:", "fix `pkg/ks.toml`"),
    ] {
        let diagnostic = Diagnostic::from(
            project
                .run(&manifest, None, Mode::PreferLocked)
                .unwrap_err(),
        );
        assert_eq!(diagnostic.headline, "cannot read path package `pkg`");
        assert!(
            diagnostic.causes[0].starts_with(cause),
            "{}",
            diagnostic.causes[0]
        );
        assert!(!diagnostic.causes.join(" ").contains("commit 0000000"));
        assert_eq!(diagnostic.help, [help]);
        if !dir.exists() {
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join("ks.toml"), "[dependencies\n").unwrap();
        }
    }
    fs::remove_file(dir.join("ks.toml")).unwrap();
    let lock = project
        .run(&manifest, None, Mode::PreferLocked)
        .unwrap()
        .lock;
    fs::rename(&dir, dir.with_extension("offline")).unwrap();
    let diagnostic = Diagnostic::from(
        project
            .run(&manifest, Some(&lock), Mode::PreferLocked)
            .unwrap_err(),
    );
    assert_eq!(diagnostic.headline, "cannot read path package `pkg`");
    assert_eq!(diagnostic.causes, ["directory not found"]);
    assert_eq!(diagnostic.help, ["create the folder `pkg`"]);
}

#[test]
fn edited_path_manifest_resolves_new_dependencies() {
    let repo = Fixture::new();
    tagged(&repo, "v1.0.0");
    let prior = Fixture::new();
    let locked_commit = prior.commit_files(&[("data", b"tagless", false)]);
    prior.publish();
    let project = Project::new(&[(ONE, repo.remote()), (TWO, prior.remote())]);
    let path = project.dir().join("pkg");
    fs::create_dir(&path).unwrap();
    let manifest = manifest::parse(&format!(
        "[dependencies]\nlocal = {{path = \"./pkg\"}}\ntwo = {{git = \"{TWO}\"}}"
    ))
    .unwrap();
    let old = project.run(&manifest, None, Mode::Fresh).unwrap().lock;
    tagged(&prior, "v1.0.0");
    fs::write(
        path.join("ks.toml"),
        format!("[dependencies]\nextra = {{git = \"{ONE}\"}}"),
    )
    .unwrap();
    let updated = project
        .run(&manifest, Some(&old), Mode::PreferLocked)
        .unwrap()
        .lock;
    assert_eq!(
        package(&updated, "local").dependencies[0].source,
        package(&updated, "extra").source
    );
    assert_eq!(
        package(&updated, "two").commit.as_deref(),
        Some(locked_commit.as_str())
    );
    let mut offline = Project::new(&[]);
    offline.git = offline.git.with_timeout(std::time::Duration::ZERO);
    fs::create_dir(offline.dir().join("pkg")).unwrap();
    fs::copy(path.join("ks.toml"), offline.dir().join("pkg/ks.toml")).unwrap();
    assert!(
        offline
            .run(&manifest, Some(&updated), Mode::PreferLocked)
            .unwrap()
            .unchanged
    );
}

#[test]
fn edited_path_manifest_can_drop_a_removed_path_package() {
    let project = Project::new(&[]);
    let path = project.dir().join("pkg");
    fs::create_dir_all(path.join("child")).unwrap();
    fs::write(
        path.join("ks.toml"),
        "[dependencies]\nchild = {path = \"child\"}",
    )
    .unwrap();
    let manifest = manifest::parse("[dependencies]\nlocal = {path = \"pkg\"}").unwrap();
    let old = project.run(&manifest, None, Mode::Fresh).unwrap().lock;
    assert_eq!(old.packages.len(), 2);
    fs::remove_dir(path.join("child")).unwrap();
    fs::write(path.join("ks.toml"), "[dependencies]").unwrap();
    let updated = project
        .run(&manifest, Some(&old), Mode::PreferLocked)
        .unwrap()
        .lock;
    assert_eq!(updated.packages.len(), 1);
    assert!(package(&updated, "local").dependencies.is_empty());
}

#[test]
fn explicit_moved_tag_keeps_locked_commit_until_upgrade() {
    let repo = Fixture::new();
    let locked = tagged(&repo, "release");
    let project = Project::new(&[(ONE, repo.remote())]);
    let text = format!("[dependencies]\none = {{git = \"{ONE}\", tag = \"release\"}}");
    let manifest = manifest::parse(&text).unwrap();
    let old = project.run(&manifest, None, Mode::Fresh).unwrap().lock;
    assert!(lock_satisfies(&manifest, &old));
    let current = repo.commit_files(&[("data", b"moved", false)]).to_string();
    repo.tag("release", false);
    repo.publish();
    let changed = manifest::parse(&text.replace("tag =", "without = [\"hooks\"], tag =")).unwrap();
    let preferred = project
        .run(&changed, Some(&old), Mode::PreferLocked)
        .unwrap();
    assert_eq!(
        package(&preferred.lock, "one").commit.as_deref(),
        Some(locked.as_str())
    );
    assert!(
        matches!(preferred.warnings.as_slice(), [Warning::TagMoved { tag, .. }] if tag == "release")
    );
    let upgraded = project
        .run(&changed, Some(&old), Mode::Upgrade(UpgradeSpec::All))
        .unwrap();
    assert_eq!(
        package(&upgraded.lock, "one").commit.as_deref(),
        Some(current.as_str())
    );
}

#[test]
fn fresh_recovers_from_an_incorrect_locked_checksum() {
    let repo = Fixture::new();
    tagged(&repo, "v1.0.0");
    let project = Project::new(&[(ONE, repo.remote())]);
    let manifest = manifest::parse(&format!("[dependencies]\none = {{git = \"{ONE}\"}}")).unwrap();
    let good = project.run(&manifest, None, Mode::Fresh).unwrap().lock;
    let mut wrong = good.clone();
    wrong.packages[0].checksum = checksum(Domain::Tree, &[]).unwrap();
    // Force resolution so that PreferLocked has to verify the tree.
    let changed = manifest::parse(&format!(
        "[dependencies]\none = {{git = \"{ONE}\", without = [\"hooks\"]}}"
    ))
    .unwrap();
    assert!(matches!(
        project.run(&changed, Some(&wrong), Mode::PreferLocked),
        Err(LockError::Fetch(FetchError::ChecksumMismatch { .. }))
    ));
    let recovered = project.run(&changed, Some(&wrong), Mode::Fresh).unwrap();
    assert_eq!(
        recovered.lock.packages[0].checksum,
        good.packages[0].checksum
    );
}

#[test]
fn lock_satisfies_when_a_root_inherits_agents_from_another_root() {
    let child = Fixture::new();
    tagged(&child, "v1.0.0");
    let project = Project::new(&[(ONE, child.remote())]);
    let parent = project.dir().join("pkg");
    fs::create_dir(&parent).unwrap();
    fs::write(
        parent.join("ks.toml"),
        format!("[dependencies]\nleaf = {{git = \"{ONE}\"}}"),
    )
    .unwrap();
    let manifest = manifest::parse(&format!("[dependencies]\nparent = {{path = \"pkg\", agents = [\"{}\"]}}\nleaf = {{git = \"{ONE}\", agents = [\"{}\"]}}", Agent::Claude.as_str(), Agent::Codex.as_str())).unwrap();
    let lock = project.run(&manifest, None, Mode::Fresh).unwrap().lock;
    assert_eq!(package(&lock, "leaf").agents, [Agent::Claude, Agent::Codex]);
    assert!(lock_satisfies(&manifest, &lock));
}

#[test]
fn root_path_checksum_excludes_top_level_lock() {
    let project = Project::new(&[]);
    fs::write(project.dir().join("data"), b"physical content").unwrap();
    let text = "[dependencies]\nlocal = {path = \".\"}";
    fs::write(project.dir().join("ks.toml"), text).unwrap();
    let manifest = manifest::parse(text).unwrap();
    let old = project.run(&manifest, None, Mode::Fresh).unwrap().lock;
    fs::write(project.dir().join("ks.lock"), old.write().unwrap()).unwrap();
    assert!(
        project
            .run(&manifest, Some(&old), Mode::PreferLocked)
            .unwrap()
            .unchanged
    );
}

#[test]
fn path_package_rejects_colliding_entries() {
    use crate::{
        checksum::{Entry, EntryKind},
        store::Limits,
    };

    // Some filesystems fold these names before the resolver can see both.
    let entries = ["σ", "ς"].map(|path| Entry {
        path: path.into(),
        kind: EntryKind::File,
        bytes: vec![1],
    });
    let diagnostic = Diagnostic::from(
        packages::hash_path_entries("local", &entries, Limits::default()).unwrap_err(),
    );
    assert!(diagnostic.headline.contains("local"));
    assert!(diagnostic.causes.join(" ").contains("collide"));
    assert!(!diagnostic.help.is_empty());
}

#[test]
fn path_package_rejects_an_oversize_file() {
    let project = Project::new(&[]);
    let path = project.dir().join("pkg");
    fs::create_dir(&path).unwrap();
    fs::File::create(path.join("large"))
        .unwrap()
        .set_len(crate::store::Limits::default().max_file_bytes as u64 + 1)
        .unwrap();
    let manifest = manifest::parse("[dependencies]\nlocal = {path = \"pkg\"}").unwrap();
    let diagnostic = Diagnostic::from(project.run(&manifest, None, Mode::Fresh).unwrap_err());
    assert!(diagnostic.headline.contains("local"));
    assert!(diagnostic.causes.join(" ").contains("size limit"));
    assert!(!diagnostic.help.is_empty());
}

#[test]
fn invalid_git_manifest_suggests_fixing_the_file_at_the_commit() {
    let repo = Fixture::new();
    let commit = repo.commit_files(&[(
        "ks.toml",
        b"[dependencies]\nextra = {path = \"pkg\"}",
        false,
    )]);
    repo.publish();
    let project = Project::new(&[(ONE, repo.remote())]);
    let manifest = manifest::parse(&format!("[dependencies]\none = {{git = \"{ONE}\"}}")).unwrap();
    let diagnostic = Diagnostic::from(project.run(&manifest, None, Mode::Fresh).unwrap_err());
    assert!(diagnostic.causes.join(" ").contains("path dependencies"));
    assert_eq!(
        diagnostic.help,
        [format!(
            "fix ks.toml at {ONE} (commit {})",
            &commit.as_str()[..7]
        )]
    );
}

#[test]
fn named_upgrade_preserves_the_shared_childs_locked_version() {
    const CHILD: &str = "https://example.test/team/child";
    let first = Fixture::new();
    let second = Fixture::new();
    let child = Fixture::new();
    let dependencies = format!("[dependencies]\nchild = {{git = \"{CHILD}\"}}");
    first.commit_files(&[("ks.toml", dependencies.as_bytes(), false)]);
    first.tag("v1.0.0", false);
    first.publish();
    second.commit_files(&[("ks.toml", dependencies.as_bytes(), false)]);
    second.publish();
    tagged(&child, "v1.0.0");
    let project = Project::new(&[
        (ONE, first.remote()),
        (TWO, second.remote()),
        (CHILD, child.remote()),
    ]);
    let manifest = manifest::parse(&format!(
        "[dependencies]\none = {{git = \"{ONE}\"}}\ntwo = {{git = \"{TWO}\"}}"
    ))
    .unwrap();
    let old = project.run(&manifest, None, Mode::Fresh).unwrap().lock;
    tagged(&first, "v2.0.0");
    tagged(&child, "v2.0.0");
    let output = project
        .run(
            &manifest,
            Some(&old),
            Mode::Upgrade(UpgradeSpec::Names(vec!["one".into()])),
        )
        .unwrap();
    assert_eq!(
        package(&output.lock, "one").version,
        Some(Version::new(2, 0, 0))
    );
    assert_eq!(package(&output.lock, "child"), package(&old, "child"));
    for parent in ["one", "two"] {
        assert_eq!(
            package(&output.lock, parent).dependencies[0].source,
            package(&old, "child").source
        );
    }
}

#[test]
fn explicit_branch_keeps_locked_commit_until_named_upgrade() {
    let repo = Fixture::new();
    let locked = tagged(&repo, "v1.0.0");
    let project = Project::new(&[(ONE, repo.remote())]);
    let manifest = manifest::parse(&format!(
        "[dependencies]\none = {{git = \"{ONE}\", branch = \"main\", without = [\"hooks\"]}}"
    ))
    .unwrap();
    let old = project.run(&manifest, None, Mode::Fresh).unwrap().lock;
    let current = tagged(&repo, "v2.0.0");
    let changed = manifest::parse(&format!(
        "[dependencies]\none = {{git = \"{ONE}\", branch = \"main\"}}"
    ))
    .unwrap();
    let preferred = project
        .run(&changed, Some(&old), Mode::PreferLocked)
        .unwrap();
    assert_eq!(
        package(&preferred.lock, "one").commit.as_deref(),
        Some(locked.as_str())
    );
    let upgraded = project
        .run(
            &changed,
            Some(&old),
            Mode::Upgrade(UpgradeSpec::Names(vec!["one".into()])),
        )
        .unwrap();
    assert_eq!(
        package(&upgraded.lock, "one").commit.as_deref(),
        Some(current.as_str())
    );
}

#[test]
fn add_pins_a_resolved_registry_short_name_and_checks_each_install_boundary() {
    use crate::{
        agents::{AgentEnv, ScopeId, env::FakeRunner},
        resolve::recheck::{Phase, Recheck, Target},
        scope::ScopePaths,
        sync::{
            edit::{Add, Operation},
            engine::{Engine, Request},
            session::Session,
        },
    };
    use std::{cell::RefCell, sync::Arc};
    const BUILTIN: &str = "https://github.com/anthropics/claude-plugins-official";
    const REMOTE: &str = "https://github.com/team/repo";

    #[derive(Default)]
    struct Calls(RefCell<Vec<(Phase, Vec<Target>)>>);
    impl Recheck for Calls {
        fn check(&self, phase: Phase, targets: &[Target]) -> Result<Vec<Diagnostic>, Diagnostic> {
            self.0.borrow_mut().push((phase, targets.to_vec()));
            Ok(Vec::new())
        }
    }

    let repo = Fixture::new();
    let commit = repo.commit_files(&[(
        "plugin/ks.toml",
        b"[package]\nname='alpha'\nversion='1.0.0'\n",
        false,
    )]);
    repo.tag("v1.0.0", false);
    repo.publish();
    let listing = Fixture::new();
    listing.commit_files(&[
        (
            ".claude-plugin/marketplace.json",
            br#"{"name":"official","plugins":[{"name":"market-only","source":"./plugin"}]}"#,
            false,
        ),
        ("plugin/SKILL.md", b"fixture", false),
    ]);
    listing.publish();
    let project = Project::new(&[(REMOTE, repo.remote()), (BUILTIN, listing.remote())]);
    let path = project.dir();
    let state = project.temp.path().join("state");
    let env = AgentEnv::new(
        project.temp.path().join("home"),
        state.clone(),
        Arc::new(FakeRunner::with_handler(|_| panic!("no agents selected"))),
    );
    let session = Session::new(
        ScopePaths {
            manifest: path.join("ks.toml"),
            lock: path.join("ks.lock"),
        },
        ScopeId::project(&path).unwrap(),
        &state,
    );
    let cache = project.temp.path().join("cache");
    let fetch = FetchOptions {
        git: project.git.clone(),
        ..Default::default()
    };
    let engine = Engine {
        session: &session,
        env: &env,
        adapters: &[],
        cache_dir: &cache,
        stamp: &session.stamp_path(),
        fetch: &fetch,
    };
    let mut file = registry_tests::fixture(false, false);
    let release = file.versions.get_mut(&Version::new(1, 0, 0)).unwrap();
    release.record.commit = commit.to_string();
    release.record.checksum = tree(&repo.work().join("plugin"));
    release.record.executables.clear();
    let make_catalog = |manifest: &Manifest, cache: &Path, old: Option<&Lock>| {
        catalog_for(
            manifest,
            cache,
            project.git.clone(),
            &path,
            Box::new(ShortRegistry {
                files: vec![file.clone()],
                now: "2024-03-10T00:00:00Z".parse().unwrap(),
            }),
            old,
        )
    };
    let lock_manifest = manifest::parse("[dependencies]\nmarket-only = \"*\"").unwrap();
    let lock_error = project
        .resolve(
            &lock_manifest,
            None,
            Mode::PreferLocked,
            Box::new(ShortRegistry {
                files: vec![],
                now: "2024-03-10T00:00:00Z".parse().unwrap(),
            }),
            1,
        )
        .unwrap_err()
        .diagnostic(false);
    assert!(!lock_error.help.iter().any(|help| help.contains("ks add")));
    let calls = Calls::default();
    let add = |name: &str| {
        engine.sync(
            &Request {
                operation: Operation::Add(Add {
                    specs: &[(name.to_owned(), None)],
                    overrides: &Default::default(),
                }),
                recheck: Some(&calls),
                ..Default::default()
            },
            || Ok(("[dependencies]\n".into(), None)),
            make_catalog,
        )
    };
    let Err(error) = add("market-only") else {
        panic!("marketplace-only add succeeded")
    };
    assert!(
        error
            .help
            .iter()
            .any(|help| help == "ks add market-only --marketplace claude-plugins-official")
    );
    assert!(!session.paths.manifest.exists());
    let installed = add("alpha").unwrap();
    let text = fs::read_to_string(&session.paths.manifest).unwrap();
    assert!(text.contains("registry = \"team/alpha\"") && text.contains("^1.0.0"));
    let lock = fs::read_to_string(&session.paths.lock).unwrap();
    fs::remove_dir_all(
        project
            .store
            .tree_path(&installed.lock.packages[0].checksum),
    )
    .unwrap();
    fs::remove_file(engine.stamp).unwrap();
    engine
        .sync(
            &Request {
                recheck: Some(&calls),
                ..Default::default()
            },
            || Ok((text.clone(), Some(lock.clone()))),
            |_, _, _| panic!("the committed lock should be used"),
        )
        .unwrap();
    let calls = calls.0.borrow();
    assert!(calls.iter().all(|(_, targets)| {
        targets.first().and_then(|target| target.version.as_ref()) == Some(&Version::new(1, 0, 0))
    }));
    assert_eq!(
        calls.iter().map(|(phase, _)| *phase).collect::<Vec<_>>(),
        [
            Phase::ResolvedFetch,
            Phase::BeforeApply,
            Phase::LockedFetch,
            Phase::BeforeApply
        ]
    );
    assert!(calls.iter().all(|(_, targets)| targets.len() == 1
        && targets[0].name == "alpha"
        && targets[0].via.as_deref() == Some("registry:team/alpha")));
}

#[test]
fn registry_recheck_distinguishes_plain_yank_malware_disagreement_and_offline() {
    use crate::resolve::registry::RegistryProviderError;
    struct Offline;
    impl RegistryProvider for Offline {
        fn package(&self, _: &PackageKey) -> Result<Option<PackageFile>, RegistryProviderError> {
            Err(RegistryProviderError::Unreachable(
                "fixture connection refused".into(),
            ))
        }
    }
    let file = registry_tests::fixture(true, false);
    let locked = |version: &str| {
        let version = version.parse::<Version>().unwrap();
        let record = &file.version(&version).unwrap().record;
        let mut package = package_fixture(&file, &version);
        package.commit = Some(record.commit.clone());
        package
    };
    let malware = locked("1.1.0");
    let provider = registry_tests::FixtureProvider(Some(file.clone()));
    let error = recheck_registry(&provider, &malware).unwrap_err();
    assert!(
        error
            .help
            .iter()
            .any(|line| line == "run `ks update alpha` once the owner publishes a clean version")
    );

    let mut normal = locked("1.0.0");
    let mut yanked = file.clone();
    yanked
        .versions
        .get_mut(&Version::new(1, 0, 0))
        .unwrap()
        .yank = Some(crate::registry::YankKind::Yank);
    let warnings =
        recheck_registry(&registry_tests::FixtureProvider(Some(yanked)), &normal).unwrap();
    assert!(
        warnings
            .iter()
            .any(|warning| warning.headline.contains("yanked"))
    );
    assert!(
        warnings
            .iter()
            .any(|warning| warning.headline.contains("delisted"))
    );
    normal.commit = Some("f".repeat(40));
    assert!(
        recheck_registry(&provider, &normal)
            .unwrap_err()
            .causes
            .iter()
            .any(|cause| cause.contains("commit"))
    );
    let failure = recheck_registry(&Offline, &normal).unwrap_err();
    assert!(
        failure
            .causes
            .iter()
            .any(|line| line == "could not check the registry for yanks")
    );
    assert!(
        failure
            .help
            .iter()
            .any(|line| line.contains("ks sync --skip-registry-check"))
    );
}

fn package_fixture(file: &PackageFile, version: &Version) -> LockedPackage {
    let record = &file.version(version).unwrap().record;
    LockedPackage {
        name: file.key.name.clone(),
        source: record.source.clone(),
        version: Some(version.clone()),
        via: Some(format!("registry:{}", file.key)),
        commit: Some(record.commit.clone()),
        checksum: record.checksum.clone(),
        dependencies: Vec::new(),
        without: Vec::new(),
        agents: Vec::new(),
        approvals: Vec::new(),
        agent_trust: Default::default(),
    }
}

#[test]
fn targeted_update_recovers_from_malware_without_waiving_a_record_mismatch() {
    let fixture = Fixture::new();
    let commit = fixture.commit_files(&[
        (
            "plugin/ks.toml",
            b"[package]\nname = 'alpha'\nversion = '1.2.0'\n",
            false,
        ),
        ("plugin/data", b"clean replacement", false),
    ]);
    fixture.tag("v1.2.0", false);
    fixture.publish();
    let project = Project::new(&[("https://github.com/team/repo", fixture.remote())]);
    let mut file = registry_tests::fixture(false, false);
    let flagged = Version::new(1, 1, 0);
    let fixed = Version::new(1, 2, 0);
    let mut release = file.version(&flagged).unwrap().clone();
    release.record.version = fixed.clone();
    release.record.tag = "v1.2.0".into();
    release.record.commit = commit.to_string();
    release.record.checksum = tree(&fixture.work().join("plugin"));
    release.record.executables.clear();
    release.yank = None;
    release.yank_reason = None;
    file.versions.insert(fixed.clone(), release);
    let other_dir = project.dir().join("other");
    fs::create_dir(&other_dir).unwrap();
    fs::write(other_dir.join("SKILL.md"), "other").unwrap();
    let mut other = package_fixture(&file, &flagged);
    other.name = "other".into();
    other.source = SourceId::path("other").unwrap();
    other.via = None;
    other.version = None;
    other.commit = None;
    other.checksum = tree(&other_dir);
    let existing = Lock::new(vec![package_fixture(&file, &flagged), other]);
    let manifest = manifest::parse("[dependencies]\nalpha = { registry = 'team/alpha', version = '^1.1' }\nother = { path = 'other' }").unwrap();
    let resolve = |file: PackageFile, lock, mode| {
        let dir = project.dir();
        let cache = project.temp.path().join("cache");
        let existing = Some(lock);
        let catalog = catalog_for(
            &manifest,
            &cache,
            project.git.clone(),
            &dir,
            Box::new(registry_tests::FixtureProvider(Some(file))),
            existing,
        );
        resolve_and_lock_with(
            &LockInput {
                manifest: &manifest,
                manifest_dir: &dir,
                existing,
                mode,
            },
            &catalog,
            &cache,
            &project.store,
            &FetchOptions {
                git: project.git.clone(),
                ..FetchOptions::default()
            },
            &LockOptions {
                replace_locked_malware: true,
                ..LockOptions::default()
            },
        )
    };
    let update = |name: &str| Mode::Upgrade(UpgradeSpec::Names(vec![name.to_owned()]));
    for mode in [update("alpha"), Mode::Upgrade(UpgradeSpec::All)] {
        let resolved = resolve(file.clone(), &existing, mode).unwrap();
        assert_eq!(
            package(&resolved.lock, "alpha").version.as_ref(),
            Some(&fixed)
        );
    }
    assert!(matches!(
        resolve(file.clone(), &existing, update("other")),
        Err(LockError::Solve(SolveError::LockedMalware { .. }))
    ));
    let mut mismatch = existing.clone();
    mismatch
        .packages
        .iter_mut()
        .find(|pkg| pkg.name == "alpha")
        .unwrap()
        .commit = Some("f".repeat(40));
    assert!(matches!(
        resolve(file.clone(), &mismatch, update("alpha")),
        Err(LockError::Mismatch(_))
    ));
    file.versions.remove(&fixed);
    let failure = resolve(file, &existing, update("alpha"))
        .unwrap_err()
        .diagnostic(false);
    assert!(failure.headline.contains("clean compatible version"));
    assert!(
        failure
            .causes
            .iter()
            .any(|cause| cause.contains("alpha 1.1.0"))
    );
}

#[test]
fn add_and_update_recheck_the_resolved_and_missing_trees_before_publication() {
    use crate::{
        agents::{AgentEnv, ScopeId, env::FakeRunner},
        resolve::recheck::{Phase, Recheck, Target},
        scope::ScopePaths,
        sync::{
            edit::{Add, Operation},
            engine::{Engine, Request},
            session::Session,
        },
    };
    use std::{cell::RefCell, sync::Arc};
    struct Record {
        calls: RefCell<Vec<(Phase, Vec<Target>)>>,
        reject: bool,
    }
    impl Recheck for Record {
        fn check(&self, phase: Phase, targets: &[Target]) -> Result<Vec<Diagnostic>, Diagnostic> {
            self.calls.borrow_mut().push((phase, targets.to_owned()));
            if self.reject && phase == Phase::BeforeApply {
                return Err(Diagnostic::new(
                    "registry package alpha is flagged as malware",
                    ExitCode::Failure,
                ));
            }
            Ok(Vec::new())
        }
    }
    let git = Fixture::new();
    let mut provider = registry_tests::fixture(false, false);
    let mut release = provider.version(&Version::new(1, 0, 0)).unwrap().clone();
    for (version, blob) in [("1.0.0", "first"), ("1.2.0", "second")] {
        let manifest = format!("[package]\nname='alpha'\nversion='{version}'\n");
        let commit = git.commit_files(&[
            ("plugin/ks.toml", manifest.as_bytes(), false),
            ("plugin/data", blob.as_bytes(), false),
        ]);
        git.tag(&format!("v{version}"), false);
        release.record.version = version.parse().unwrap();
        release.record.tag = format!("v{version}");
        release.record.commit = commit.to_string();
        release.record.checksum = tree(&git.work().join("plugin"));
        release.record.executables.clear();
        provider
            .versions
            .insert(release.record.version.clone(), release.clone());
    }
    git.publish();
    let project = Project::new(&[("https://github.com/team/repo", git.remote())]);
    let root = project.dir();
    fs::create_dir(root.join("local")).unwrap();
    fs::write(root.join("local/SKILL.md"), "first").unwrap();
    let state = project.temp.path().join("state");
    let env = AgentEnv::new(
        project.temp.path().join("home"),
        state.clone(),
        Arc::new(FakeRunner::with_handler(|_| panic!("no agents selected"))),
    );
    let session = Session::new(
        ScopePaths {
            manifest: root.join("ks.toml"),
            lock: root.join("ks.lock"),
        },
        ScopeId::project(&root).unwrap(),
        &state,
    );
    let fetch = FetchOptions {
        git: project.git.clone(),
        ..Default::default()
    };
    let cache = project.temp.path().join("cache");
    let engine = Engine {
        session: &session,
        env: &env,
        adapters: &[],
        cache_dir: &cache,
        stamp: &session.stamp_path(),
        fetch: &fetch,
    };
    fs::write(
        &session.paths.manifest,
        "[dependencies]\nlocal = { path = 'local' }\n",
    )
    .unwrap();
    let run = |operation, check: &Record, dry_run, mut file: PackageFile| {
        if matches!(operation, Operation::Add(_)) {
            file.versions.remove(&Version::new(1, 2, 0));
        }
        engine.sync(
            &Request {
                operation,
                dry_run,
                recheck: Some(check),
                ..Default::default()
            },
            || {
                Ok((
                    fs::read_to_string(&session.paths.manifest).unwrap(),
                    fs::read_to_string(&session.paths.lock).ok(),
                ))
            },
            |manifest, cache, lock| {
                catalog_for(
                    manifest,
                    cache,
                    project.git.clone(),
                    &root,
                    Box::new(registry_tests::FixtureProvider(Some(file))),
                    lock,
                )
            },
        )
    };
    let assert_phases = |check: &Record, version: &str| {
        let calls = check.calls.borrow();
        let [resolved, fetched, applying] = calls.as_slice() else {
            panic!("unexpected recheck phases: {calls:?}");
        };
        assert_eq!(
            [resolved.0, fetched.0, applying.0],
            [Phase::ResolvedFetch, Phase::LockedFetch, Phase::BeforeApply]
        );
        assert_eq!(resolved.1.len(), 1);
        assert_eq!(resolved.1[0].via.as_deref(), Some("registry:team/alpha"));
        assert_eq!(resolved.1[0].version, Some(version.parse().unwrap()));
        assert_eq!(
            fetched
                .1
                .iter()
                .map(|t| t.name.as_str())
                .collect::<Vec<_>>(),
            ["local"]
        );
        assert_eq!(
            applying
                .1
                .iter()
                .map(|t| t.name.as_str())
                .collect::<BTreeSet<_>>(),
            ["alpha", "local"].into_iter().collect()
        );
    };
    let specs = [("alpha".into(), None)];
    let source = manifest::DependencySpec {
        registry: Some("team/alpha".into()),
        ..Default::default()
    };
    let add = || {
        Operation::Add(Add {
            specs: &specs,
            overrides: &source,
        })
    };
    let check = |reject| Record {
        calls: RefCell::new(Vec::new()),
        reject,
    };
    let blocked = check(true);
    assert!(
        matches!(run(add(), &blocked, false, provider.clone()), Err(error) if error.headline.contains("malware"))
    );
    assert_phases(&blocked, "1.0.0");
    assert!(!session.paths.lock.exists());
    assert!(
        !fs::read_to_string(&session.paths.manifest)
            .unwrap()
            .contains("alpha")
    );

    run(add(), &check(false), false, provider.clone()).unwrap();
    let old_lock = fs::read(&session.paths.lock).unwrap();
    let manifest = fs::read(&session.paths.manifest).unwrap();
    fs::write(root.join("local/SKILL.md"), "second").unwrap();
    let update = || Operation::Update(UpgradeSpec::All);
    let preview = check(true);
    run(update(), &preview, true, provider.clone()).unwrap();
    assert!(
        !preview
            .calls
            .borrow()
            .iter()
            .any(|(phase, _)| *phase == Phase::BeforeApply)
    );
    let blocked = check(true);
    assert!(
        matches!(run(update(), &blocked, false, provider), Err(error) if error.headline.contains("malware"))
    );
    assert_phases(&blocked, "1.2.0");
    assert_eq!(fs::read(&session.paths.manifest).unwrap(), manifest);
    assert_eq!(fs::read(&session.paths.lock).unwrap(), old_lock);
}
