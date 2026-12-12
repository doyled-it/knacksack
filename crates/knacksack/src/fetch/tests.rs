//! Exercise the fetch contract against isolated local Git repositories.

use std::fs;
use std::process::Command;
use std::sync::Mutex;

use crate::checksum::{Entry, EntryKind};
use crate::git::{GitEnv, GitError, testutil::Fixture};
use crate::output::diagnostic::Diagnostic;

use super::*;

struct TestCache {
    root: tempfile::TempDir,
    store: Store,
    options: FetchOptions,
}

impl TestCache {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let config = root.path().join("gitconfig");
        fs::create_dir(&home).unwrap();
        fs::write(&config, "").unwrap();
        let options = FetchOptions {
            git: Git::default().with_env(GitEnv::isolated(home, config)),
            ..FetchOptions::default()
        };
        let store = Store::open(root.path()).unwrap();
        Self {
            root,
            store,
            options,
        }
    }

    fn run(&self, requests: Vec<FetchRequest>) -> Vec<Result<Fetched, FetchError>> {
        fetch_all(
            &self.store,
            self.root.path(),
            requests,
            &self.options,
            &|_| {},
        )
    }

    fn one(&self, request: FetchRequest) -> Result<Fetched, FetchError> {
        self.run(vec![request]).pop().unwrap()
    }

    fn trees(&self) -> PathBuf {
        self.root.path().join("store/v1/trees")
    }

    fn assert_no_trees(&self) {
        let trees = self.trees();
        assert!(!trees.exists() || trees.read_dir().unwrap().next().is_none());
    }
}

fn request(fixture: &Fixture, name: &str, target: Target) -> FetchRequest {
    FetchRequest {
        name: name.to_owned(),
        identity: SourceId::parse_git(&format!("https://example.test/{name}"), None).unwrap(),
        fetch: FetchUrl::Local(fixture.remote().to_owned()),
        target,
        subdir: None,
        expected: None,
    }
}

fn file_checksum(bytes: &[u8]) -> Checksum {
    checksum::checksum(
        Domain::Tree,
        &[Entry {
            path: "README.md".into(),
            kind: EntryKind::File,
            bytes: bytes.into(),
        }],
    )
    .unwrap()
}

#[test]
fn locked_tree_is_cached_without_git_or_a_remote() {
    // Scope PATH to the child test; other tests use real Git concurrently.
    const CHILD: &str = "KNACKSACK_TEST_WITHOUT_GIT";
    if std::env::var_os(CHILD).is_none() {
        let empty = tempfile::tempdir().unwrap();
        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "fetch::tests::locked_tree_is_cached_without_git_or_a_remote",
            ])
            .current_dir(empty.path())
            .env("PATH", empty.path())
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            child.status.success(),
            "{}{}",
            String::from_utf8_lossy(&child.stdout),
            String::from_utf8_lossy(&child.stderr)
        );
        let stdout = String::from_utf8_lossy(&child.stdout);
        assert!(stdout.contains("1 passed; 0 failed"), "{stdout}");
        return;
    }

    let cache = TestCache::new();
    let commit = "0000000000000000000000000000000000000001".parse().unwrap();
    let entries = [Entry {
        path: "README.md".into(),
        kind: EntryKind::File,
        bytes: b"cached".to_vec(),
    }];
    let expected = file_checksum(b"cached");
    let path = cache
        .store
        .add_tree(
            &entries,
            &expected,
            NamePolicy::Host,
            store::Limits::default(),
        )
        .unwrap();
    let identity = SourceId::parse_git("https://example.test/offline", None).unwrap();
    let fetch = FetchUrl::Local(cache.root.path().join("missing"));
    let repo = CacheRepo::new(cache.root.path(), &identity, cache.options.git.clone());
    let input = FetchRequest {
        name: "offline".into(),
        identity,
        fetch: fetch.clone(),
        subdir: None,
        target: Target::Commit(commit),
        expected: Some(expected.clone()),
    };
    let events = Mutex::new(Vec::new());
    let output = fetch_all(
        &cache.store,
        cache.root.path(),
        vec![input],
        &cache.options,
        &|event| {
            events.lock().unwrap().push(event);
        },
    )
    .pop()
    .unwrap()
    .unwrap();
    assert!(output.cached);
    assert_eq!(output.checksum, expected);
    assert_eq!(output.tree_path, path);
    assert!(!cache.root.path().join("git").exists());
    assert!(matches!(
        repo.head_of(&fetch, RefSpec::DefaultBranch),
        Err(GitError::MissingGit)
    ));
    assert_eq!(
        events.into_inner().unwrap(),
        [
            FetchEvent::Started {
                name: "offline".into()
            },
            FetchEvent::Cached {
                name: "offline".into()
            },
        ]
    );
}

