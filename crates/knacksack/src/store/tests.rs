//! Store policy and extraction tests.

use std::fs;
use std::path::{Path, PathBuf};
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
fn cache_paths_reject_parent_components() {
    let scratch = tempfile::tempdir().unwrap();
    let path = scratch.path().join("parent").join("..").join("cache");
    let error = Diagnostic::from(Store::open(&path).unwrap_err());
    assert!(error.causes[0].contains(&path.display().to_string()));
    for env in [
        StoreEnv {
            home: Some(path.clone()),
            ..StoreEnv::default()
        },
        StoreEnv {
            knacksack_cache_dir: Some(path.clone()),
            ..StoreEnv::default()
        },
        StoreEnv {
            local_app_data: Some(path.clone()),
            is_windows: true,
            ..StoreEnv::default()
        },
    ] {
        let error = Diagnostic::from(cache_dir(&env).unwrap_err());
        assert!(error.causes[0].contains(&path.display().to_string()));
    }
}

#[test]
fn verify_rewalks_the_tree_and_explains_how_to_repair_it() {
    let scratch = tempfile::tempdir().unwrap();
    let store = Store::open(scratch.path()).unwrap();
    let entries = [file("data", b"original")];
    let expected = checksum(Domain::Tree, &entries).unwrap();
    let tree = store.tree_path(&expected);
    let check_error = || {
        let error = Diagnostic::from(store.verify(&expected).unwrap_err());
        assert!(error.headline.contains(&tree.display().to_string()));
        assert!(!error.causes.is_empty());
        assert!(error.help[0].contains("remove"));
        assert!(error.help[0].contains("ks sync"));
    };
    check_error();
    store
        .add_tree(&entries, &expected, NamePolicy::Host, Limits::default())
        .unwrap();
    store.verify(&expected).unwrap();
    fs::write(tree.join("data"), b"changed").unwrap();
    check_error();
    assert_eq!(
        store
            .add_tree(&entries, &expected, NamePolicy::Host, Limits::default())
            .unwrap(),
        tree
    );
    assert_eq!(fs::read(tree.join("data")).unwrap(), b"changed");
    fs::remove_file(tree.join("data")).unwrap();
    check_error();
}

#[test]
fn sweep_skips_a_live_stage_even_at_zero_age() {
    let scratch = tempfile::tempdir().unwrap();
    let store = Store::open(scratch.path()).unwrap();
    let entries = [file("data", b"original")];
    let expected = checksum(Domain::Tree, &entries).unwrap();
    let tree = store
        .add_tree_with(
            &entries,
            &expected,
            NamePolicy::Host,
            Limits::default(),
            |path| {
                std::thread::sleep(Duration::from_millis(10));
                store.sweep_stale(Duration::ZERO).unwrap();
                assert!(path.join("data").is_file());
            },
        )
        .unwrap();
    assert_eq!(fs::read(tree.join("data")).unwrap(), b"original");
}

#[test]
fn link_targets_count_toward_the_per_file_cap() {
    let limits = Limits {
        max_file_bytes: 3,
        ..Limits::default()
    };
    check_entries(&[link("s", b"abc")], NamePolicy::Host, limits).unwrap();
    let error = check_entries(&[link("s", b"abcd")], NamePolicy::Host, limits).unwrap_err();
    assert!(Diagnostic::from(error).headline.contains("3 bytes"));
}

#[test]
fn add_tree_applies_strict_names_and_rejects_file_parents() {
    let scratch = tempfile::tempdir().unwrap();
    let store = Store::open(scratch.path()).unwrap();
    let entries = [file("docs/COM1.md", b"")];
    let expected = checksum(Domain::Tree, &entries).unwrap();
    let strict = store
        .add_tree(&entries, &expected, NamePolicy::Strict, Limits::default())
        .unwrap_err();
    assert!(
        Diagnostic::from(strict)
            .headline
            .contains("Windows reserved device name")
    );
    let parent = store
        .add_tree(
            &[file("docs", b""), file("docs/readme.md", b"")],
            &expected,
            NamePolicy::Host,
            Limits::default(),
        )
        .unwrap_err();
    assert!(
        Diagnostic::from(parent)
            .headline
            .contains("is inside file docs")
    );
}

