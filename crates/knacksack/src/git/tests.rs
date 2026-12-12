use std::time::Duration;

use super::testutil::Fixture;
use super::*;
use crate::checksum::EntryKind;
use crate::output::diagnostic::Diagnostic;
use crate::source::SourceId;

#[test]
fn rejects_option_like_inputs_and_subdir_traversal_before_git_runs() {
    for url in [
        "-example.org:repo",
        "-user@example.org:repo",
        "ext::ssh test",
        "file:///tmp/repo",
        "http://example.org/repo",
    ] {
        assert!(FetchUrl::parse(url).is_err(), "{url}");
    }

    let tmp = tempfile::tempdir().unwrap();
    let caller = Git::default().with_executable(tmp.path().join("no-git"));
    let identity = SourceId::parse_git("https://example.org/repo", None).unwrap();
    let repo = CacheRepo::new(tmp.path(), &identity, caller);
    let url = FetchUrl::parse("https://example.org/repo").unwrap();
    for name in ["--upload-pack=bad", "next..main", "line\nbreak", "topic*"] {
        assert!(matches!(
            repo.head_of(&url, RefSpec::Branch(name.into())),
            Err(GitError::InvalidRef(_))
        ));
    }
    let commit = "0123456789abcdef0123456789abcdef01234567".parse().unwrap();
    assert!(matches!(
        read_entries(&repo, &commit, Some("x/../y"), &Limits::default()),
        Err(ReadError::InvalidSubdir(_))
    ));
}

#[test]
fn version_parser_enforces_minimum() {
    for version in [
        "git version 2.30",
        "git version 2.54.0 (Apple Git-157)",
        "git version 2.46.0.windows.1",
        "git version 3.0.0",
    ] {
        assert!(process::supported_version(version.as_bytes()), "{version}");
    }
    for version in [
        "git version 2.29.99",
        "git version 1.99",
        "git version 2",
        "something else",
    ] {
        assert!(!process::supported_version(version.as_bytes()), "{version}");
    }
}

#[test]
fn missing_git_has_install_help() {
    let tmp = tempfile::tempdir().unwrap();
    let git = Git::default().with_executable(tmp.path().join("not-installed"));
    let error = git.check_version().unwrap_err();
    assert!(matches!(error, GitError::MissingGit));
    let diagnostic = crate::output::diagnostic::Diagnostic::from(error);
    assert!(
        diagnostic
            .help
            .iter()
            .any(|help| help.contains("install or upgrade"))
    );
}

#[cfg(unix)]
#[test]
fn process_rejects_excessive_version_output() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let shim = tmp.path().join("git");
    std::fs::write(&shim, "#!/bin/sh\nexec head -c 4097 /dev/zero\n").unwrap();
    std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o700)).unwrap();
    let git = Git::default().with_executable(shim);
    assert!(matches!(
        git.check_version(),
        Err(GitError::OutputLimit("stdout"))
    ));
}

#[cfg(unix)]
#[test]
fn timeout_kills_git() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::Instant;
    let tmp = tempfile::tempdir().unwrap();
    let shim = tmp.path().join("git");
    std::fs::write(&shim, "#!/bin/sh\nexec sleep 30\n").unwrap();
    std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o700)).unwrap();
    let git = Git::default()
        .with_executable(shim)
        .with_timeout(Duration::from_millis(100));
    let started = Instant::now();
    assert!(matches!(git.check_version(), Err(GitError::Timeout { .. })));
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn lists_peeled_tags_and_resolves_every_ref_type() {
    let fixture = Fixture::new();
    let first = fixture.commit_files(&[("first", b"one", false)]);
    fixture.run_at(
        fixture.work(),
        ["update-ref", "refs/tags/-v1", first.as_str()],
    );
    fixture.branch("old");
    let second = fixture.commit_files(&[("second", b"two", false)]);
    fixture.tag("v2", true);
    fixture.publish();
    let (repo, url) = fixture.cache();
    let tags = repo.list_tags(&url).unwrap();
    assert_eq!(
        tags.iter()
            .map(|tag| (tag.name.as_str(), tag.commit.as_str(), tag.annotated))
            .collect::<Vec<_>>(),
        [
            ("-v1", first.as_str(), false),
            ("v2", second.as_str(), true)
        ]
    );
    for (spec, expected) in [
        (RefSpec::DefaultBranch, &second),
        (RefSpec::Branch("old".into()), &first),
        (RefSpec::Tag("v2".into()), &second),
        (RefSpec::Tag("-v1".into()), &first),
        (RefSpec::Rev(first.to_string()), &first),
    ] {
        assert_eq!(
            repo.head_of(&url, spec).unwrap().as_str(),
            expected.as_str()
        );
    }
}

