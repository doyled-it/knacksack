use std::{
    fs::{self, File},
    path::{Path, PathBuf},
};

use assert_cmd::{Command, cargo::cargo_bin_cmd};
use predicates::{
    prelude::PredicateBooleanExt,
    str::{contains, is_empty},
};
use tempfile::{TempDir, tempdir};

const REPO: &str = "0123456789abcdef";
const TREE: &str = "aa11111111111111111111111111111111111111111111111111111111111111";

struct Sandbox {
    _root: TempDir,
    home: PathBuf,
    cache: PathBuf,
    state: PathBuf,
    config: PathBuf,
}

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn sandbox() -> Sandbox {
    let root = tempdir().unwrap();
    let base = root.path().canonicalize().unwrap();
    let home = base.join("home");
    let sandbox = Sandbox {
        cache: base.join("cache"),
        state: base.join("state"),
        config: base.join("config"),
        home,
        _root: root,
    };
    fs::create_dir_all(&sandbox.home).unwrap();
    write(
        &sandbox.state.join("agents/claude/marker/owner.json"),
        b"{}",
    );
    write(
        &sandbox
            .cache
            .join(format!("store/v1/trees/{}/{TREE}/SKILL.md", &TREE[..2])),
        &vec![b'x'; 3 * 1024 * 1024],
    );
    write(&sandbox.cache.join("store/v1/publish.lock"), b"");
    write(&sandbox.cache.join("git").join(REPO).join("ks.lock"), b"");
    write(
        &sandbox.cache.join("git").join(REPO).join("objects/pack"),
        &vec![b'p'; 1024 * 1024],
    );
    sandbox
}

impl Sandbox {
    fn ks(&self) -> Command {
        let mut command = cargo_bin_cmd!("ks");
        command
            .env_clear()
            .env("HOME", &self.home)
            .env("USERPROFILE", &self.home)
            .env("KNACKSACK_CACHE_DIR", &self.cache)
            .env("KNACKSACK_STATE_DIR", &self.state)
            .env("KNACKSACK_CONFIG_DIR", &self.config)
            .current_dir(&self.home)
            .args(["cache", "clean"]);
        #[cfg(windows)]
        if let Some(system_root) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", system_root);
        }
        command
    }
}

fn listing(root: &Path) -> Vec<String> {
    fn walk(dir: &Path, root: &Path, found: &mut Vec<String>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            found.push(path.strip_prefix(root).unwrap().display().to_string());
            if fs::symlink_metadata(&path).unwrap().is_dir() {
                walk(&path, root, found);
            }
        }
    }
    let mut found = Vec::new();
    walk(root, root, &mut found);
    found.sort();
    found
}

#[test]
fn frees_the_cache_and_says_how_much() {
    let sandbox = sandbox();
    sandbox
        .ks()
        .assert()
        .success()
        .stdout(is_empty())
        .stderr(contains("Freed 4.0 MiB from the cache in "));
    assert!(
        !listing(&sandbox.cache)
            .iter()
            .any(|name| name.contains("SKILL.md") || name.contains("objects"))
    );
    sandbox
        .ks()
        .assert()
        .success()
        .stderr(contains("Nothing to remove from the cache"));
}

#[test]
fn a_dry_run_changes_nothing() {
    let sandbox = sandbox();
    let before = listing(&sandbox.cache);
    sandbox
        .ks()
        .arg("--dry-run")
        .assert()
        .success()
        .stderr(contains("Would free 4.0 MiB from the cache"))
        .stderr(contains(" in ").not());
    assert_eq!(listing(&sandbox.cache), before);
}

#[test]
fn verbose_names_what_was_removed() {
    let sandbox = sandbox();
    sandbox
        .ks()
        .arg("-v")
        .assert()
        .success()
        .stderr(contains("removed 1 package tree and 1 repository from"))
        .stderr(contains(sandbox.cache.display().to_string()));
}

#[test]
fn quiet_hides_the_status_line() {
    let sandbox = sandbox();
    sandbox.ks().arg("-q").assert().success().stderr(is_empty());
}

#[test]
fn json_reports_the_numbers() {
    let sandbox = sandbox();
    let output = sandbox
        .ks()
        .arg("--json")
        .assert()
        .success()
        .stderr(is_empty())
        .get_output()
        .stdout
        .clone();
    let document: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(document["status"], "ok");
    assert_eq!(document["dry_run"], false);
    assert_eq!(document["freed_bytes"], 4 * 1024 * 1024);
    assert_eq!(document["removed"]["trees"], 1);
    assert_eq!(document["removed"]["repositories"], 1);
    assert_eq!(document["removed"]["marketplaces"], 0);
    assert_eq!(document["removed"]["registries"], 0);
    assert_eq!(document["kept_in_use"], 0);
    assert_eq!(document["left_unrecognised"], 0);
    assert_eq!(document["path"], sandbox.cache.to_string_lossy().as_ref());
}

