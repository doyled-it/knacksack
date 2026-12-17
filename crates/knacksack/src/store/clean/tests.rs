use std::fs::{self, File};
use std::path::{Path, PathBuf};

use std::time::Duration;

use super::{Protected, check_cache_folder, clean, clean_waiting, size};

const TREE_A: &str = "aa11111111111111111111111111111111111111111111111111111111111111";
const TREE_B: &str = "bb22222222222222222222222222222222222222222222222222222222222222";
const REPO: &str = "0123456789abcdef";
const REGISTRY: &str = "fedcba9876543210";

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

/// A cache holding every kind of entry knacksack writes.
fn cache() -> (tempfile::TempDir, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap().join("cache");
    write(&root.join("store/v1/publish.lock"), b"");
    for tree in [TREE_A, TREE_B] {
        write(
            &root.join(format!("store/v1/trees/{}/{tree}/SKILL.md", &tree[..2])),
            &[b'x'; 100],
        );
    }
    write(&root.join("git").join(REPO).join("ks.lock"), b"");
    write(&root.join("git").join(REPO).join("HEAD"), &[b'h'; 10]);
    write(
        &root.join("git").join(REPO).join("objects/pack/p"),
        &[b'p'; 1000],
    );
    write(&root.join("marketplaces/v1/tools/.lock"), b"");
    write(
        &root.join("marketplaces/v1/tools/manifest.json"),
        &[b'm'; 50],
    );
    write(&root.join("marketplaces/v1/tools/meta.json"), &[b'j'; 5]);
    write(
        &root.join("registry").join(REGISTRY).join("http-0abc"),
        &[b'r'; 20],
    );
    (temp, root)
}

fn all_files(root: &Path) -> Vec<String> {
    fn walk(dir: &Path, root: &Path, found: &mut Vec<String>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            let meta = fs::symlink_metadata(&path).unwrap();
            if meta.is_dir() {
                walk(&path, root, found);
            } else {
                found.push(
                    path.strip_prefix(root)
                        .unwrap()
                        .components()
                        .map(|part| part.as_os_str().to_string_lossy().into_owned())
                        .collect::<Vec<_>>()
                        .join("/"),
                );
            }
        }
    }
    let mut found = Vec::new();
    walk(root, root, &mut found);
    found.sort();
    found
}

#[test]
fn removes_everything_it_made_and_keeps_the_lock_files() {
    let (_temp, root) = cache();
    let report = clean(&root, false);
    assert_eq!(report.trees, 2);
    assert_eq!(report.repositories, 1);
    assert_eq!(report.marketplaces, 1);
    assert_eq!(report.registries, 1);
    assert_eq!(report.freed_bytes, 200 + 1010 + 55 + 20);
    assert!(report.failures.is_empty(), "{:?}", report.failures);
    assert!(report.unrecognised.is_empty());
    assert_eq!(
        all_files(&root),
        [
            format!("git/{REPO}/ks.lock"),
            "marketplaces/v1/tools/.lock".to_owned(),
            "store/v1/publish.lock".to_owned(),
        ]
    );
    assert!(root.is_dir());
}

#[test]
fn a_second_clean_finds_nothing() {
    let (_temp, root) = cache();
    clean(&root, false);
    let report = clean(&root, false);
    assert!(!report.removed_anything());
    assert_eq!(report.freed_bytes, 0);
}

#[test]
fn a_dry_run_reports_the_same_numbers_and_changes_nothing() {
    let (_temp, root) = cache();
    let before = all_files(&root);
    let dry = clean(&root, true);
    assert_eq!(all_files(&root), before);
    let real = clean(&root, false);
    assert_eq!(dry, real);
}

#[cfg(unix)]
#[test]
fn a_clean_can_relock_while_a_copy_of_the_previous_lock_handle_is_open() {
    let (_temp, root) = cache();
    let path = root.join("marketplaces/v1/tools/.lock");
    let super::Held::Yes(Some(guard)) = super::hold(&path, Duration::ZERO, false) else {
        panic!("could not lock the marketplace fixture");
    };
    // A fork before exec can leave the child with a copy of this descriptor.
    let inherited = guard.file.try_clone().unwrap();
    drop(guard);

    let report = clean(&root, false);
    assert_eq!(report.kept_in_use, 0, "{report:?}");
    assert_eq!(report.marketplaces, 1, "{report:?}");
    drop(inherited);
}

#[test]
fn a_missing_cache_folder_is_empty() {
    let temp = tempfile::tempdir().unwrap();
    let report = clean(&temp.path().join("nope"), false);
    assert_eq!(report, Default::default());
}

