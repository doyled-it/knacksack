//! Store policy and extraction tests.

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use super::{Limits, NamePolicy, Store, StoreEnv, cache_dir, policy::check_entries};
#[cfg(unix)]
use crate::checksum::entries_from_dir;
use crate::checksum::{Domain, Entry, EntryKind, checksum};
use crate::output::diagnostic::Diagnostic;

fn file(path: &str, bytes: &[u8]) -> Entry {
    Entry {
        path: path.into(),
        kind: EntryKind::File,
        bytes: bytes.into(),
    }
}

fn link(path: &str, target: &[u8]) -> Entry {
    Entry {
        kind: EntryKind::Symlink,
        ..file(path, target)
    }
}

#[test]
fn resolves_all_platform_defaults_and_absolute_override() {
    let scratch = tempfile::tempdir().unwrap();
    let home = scratch.path().join("home");
    let local = scratch.path().join("local");
    let custom = scratch.path().join("override");

    for (is_windows, is_macos, expected) in [
        (false, false, home.join(".cache").join("knacksack")),
        (
            false,
            true,
            home.join("Library").join("Caches").join("knacksack"),
        ),
        (true, false, local.join("knacksack").join("cache")),
    ] {
        let mut env = StoreEnv {
            knacksack_cache_dir: None,
            home: Some(home.clone()),
            local_app_data: Some(local.clone()),
            is_windows,
            is_macos,
        };
        assert_eq!(cache_dir(&env).unwrap(), expected);
        env.knacksack_cache_dir = Some(PathBuf::new());
        assert_eq!(cache_dir(&env).unwrap(), expected);
        env.knacksack_cache_dir = Some(custom.clone());
        assert_eq!(cache_dir(&env).unwrap(), custom);
        env.knacksack_cache_dir = Some("relative".into());
        let error = Diagnostic::from(cache_dir(&env).unwrap_err());
        assert_eq!(error.headline, "KNACKSACK_CACHE_DIR must be absolute");
        assert_eq!(error.help, ["set KNACKSACK_CACHE_DIR to an absolute path"]);
    }
}

#[test]
fn missing_or_relative_platform_base_has_cache_override_help() {
    for env in [
        StoreEnv::default(),
        StoreEnv {
            home: Some("relative".into()),
            ..StoreEnv::default()
        },
        StoreEnv {
            is_windows: true,
            local_app_data: Some(PathBuf::new()),
            ..StoreEnv::default()
        },
    ] {
        let error = Diagnostic::from(cache_dir(&env).unwrap_err());
        assert_eq!(
            error.headline,
            "cannot locate the knacksack cache directory"
        );
        assert_eq!(error.help, ["set KNACKSACK_CACHE_DIR to an absolute path"]);
    }
}

#[test]
fn rejects_unsafe_names_with_exact_diagnostics() {
    for (path, rule) in [
        (".git/config", "'.git' segment"),
        ("nested/.GiT/config", "'.git' segment"),
        ("nested/a\\b", "backslash"),
        ("nested/../b", "'..' segment"),
        ("nested/./b", "'.' segment"),
        ("/absolute", "absolute path"),
        ("C:/absolute", "absolute path"),
        ("", "empty segment"),
        ("nested//b", "empty segment"),
        ("nested/a\0b", "NUL byte"),
    ] {
        let error =
            check_entries(&[file(path, b"")], NamePolicy::Host, Limits::default()).unwrap_err();
        assert_eq!(
            Diagnostic::from(error).headline,
            format!("invalid package path {path:?} ({rule})")
        );
    }
}

#[test]
fn windows_rules_apply_only_to_windows_or_strict_policy() {
    for (path, rule) in [
        ("nested/CON.txt", "Windows reserved device name"),
        ("prn", "Windows reserved device name"),
        ("aux.tar.gz", "Windows reserved device name"),
        ("NuL", "Windows reserved device name"),
        ("com1", "Windows reserved device name"),
        ("COM9.sh", "Windows reserved device name"),
        ("lpt1", "Windows reserved device name"),
        ("lpt9.txt", "Windows reserved device name"),
        ("ends./file", "Windows trailing dot or space"),
        ("ends ", "Windows trailing dot or space"),
        ("c:drive-relative", "Windows colon"),
        ("x/stream:name", "Windows colon"),
        ("nested/GiT~1/config", "Windows short name for '.git'"),
    ] {
        let entries = [file(path, b"")];
        let error = check_entries(&entries, NamePolicy::Strict, Limits::default()).unwrap_err();
        assert_eq!(
            Diagnostic::from(error).headline,
            format!("invalid package path {path:?} ({rule})")
        );
        assert_eq!(
            check_entries(&entries, NamePolicy::Host, Limits::default()).is_err(),
            cfg!(windows)
        );
    }
    for path in ["COM0.txt", "com10", "LPT0", "LPT10"] {
        check_entries(&[file(path, b"")], NamePolicy::Strict, Limits::default()).unwrap();
    }
}