#[test]
fn mismatch_names_both_checksums_commit_and_source_and_writes_no_tree() {
    let cache = TestCache::new();
    let fixture = Fixture::new();
    let commit = fixture.commit_files(&[("README.md", b"actual", false)]);
    fixture.publish();
    let mut input = request(&fixture, "mismatch", Target::Commit(commit.clone()));
    let expected = file_checksum(b"expected");
    input.expected = Some(expected.clone());
    let identity = input.identity.clone();
    let error = cache.one(input).unwrap_err();
    assert!(matches!(error, FetchError::ChecksumMismatch { .. }));
    let diagnostic = Diagnostic::from(error);
    assert_eq!(diagnostic.headline, "checksum mismatch for mismatch");
    let causes = diagnostic.causes.join(" ");
    for value in [
        expected.to_string(),
        file_checksum(b"actual").to_string(),
        commit.to_string(),
        identity.to_string(),
    ] {
        assert!(causes.contains(&value));
    }
    assert!(causes.contains("the upstream ref may have moved or the lock may have been edited"));
    assert_eq!(
        diagnostic.help,
        ["run `ks lock` to refresh the lock if you trust the new content"]
    );
    cache.assert_no_trees();
}

#[test]
fn unlocked_fetch_returns_checksum_and_locked_retry_uses_store() {
    let cache = TestCache::new();
    let fixture = Fixture::new();
    let commit = fixture.commit_files(&[("README.md", b"content", false)]);
    fixture.publish();
    let mut input = request(&fixture, "retry", Target::Commit(commit.clone()));
    let first = cache.one(input.clone()).unwrap();
    assert_eq!(first.checksum, file_checksum(b"content"));
    assert_eq!(first.commit, commit);
    assert!(!first.cached);
    assert_eq!(
        fs::read(first.tree_path.join("README.md")).unwrap(),
        b"content"
    );
    input.expected = Some(first.checksum.clone());
    let second = cache.one(input).unwrap();
    assert!(second.cached);
    assert_eq!(second.checksum, first.checksum);
    assert_eq!(second.tree_path, first.tree_path);
}

#[test]
fn moved_branch_is_verified_even_when_the_previous_tree_is_cached() {
    let cache = TestCache::new();
    let fixture = Fixture::new();
    fixture.commit_files(&[("README.md", b"old", false)]);
    fixture.publish();
    let mut input = request(
        &fixture,
        "moving",
        Target::Ref(RefSpec::Branch("main".into())),
    );
    let initial = cache.one(input.clone()).unwrap();
    let moved = fixture.commit_files(&[("README.md", b"new", false)]);
    fixture.publish();
    input.expected = Some(initial.checksum);
    assert!(
        matches!(cache.one(input), Err(FetchError::ChecksumMismatch { commit, .. }) if *commit == moved)
    );
    assert!(!cache.store.contains(&file_checksum(b"new")));
}

