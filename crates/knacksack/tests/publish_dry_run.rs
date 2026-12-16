use std::{fs, path::Path, process::Command as Process};

use assert_cmd::cargo::cargo_bin_cmd;
use predicates::{prelude::PredicateBooleanExt, str::contains};
use tempfile::tempdir;

fn git(dir: &Path, args: &[&str]) {
    let status = Process::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

fn package(root: &Path) {
    fs::create_dir_all(root.join("skills/example")).unwrap();
    fs::write(
        root.join("ks.toml"),
        "[package]\nname = 'example'\nversion = '1.0.0'\ndescription = 'Example'\n",
    )
    .unwrap();
    fs::write(
        root.join("skills/example/SKILL.md"),
        "---\nname: example\ndescription: example\n---\nbody\n",
    )
    .unwrap();
    git(root, &["init", "-q", "-b", "main", "."]);
    git(root, &["config", "user.name", "Test"]);
    git(root, &["config", "user.email", "test@example.test"]);
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", "release"]);
    git(root, &["tag", "v1.0.0"]);
    git(
        root,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/team/example.git",
        ],
    );
}

fn ks(root: &Path, scratch: &Path) -> assert_cmd::Command {
    let mut command = cargo_bin_cmd!("ks");
    command
        .current_dir(root)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", scratch.join("home"))
        .env("KNACKSACK_CONFIG_DIR", scratch.join("config"))
        .env("KNACKSACK_STATE_DIR", scratch.join("state"))
        .env("KNACKSACK_CACHE_DIR", scratch.join("cache"));
    #[cfg(windows)]
    command.env(
        "SystemRoot",
        std::env::var_os("SystemRoot").unwrap_or_default(),
    );
    command
}

#[test]
fn refuses_a_folder_marketplace_source_as_the_publish_origin() {
    let scratch = tempdir().unwrap();
    let root = scratch.path().join("package");
    fs::create_dir(&root).unwrap();
    package(&root);
    git(
        &root,
        &[
            "remote",
            "set-url",
            "origin",
            "path+../skills/plugins/example",
        ],
    );
    ks(&root, scratch.path())
        .args(["publish", "--dry-run"])
        .assert()
        .failure()
        .stderr(contains("origin must point to a GitHub repository"));
}

#[test]
fn refuses_to_publish_a_package_with_a_folder_marketplace_dependency() {
    let scratch = tempdir().unwrap();
    let root = scratch.path().join("package");
    fs::create_dir(&root).unwrap();
    package(&root);
    let path = root.join("ks.toml");
    let manifest = fs::read_to_string(&path).unwrap();
    fs::write(path, format!("{manifest}\n[marketplaces]\nwork = {{ path = '../skills' }}\n[dependencies]\nhelper = {{ marketplace = 'work' }}\n")).unwrap();
    ks(&root, scratch.path())
        .args(["publish", "--dry-run"])
        .assert()
        .failure()
        .stderr(contains("uses the local marketplace"));
}

#[test]
fn a_dry_run_prints_one_human_line_and_json_only_on_request() {
    let scratch = tempdir().unwrap();
    let root = scratch.path().join("package");
    fs::create_dir(&root).unwrap();
    package(&root);

    ks(&root, scratch.path())
        .args(["publish", "--dry-run"])
        .assert()
        .success()
        .stdout("")
        .stderr(contains("Would publish team/example v1.0.0 at commit "));

    ks(&root, scratch.path())
        .args(["--json", "publish", "--dry-run"])
        .assert()
        .success()
        .stdout(contains(r#""action":"dry_run""#).and(contains(r#""repo":"team/example""#)))
        .stderr("");
}