#[test]
fn pins_commit_by_sha_across_gc_and_concurrent_access() {
    let fixture = Fixture::new();
    let sha = fixture.commit_files(&[("f", b"data", false)]);
    fixture.publish();
    let (repo, url) = fixture.cache();
    let barrier = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        let first = scope.spawn(|| {
            barrier.wait();
            repo.ensure_commit(&url, &sha).unwrap();
        });
        barrier.wait();
        repo.ensure_commit(&url, &sha).unwrap();
        first.join().unwrap();
    });
    fixture.run_at(repo.path(), ["gc", "--prune=now"]);
    let pin = format!("refs/ks/{sha}");
    assert_eq!(
        fixture.run_at(repo.path(), ["rev-parse", &pin]).trim(),
        sha.as_str()
    );
}

#[test]
fn lock_times_out_while_another_handle_owns_it() {
    let fixture = Fixture::new();
    let sha = fixture.commit_files(&[("f", b"data", false)]);
    fixture.publish();
    let (repo, url) = fixture.cache();
    let repo = repo.with_lock_timeout(Duration::from_millis(50));
    repo.ensure_commit(&url, &sha).unwrap();
    let guard = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(repo.path().join("ks.lock"))
        .unwrap();
    guard.lock().unwrap();
    std::thread::scope(|scope| {
        let waiting = scope.spawn(|| repo.ensure_commit(&url, &sha));
        assert!(matches!(
            waiting.join().unwrap(),
            Err(GitError::LockTimeout { .. })
        ));
        drop(guard);
    });
}

#[test]
fn moved_tag_reports_mismatch_when_requested_object_is_absent() {
    let fixture = Fixture::new();
    fixture.commit_files(&[("f", b"data", false)]);
    fixture.tag("moving", true);
    fixture.branch("other");
    fixture.publish();
    let (repo, url) = fixture.cache();
    let stale = repo.head_of(&url, RefSpec::Tag("moving".into())).unwrap();
    let replacement = fixture.run_at(
        fixture.work(),
        ["commit-tree", "HEAD^{tree}", "-m", "replacement"],
    );
    fixture.run_at(
        fixture.work(),
        ["update-ref", "refs/heads/main", replacement.trim()],
    );
    fixture.tag("moving", true);
    fixture.run_at(fixture.work(), ["branch", "-D", "other"]);
    fixture.run_at(fixture.work(), ["push", "origin", "--delete", "other"]);
    let unrelated = fixture.run_at(
        fixture.work(),
        ["commit-tree", "HEAD^{tree}", "-m", "other branch"],
    );
    fixture.run_at(
        fixture.work(),
        ["update-ref", "refs/heads/z-branch", unrelated.trim()],
    );
    let new_head = fixture.run_at(
        fixture.work(),
        ["commit-tree", "HEAD^{tree}", "-m", "new branch head"],
    );
    fixture.run_at(
        fixture.work(),
        ["update-ref", "refs/heads/main", new_head.trim()],
    );
    fixture.publish();
    fixture.run_at(fixture.remote(), ["gc", "--prune=now"]);
    let error = repo.ensure_commit(&url, &stale).unwrap_err();
    assert!(matches!(error, GitError::CommitMismatch { .. }));
    let diagnostic = Diagnostic::from(error);
    for expected in [stale.as_str(), replacement.trim(), "refs/tags/moving"] {
        assert!(
            diagnostic.headline.contains(expected),
            "{}",
            diagnostic.headline
        );
    }
    assert!(
        fixture
            .run_at(
                repo.path(),
                ["for-each-ref", "refs/ks-fetch", "refs/ks-fetch-tags"]
            )
            .is_empty()
    );
}

#[test]
fn reader_uses_committed_modes_and_ignores_submodules_outside_subdir() {
    let fixture = Fixture::new();
    let base = fixture.commit_files(&[("pkg/run", b"exec", true), ("pkg/data", b"plain", false)]);
    fixture.add_symlink("pkg/link", b"data");
    fixture.add_submodule("other/sub", &base);
    let sha = fixture.commit_index();
    fixture.publish();
    let (repo, url) = fixture.cache();
    repo.ensure_commit(&url, &sha).unwrap();
    let read = || read_entries(&repo, &sha, Some("./pkg//"), &Limits::default());
    let entries = read().unwrap();
    assert_eq!(
        entries
            .iter()
            .map(|e| (e.path.as_str(), e.kind, e.bytes.as_slice()))
            .collect::<Vec<_>>(),
        [
            ("data", EntryKind::File, b"plain".as_slice()),
            ("link", EntryKind::Symlink, b"data".as_slice()),
            ("run", EntryKind::Executable, b"exec".as_slice())
        ]
    );
    fixture.run_at(repo.path(), ["config", "core.fileMode", "false"]);
    assert_eq!(read().unwrap(), entries);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fixture.run_at(fixture.work(), ["checkout-index", "--force", "--all"]);
        assert_ne!(
            std::fs::metadata(fixture.work().join("pkg/run"))
                .unwrap()
                .permissions()
                .mode()
                & 0o111,
            0
        );
        std::fs::set_permissions(
            fixture.work().join("pkg/run"),
            std::fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        assert_eq!(read().unwrap(), entries);
    }
    assert!(
        matches!(read_entries(&repo, &sha, Some("other"), &Limits::default()),
        Err(ReadError::Submodule(path)) if path == "sub")
    );
    assert!(
        matches!(read_entries(&repo, &sha, Some("missing"), &Limits::default()),
        Err(ReadError::MissingSubdir { available, .. }) if available == ["other", "pkg"])
    );
}