#[test]
fn selects_and_rebases_package_subdirectory() {
    let cache = TestCache::new();
    let fixture = Fixture::new();
    let commit = fixture.commit_files(&[
        ("README.md", b"outside", false),
        ("plugins/demo/README.md", b"inside", false),
    ]);
    fixture.publish();
    let mut input = request(&fixture, "subdir", Target::Commit(commit));
    input.subdir = Some("plugins/demo".into());
    let fetched = cache.one(input).unwrap();
    assert_eq!(fetched.checksum, file_checksum(b"inside"));
    assert_eq!(
        fs::read(fetched.tree_path.join("README.md")).unwrap(),
        b"inside"
    );
    assert!(!fetched.tree_path.join("plugins").exists());
}

#[test]
fn resolves_branch_annotated_tag_and_default_branch() {
    let cache = TestCache::new();
    let fixture = Fixture::new();
    let older = fixture.commit_files(&[("README.md", b"tag", false)]);
    fixture.tag("shared", true);
    let newer = fixture.commit_files(&[("README.md", b"branch", false)]);
    fixture.branch("shared");
    let latest = fixture.commit_files(&[("README.md", b"default", false)]);
    fixture.publish();
    for (target, commit, bytes) in [
        (RefSpec::Branch("shared".into()), newer, &b"branch"[..]),
        (RefSpec::Tag("shared".into()), older, &b"tag"[..]),
        (RefSpec::DefaultBranch, latest, &b"default"[..]),
    ] {
        let fetched = cache
            .one(request(&fixture, "refs", Target::Ref(target)))
            .unwrap();
        assert_eq!(fetched.commit, commit);
        assert_eq!(fetched.checksum, file_checksum(bytes));
    }
}

#[test]
fn parallel_duplicates_share_work_and_preserve_order_names_and_events() {
    let mut cache = TestCache::new();
    cache.options.jobs = 8;
    let fixtures: Vec<_> = (0..4).map(|_| Fixture::new()).collect();
    let first: Vec<_> = fixtures
        .iter()
        .enumerate()
        .map(|(i, fixture)| {
            fixture.commit_files(&[("README.md", &[b'A' + i as u8], false)]);
            fixture.publish();
            request(
                fixture,
                &format!("source-{i}"),
                Target::Ref(RefSpec::DefaultBranch),
            )
        })
        .collect();

    let mut inputs = Vec::new();
    for i in 0..12 {
        let mut input = first[i % 4].clone();
        input.name = format!("package-{i}");
        if i >= 4 {
            // A fresh ref lookup using this URL would fail.
            input.fetch = FetchUrl::Local(cache.root.path().join("missing"));
        }
        inputs.push(input);
    }
    let events = Mutex::new(Vec::new());
    let outputs = fetch_all(
        &cache.store,
        cache.root.path(),
        inputs,
        &cache.options,
        &|event| {
            events.lock().unwrap().push(event);
        },
    );
    let mut events_by_name = std::collections::HashMap::<_, Vec<_>>::new();
    for event in events.into_inner().unwrap() {
        let (name, kind) = match event {
            FetchEvent::Started { name } => (name, "started"),
            FetchEvent::Fetched { name, .. } => (name, "fetched"),
            other => panic!("unexpected event: {other:?}"),
        };
        events_by_name.entry(name).or_default().push(kind);
    }
    for (i, output) in outputs.into_iter().enumerate() {
        let output = output.unwrap();
        assert_eq!(output.name, format!("package-{i}"));
        assert_eq!(output.identity, first[i % 4].identity);
        assert_eq!(output.checksum, file_checksum(&[b'A' + (i % 4) as u8]));
        assert_eq!(
            events_by_name.remove(&output.name).unwrap(),
            ["started", "fetched"]
        );
    }
    assert!(events_by_name.is_empty());
    let trees = cache
        .trees()
        .read_dir()
        .unwrap()
        .map(|shard| shard.unwrap().path().read_dir().unwrap().count())
        .sum::<usize>();
    assert_eq!(trees, 4);
}