#[test]
fn extract_reports_collisions_using_package_paths() {
    let scratch = tempfile::tempdir().unwrap();
    fs::write(scratch.path().join("first"), b"original").unwrap();
    let error = super::extract::extract(&[file("first", b"other")], scratch.path()).unwrap_err();
    let error = Diagnostic::from(error);
    assert!(error.headline.contains("first"));
    assert!(error.causes[0].contains("same file name"));
    assert!(
        !error
            .headline
            .contains(&scratch.path().display().to_string())
    );
}

#[cfg(target_os = "macos")]
#[test]
fn extract_reports_native_unicode_normalization_collisions() {
    let scratch = tempfile::tempdir().unwrap();
    let entries = [file("caf\u{e9}", b"a"), file("cafe\u{301}", b"b")];
    fs::write(scratch.path().join(&entries[0].path), b"").unwrap();
    if !scratch.path().join(&entries[1].path).is_file() {
        return;
    }
    let target = tempfile::tempdir().unwrap();
    let error = super::extract::extract(&entries, target.path()).unwrap_err();
    assert!(Diagnostic::from(error).headline.contains(&entries[1].path));
}

#[cfg(unix)]
#[test]
fn directory_mode_normalizer_removes_extra_permission_bits() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = tempfile::tempdir().unwrap();
    fs::set_permissions(scratch.path(), fs::Permissions::from_mode(0o777)).unwrap();
    super::extract::set_dir_mode(scratch.path(), 0o755).unwrap();
    assert_eq!(
        fs::metadata(scratch.path()).unwrap().permissions().mode() & 0o777,
        0o755
    );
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
            format!("invalid package path {path} ({rule})")
        );
    }
}