#[test]
fn rejects_unicode_case_collisions_and_directory_aliases() {
    for (one, two, first, second) in [
        ("Über.md", "über.md", "Über.md", "über.md"),
        ("Docs/a", "docs/b", "Docs", "docs"),
        ("Docs", "docs/b", "Docs", "docs"),
    ] {
        let entries = [file(one, b"a"), file(two, b"b")];
        let error = check_entries(&entries, NamePolicy::Host, Limits::default()).unwrap_err();
        assert_eq!(
            Diagnostic::from(error).headline,
            format!("package paths {first:?} and {second:?} collide by case")
        );
    }
    let scratch = tempfile::tempdir().unwrap();
    let cache = scratch.path().join("cache");
    let store = Store::open(&cache).unwrap();
    let entries = [file("FILE", b"a"), file("file", b"b")];
    let expected = checksum(Domain::Tree, &entries).unwrap();
    assert!(
        store
            .add_tree(&entries, &expected, NamePolicy::Host, Limits::default())
            .is_err()
    );
    assert!(!cache.exists());
}

#[test]
fn rejects_unsafe_symlink_targets_and_children() {
    for (target, rule) in [
        (&b""[..], "empty target"),
        (b"x\0y", "NUL byte in target"),
        (b"/absolute", "absolute target"),
        (b"C:/absolute", "absolute target"),
        (b"../outside", "target leaves the package root"),
        (b"s", "target loops"),
    ] {
        let error =
            check_entries(&[link("s", target)], NamePolicy::Host, Limits::default()).unwrap_err();
        assert_eq!(
            Diagnostic::from(error).headline,
            format!("invalid package symlink \"s\" ({rule})")
        );
    }
    let error = check_entries(
        &[link("s", b"."), file("s/child", b"")],
        NamePolicy::Host,
        Limits::default(),
    )
    .unwrap_err();
    assert_eq!(
        Diagnostic::from(error).headline,
        "package path \"s/child\" is inside symlink \"s\""
    );
}

#[test]
fn resolves_symlink_chains_segment_by_segment() {
    for target in [b"d/e/../..".as_slice(), b"d/e/.."] {
        let error = check_entries(
            &[link("d/e", b".."), link("l", target)],
            NamePolicy::Host,
            Limits::default(),
        )
        .unwrap_err();
        assert_eq!(
            Diagnostic::from(error).headline,
            "invalid package symlink \"l\" (target leaves the package root)"
        );
    }
    check_entries(
        &[link("d/e", b".."), link("l", b"d/e/missing")],
        NamePolicy::Host,
        Limits::default(),
    )
    .unwrap();

    let entries: Vec<_> = (0..=40)
        .map(|i| link(&i.to_string(), (i + 1).to_string().as_bytes()))
        .collect();
    let error = check_entries(&entries, NamePolicy::Host, Limits::default()).unwrap_err();
    assert_eq!(
        Diagnostic::from(error).headline,
        "invalid package symlink \"0\" (target exceeds 40 symlinks)"
    );
    check_entries(&entries[1..], NamePolicy::Host, Limits::default()).unwrap();
}

#[test]
fn enforces_entry_total_and_per_file_caps() {
    let defaults = Limits::default();
    assert_eq!(defaults.max_entries, 20_000);
    assert_eq!(defaults.max_total_bytes, 256 * 1024 * 1024);
    assert_eq!(defaults.max_file_bytes, 64 * 1024 * 1024);
    let entries = [file("a", b"abc"), file("b", b"de")];
    for (limits, headline) in [
        (
            Limits {
                max_entries: 1,
                ..defaults
            },
            "package exceeds the limit of 1 entries",
        ),
        (
            Limits {
                max_total_bytes: 4,
                ..defaults
            },
            "package exceeds the total size limit of 4 bytes at \"b\"",
        ),
        (
            Limits {
                max_file_bytes: 2,
                ..defaults
            },
            "package file \"a\" exceeds the size limit of 2 bytes",
        ),
    ] {
        let error = check_entries(&entries, NamePolicy::Host, limits).unwrap_err();
        assert_eq!(Diagnostic::from(error).headline, headline);
    }
    check_entries(
        &entries,
        NamePolicy::Host,
        Limits {
            max_entries: 2,
            max_total_bytes: 5,
            max_file_bytes: 3,
        },
    )
    .unwrap();
}

