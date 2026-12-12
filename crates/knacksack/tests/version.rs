use std::{fs, path::Path};

use assert_cmd::{Command, cargo::cargo_bin_cmd};
use predicates::str::contains;
use tempfile::tempdir;

fn ks(root: &Path, args: &[&str]) -> Command {
    let mut command = cargo_bin_cmd!("ks");
    command.env_clear().current_dir(root).args(args);
    #[cfg(windows)]
    if let Some(system_root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", system_root);
    }
    command
}

#[test]
fn skill_dry_run_and_exact_version_preserve_toml() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let manifest = root.join("ks.toml");
    let before = "[package]\r\nname = 'hello'\r\nversion = '1.2.3' # keep";
    fs::write(&manifest, before).unwrap();
    fs::write(root.join("SKILL.md"), "").unwrap();
    ks(root, &["version", "minor", "--dry-run"])
        .assert()
        .success()
        .stderr(contains("Would bump hello 1.2.3 to 1.3.0 in 1 file"));
    assert_eq!(fs::read_to_string(&manifest).unwrap(), before);
    ks(root, &["version", "1.3.0-rc.1", "--json"])
        .assert()
        .success()
        .stderr("")
        .stdout(contains("\"version\":\"1.3.0-rc.1\""));
    let updated = fs::read_to_string(&manifest).unwrap();
    assert!(updated.contains("1.3.0-rc.1"));
    assert!(updated.ends_with(" # keep"));
    assert_eq!(updated.matches("\r\n").count(), 2);
    ks(root, &["version", "1.3.0-rc.1+extra"])
        .assert()
        .code(1)
        .stderr(contains("greater"))
        .stderr(contains("help:"));
    ks(root, &["version", "patch"])
        .assert()
        .success()
        .stderr(contains("Bumped hello 1.3.0-rc.1 to 1.3.1 in 1 file"))
        .stderr(contains("next: commit the change, then run ks release"));
}

#[test]
fn marketplace_selection_updates_both_plugin_manifests() {
    let dir = tempdir().unwrap();
    ks(dir.path(), &["new", "--marketplace", "market"])
        .assert()
        .success();
    let root = dir.path().join("market");
    for name in ["hello", "world"] {
        ks(&root, &["new", "--plugin", name]).assert().success();
    }
    ks(&root, &["marketplace", "build"]).assert().success();
    ks(&root, &["version", "minor"])
        .assert()
        .code(1)
        .stderr(contains("--plugin"))
        .stderr(contains("hello"))
        .stderr(contains("world"));
    let plugin = root.join("plugins/hello");
    let file = plugin.join(".claude-plugin/plugin.json");
    fs::write(&file, "{\"homepage\":\"https://example.org\"}\r\n").unwrap();
    ks(&root, &["version", "minor", "--plugin", "hello"])
        .assert()
        .success()
        .stderr(contains("Bumped hello 0.1.0 to 0.2.0 in 3 files"));
    for path in [".claude-plugin/plugin.json", ".codex-plugin/plugin.json"] {
        let bytes = fs::read(plugin.join(path)).unwrap();
        assert!(!bytes.contains(&b'\r'));
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(json["version"], "0.2.0");
    }
    assert!(
        fs::read_to_string(file)
            .unwrap()
            .contains("https://example.org")
    );
    ks(&root, &["check"]).assert().success();
}

#[test]
fn failed_plugin_write_restores_earlier_files() {
    let dir = tempdir().unwrap();
    ks(dir.path(), &["new", "--plugin", "hello"])
        .assert()
        .success();
    let root = dir.path().join("hello");
    let manifest = fs::read(root.join("ks.toml")).unwrap();
    let first = fs::read(root.join(".claude-plugin/plugin.json")).unwrap();
    let second = root.join(".codex-plugin/plugin.json");
    let original = fs::read(&second).unwrap();
    let mut permissions = fs::metadata(&second).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&second, permissions).unwrap();
    ks(&root, &["version", "patch"]).assert().code(1);
    #[cfg(windows)]
    {
        let mut permissions = fs::metadata(&second).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(&second, permissions).unwrap();
    }
    assert_eq!(fs::read(root.join("ks.toml")).unwrap(), manifest);
    assert_eq!(
        fs::read(root.join(".claude-plugin/plugin.json")).unwrap(),
        first
    );
    assert_eq!(fs::read(second).unwrap(), original);
}

#[test]
fn refuses_to_write_while_another_version_edit_owns_the_package() {
    let dir = tempdir().unwrap();
    ks(dir.path(), &["new", "--skill", "hello"])
        .assert()
        .success();
    let root = dir.path().join("hello");
    let manifest = root.join("ks.toml");
    let original = fs::read(&manifest).unwrap();
    let lock = root.join(".ks-version.lock");
    fs::write(&lock, "").unwrap();
    ks(&root, &["version", "patch"])
        .assert()
        .code(1)
        .stderr(contains("another version edit"));
    assert_eq!(fs::read(&manifest).unwrap(), original);
    assert!(lock.is_file());
    fs::remove_file(&lock).unwrap();
    ks(&root, &["version", "patch"]).assert().success();
    assert!(!lock.exists());
}