#[test]
fn reader_applies_each_limit() {
    let fixture = Fixture::new();
    let sha = fixture.commit_files(&[("first", b"123", false), ("second", b"45", false)]);
    fixture.publish();
    let (repo, url) = fixture.cache();
    repo.ensure_commit(&url, &sha).unwrap();
    for limits in [
        Limits {
            max_entries: 1,
            ..Limits::default()
        },
        Limits {
            max_total_bytes: 4,
            ..Limits::default()
        },
        Limits {
            max_file_bytes: 2,
            ..Limits::default()
        },
    ] {
        let result = read_entries(&repo, &sha, None, &limits);
        assert!(matches!(result, Err(ReadError::Limit { .. })), "{result:?}");
    }
    let exact = Limits {
        max_entries: 2,
        max_total_bytes: 5,
        max_file_bytes: 3,
    };
    assert_eq!(read_entries(&repo, &sha, None, &exact).unwrap().len(), 2);
}

#[test]
fn reader_rejects_non_utf8_path() {
    let fixture = Fixture::new();
    let sha = fixture.commit_files(&[("pkg/valid", b"data", false)]);
    let oid = fixture.run_at(fixture.work(), ["rev-parse", &format!("{sha}:pkg/valid")]);
    let mut row = format!("100644 blob {}\t", oid.trim()).into_bytes();
    row.extend_from_slice(b"bad-\xff\0");
    let pkg = fixture.run_at(fixture.work(), ["rev-parse", &format!("{sha}:pkg")]);
    row.extend_from_slice(format!("040000 tree {}\tpkg\0", pkg.trim()).as_bytes());
    let tree = fixture.run(fixture.work(), ["mktree", "-z"], Some(&row));
    let commit = fixture.run_at(
        fixture.work(),
        ["commit-tree", tree.trim(), "-m", "invalid path"],
    );
    let sha: Commit = commit.trim().parse().unwrap();
    fixture.run_at(
        fixture.work(),
        ["update-ref", "refs/heads/main", sha.as_str()],
    );
    fixture.publish();
    let (repo, url) = fixture.cache();
    repo.ensure_commit(&url, &sha).unwrap();
    let diagnostic =
        Diagnostic::from(read_entries(&repo, &sha, None, &Limits::default()).unwrap_err());
    assert_diagnostic(&diagnostic);
    assert!(diagnostic.headline.contains("bad-�"));
    let entries = read_entries(&repo, &sha, Some("pkg"), &Limits::default()).unwrap();
    assert_eq!(entries[0].path, "valid");
}

#[cfg(unix)]
#[test]
fn reader_matches_checksum_from_checkout() {
    use crate::checksum::{Domain, checksum, entries_from_dir};
    let fixture = Fixture::new();
    fixture.commit_files(&[
        ("pkg/run", b"exec", true),
        ("pkg/data", b"plain\r\n", false),
    ]);
    fixture.add_symlink("pkg/link", b"data");
    let sha = fixture.commit_index();
    fixture.run_at(fixture.work(), ["checkout-index", "--force", "--all"]);
    fixture.publish();
    let (repo, url) = fixture.cache();
    repo.ensure_commit(&url, &sha).unwrap();
    let entries = read_entries(&repo, &sha, Some("pkg"), &Limits::default()).unwrap();
    let checkout = entries_from_dir(&fixture.work().join("pkg")).unwrap();
    assert_eq!(
        checksum(Domain::Tree, &entries).unwrap(),
        checksum(Domain::Tree, &checkout).unwrap()
    );
}

fn assert_diagnostic(diagnostic: &Diagnostic) {
    assert!(!diagnostic.headline.is_empty());
    assert!(
        diagnostic.causes.iter().any(|cause| !cause.is_empty()),
        "{}",
        diagnostic.headline
    );
    assert!(
        diagnostic.help.iter().any(|help| !help.is_empty()),
        "{}",
        diagnostic.headline
    );
}

#[test]
fn unreachable_remote_keeps_git_stderr_and_access_command() {
    let fixture = Fixture::new();
    let (repo, _) = fixture.cache();
    let missing = fixture.remote().with_file_name("missing remote@local.git");
    let url = FetchUrl::Local(missing.clone());
    let head = repo.head_of(&url, RefSpec::DefaultBranch).unwrap_err();
    let oid = "0123456789abcdef0123456789abcdef01234567".parse().unwrap();
    let ensure = repo.ensure_commit(&url, &oid).unwrap_err();
    for error in [head, ensure] {
        let diagnostic = Diagnostic::from(error);
        assert_diagnostic(&diagnostic);
        assert!(
            diagnostic
                .causes
                .join(" ")
                .contains("does not appear to be a git repository")
        );
        assert!(diagnostic.help.join(" ").contains("git ls-remote"));
        assert!(
            diagnostic
                .help
                .join(" ")
                .contains(&*missing.to_string_lossy())
        );
    }
}