#[test]
fn adds_a_tree_with_the_original_bytes_and_modes_and_reuses_it() {
    let scratch = tempfile::tempdir().unwrap();
    let cache = scratch.path().join("cache");
    let store = Store::open(&cache).unwrap();
    let entries = [
        file("bin/tool", b"hello\n"),
        Entry {
            kind: EntryKind::Executable,
            ..file("bin/run", b"#!/bin/sh\n")
        },
    ];
    let expected = checksum(Domain::Tree, &entries).unwrap();
    let digest = expected.to_string();
    let hex = digest.strip_prefix("sha256:").unwrap();
    let tree = cache.join("store/v1/trees").join(&hex[..2]).join(hex);
    assert_eq!(tree, store.tree_path(&expected));
    assert!(!store.contains(&expected));
    let add = || {
        store
            .add_tree(&entries, &expected, NamePolicy::Host, Limits::default())
            .unwrap()
    };
    assert_eq!(add(), tree);
    assert!(store.contains(&expected));
    assert_eq!(fs::read(tree.join("bin/tool")).unwrap(), b"hello\n");
    assert_eq!(fs::read(tree.join("bin/run")).unwrap(), b"#!/bin/sh\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for (path, expected_mode) in [("bin/tool", 0o644), ("bin/run", 0o755)] {
            assert_eq!(
                fs::metadata(tree.join(path)).unwrap().permissions().mode() & 0o777,
                expected_mode
            );
        }
        let read_back = entries_from_dir(&tree).unwrap();
        assert_eq!(checksum(Domain::Tree, &read_back).unwrap(), expected);
    }
    assert_eq!(add(), tree);
    assert_eq!(fs::read_dir(cache.join("store/v1/tmp")).unwrap().count(), 0);
}

#[test]
fn checksum_mismatch_writes_nothing() {
    let scratch = tempfile::tempdir().unwrap();
    let cache = scratch.path().join("cache");
    let store = Store::open(&cache).unwrap();
    let wrong = checksum(Domain::Tree, &[file("b", b"")]).unwrap();
    let error = store
        .add_tree(
            &[file("a", b"")],
            &wrong,
            NamePolicy::Host,
            Limits::default(),
        )
        .unwrap_err();
    assert_eq!(
        Diagnostic::from(error).headline,
        "package tree checksum mismatch"
    );
    assert!(!cache.exists());
}

#[test]
fn concurrent_adds_publish_one_tree_with_no_temporary_directories() {
    let scratch = tempfile::tempdir().unwrap();
    let cache = scratch.path().join("cache");
    let store = Store::open(&cache).unwrap();
    for entries in [vec![file("dir/file", b"same payload")], vec![]] {
        let expected = checksum(Domain::Tree, &entries).unwrap();
        let barrier = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            let add = || {
                barrier.wait();
                store
                    .add_tree(&entries, &expected, NamePolicy::Host, Limits::default())
                    .unwrap()
            };
            let threads: Vec<_> = (0..8).map(|_| scope.spawn(add)).collect();
            for thread in threads {
                assert_eq!(thread.join().unwrap(), store.tree_path(&expected));
            }
        });
        let tree = store.tree_path(&expected);
        assert_eq!(fs::read_dir(tree.parent().unwrap()).unwrap().count(), 1);
        assert_eq!(fs::read_dir(cache.join("store/v1/tmp")).unwrap().count(), 0);
    }
}

#[test]
fn changed_extracted_tree_is_not_published() {
    let scratch = tempfile::tempdir().unwrap();
    let cache = scratch.path().join("cache");
    let store = Store::open(&cache).unwrap();
    let entries = [file("a", b"a")];
    let expected = checksum(Domain::Tree, &entries).unwrap();
    let error = store
        .add_tree_with(
            &entries,
            &expected,
            NamePolicy::Host,
            Limits::default(),
            |tmp| {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    assert_eq!(
                        fs::metadata(tmp).unwrap().permissions().mode() & 0o777,
                        0o700
                    );
                }
                fs::write(tmp.join("a"), b"different").unwrap();
            },
        )
        .unwrap_err();
    assert_eq!(
        Diagnostic::from(error).headline,
        "extracted package tree checksum mismatch"
    );
    assert!(!store.contains(&expected));
    assert_eq!(fs::read_dir(cache.join("store/v1/tmp")).unwrap().count(), 0);
}

#[test]
fn sweep_only_removes_stale_temporary_directories() {
    let scratch = tempfile::tempdir().unwrap();
    let cache = scratch.path().join("cache");
    let store = Store::open(&cache).unwrap();
    let tmp = cache.join("store/v1/tmp");
    store.sweep_stale(Duration::ZERO).unwrap();
    assert!(!cache.exists());
    let stale = tmp.join("stale");
    let fresh = tmp.join("fresh");
    fs::create_dir_all(&stale).unwrap();
    fs::create_dir(&fresh).unwrap();
    let mut options = fs::OpenOptions::new();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        const FILE_WRITE_ATTRIBUTES: u32 = 0x0100;
        options
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .access_mode(FILE_WRITE_ATTRIBUTES);
    }
    options
        .read(true)
        .open(&stale)
        .unwrap()
        .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000))
        .unwrap();
    fs::write(tmp.join("file"), b"leave alone").unwrap();
    store.sweep_stale(Duration::from_secs(60)).unwrap();
    assert!(!stale.exists());
    assert!(fresh.is_dir());
    assert!(tmp.join("file").is_file());
}