#[test]
fn a_missing_cache_folder_is_not_an_error() {
    let sandbox = sandbox();
    fs::remove_dir_all(&sandbox.cache).unwrap();
    sandbox
        .ks()
        .assert()
        .success()
        .stderr(contains("Nothing to remove, `"))
        .stderr(contains("does not exist"));
    assert!(!sandbox.cache.exists());
}

#[test]
fn never_touches_the_state_folder_the_config_folder_or_foreign_files() {
    let sandbox = sandbox();
    write(&sandbox.config.join("ks.toml"), b"[dependencies]\n");
    write(&sandbox.cache.join("notes.txt"), b"mine");
    let state = listing(&sandbox.state);
    let config = listing(&sandbox.config);
    sandbox.ks().assert().success().stderr(contains(
        "note: left 1 entry in the cache folder that ks did not create",
    ));
    assert_eq!(listing(&sandbox.state), state);
    assert_eq!(listing(&sandbox.config), config);
    assert_eq!(fs::read(sandbox.cache.join("notes.txt")).unwrap(), b"mine");
}

#[test]
fn verbose_names_the_entries_it_left() {
    let sandbox = sandbox();
    write(&sandbox.cache.join("notes.txt"), b"mine");
    sandbox
        .ks()
        .arg("-v")
        .assert()
        .success()
        .stderr(contains("`notes.txt`"));
}

#[test]
fn refuses_a_cache_folder_that_is_the_home_folder() {
    let sandbox = sandbox();
    write(&sandbox.home.join("git").join(REPO).join("ks.lock"), b"");
    write(&sandbox.home.join("git").join(REPO).join("HEAD"), b"ref");
    write(&sandbox.home.join("documents/report.txt"), b"keep");
    let before = listing(&sandbox.home);
    sandbox
        .ks()
        .env("KNACKSACK_CACHE_DIR", &sandbox.home)
        .assert()
        .code(1)
        .stdout(is_empty())
        .stderr(contains("error: refusing to clean `"))
        .stderr(contains("as the cache folder"))
        .stderr(contains("your home folder"))
        .stderr(contains(
            "help: set KNACKSACK_CACHE_DIR to a folder only knacksack uses",
        ));
    assert_eq!(listing(&sandbox.home), before);
}

#[test]
fn refuses_a_cache_folder_that_is_the_state_folder() {
    let sandbox = sandbox();
    let before = listing(&sandbox.state);
    sandbox
        .ks()
        .env("KNACKSACK_CACHE_DIR", &sandbox.state)
        .assert()
        .code(1)
        .stderr(contains("it is the state folder"))
        .stderr(contains("Claude Code loads plugins from"));
    assert_eq!(listing(&sandbox.state), before);
}

#[test]
fn refuses_a_cache_folder_inside_the_state_folder_or_holding_it() {
    let sandbox = sandbox();
    let inside = sandbox.state.join("cache");
    write(&inside.join("store/v1/publish.lock"), b"");
    let before = listing(&sandbox.state);
    sandbox
        .ks()
        .env("KNACKSACK_CACHE_DIR", &inside)
        .assert()
        .code(1)
        .stderr(contains("it is inside the state folder"));
    sandbox
        .ks()
        .env("KNACKSACK_CACHE_DIR", sandbox.state.parent().unwrap())
        .assert()
        .code(1)
        .stderr(contains("it contains"));
    assert_eq!(listing(&sandbox.state), before);
}

#[cfg(unix)]
#[test]
fn refuses_a_symlink_that_points_at_the_state_folder() {
    let sandbox = sandbox();
    let link = sandbox.home.join("cache-link");
    std::os::unix::fs::symlink(&sandbox.state, &link).unwrap();
    let before = listing(&sandbox.state);
    sandbox
        .ks()
        .env("KNACKSACK_CACHE_DIR", &link)
        .assert()
        .code(1)
        .stderr(contains("it is the state folder"));
    assert_eq!(listing(&sandbox.state), before);
}

#[test]
fn a_relative_cache_folder_gets_the_existing_error() {
    let sandbox = sandbox();
    sandbox
        .ks()
        .env("KNACKSACK_CACHE_DIR", "relative/path")
        .assert()
        .code(1)
        .stderr(contains("KNACKSACK_CACHE_DIR must be absolute"));
}