#[test]
fn resolving_head_in_an_empty_remote_has_an_empty_repository_hint() {
    let fixture = Fixture::new();
    let (repo, url) = fixture.cache();
    let diagnostic = Diagnostic::from(repo.head_of(&url, RefSpec::DefaultBranch).unwrap_err());
    assert_diagnostic(&diagnostic);
    assert!(diagnostic.causes.join(" ").contains("empty"));
}

#[test]
fn refuses_tag_whose_peeled_object_is_not_a_commit() {
    let fixture = Fixture::new();
    let sha = fixture.commit_files(&[("f", b"data", false)]);
    let blob = fixture.run_at(fixture.work(), ["rev-parse", &format!("{sha}:f")]);
    fixture.run_at(
        fixture.work(),
        ["tag", "-a", "-m", "a blob", "blob", blob.trim()],
    );
    fixture.publish();
    let (repo, url) = fixture.cache();
    let tag = repo.list_tags(&url).unwrap().remove(0);
    assert_eq!(tag.commit.as_str(), blob.trim());
    assert!(tag.annotated);
    let diagnostic = Diagnostic::from(repo.ensure_commit(&url, &tag.commit).unwrap_err());
    assert_diagnostic(&diagnostic);
    assert_eq!(diagnostic.headline, "tag blob does not point at a commit");
}

#[test]
fn reader_limits_the_selected_tree_in_a_large_repository() {
    let fixture = Fixture::new();
    let base = fixture.commit_files(&[("pkg/file", b"data", false)]);
    let oid = fixture.run_at(fixture.work(), ["rev-parse", &format!("{base}:pkg/file")]);
    let pkg = fixture.run_at(fixture.work(), ["rev-parse", &format!("{base}:pkg")]);
    let suffix = "x".repeat(240);
    let rows = (0..3000)
        .map(|index| format!("100644 blob {}\tfile-{index}-{suffix}\n", oid.trim()))
        .collect::<String>();
    let huge = fixture.run(fixture.work(), ["mktree"], Some(rows.as_bytes()));
    let rows = format!(
        "040000 tree {}\tpkg\n040000 tree {}\thuge\n",
        pkg.trim(),
        huge.trim()
    );
    let root = fixture.run(fixture.work(), ["mktree"], Some(rows.as_bytes()));
    let sha = fixture.run_at(
        fixture.work(),
        ["commit-tree", root.trim(), "-m", "large tree"],
    );
    let sha: Commit = sha.trim().parse().unwrap();
    fixture.run_at(
        fixture.work(),
        ["update-ref", "refs/heads/main", sha.as_str()],
    );
    fixture.publish();
    let (repo, url) = fixture.cache();
    repo.ensure_commit(&url, &sha).unwrap();
    let limits = Limits {
        max_entries: 100,
        ..Limits::default()
    };
    assert_eq!(
        read_entries(&repo, &sha, Some("pkg"), &limits).unwrap()[0].path,
        "file"
    );
    for subdir in [None, Some("huge")] {
        let error = read_entries(&repo, &sha, subdir, &limits).unwrap_err();
        assert!(
            matches!(
                error,
                ReadError::Limit {
                    name: "entry count",
                    max: 100,
                    ..
                }
            ),
            "{error:?}"
        );
        assert_diagnostic(&Diagnostic::from(error));
    }
    let error = read_entries(&repo, &sha, Some("missing"), &limits).unwrap_err();
    let diagnostic = Diagnostic::from(error);
    assert_diagnostic(&diagnostic);
    assert!(diagnostic.help.join(" ").contains("subdir"));
    assert!(diagnostic.help.join(" ").contains("pkg"));
}

#[test]
fn a_file_used_as_subdir_is_reported_as_a_file() {
    let fixture = Fixture::new();
    let commit = fixture.commit_files(&[("pkg/readme", b"data", false)]);
    fixture.publish();
    let (repo, url) = fixture.cache();
    repo.ensure_commit(&url, &commit).unwrap();
    let error = read_entries(&repo, &commit, Some("pkg/readme"), &Limits::default()).unwrap_err();
    let diagnostic = Diagnostic::from(error);
    assert_diagnostic(&diagnostic);
    assert!(diagnostic.headline.contains("is a file, not a directory"));
}