#[test]
fn windows_rules_apply_only_to_windows_or_strict_policy() {
    for (path, rule) in [
        ("nested/CON.txt", "Windows reserved device name"),
        ("CONIN$", "Windows reserved device name"),
        ("conout$.txt", "Windows reserved device name"),
        ("ConIn$.txt", "Windows reserved device name"),
        ("CONOUT$", "Windows reserved device name"),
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
            format!("invalid package path {path} ({rule})")
        );
        assert_eq!(
            check_entries(&entries, NamePolicy::Host, Limits::default()).is_err(),
            cfg!(windows)
        );
    }
    for byte in (1..=31).chain(b"<>\"|?*".iter().copied()) {
        let path = format!("nested/a{}b", char::from(byte));
        let entries = [file(&path, b"")];
        let error = check_entries(&entries, NamePolicy::Strict, Limits::default()).unwrap_err();
        assert!(
            Diagnostic::from(error)
                .headline
                .contains("Windows forbidden character")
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
        ("FILE", "file", "FILE", "file"),
        ("Über.md", "über.md", "Über.md", "über.md"),
        ("Docs/a", "docs/b", "Docs", "docs"),
        ("Docs", "docs/b", "Docs", "docs"),
    ] {
        let entries = [file(one, b"a"), file(two, b"b")];
        let error = check_entries(&entries, NamePolicy::Host, Limits::default()).unwrap_err();
        assert_eq!(
            Diagnostic::from(error).headline,
            format!("package paths {first} and {second} collide by case or Unicode form")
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
fn rejects_canonical_unicode_collisions_with_original_spellings() {
    for (one, two, first, second) in [
        (
            "docs/café.md",
            "docs/cafe\u{301}.md",
            "docs/café.md",
            "docs/cafe\u{301}.md",
        ),
        (
            "docs/가/a.md",
            "docs/\u{1100}\u{1161}/b.md",
            "docs/가",
            "docs/\u{1100}\u{1161}",
        ),
        // A capital J with a combining caron composes only after lowercasing.
        ("J\u{30c}.md", "ǰ.md", "J\u{30c}.md", "ǰ.md"),
    ] {
        let entries = [file(one, b"a"), file(two, b"b")];
        let error = check_entries(&entries, NamePolicy::Host, Limits::default()).unwrap_err();
        let diagnostic = Diagnostic::from(error);
        assert_eq!(
            diagnostic.headline,
            format!("package paths {first} and {second} collide by case or Unicode form")
        );
        assert_eq!(
            diagnostic.causes,
            ["the names differ only by case or Unicode form"]
        );
    }
}

#[test]
fn all_greek_sigma_spellings_collide() {
    for (one, two) in [("Σ", "σ"), ("Σ", "ς"), ("σ", "ς"), ("ΟΣ", "οσ")] {
        let entries = [file(one, b"a"), file(two, b"b")];
        let error = check_entries(&entries, NamePolicy::Host, Limits::default()).unwrap_err();
        assert_eq!(
            Diagnostic::from(error).headline,
            format!("package paths {one} and {two} collide by case or Unicode form")
        );
    }
}

#[test]
fn sharp_s_uses_unicode_lowercase() {
    // Unicode lowercase maps capital sharp s to small sharp s.
    assert_eq!("ẞ".to_lowercase(), "ß");
    let distinct = [file("ẞ", b"a"), file("ss", b"b")];
    check_entries(&distinct, NamePolicy::Host, Limits::default()).unwrap();
    let colliding = [file("ẞ", b"a"), file("ß", b"b")];
    check_entries(&colliding, NamePolicy::Host, Limits::default()).unwrap_err();
}

#[test]
fn dotted_capital_i_uses_unicode_lowercase() {
    // Unicode lowercase retains the dot as a separate combining mark.
    assert_eq!("İ".to_lowercase(), "i\u{307}");
    let distinct = [file("İ", b"a"), file("i", b"b")];
    check_entries(&distinct, NamePolicy::Host, Limits::default()).unwrap();
    let colliding = [file("İ", b"a"), file("i\u{307}", b"b")];
    check_entries(&colliding, NamePolicy::Host, Limits::default()).unwrap_err();
}

#[test]
fn accepts_distinct_ascii_and_nfc_paths() {
    let entries = [
        file("docs/café.md", b"a"),
        file("docs/cafe.md", b"b"),
        file("docs/guide.md", b"c"),
    ];
    check_entries(&entries, NamePolicy::Host, Limits::default()).unwrap();
}

#[test]
fn package_can_use_the_stage_marker_name() {
    let scratch = tempfile::tempdir().unwrap();
    let store = Store::open(scratch.path()).unwrap();
    let entries = [file(".ks-stage", b"package contents")];
    let expected = checksum(Domain::Tree, &entries).unwrap();
    let path = store
        .add_tree_with(
            &entries,
            &expected,
            NamePolicy::Host,
            Limits::default(),
            |tree| assert!(tree.parent().unwrap().join(".ks-stage").is_file()),
        )
        .unwrap();
    assert_eq!(
        fs::read(path.join(".ks-stage")).unwrap(),
        b"package contents"
    );
    store.verify(&expected).unwrap();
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
            format!("invalid package symlink s ({rule})")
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
        "package path s/child is inside symlink s"
    );
}

#[test]
fn resolves_symlink_chains_segment_by_segment() {
    let mutual = [link("a", b"b"), link("b", b"a")];
    let error = check_entries(&mutual, NamePolicy::Host, Limits::default()).unwrap_err();
    assert!(Diagnostic::from(error).headline.contains("target loops"));
    check_entries(
        &[link("d/e", b"../d/")],
        NamePolicy::Host,
        Limits::default(),
    )
    .unwrap();
    for target in [b"d/e/../..".as_slice(), b"d/e/.."] {
        let error = check_entries(
            &[link("d/e", b".."), link("l", target)],
            NamePolicy::Host,
            Limits::default(),
        )
        .unwrap_err();
        assert_eq!(
            Diagnostic::from(error).headline,
            "invalid package symlink l (target leaves the package root)"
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
        "invalid package symlink 0 (target exceeds 40 symlinks)"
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
            "package exceeds the total size limit of 4 bytes at b",
        ),
        (
            Limits {
                max_file_bytes: 2,
                ..defaults
            },
            "package file a exceeds the size limit of 2 bytes",
        ),
    ] {
        let error = check_entries(&entries, NamePolicy::Host, limits).unwrap_err();
        let diagnostic = Diagnostic::from(error);
        assert_eq!(diagnostic.headline, headline);
        assert!(!diagnostic.causes.is_empty());
        assert!(diagnostic.help[0].contains("Limits::max_"));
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
    store.verify(&expected).unwrap();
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
        for path in [
            tree.clone(),
            tree.join("bin"),
            tree.parent().unwrap().to_path_buf(),
            cache.join("store/v1/tmp"),
        ] {
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o755,
                "{}",
                path.display()
            );
        }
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
    let diagnostic = Diagnostic::from(error);
    assert_eq!(diagnostic.headline, "package tree checksum mismatch");
    assert!(diagnostic.causes[0].contains("expected"));
    assert!(diagnostic.help[0].contains("ks lock"));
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
fn concurrent_adds_reuse_a_tree_that_already_exists() {
    let scratch = tempfile::tempdir().unwrap();
    let store = Store::open(scratch.path()).unwrap();
    let entries = [file("a", b"from package")];
    let expected = checksum(Domain::Tree, &entries).unwrap();
    let tree = store
        .add_tree(&entries, &expected, NamePolicy::Host, Limits::default())
        .unwrap();
    fs::write(tree.join("a"), b"existing").unwrap();
    let barrier = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        let add = || {
            barrier.wait();
            store
                .add_tree_with(
                    &entries,
                    &expected,
                    NamePolicy::Host,
                    Limits::default(),
                    |_| {
                        panic!("existing tree should bypass extraction");
                    },
                )
                .unwrap()
        };
        let first = scope.spawn(add);
        let second = scope.spawn(add);
        assert_eq!(first.join().unwrap(), tree);
        assert_eq!(second.join().unwrap(), tree);
    });
    assert_eq!(fs::read(tree.join("a")).unwrap(), b"existing");
}

#[cfg(unix)]
#[test]
fn extracted_executable_bit_mismatch_is_rejected() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = tempfile::tempdir().unwrap();
    let store = Store::open(scratch.path()).unwrap();
    let entries = [file("data", b"original")];
    let expected = checksum(Domain::Tree, &entries).unwrap();
    let error = store
        .add_tree_with(
            &entries,
            &expected,
            NamePolicy::Host,
            Limits::default(),
            |stage| {
                fs::set_permissions(stage.join("data"), fs::Permissions::from_mode(0o755)).unwrap();
            },
        )
        .unwrap_err();
    assert_eq!(
        Diagnostic::from(error).headline,
        "extracted package tree checksum mismatch"
    );
    assert!(!store.contains(&expected));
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
    let fresh_lock = tmp.join("fresh-lock");
    fs::create_dir_all(&stale).unwrap();
    fs::create_dir(&fresh).unwrap();
    fs::create_dir(&fresh_lock).unwrap();
    fs::write(fresh_lock.join(".ks-stage"), b"").unwrap();
    fs::write(stale.join(".ks-stage"), b"").unwrap();
    make_stale(&stale.join(".ks-stage"), false);
    make_stale(&stale, true);
    make_stale(&fresh_lock, true);
    fs::write(tmp.join("file"), b"stray").unwrap();
    make_stale(&tmp.join("file"), false);
    store.sweep_stale(Duration::from_secs(60)).unwrap();
    assert!(!stale.exists());
    assert!(fresh.is_dir());
    assert!(fresh_lock.is_dir());
    assert!(!tmp.join("file").exists());
}