#[test]
fn missing_remote_does_not_cancel_other_requests() {
    let cache = TestCache::new();
    let fixture = Fixture::new();
    let commit = fixture.commit_files(&[("README.md", b"works", false)]);
    fixture.publish();
    let mut bad = request(&fixture, "bad", Target::Ref(RefSpec::DefaultBranch));
    bad.fetch = FetchUrl::Local(cache.root.path().join("missing-remote"));
    let events = Mutex::new(Vec::new());
    let outputs = fetch_all(
        &cache.store,
        cache.root.path(),
        vec![
            request(&fixture, "first", Target::Commit(commit.clone())),
            bad,
            request(&fixture, "last", Target::Commit(commit)),
        ],
        &cache.options,
        &|event| events.lock().unwrap().push(event),
    );
    assert!(outputs[0].is_ok());
    assert!(outputs[2].is_ok());
    let error = outputs[1].as_ref().unwrap_err().clone();
    assert!(matches!(error, FetchError::Git(_)));
    assert!(!error.to_string().contains("missing-remote"));
    let events = events.into_inner().unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, FetchEvent::Failed { .. }))
            .collect::<Vec<_>>(),
        [&FetchEvent::Failed { name: "bad".into() }],
    );
    assert!(
        Diagnostic::from(error)
            .help
            .join(" ")
            .contains("git ls-remote")
    );
}

#[test]
fn panicking_event_handlers_preserve_results_and_store_the_tree() {
    let cache = TestCache::new();
    let fixture = Fixture::new();
    let commit = fixture.commit_files(&[("README.md", b"works", false)]);
    fixture.publish();
    let mut bad = request(&fixture, "bad", Target::Ref(RefSpec::DefaultBranch));
    bad.fetch = FetchUrl::Local(cache.root.path().join("missing-remote"));
    let seen = Mutex::new(Vec::new());
    let outputs = fetch_all(
        &cache.store,
        cache.root.path(),
        vec![request(&fixture, "good", Target::Commit(commit)), bad],
        &cache.options,
        &|event| {
            seen.lock().unwrap().push(event);
            panic!("private callback detail");
        },
    );
    assert_eq!(
        outputs[0].as_ref().unwrap().checksum,
        file_checksum(b"works")
    );
    assert!(matches!(outputs[1], Err(FetchError::Git(_))));
    cache.store.verify(&file_checksum(b"works")).unwrap();
    let seen = seen.into_inner().unwrap();
    assert_eq!(seen.len(), 4);
    assert!(
        seen.iter()
            .any(|event| matches!(event, FetchEvent::Fetched { .. }))
    );
    assert!(
        seen.iter()
            .any(|event| matches!(event, FetchEvent::Failed { .. }))
    );
}

#[test]
fn all_group_members_start_before_work_and_receive_one_terminal_event() {
    let mut cache = TestCache::new();
    cache.options.jobs = 1;
    let fixture = Fixture::new();
    let commit = fixture.commit_files(&[("pkg/README.md", b"works", false)]);
    fixture.publish();
    let mut first = request(&fixture, "first", Target::Commit(commit.clone()));
    first.subdir = Some("pkg".into());
    let mut second = first.clone();
    second.name = "second".into();
    second.subdir = Some("./pkg//".into());
    second.target = Target::Ref(RefSpec::Branch("main".into()));
    let events = Mutex::new(Vec::new());
    let checksum = file_checksum(b"works");
    let outputs = fetch_all(
        &cache.store,
        cache.root.path(),
        vec![first, second],
        &cache.options,
        &|event| {
            let kind = match event {
                FetchEvent::Started { name } => (name, "started", cache.store.contains(&checksum)),
                FetchEvent::Fetched { name, .. } => {
                    (name, "fetched", cache.store.contains(&checksum))
                }
                other => panic!("unexpected event: {other:?}"),
            };
            events.lock().unwrap().push(kind);
        },
    );
    assert!(outputs.iter().all(Result::is_ok), "{outputs:?}");
    assert_eq!(
        events.into_inner().unwrap(),
        [
            ("first".into(), "started", false),
            ("second".into(), "started", false),
            ("first".into(), "fetched", true),
            ("second".into(), "fetched", true),
        ]
    );
}