#[cfg(unix)]
#[test]
fn marketplace_commit_target_fetches_the_hint_before_wide_fallback() {
    use crate::fetch::{FetchOptions, FetchRequest, Target, fetch_all};
    use crate::marketplace::{Marketplace, Pin, PluginEntry};
    use crate::store::Store;

    let fixture = Fixture::new();
    fixture.commit_files(&[("main", b"default only", false)]);
    fixture.run_at(fixture.work(), ["switch", "--create", "topic"]);
    let topic = fixture.commit_files(&[("feature", b"topic only", false)]);
    fixture.run_at(fixture.work(), ["switch", "main"]);
    let manifest = serde_json::json!({
        "name": "Tools",
        "plugins": [{
            "name": "tool",
            "source": {
                "source": "url",
                "url": "https://example.org/repo",
                "sha": topic.as_str(),
                "ref": "refs/heads/topic"
            }
        }]
    })
    .to_string();
    let main = fixture.commit_files(&[(
        ".claude-plugin/marketplace.json",
        manifest.as_bytes(),
        false,
    )]);
    fixture.publish();
    fixture.run_at(
        fixture.remote(),
        ["config", "uploadpack.allowAnySHA1InWant", "false"],
    );

    let (manifest_repo, url) = fixture.cache();
    manifest_repo.ensure_commit(&url, &main).unwrap();
    let identity = SourceId::parse_git("https://example.org/repo", None).unwrap();
    let market = Marketplace::read(&manifest_repo, &main, &identity, &url).unwrap();
    let PluginEntry::Supported(plugin) = market.plugins.into_iter().next().unwrap() else {
        panic!("expected a supported plugin");
    };
    let Pin::Rev(commit) = plugin.pin else {
        panic!("expected a commit pin");
    };

    let tmp = tempfile::tempdir().unwrap();
    // Some Git versions permit a direct want for an advertised ref tip
    // even when allowAnySHA1InWant is off. Force this server path in the test.
    let git = shim(
        tmp.path(),
        r#"
case " $* " in
    *' fetch '*'+refs/heads/topic:refs/ks-fetch/1 '*) test -f attempted-sha || exit 1;;
    *' fetch '*':refs/ks-fetch/0 '*) : > attempted-sha; echo 'server declined by-SHA fetch' >&2; exit 1;;
    *' fetch '*) echo 'unexpected wide fetch' >&2; exit 1;;
esac
exec git "$@"
"#,
    );
    let store = Store::open(tmp.path()).unwrap();
    let options = FetchOptions {
        git,
        ..FetchOptions::default()
    };
    let request = FetchRequest {
        name: plugin.name,
        identity: plugin.repo,
        fetch: url,
        subdir: plugin.subdir,
        target: Target::Commit(commit),
        expected: None,
    };
    let unhinted = FetchRequest {
        name: "locked".into(),
        target: Target::Commit(topic.as_str().parse().unwrap()),
        ..request.clone()
    };
    let fetched = fetch_all(
        &store,
        tmp.path(),
        vec![unhinted, request],
        &options,
        &|_| {},
    );
    for result in fetched {
        let fetched = result.unwrap();
        assert_eq!(fetched.commit, topic);
        assert_eq!(
            std::fs::read(fetched.tree_path.join("feature")).unwrap(),
            b"topic only"
        );
    }
}

