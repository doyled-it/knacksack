use std::{fs, path::Path};

use assert_cmd::{Command, cargo::cargo_bin_cmd};
use predicates::str::contains;
use tempfile::tempdir;

fn new(root: &Path) -> Command {
    let mut command = cargo_bin_cmd!("ks");
    command.env_clear().current_dir(root).arg("new");
    #[cfg(windows)]
    if let Some(system_root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", system_root);
    }
    command
}

#[test]
fn creates_a_skill_in_the_named_child() {
    let dir = tempdir().unwrap();
    new(dir.path())
        .args(["--skill", "sample"])
        .assert()
        .success()
        .stderr(contains("Created skill `sample` in 2 files"))
        .stderr(contains("next: cd sample"));
    let root = dir.path().join("sample");
    let manifest =
        knacksack::manifest::parse(&fs::read_to_string(root.join("ks.toml")).unwrap()).unwrap();
    assert_eq!(manifest.package.unwrap().name, "sample");
    assert_eq!(
        knacksack::author::read_skill(&root.join("SKILL.md"))
            .unwrap()
            .name,
        "sample"
    );
}

#[test]
fn uses_the_current_folder_name_when_omitted() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("sample");
    fs::create_dir(&root).unwrap();
    new(&root)
        .arg("--plugin")
        .assert()
        .success()
        .stderr(contains("Created plugin `sample` in 4 files"))
        .stderr(contains("next: run ks check"));
    assert!(root.join("skills/sample/SKILL.md").is_file());
    for path in [".claude-plugin/plugin.json", ".codex-plugin/plugin.json"] {
        let doc: serde_json::Value =
            serde_json::from_slice(&fs::read(root.join(path)).unwrap()).unwrap();
        assert_eq!(doc["name"], "sample");
    }
}

#[test]
fn creates_a_marketplace_the_builder_already_considers_current() {
    let dir = tempdir().unwrap();
    new(dir.path())
        .args(["--marketplace", "sample"])
        .assert()
        .success()
        .stderr(contains("Created marketplace `sample` in 3 files"));
    let root = dir.path().join("sample");
    assert!(root.join("plugins").is_dir());
    assert!(
        knacksack::author::build::prepare(&root)
            .unwrap_or_else(|error| panic!("{}", error.headline))
            .iter()
            .all(|file| file.generation() == knacksack::author::Generation::Unchanged)
    );
}

#[test]
fn refuses_nonempty_destinations_and_lists_their_entries() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("sample");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("SKILL.md"), "keep me").unwrap();
    fs::write(root.join("notes.md"), "keep me too").unwrap();

    for (cwd, args) in [
        (root.as_path(), &["--skill"][..]),
        (dir.path(), &["--skill", "sample"][..]),
    ] {
        new(cwd)
            .args(args)
            .assert()
            .code(1)
            .stderr(contains("SKILL.md"))
            .stderr(contains("notes.md"));
    }
    assert_eq!(
        fs::read_to_string(root.join("SKILL.md")).unwrap(),
        "keep me"
    );
    assert!(!root.join("ks.toml").exists());
}

#[test]
fn refuses_names_outside_the_package_name_rule() {
    let dir = tempdir().unwrap();
    for name in ["../sample", "Bad", ""] {
        new(dir.path())
            .args(["--skill", name])
            .assert()
            .code(1)
            .stderr(contains("invalid package name"));
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}