#[test]
fn json_failure_uses_the_error_document() {
    let sandbox = sandbox();
    let output = sandbox
        .ks()
        .env("KNACKSACK_CACHE_DIR", &sandbox.home)
        .arg("--json")
        .assert()
        .code(1)
        .get_output()
        .stdout
        .clone();
    let document: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(document["status"], "error");
}

#[test]
fn keeps_what_another_ks_holds_and_says_so_even_when_quiet() {
    let sandbox = sandbox();
    let lock = File::options()
        .read(true)
        .write(true)
        .open(sandbox.cache.join("git").join(REPO).join("ks.lock"))
        .unwrap();
    lock.lock().unwrap();
    sandbox
        .ks()
        .arg("-q")
        .assert()
        .success()
        .stderr(contains(
            "warning: kept 1 cached entry that another ks is using",
        ))
        .stderr(contains(
            "help: run `ks cache clean` again when that command finishes",
        ));
    assert!(
        sandbox
            .cache
            .join("git")
            .join(REPO)
            .join("objects/pack")
            .exists()
    );
    lock.unlock().unwrap();
    drop(lock);
    sandbox.ks().assert().success();
    assert!(
        !sandbox
            .cache
            .join("git")
            .join(REPO)
            .join("objects")
            .exists()
    );
}

#[cfg(unix)]
#[test]
fn a_failed_removal_is_reported_and_the_rest_is_still_removed() {
    use std::os::unix::fs::PermissionsExt;
    let sandbox = sandbox();
    let objects = sandbox.cache.join("git").join(REPO).join("objects");
    write(&objects.join("pack"), b"p");
    fs::set_permissions(&objects, fs::Permissions::from_mode(0o500)).unwrap();
    let assert = sandbox.ks().assert();
    fs::set_permissions(&objects, fs::Permissions::from_mode(0o700)).unwrap();
    let output = assert.get_output().clone();
    if output.status.success() {
        // A user that ignores file permissions cannot make this fail.
        return;
    }
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("error: could not remove 1 cached entry"),
        "{stderr}"
    );
    assert!(stderr.contains("help: fix the permissions"), "{stderr}");
    assert!(
        !sandbox
            .cache
            .join(format!("store/v1/trees/{}/{TREE}", &TREE[..2]))
            .exists()
    );
}

#[test]
fn global_and_locked_flags_are_accepted() {
    let sandbox = sandbox();
    sandbox.ks().args(["-g", "--locked"]).assert().success();
}

#[cfg(unix)]
#[test]
fn a_failed_removal_prints_one_json_document_with_the_figures() {
    use std::os::unix::fs::PermissionsExt;
    let sandbox = sandbox();
    let registry = sandbox.cache.join("registry/fedcba9876543210");
    write(&registry.join("http-0abc"), b"r");
    let blocked = sandbox.cache.join("registry/fedcba9876543210");
    fs::set_permissions(&blocked, fs::Permissions::from_mode(0o500)).unwrap();
    let assert = sandbox.ks().arg("--json").assert();
    fs::set_permissions(&blocked, fs::Permissions::from_mode(0o700)).unwrap();
    let output = assert.get_output().clone();
    if output.status.success() {
        return;
    }
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert_eq!(stdout.lines().count(), 1, "{stdout}");
    let document: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(document["status"], "error");
    assert_eq!(document["removed"]["trees"], 1);
    assert!(document["freed_bytes"].as_u64().unwrap() > 0);
}

#[cfg(unix)]
#[test]
fn nothing_freed_and_a_failure_does_not_say_nothing_to_remove() {
    use std::os::unix::fs::PermissionsExt;
    let sandbox = sandbox();
    fs::remove_dir_all(sandbox.cache.join("store")).unwrap();
    fs::remove_dir_all(sandbox.cache.join("git")).unwrap();
    let registry = sandbox.cache.join("registry/fedcba9876543210");
    write(&registry.join("http-0abc"), b"r");
    fs::set_permissions(&registry, fs::Permissions::from_mode(0o500)).unwrap();
    let assert = sandbox.ks().assert();
    fs::set_permissions(&registry, fs::Permissions::from_mode(0o700)).unwrap();
    let output = assert.get_output().clone();
    if output.status.success() {
        return;
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!stderr.contains("Nothing to remove"), "{stderr}");
    assert!(stderr.contains("error: could not remove"), "{stderr}");
}