#[cfg(unix)]
fn shim(root: &std::path::Path, script: &str) -> Git {
    use std::os::unix::fs::PermissionsExt;

    let exe = root.join("git-shim");
    std::fs::write(&exe, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
    Git::default()
        .with_env(GitEnv::isolated(root, root.join("empty-config")))
        .with_executable(exe)
}

#[cfg(unix)]
#[test]
fn lists_tags_even_when_the_remote_advertises_unusable_rows() {
    let tmp = tempfile::tempdir().unwrap();
    let git = shim(
        tmp.path(),
        r#"case " $* " in *' --version '*) echo 'git version 2.50'; exit 0;; esac
oid=0123456789abcdef0123456789abcdef01234567
printf '%s\trefs/tags/bad-\377\n%s\trefs/tags/control-\001\n%s\trefs/tags/bad..tag\n%s\trefs/tags/good\n' "$oid" "$oid" "$oid" "$oid"
echo 'malformed row'"#,
    );
    let id = SourceId::parse_git("https://example.org/repo", None).unwrap();
    let repo = CacheRepo::new(tmp.path(), &id, git);
    let url = FetchUrl::parse("https://example.org/repo").unwrap();
    let tags = repo.list_tags(&url).unwrap();
    assert_eq!(
        tags.iter().map(|tag| tag.name.as_str()).collect::<Vec<_>>(),
        ["good"]
    );
}

#[cfg(unix)]
#[test]
fn remote_diagnostic_redacts_credentials_and_truncates_stderr() {
    let tmp = tempfile::tempdir().unwrap();
    let git = shim(
        tmp.path(),
        r#"case " $* " in *' --version '*) echo 'git version 2.50'; exit 0;; esac
error='   rejected https://private-user:private-password@example.org/repo and ssh://another@another.example/repo'
printf '%s\n' "$error" >&2
head -c "$((2047 - ${#error}))" /dev/zero | tr '\000' x >&2
printf 'after-cap' >&2
exit 1"#,
    );
    let id = SourceId::parse_git("https://example.org/repo", None).unwrap();
    let repo = CacheRepo::new(tmp.path(), &id, git);
    let url = FetchUrl::parse("https://private-user:private-password@example.org/repo").unwrap();
    let diagnostic = Diagnostic::from(repo.head_of(&url, RefSpec::DefaultBranch).unwrap_err());
    assert_diagnostic(&diagnostic);
    let cause = &diagnostic.causes[0];
    assert!(cause.starts_with("rejected "));
    assert!(cause.contains("https://example.org/repo"));
    assert!(cause.len() <= 2048);
    let all = format!("{cause} {}", diagnostic.help.join(" "));
    for secret in ["private-user", "private-password", "another@", "after-cap"] {
        assert!(!all.contains(secret));
    }
    assert!(all.contains(&url.ls_remote_command().unwrap()));
}

#[cfg(unix)]
#[test]
fn git_and_resolver_errors_share_the_ssh_retry_command() {
    use crate::resolve::{catalog::CatalogError, explain, solve::SolveError};

    let tmp = tempfile::tempdir().unwrap();
    let git = shim(
        tmp.path(),
        r#"case " $* " in *' --version '*) echo 'git version 2.50'; exit 0;; esac
echo 'repository unavailable' >&2
exit 1"#,
    );
    let transport = "ssh://git@host/o/r";
    let source = SourceId::parse_git(transport, None).unwrap();
    let fetch = FetchUrl::parse(transport).unwrap();
    let repo = CacheRepo::new(tmp.path(), &source, git);
    let process = Diagnostic::from(repo.head_of(&fetch, RefSpec::DefaultBranch).unwrap_err());
    let resolver = explain(&SolveError::Catalog {
        error: CatalogError::Source {
            source,
            message: process.causes.join(" "),
        },
        fetch: Some(fetch),
    });
    let command = "git ls-remote ssh://git@host/o/r";
    assert!(process.help.join(" ").contains(command));
    assert!(resolver.help.join(" ").contains(command));
}

#[cfg(unix)]
#[test]
fn xcode_install_shim_is_missing_git() {
    let tmp = tempfile::tempdir().unwrap();
    let git = shim(
        tmp.path(),
        "echo 'xcode-select: note: No developer tools were found' >&2\nexit 1",
    );
    let error = git.check_version().unwrap_err();
    assert!(matches!(error, GitError::MissingGit));
    assert_diagnostic(&Diagnostic::from(error));
}

#[cfg(unix)]
#[test]
fn subprocess_stderr_limit_catches_a_flood() {
    let tmp = tempfile::tempdir().unwrap();
    let git = shim(tmp.path(), "exec yes flood >&2").with_timeout(Duration::from_secs(10));
    let start = std::time::Instant::now();
    assert!(matches!(
        git.check_version(),
        Err(GitError::OutputLimit("stderr"))
    ));
    assert!(start.elapsed() < Duration::from_secs(3));
}

#[cfg(unix)]
#[test]
fn lingering_process_does_not_hold_stdout_until_the_command_timeout() {
    let tmp = tempfile::tempdir().unwrap();
    let git = shim(tmp.path(), "sleep 20 &\necho 'git version 2.50'")
        .with_timeout(Duration::from_secs(10));
    let start = std::time::Instant::now();
    git.check_version().unwrap();
    assert!(start.elapsed() < Duration::from_secs(4));
}

#[cfg(unix)]
#[test]
fn prefers_system_kill_to_a_failing_path_entry() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::process::Command;

    const CHILD: &str = "KNACKSACK_TEST_KILL_PATH";
    if std::env::var_os(CHILD).is_none() {
        if !["/bin/kill", "/usr/bin/kill"]
            .iter()
            .any(|path| Path::new(path).is_file())
        {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let kill = tmp.path().join("kill");
        fs::write(&kill, "#!/bin/sh\nexit 1\n").unwrap();
        fs::set_permissions(kill, fs::Permissions::from_mode(0o700)).unwrap();
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "git::tests::prefers_system_kill_to_a_failing_path_entry",
            ])
            .env("PATH", tmp.path())
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
        return;
    }

    let tmp = tempfile::tempdir().unwrap();
    let git = shim(tmp.path(), "/bin/sleep 3 &\necho 'git version 2.50'");
    git.check_version().unwrap();
}