#[test]
fn leaves_entries_it_did_not_make() {
    let (_temp, root) = cache();
    write(&root.join("notes.txt"), b"mine");
    write(&root.join("other/file"), b"mine");
    write(&root.join("git/project/src/main.rs"), b"mine");
    write(&root.join("store/v2/data"), b"mine");
    write(
        &root.join("registry").join(REGISTRY).join("notes.md"),
        b"mine",
    );
    write(&root.join("marketplaces/v1/tools/extra.txt"), b"mine");
    let report = clean(&root, false);
    for kept in [
        "notes.txt",
        "other/file",
        "git/project/src/main.rs",
        "store/v2/data",
        &format!("registry/{REGISTRY}/notes.md"),
        "marketplaces/v1/tools/extra.txt",
        &format!("registry/{REGISTRY}/http-0abc"),
        "marketplaces/v1/tools/manifest.json",
    ] {
        assert!(root.join(kept).exists(), "{kept} was removed");
    }
    assert!(!root.join(format!("git/{REPO}/HEAD")).exists());
    for name in ["notes.txt", "other", "git/project", "store/v2"] {
        assert!(report.unrecognised.contains(&name.to_owned()), "{name}");
    }
    assert_eq!(report.registries, 0);
    assert_eq!(report.marketplaces, 0);
}

#[test]
fn a_store_folder_with_foreign_content_is_left_whole() {
    let (_temp, root) = cache();
    write(&root.join("store/v1/notes.txt"), b"not ours");
    let report = clean(&root, false);
    assert_eq!(report.trees, 0);
    assert!(
        root.join(format!("store/v1/trees/{}/{TREE_A}/SKILL.md", &TREE_A[..2]))
            .exists()
    );
    assert!(report.unrecognised.contains(&"store/v1".to_owned()));
}

#[test]
fn a_git_folder_without_a_lock_file_is_not_a_repository_of_ours() {
    let (_temp, root) = cache();
    let foreign = "1111111111111111";
    write(&root.join("git").join(foreign).join("data"), b"mine");
    let report = clean(&root, false);
    assert!(root.join("git").join(foreign).join("data").exists());
    assert!(report.unrecognised.contains(&format!("git/{foreign}")));
}

#[cfg(unix)]
#[test]
fn never_follows_a_symlink() {
    use std::os::unix::fs::symlink;
    let (_temp, root) = cache();
    let outside = root.parent().unwrap().join("outside");
    write(&outside.join(REPO).join("ks.lock"), b"");
    write(&outside.join(REPO).join("precious"), b"keep");
    fs::remove_dir_all(root.join("git")).unwrap();
    symlink(&outside, root.join("git")).unwrap();
    let inner = root.parent().unwrap().join("inner");
    write(&inner.join("data"), b"keep");
    symlink(&inner, root.join("registry").join("aaaaaaaaaaaaaaaa")).unwrap();
    let report = clean(&root, false);
    assert!(outside.join(REPO).join("precious").exists());
    assert!(inner.join("data").exists());
    assert!(report.skipped_links.contains(&"git".to_owned()));
    assert!(
        report
            .skipped_links
            .contains(&"registry/aaaaaaaaaaaaaaaa".to_owned())
    );
    assert_eq!(report.repositories, 0);
    assert_eq!(report.trees, 2);
}

#[cfg(unix)]
#[test]
fn a_link_inside_a_tree_is_removed_without_touching_its_target() {
    use std::os::unix::fs::symlink;
    let (_temp, root) = cache();
    let outside = root.parent().unwrap().join("outside.txt");
    fs::write(&outside, b"keep").unwrap();
    let tree = root.join(format!("store/v1/trees/{}/{TREE_A}", &TREE_A[..2]));
    symlink(&outside, tree.join("link")).unwrap();
    clean(&root, false);
    assert!(outside.exists());
    assert!(!tree.exists());
}