#[cfg(unix)]
#[test]
fn accepted_random_symlink_graphs_stay_inside_after_extraction() {
    let scratch = tempfile::tempdir().unwrap();
    let store = Store::open(scratch.path()).unwrap();
    let mut state: u64 = 0xa076_1d64_78bd_642f;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state as usize
    };
    let targets_at_root: &[&[u8]] = &[
        b"d",
        b"d/e",
        b"l",
        b"m",
        b"d/e/..",
        b"d/e/../..",
        b"d/../data",
        b"data",
    ];
    let targets_in_dir: &[&[u8]] = &[b".", b"..", b"../l", b"../m", b"e", b"../l/..", b"../data"];
    let mut accepted = 0;
    let mut rejected = 0;
    for _ in 0..512 {
        let mut pick = |targets: &[&'static [u8]]| targets[next() % targets.len()];
        let entries = [
            file("data/payload", b"payload"),
            link("d/e", pick(targets_in_dir)),
            link("l", pick(targets_at_root)),
            link("m", pick(targets_at_root)),
        ];
        if check_entries(&entries, NamePolicy::Host, Limits::default()).is_err() {
            rejected += 1;
            continue;
        }
        let expected = checksum(Domain::Tree, &entries).unwrap();
        let tree = store
            .add_tree(&entries, &expected, NamePolicy::Host, Limits::default())
            .unwrap()
            .canonicalize()
            .unwrap();
        for entry in &entries[1..] {
            let target = tree.join(&entry.path).canonicalize().unwrap();
            assert!(target.starts_with(&tree), "{entries:?}: {target:?}");
        }
        accepted += 1;
    }
    assert!(
        accepted > 5 && rejected > 5,
        "{accepted} accepted, {rejected} rejected"
    );
}

#[cfg(windows)]
#[test]
fn refuses_windows_symlinks_with_help_without_writing() {
    let scratch = tempfile::tempdir().unwrap();
    let cache = scratch.path().join("cache");
    let store = Store::open(&cache).unwrap();
    let entries = [link("s", b".")];
    let expected = checksum(Domain::Tree, &entries).unwrap();
    let error = Diagnostic::from(
        store
            .add_tree(&entries, &expected, NamePolicy::Host, Limits::default())
            .unwrap_err(),
    );
    assert_eq!(
        error.headline,
        "cannot extract package symlink \"s\" on Windows"
    );
    assert_eq!(error.help, ["enable Developer Mode or remove the symlink"]);
    assert!(!cache.exists());
}

#[cfg(unix)]
#[test]
fn native_lookup_refuses_symlink_escape_through_case_alias() {
    let scratch = tempfile::tempdir().unwrap();
    fs::write(scratch.path().join("alias"), b"").unwrap();
    if !scratch.path().join("ALIAS").is_file() {
        return;
    }

    let cache = scratch.path().join("cache");
    let store = Store::open(&cache).unwrap();
    let entries = [link("d/e", b".."), link("l", b"d/E/..")];
    check_entries(&entries, NamePolicy::Host, Limits::default()).unwrap();
    let expected = checksum(Domain::Tree, &entries).unwrap();
    let error = store
        .add_tree(&entries, &expected, NamePolicy::Host, Limits::default())
        .unwrap_err();
    assert_eq!(
        Diagnostic::from(error).headline,
        "invalid package symlink \"l\" (target leaves the package root)"
    );
    assert!(!store.contains(&expected));
    assert_eq!(fs::read_dir(cache.join("store/v1/tmp")).unwrap().count(), 0);
}

#[test]
fn publish_collision_with_file_preserves_file_and_discards_stage() {
    let scratch = tempfile::tempdir().unwrap();
    let cache = scratch.path().join("cache");
    let store = Store::open(&cache).unwrap();
    let entries = [file("a", b"a")];
    let expected = checksum(Domain::Tree, &entries).unwrap();
    let target = store.tree_path(&expected);
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::write(&target, b"preexisting").unwrap();
    assert!(!store.contains(&expected));

    let error = store
        .add_tree(&entries, &expected, NamePolicy::Host, Limits::default())
        .unwrap_err();
    assert_eq!(
        Diagnostic::from(error).headline,
        format!("cannot publish package tree at {target:?}")
    );
    assert_eq!(fs::read(target).unwrap(), b"preexisting");
    assert_eq!(fs::read_dir(cache.join("store/v1/tmp")).unwrap().count(), 0);
}