fn make_stale(path: &Path, directory: bool) {
    let mut options = fs::OpenOptions::new();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        const FILE_WRITE_ATTRIBUTES: u32 = 0x0100;
        options
            .custom_flags(if directory {
                FILE_FLAG_BACKUP_SEMANTICS
            } else {
                0
            })
            .access_mode(FILE_WRITE_ATTRIBUTES);
    }
    #[cfg(not(windows))]
    let _ = directory;
    options
        .read(true)
        .open(path)
        .unwrap()
        .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000))
        .unwrap();
}

#[cfg(unix)]
#[test]
fn sweep_continues_after_an_undeletable_stage() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = tempfile::tempdir().unwrap();
    let store = Store::open(scratch.path()).unwrap();
    let tmp = scratch.path().join("store/v1/tmp");
    for name in ["one", "two"] {
        let stage = tmp.join(name);
        fs::create_dir_all(&stage).unwrap();
        fs::write(stage.join("child"), b"").unwrap();
        make_stale(&stage, true);
    }
    let mut stages = fs::read_dir(&tmp).unwrap();
    let first = stages.next().unwrap().unwrap().path();
    let second = stages.next().unwrap().unwrap().path();
    fs::set_permissions(&first, fs::Permissions::from_mode(0o500)).unwrap();
    let result = store.sweep_stale(Duration::from_secs(60));
    fs::set_permissions(&first, fs::Permissions::from_mode(0o700))
        .or_else(|error| {
            // Privileged users can also remove the first stage.
            if error.kind() == std::io::ErrorKind::NotFound {
                Ok(())
            } else {
                Err(error)
            }
        })
        .unwrap();
    if first.exists() {
        let error = Diagnostic::from(result.unwrap_err());
        assert!(error.headline.contains(&first.display().to_string()));
    }
    assert!(!second.exists());
}