#[test]
fn keeps_a_repository_another_process_holds() {
    let (_temp, root) = cache();
    let lock = File::options()
        .read(true)
        .write(true)
        .open(root.join("git").join(REPO).join("ks.lock"))
        .unwrap();
    lock.lock().unwrap();
    let report = clean(&root, false);
    assert_eq!(report.kept_in_use, 1);
    assert_eq!(report.repositories, 0);
    assert!(root.join("git").join(REPO).join("objects/pack/p").exists());
    assert_eq!(report.marketplaces, 1);
    drop(lock);
    // A child forked by a parallel test thread inherits the descriptor until
    // its exec, so the lock can outlive the drop for an instant. Retry.
    let mut report = clean(&root, false);
    for _ in 0..100 {
        if report.repositories == 1 {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
        report = clean(&root, false);
    }
    assert_eq!(report.repositories, 1);
    assert_eq!(report.kept_in_use, 0);
}

#[test]
fn keeps_a_marketplace_another_process_holds() {
    let (_temp, root) = cache();
    let lock = File::options()
        .read(true)
        .write(true)
        .open(root.join("marketplaces/v1/tools/.lock"))
        .unwrap();
    lock.lock().unwrap();
    let report = clean(&root, false);
    assert_eq!(report.kept_in_use, 1);
    assert!(root.join("marketplaces/v1/tools/manifest.json").exists());
}

#[test]
fn keeps_a_staging_folder_an_extraction_holds() {
    let (_temp, root) = cache();
    let stage = root.join("store/v1/tmp/stage-1");
    write(&stage.join("tree/file"), &[b's'; 30]);
    write(&stage.join(".ks-stage"), b"");
    let lock = File::options()
        .read(true)
        .write(true)
        .open(stage.join(".ks-stage"))
        .unwrap();
    lock.lock().unwrap();
    let stale = root.join("store/v1/tmp/stage-2");
    write(&stale.join("tree/file"), &[b's'; 40]);
    let report = clean(&root, false);
    assert!(stage.join("tree/file").exists(), "a held stage must stay");
    assert!(!stale.exists(), "a stale stage is removed");
    assert!(report.freed_bytes >= 200 + 40);
    assert!(!report.freed_bytes.to_string().is_empty());
}

#[test]
fn counts_a_failure_and_carries_on() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let (_temp, root) = cache();
        let repo = root.join("git").join(REPO);
        let locked = repo.join("objects");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o500)).unwrap();
        let report = clean(&root, false);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
        if report.failures.is_empty() {
            // Running as a user that ignores permissions (for example root).
            return;
        }
        assert_eq!(report.trees, 2);
        assert_eq!(report.registries, 1);
        assert!(report.failures[0].0.starts_with(&repo));
    }
}

#[test]
fn size_adds_regular_files_only() {
    let (_temp, root) = cache();
    assert_eq!(size(&root), 200 + 1010 + 55 + 20);
    assert_eq!(size(&root.join("missing")), 0);
}

fn protected(home: &Path, state: &Path, config: &Path) -> Protected {
    Protected {
        home: home.to_owned(),
        folders: vec![
            ("state folder", state.to_owned()),
            ("config folder", config.to_owned()),
            ("Claude Code folder", home.join(".claude")),
            ("Codex folder", home.join(".codex")),
        ],
    }
}

fn layout() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let home = base.join("home");
    let state = home.join("state");
    let config = home.join("config");
    for dir in [&state, &config, &home.join(".claude")] {
        fs::create_dir_all(dir).unwrap();
    }
    (temp, home, state, config)
}