#[test]
fn job_count_extremes_and_empty_requests_work() {
    let mut cache = TestCache::new();
    let fixture = Fixture::new();
    let commit = fixture.commit_files(&[("README.md", b"works", false)]);
    fixture.publish();
    for jobs in [0, usize::MAX] {
        cache.options.jobs = jobs;
        assert!(cache.run(Vec::new()).is_empty());
        let results = cache.run(vec![
            request(&fixture, "one", Target::Commit(commit.clone())),
            request(&fixture, "two", Target::Ref(RefSpec::DefaultBranch)),
        ]);
        assert_eq!(results.len(), 2);
        assert!(results.iter().all(Result::is_ok), "{results:?}");
    }
}

#[test]
fn relative_marketplace_plugins_share_the_marketplace_cache_repository() {
    use crate::marketplace::{Marketplace, Pin, PluginEntry};

    let fixture = Fixture::new();
    let market_url = "https://example.org/market";
    let market_identity = SourceId::parse_git(market_url, None).unwrap();
    let commit = fixture.commit_files(&[(
        ".claude-plugin/marketplace.json",
        br#"{"name":"Tools","metadata":{"pluginRoot":"./plugins//"},"plugins":[
            {"name":"one","source":"./one//"},
            {"name":"two","source":{"source":"local","path":"./two"}},
            {"name":"three","source":"./three/."}
        ]}"#,
        false,
    )]);
    fixture.publish();
    let fetch = FetchUrl::Local(fixture.remote().to_owned());
    let cache = TestCache::new();
    let marketplace_repo = CacheRepo::new(
        cache.root.path(),
        &market_identity,
        cache.options.git.clone(),
    );
    marketplace_repo.ensure_commit(&fetch, &commit).unwrap();
    let market = Marketplace::read(&marketplace_repo, &commit, &market_identity, &fetch).unwrap();
    assert_eq!(market.plugins.len(), 3);
    for (entry, subdir) in
        market
            .plugins
            .into_iter()
            .zip(["plugins/one", "plugins/two", "plugins/three"])
    {
        let PluginEntry::Supported(plugin) = entry else {
            panic!("expected a supported plugin");
        };
        let Pin::Rev(commit) = plugin.pin else {
            panic!("expected a commit pin");
        };
        assert_eq!(
            plugin.source,
            SourceId::parse_git(market_url, Some(subdir)).unwrap()
        );
        assert_eq!(plugin.subdir.as_deref(), Some(subdir));
        let request = FetchRequest {
            name: plugin.name,
            identity: plugin.repo,
            fetch: plugin.fetch,
            subdir: plugin.subdir,
            target: Target::Commit(commit),
            expected: None,
        };
        assert_eq!(
            cache_repo(cache.root.path(), &request, &cache.options).path(),
            marketplace_repo.path()
        );
    }
}

#[test]
fn directory_presence_is_trusted_unless_cached_verification_is_enabled() {
    let mut cache = TestCache::new();
    let fixture = Fixture::new();
    let commit = fixture.commit_files(&[("README.md", b"works", false)]);
    fixture.publish();
    let expected = file_checksum(b"works");
    let tree = cache.store.tree_path(&expected);
    fs::create_dir_all(&tree).unwrap();
    let mut input = request(&fixture, "cache", Target::Commit(commit));
    input.expected = Some(expected.clone());

    assert!(cache.one(input.clone()).unwrap().cached);
    assert!(!tree.join("README.md").exists());
    cache.options.verify_cached = true;
    let error = cache.one(input).unwrap_err();
    assert!(matches!(error, FetchError::Store(_)));
    let direct = Diagnostic::from(cache.store.verify(&expected).unwrap_err());
    let through_fetch = Diagnostic::from(error);
    assert_eq!(through_fetch.headline, direct.headline);
    assert_eq!(through_fetch.causes, direct.causes);
    assert_eq!(through_fetch.help, direct.help);
    assert!(!tree.join("README.md").exists());
    assert!(!cache.root.path().join("git").exists());
}

