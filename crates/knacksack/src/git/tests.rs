use std::time::Duration;

use super::testutil::Fixture;
use super::*;
use crate::checksum::EntryKind;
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
    fixture.tag("v1", false);
    fixture.branch("old");
    let second = fixture.commit_files(&[("second", b"two", false)]);
    fixture.tag("v2", true);
    fixture.publish();
    let (repo, url) = fixture.cache();
    let tags = repo.list_tags(&url).unwrap();
    assert_eq!(
        tags.iter()
            .map(|tag| (tag.name.as_str(), tag.commit.as_str()))
            .collect::<Vec<_>>(),
        [("v1", first.as_str()), ("v2", second.as_str())]
    );
    for (spec, expected) in [
        (RefSpec::DefaultBranch, &second),
        (RefSpec::Branch("old".into()), &first),
        (RefSpec::Tag("v2".into()), &second),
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
    let repo = repo.with_lock_timeout(Duration::from_millis(30));
    repo.ensure_commit(&url, &sha).unwrap();
    let lock = std::fs::File::open(repo.path().join("ks.lock")).unwrap();
    #[cfg(windows)]
    let lock = {
        drop(lock);
        std::fs::OpenOptions::new()
            .write(true)
            .open(repo.path().join("ks.lock"))
            .unwrap()
    };
    lock.lock().unwrap();
    assert!(matches!(
        repo.ensure_commit(&url, &sha),
        Err(GitError::LockTimeout { .. })
    ));
}

#[test]
fn moved_tag_reports_mismatch_when_requested_object_is_absent() {
    let fixture = Fixture::new();
    fixture.commit_files(&[("f", b"data", false)]);
    fixture.tag("moving", true);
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
    fixture.publish();
    fixture.run_at(fixture.remote(), ["gc", "--prune=now"]);
    assert!(matches!(
        repo.ensure_commit(&url, &stale),
        Err(GitError::CommitMismatch { .. })
    ));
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
        assert!(matches!(
            read_entries(&repo, &sha, None, &limits),
            Err(ReadError::Limit { .. })
        ));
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
    let sha = fixture.commit_files(&[("valid", b"data", false)]);
    let oid = fixture.run_at(fixture.work(), ["rev-parse", &format!("{sha}:valid")]);
    let mut row = format!("100644 blob {}\t", oid.trim()).into_bytes();
    row.extend_from_slice(b"bad-\xff\0");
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
    assert!(matches!(
        read_entries(&repo, &sha, None, &Limits::default()),
        Err(ReadError::NonUtf8Path(_))
    ));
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