#[test]
fn accepts_an_ordinary_cache_folder() {
    let (_temp, home, state, config) = layout();
    let cache = home.join(".cache/knacksack");
    let resolved = check_cache_folder(&cache, &protected(&home, &state, &config)).unwrap();
    // Windows may report the same folder with or without the `\\?\` prefix.
    let plain = |path: &Path| {
        path.to_string_lossy()
            .trim_start_matches(r"\\?\")
            .to_owned()
    };
    assert_eq!(plain(&resolved), plain(&cache));
}

#[test]
fn refuses_the_home_folder_and_its_parents() {
    let (_temp, home, state, config) = layout();
    let guard = protected(&home, &state, &config);
    for cache in [home.clone(), home.parent().unwrap().to_owned()] {
        let error = check_cache_folder(&cache, &guard).unwrap_err();
        assert!(error.headline.contains("refusing to clean"), "{error:?}");
        assert!(error.help[0].contains("KNACKSACK_CACHE_DIR"));
    }
}

#[test]
fn refuses_the_state_config_and_agent_folders_and_what_holds_them() {
    let (_temp, home, state, config) = layout();
    let guard = protected(&home, &state, &config);
    let cases = [
        (state.clone(), "it is the state folder"),
        (state.join("agents"), "it is inside the state folder"),
        (config.clone(), "it is the config folder"),
        (home.join(".claude"), "it is the Claude Code folder"),
        (
            home.join(".claude/plugins"),
            "inside the Claude Code folder",
        ),
        (home.join(".codex"), "it is the Codex folder"),
    ];
    for (cache, expected) in cases {
        let error = check_cache_folder(&cache, &guard).unwrap_err();
        assert!(
            error.causes[0].contains(expected),
            "{}: {:?}",
            cache.display(),
            error.causes
        );
    }
    let state_causes = check_cache_folder(&state, &guard).unwrap_err().causes;
    assert!(state_causes[1].contains("Claude Code loads plugins from"));

    // A cache folder that holds the state folder is refused too.
    let holder = Protected {
        home: home.parent().unwrap().join("other"),
        folders: vec![("state folder", state.clone())],
    };
    let error = check_cache_folder(&home, &holder).unwrap_err();
    assert!(error.causes[0].contains("it contains the state folder"));
}

#[test]
fn refuses_the_file_system_root() {
    let (_temp, home, state, config) = layout();
    let root = Path::new(if cfg!(windows) { "C:\\" } else { "/" });
    let error = check_cache_folder(root, &protected(&home, &state, &config)).unwrap_err();
    assert!(error.causes[0].contains("root of the file system"));
}

#[cfg(unix)]
#[test]
fn a_symlink_to_a_protected_folder_is_still_refused() {
    let (_temp, home, state, config) = layout();
    let link = home.parent().unwrap().join("innocent");
    std::os::unix::fs::symlink(&home, &link).unwrap();
    let guard = protected(&home, &state, &config);
    assert!(check_cache_folder(&link, &guard).is_err());
    let link_to_state = home.parent().unwrap().join("to-state");
    std::os::unix::fs::symlink(&state, &link_to_state).unwrap();
    assert!(check_cache_folder(&link_to_state.join("deeper"), &guard).is_err());
}

#[cfg(unix)]
#[test]
fn a_cache_folder_that_is_a_symlink_to_a_safe_place_is_resolved() {
    let (_temp, home, state, config) = layout();
    let disk = home.parent().unwrap().join("bigdisk");
    fs::create_dir_all(&disk).unwrap();
    let link = home.join("cache-link");
    std::os::unix::fs::symlink(&disk, &link).unwrap();
    let resolved = check_cache_folder(&link, &protected(&home, &state, &config)).unwrap();
    assert_eq!(resolved, disk);
}

#[test]
fn gives_up_on_a_store_another_process_holds_instead_of_hanging() {
    let (_temp, root) = cache();
    let lock = File::options()
        .read(true)
        .write(true)
        .open(root.join("store/v1/publish.lock"))
        .unwrap();
    lock.lock().unwrap();
    let started = std::time::Instant::now();
    let report = clean_waiting(&root, false, Duration::from_millis(100));
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(report.kept_in_use, 1);
    assert_eq!(report.trees, 0);
    assert!(
        root.join(format!("store/v1/trees/{}/{TREE_A}/SKILL.md", &TREE_A[..2]))
            .exists()
    );
    // The other entries are not held, so they are still cleaned.
    assert_eq!(report.repositories, 1);
    drop(lock);
    assert_eq!(clean(&root, false).trees, 2);
}

#[test]
fn a_missing_store_lock_is_made_and_held_rather_than_skipped() {
    let (_temp, root) = cache();
    fs::remove_file(root.join("store/v1/publish.lock")).unwrap();
    let report = clean(&root, false);
    assert_eq!(report.trees, 2);
    assert!(root.join("store/v1/publish.lock").is_file());
}

#[test]
fn removes_the_windows_executable_record_with_its_tree_and_nothing_else() {
    let (_temp, root) = cache();
    write(&root.join("store/v1/exec").join(TREE_A), b"[\"bin/run\"]");
    write(&root.join("store/v1/exec").join(TREE_B), b"[\"bin/run\"]");
    let report = clean(&root, false);
    assert!(report.failures.is_empty());
    assert!(report.unrecognised.is_empty(), "{:?}", report.unrecognised);
    assert!(!root.join("store/v1/exec").join(TREE_A).exists());
    assert!(!root.join("store/v1/exec").join(TREE_B).exists());
    assert_eq!(report.trees, 2);
}

#[test]
fn leaves_the_empty_folders_a_writer_may_be_about_to_use() {
    let (_temp, root) = cache();
    clean(&root, false);
    assert!(root.join("store/v1/trees").join(&TREE_A[..2]).is_dir());
    assert!(root.join("store/v1/tmp").is_dir());
}

#[test]
fn a_failed_removal_is_not_counted_as_removed() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let (_temp, root) = cache();
        let tree = root.join(format!("store/v1/trees/{}/{TREE_A}", &TREE_A[..2]));
        write(&tree.join("sub/file"), b"x");
        // A parent that cannot be renamed out of makes the fallback removal fail too.
        let shard = tree.parent().unwrap().to_owned();
        fs::set_permissions(&shard, fs::Permissions::from_mode(0o500)).unwrap();
        let report = clean(&root, false);
        fs::set_permissions(&shard, fs::Permissions::from_mode(0o700)).unwrap();
        if report.failures.is_empty() {
            return;
        }
        assert_eq!(
            report.trees, 1,
            "only the tree in the other shard was removed"
        );
    }
}