#[test]
fn one_resolution_snapshots_a_branch_for_different_subdirectories() {
    let mut cache = TestCache::new();
    cache.options.jobs = 1;
    let fixture = Fixture::new();
    let original = fixture.commit_files(&[
        ("a/README.md", b"old a", false),
        ("b/README.md", b"old b", false),
    ]);
    fixture.publish();
    let moved = fixture.commit_files(&[("b/README.md", b"new b", false)]);
    let mut a = request(&fixture, "a", Target::Ref(RefSpec::Branch("main".into())));
    a.subdir = Some("a".into());
    let mut b = a.clone();
    b.name = "b".into();
    b.subdir = Some("b".into());
    let resolutions = std::sync::atomic::AtomicUsize::new(0);
    use std::sync::atomic::Ordering::Relaxed;
    let outputs = fetch_all_impl(
        &cache.store,
        cache.root.path(),
        vec![a, b],
        &cache.options,
        &|_| {},
        &|point| {
            if matches!(point, TestPoint::AfterResolution) && resolutions.fetch_add(1, Relaxed) == 0
            {
                fixture.publish();
            }
        },
    );
    let a = outputs[0].as_ref().unwrap();
    let b = outputs[1].as_ref().unwrap();
    assert_eq!(a.commit, original);
    assert_eq!(b.commit, original);
    assert_eq!(a.checksum, file_checksum(b"old a"));
    assert_eq!(b.checksum, file_checksum(b"old b"));
    assert_eq!(resolutions.load(Relaxed), 1);
    let (_, url) = fixture.cache();
    let repo = CacheRepo::new(cache.root.path(), &a.identity, cache.options.git.clone());
    assert_eq!(repo.head_of(&url, RefSpec::DefaultBranch).unwrap(), moved);
}

#[test]
fn a_tag_moved_after_resolution_still_checks_the_resolved_commit() {
    let cache = TestCache::new();
    let fixture = Fixture::new();
    let old = fixture.commit_files(&[("README.md", b"locked", false)]);
    let resolved = fixture.commit_files(&[("README.md", b"changed", false)]);
    fixture.tag("release", false);
    fixture.publish();
    let mut input = request(&fixture, "tag", Target::Ref(RefSpec::Tag("release".into())));
    input.expected = Some(file_checksum(b"locked"));
    let moved = std::sync::atomic::AtomicBool::new(false);
    use std::sync::atomic::Ordering::Relaxed;
    let output = fetch_all(
        &cache.store,
        cache.root.path(),
        vec![input],
        &cache.options,
        &|event| {
            if matches!(event, FetchEvent::Started { .. }) {
                fixture.run_at(
                    fixture.remote(),
                    ["update-ref", "refs/tags/release", old.as_str()],
                );
                moved.store(true, Relaxed);
            }
        },
    );
    assert!(moved.load(Relaxed));
    let Err(FetchError::ChecksumMismatch { commit, actual, .. }) = &output[0] else {
        panic!("expected a checksum mismatch, got {output:?}");
    };
    assert_eq!(**commit, resolved);
    assert_eq!(*actual, file_checksum(b"changed"));
    cache.assert_no_trees();
}

#[test]
fn fetch_panic_cause_keeps_borrowed_and_owned_strings() {
    let cache = TestCache::new();
    let fixture = Fixture::new();
    let commit = fixture.commit_files(&[("README.md", b"works", false)]);
    fixture.publish();
    for owned in [false, true] {
        let mut outputs = fetch_all_impl(
            &cache.store,
            cache.root.path(),
            vec![request(&fixture, "panic", Target::Commit(commit.clone()))],
            &cache.options,
            &|_| {},
            &|point| {
                if matches!(point, TestPoint::FetchOne) {
                    if owned {
                        std::panic::panic_any(String::from("driver panic detail"));
                    }
                    panic!("driver panic detail");
                }
            },
        );
        let error = outputs.pop().unwrap().unwrap_err();
        assert!(matches!(error, FetchError::Internal { .. }));
        let diagnostic = Diagnostic::from(error);
        assert_eq!(diagnostic.headline, "internal error fetching panic");
        assert_eq!(diagnostic.causes[0], "this is a Knacksack bug");
        assert!(diagnostic.causes.join(" ").contains("driver panic detail"));
    }
    cache.assert_no_trees();
}