#[cfg(unix)]
#[test]
fn publish_permission_failure_names_the_cache_and_its_override() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = tempfile::tempdir().unwrap();
    let store = Store::open(scratch.path()).unwrap();
    let entries = [file("a", b"")];
    let expected = checksum(Domain::Tree, &entries).unwrap();
    let target = store.tree_path(&expected);
    let parent = target.parent().unwrap();
    fs::create_dir_all(parent).unwrap();
    fs::set_permissions(parent, fs::Permissions::from_mode(0o500)).unwrap();
    let result = store.add_tree(&entries, &expected, NamePolicy::Host, Limits::default());
    fs::set_permissions(parent, fs::Permissions::from_mode(0o755)).unwrap();
    if !target.exists() {
        let error = Diagnostic::from(result.unwrap_err());
        assert_eq!(
            error.headline,
            format!("cannot publish package tree at {}", target.display())
        );
        assert!(!error.causes.is_empty());
        assert!(error.help[0].contains(&scratch.path().display().to_string()));
        assert!(error.help[0].contains("KNACKSACK_CACHE_DIR"));
    }
    assert_eq!(
        fs::read_dir(scratch.path().join("store/v1/tmp"))
            .unwrap()
            .count(),
        0
    );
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
    let paths: Vec<_> = (0..24)
        .map(|i| {
            if i % 2 == 0 {
                format!("link-{i}")
            } else {
                format!("nested/link-{i}")
            }
        })
        .collect();
    let mut accepted = 0;
    let mut rejected = 0;
    for graph in 0..128 {
        let mut entries = vec![file("data/payload", b"payload")];
        for (i, path) in paths.iter().enumerate() {
            let root = if path.contains("/") { "../" } else { "" };
            let earlier = if i == 0 {
                "data/payload"
            } else {
                &paths[next() % i]
            };
            let target = match next() % 5 {
                0 => format!("{root}data/payload"),
                1 => format!("{root}data/"),
                2 => format!("{root}{earlier}"),
                3 if graph % 3 == 0 => format!("{root}../outside"),
                3 => format!("{root}nested/../data/payload"),
                _ => format!("{root}."),
            };
            entries.push(link(path, target.as_bytes()));
        }
        if check_entries(&entries, NamePolicy::Host, Limits::default()).is_err() {
            rejected += 1;
            continue;
        }
        let expected = checksum(Domain::Tree, &entries).unwrap();
        let tree = store
            .add_tree(&entries, &expected, NamePolicy::Host, Limits::default())
            .unwrap_or_else(|error| panic!("{entries:?}: {error}"));
        let tree = tree
            .canonicalize()
            .unwrap_or_else(|error| panic!("{entries:?}: {error}"));
        for entry in &entries[1..] {
            let target = tree
                .join(&entry.path)
                .canonicalize()
                .unwrap_or_else(|error| panic!("{entries:?}: {}: {error}", entry.path));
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
        "cannot extract package symlink s on Windows"
    );
    assert_eq!(
        error.help,
        ["ask the package author to replace the symlink with a file or directory"]
    );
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
        "invalid package symlink l (target leaves the package root)"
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
        format!("cannot publish package tree at {}", target.display())
    );
    assert_eq!(fs::read(target).unwrap(), b"preexisting");
    assert_eq!(fs::read_dir(cache.join("store/v1/tmp")).unwrap().count(), 0);
}