#[cfg(unix)]
#[test]
fn timeout_kills_a_grandchild() {
    let tmp = tempfile::tempdir().unwrap();
    let pidfile = tmp.path().join("pid");
    let git = shim(
        tmp.path(),
        &format!("sleep 20 &\necho $! > '{}'\nwait", pidfile.display()),
    )
    .with_timeout(Duration::from_millis(1500));
    let diagnostic = Diagnostic::from(git.check_version().unwrap_err());
    assert_diagnostic(&diagnostic);
    assert!(diagnostic.headline.contains("git --version"));
    assert!(diagnostic.headline.contains("1.5"));
    let pid = std::fs::read_to_string(pidfile).unwrap();
    let pid = pid.trim();
    let start = std::time::Instant::now();
    loop {
        let status = std::process::Command::new("kill")
            .args(["-0", pid])
            .env("LC_ALL", "C")
            .output()
            .unwrap();
        if !status.status.success() {
            let stderr = String::from_utf8_lossy(&status.stderr);
            assert!(
                stderr.to_ascii_lowercase().contains("no such process"),
                "{stderr}"
            );
            break;
        }
        if zombie(pid) {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "sleep {pid} is still running"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(unix)]
#[test]
fn global_filters_do_not_run_when_reading_committed_blobs() {
    let fixture = Fixture::new();
    let sha = fixture.commit_files(&[
        (
            ".gitattributes",
            b"*.txt filter=marker diff=marker\n",
            false,
        ),
        ("pkg/asset.txt", b"raw\r\n", false),
    ]);
    fixture.publish();
    let tmp = tempfile::tempdir().unwrap();
    let marker = tmp.path().join("filter-ran");
    let config = tmp.path().join("config");
    let command = format!("touch '{}' && cat", marker.display());
    std::fs::write(
        &config,
        format!(
            "[filter \"marker\"]\n clean = {command}\n smudge = {command}\n required = true\n[diff \"marker\"]\n textconv = {command}\n"
        ),
    ).unwrap();
    let git = Git::default().with_env(GitEnv::isolated(tmp.path(), &config));
    let id = SourceId::parse_git("https://example.org/repo", None).unwrap();
    let repo = CacheRepo::new(tmp.path(), &id, git);
    let url = FetchUrl::Local(fixture.remote().to_owned());
    repo.ensure_commit(&url, &sha).unwrap();
    let entries = read_entries(&repo, &sha, Some("pkg"), &Limits::default()).unwrap();
    assert_eq!(entries[0].bytes, b"raw\r\n");
    assert!(!marker.exists());
}

#[cfg(unix)]
#[test]
fn remote_arguments_are_original_and_passed_after_end_of_options() {
    let tmp = tempfile::tempdir().unwrap();
    let git = shim(
        tmp.path(),
        r#"
case " $* " in *' --version '*) echo 'git version 2.50'; exit 0;; esac
while [ "$1" != "--" ]; do shift; done
shift
case "$1" in
    https://example.org/group/repo|ssh://user@example.org:2222/group/repo) ;;
    *) exit 13 ;;
esac
printf '0123456789abcdef0123456789abcdef01234567\tHEAD\n'
"#,
    );
    let id = SourceId::parse_git("https://example.org/repo", None).unwrap();
    let repo = CacheRepo::new(tmp.path(), &id, git);
    for address in [
        "https://example.org/group/repo",
        "ssh://user@example.org:2222/group/repo",
    ] {
        let url = FetchUrl::parse(address).unwrap();
        assert_eq!(
            repo.head_of(&url, RefSpec::DefaultBranch).unwrap().as_str(),
            "0123456789abcdef0123456789abcdef01234567"
        );
    }
}

#[cfg(unix)]
#[test]
fn full_fetch_pins_a_commit_without_leaving_fetched_branch_or_tag_refs() {
    let fixture = Fixture::new();
    let old = fixture.commit_files(&[("f", b"old", false)]);
    fixture.commit_files(&[("f", b"new", false)]);
    fixture.tag("v1", true);
    fixture.branch("topic");
    fixture.publish();
    let tmp = tempfile::tempdir().unwrap();
    let git = shim(
        tmp.path(),
        r#"
case " $* " in *' fetch '*' --depth=1 '*) echo 'server declined shallow fetch' >&2; exit 1;; esac
exec git "$@"
"#,
    )
    .with_env(GitEnv::isolated(tmp.path(), tmp.path().join("config")));
    let id = SourceId::parse_git("https://example.org/repo", None).unwrap();
    let repo = CacheRepo::new(tmp.path(), &id, git);
    let url = FetchUrl::Local(fixture.remote().to_owned());
    repo.ensure_commit(&url, &old).unwrap();
    let refs = fixture.run_at(repo.path(), ["for-each-ref", "--format=%(refname)"]);
    assert_eq!(refs.trim(), format!("refs/ks/{old}"));
}