#[test]
fn six_commits_of_one_repository_fetch_with_four_jobs() {
    let mut cache = TestCache::new();
    cache.options.jobs = 4;
    assert_eq!(cache.options.lock_timeout, Duration::from_secs(600));
    let fixture = Fixture::new();
    let mut inputs = Vec::new();
    for i in 0..6 {
        let commit = fixture.commit_files(&[("README.md", &[b'A' + i], false)]);
        inputs.push(request(&fixture, "shared", Target::Commit(commit)));
    }
    fixture.publish();
    let outputs = cache.run(inputs);
    for (i, output) in outputs.into_iter().enumerate() {
        assert_eq!(output.unwrap().checksum, file_checksum(&[b'A' + i as u8]));
    }
}

#[cfg(unix)]
#[test]
fn strict_name_policy_reaches_the_store() {
    let mut cache = TestCache::new();
    cache.options.policy = NamePolicy::Strict;
    let fixture = Fixture::new();
    let commit = fixture.commit_files(&[("bad.", b"file", false)]);
    fixture.publish();
    let error = cache
        .one(request(&fixture, "strict", Target::Commit(commit)))
        .unwrap_err();
    assert!(matches!(error, FetchError::Store(_)));
    assert!(Diagnostic::from(error).causes.join(" ").contains("dot"));
    cache.assert_no_trees();
}

#[test]
fn store_cap_surfaces_after_the_git_reader_accepts_the_tree() {
    let mut cache = TestCache::new();
    cache.options.store_limits = Some(store::Limits {
        max_entries: 0,
        ..store::Limits::default()
    });
    let fixture = Fixture::new();
    let commit = fixture.commit_files(&[("README.md", b"file", false)]);
    fixture.publish();
    let error = cache
        .one(request(&fixture, "cap", Target::Commit(commit)))
        .unwrap_err();
    assert!(matches!(error, FetchError::Store(_)));
    assert!(
        Diagnostic::from(error)
            .headline
            .contains("limit of 0 entries")
    );
    cache.assert_no_trees();
}

#[test]
fn escaping_symlink_surfaces_store_diagnostic() {
    let cache = TestCache::new();
    let fixture = Fixture::new();
    fixture.add_symlink("escape", b"../outside");
    let commit = fixture.commit_index();
    fixture.publish();
    let error = cache
        .one(request(&fixture, "symlink", Target::Commit(commit)))
        .unwrap_err();
    assert!(matches!(error, FetchError::Store(_)));
    let diagnostic = Diagnostic::from(error);
    assert!(diagnostic.headline.contains("escape"));
    assert!(!diagnostic.causes.is_empty());
    assert!(!diagnostic.help.is_empty());
    cache.assert_no_trees();
}

#[test]
fn read_limits_surface_in_diagnostic() {
    let mut cache = TestCache::new();
    cache.options.limits.max_file_bytes = 2;
    let fixture = Fixture::new();
    let commit = fixture.commit_files(&[("README.md", b"large", false)]);
    fixture.publish();
    let error = cache
        .one(request(&fixture, "limit", Target::Commit(commit)))
        .unwrap_err();
    assert!(matches!(error, FetchError::Read(_)));
    let diagnostic = Diagnostic::from(error);
    assert!(diagnostic.headline.contains("README.md"));
    assert!(diagnostic.headline.contains("limit of 2"));
    cache.assert_no_trees();
}