#[cfg(unix)]
#[test]
fn git_process_scrubs_poisoned_environment_and_keeps_transport_settings() {
    let fixture = Fixture::new();
    let sha = fixture.commit_files(&[("f", b"data", false)]);
    fixture.publish();
    let tmp = tempfile::tempdir().unwrap();
    let poisoned = [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_COMMON_DIR",
        "GIT_NAMESPACE",
        "GIT_SHALLOW_FILE",
        "GIT_CONFIG_COUNT",
        "GIT_CONFIG_KEY_42",
        "GIT_CONFIG_VALUE_42",
        "GIT_CONFIG_PARAMETERS",
        "GIT_EXEC_PATH",
        "GIT_EXTERNAL_DIFF",
        "GIT_DIFF_OPTS",
        "GIT_PAGER",
        "GIT_EDITOR",
        "GIT_SEQUENCE_EDITOR",
    ];
    let mut env = GitEnv::isolated(tmp.path(), tmp.path().join("config"));
    let mut script = String::new();
    for key in poisoned {
        env = env.with_child_var(key, "poison");
        script.push_str(&format!("[ -z \"${{{key}+set}}\" ] || exit 21\n"));
    }
    for key in [
        "GIT_SSH_COMMAND",
        "GIT_SSL_CAINFO",
        "GIT_CURL_VERBOSE",
        "GIT_HTTP_USER_AGENT",
        "HTTPS_PROXY",
    ] {
        env = env.with_child_var(key, "kept");
        script.push_str(&format!("[ \"${{{key}}}\" = kept ] || exit 22\n"));
    }
    script.push_str(
        r#"
case "$*" in
    *ls-remote*|*--version*)
        [ "$GIT_CEILING_DIRECTORIES" = "$(pwd -P)" ] || exit 23
        git rev-parse --git-dir >/dev/null 2>&1 && exit 24 ;;
esac
exec git "$@"
"#,
    );
    let git = shim(tmp.path(), &script).with_env(env);
    let id = SourceId::parse_git("https://example.org/repo", None).unwrap();
    let repo = CacheRepo::new(tmp.path(), &id, git);
    let url = FetchUrl::Local(fixture.remote().to_owned());
    assert_eq!(repo.head_of(&url, RefSpec::DefaultBranch).unwrap(), sha);
    repo.ensure_commit(&url, &sha).unwrap();
    assert_eq!(
        read_entries(&repo, &sha, None, &Limits::default()).unwrap()[0].path,
        "f"
    );
}

#[test]
fn hook_path_uses_the_platform_null_device() {
    assert_eq!(
        process::HOOKS_PATH,
        if cfg!(windows) {
            "core.hooksPath=NUL"
        } else {
            "core.hooksPath=/dev/null"
        }
    );
}

#[cfg(unix)]
fn zombie(pid: &str) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .ok()
        .and_then(|status| {
            status
                .rsplit_once(") ")
                .map(|(_, fields)| fields.starts_with("Z "))
        })
        .unwrap_or(false)
}

#[cfg(unix)]
#[test]
fn subprocess_stdout_limit_catches_a_flood() {
    let tmp = tempfile::tempdir().unwrap();
    let git = shim(tmp.path(), "exec yes flood").with_timeout(Duration::from_secs(10));
    let start = std::time::Instant::now();
    assert!(matches!(
        git.check_version(),
        Err(GitError::OutputLimit("stdout"))
    ));
    assert!(start.elapsed() < Duration::from_secs(3));
}

#[test]
fn git_errors_render_a_headline_cause_and_help() {
    let errors = [
        GitError::MissingGit,
        GitError::UnsupportedVersion,
        GitError::Timeout {
            command: "git fetch".into(),
            duration: Duration::from_secs(2),
        },
        GitError::LockTimeout {
            path: "git/ks.lock".into(),
        },
        GitError::OutputLimit("stdout"),
        GitError::Io(std::io::Error::other("failed fixture read")),
        GitError::Termination(std::io::Error::other("failed fixture kill")),
        GitError::InvalidOutput("missing ref name"),
        GitError::InvalidRef("bad..name".into()),
        GitError::RefNotFound("HEAD".into()),
        GitError::RefNotFound("refs/heads/topic".into()),
        GitError::TagNotCommit {
            name: "v1".into(),
            kind: "tree".into(),
        },
        GitError::CommitMismatch {
            expected: "abc".into(),
            actual: Some("def".into()),
            reference: "refs/tags/v1".into(),
        },
    ];
    for error in errors {
        assert_diagnostic(&error.into());
    }
}

#[test]
fn read_errors_render_a_headline_cause_and_help() {
    let errors = [
        ReadError::Git(GitError::OutputLimit("stdout")),
        ReadError::InvalidSubdir(crate::source::SourceError::InvalidSubdir),
        ReadError::MissingSubdir {
            subdir: "pkg".into(),
            available: vec![],
        },
        ReadError::MissingSubdir {
            subdir: "pkg".into(),
            available: vec!["packages".into()],
        },
        ReadError::NonUtf8Path("path-�".into()),
        ReadError::Submodule("vendor/example".into()),
        ReadError::UnsupportedMode {
            path: "f".into(),
            mode: "160001".into(),
        },
        ReadError::Limit {
            path: "f".into(),
            name: "file byte",
            max: 100,
        },
    ];
    for error in errors {
        assert_diagnostic(&error.into());
    }
}
