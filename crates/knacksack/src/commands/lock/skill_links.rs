use std::{env, ffi::OsString, fs, path::Path, process::Command};

use serde_json::{Value, json};

use crate::{
    checksum::{Domain, checksum, entries_from_dir},
    git::testutil::Fixture,
    lock::{Lock, LockedPackage},
    source::SourceId,
    store::Store,
};

const URL: &str = "https://example.test/team/work";
const CHILD: &str = "KNACKSACK_TEST_SKILL_LINK_COMMAND";
const MANIFEST: &[u8] = b"[package]\nname = 'work'\nversion = '0.1.0'\n";
const SKILL: &[u8] = b"---\nname: work\ndescription: fixture skill\n---\n";

#[test]
fn skill_link_command() {
    if let Ok(command) = env::var(CHILD) {
        let args = ["ks", &command, "--json"].map(OsString::from);
        std::process::exit(crate::run(args) as i32);
    }
}

fn run(repo: &Fixture, cwd: &Path, cache: &str, command: &str) -> (Option<i32>, Value) {
    let root = repo.work().parent().unwrap();
    let output = Command::new(env::current_exe().unwrap())
        .env_clear()
        .env(CHILD, command)
        .env("HOME", root.join("home"))
        .env("PATH", "/usr/bin:/bin")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("KNACKSACK_CONFIG_DIR", root.join("config"))
        .env("KNACKSACK_CACHE_DIR", root.join(cache))
        .env("KNACKSACK_STATE_DIR", root.join("state"))
        .current_dir(cwd)
        .args([
            "--exact",
            "commands::lock::skill_links::skill_link_command",
            "--nocapture",
        ])
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let document = stdout
        .lines()
        .find(|line| line.starts_with('{'))
        .unwrap_or_else(|| {
            panic!(
                "ks {command}: {stdout}\n{}",
                String::from_utf8_lossy(&output.stderr)
            )
        });
    (
        output.status.code(),
        serde_json::from_str(document).unwrap(),
    )
}

fn git_project(repo: &Fixture) -> std::path::PathBuf {
    repo.publish();
    let root = repo.work().parent().unwrap();
    let project = root.join("project");
    fs::create_dir(&project).unwrap();
    fs::write(
        root.join("home/.gitconfig"),
        format!(
            "[ssh]\nvariant = simple\n[core]\nsshCommand = /bin/sh -c 'exec git upload-pack \"$HOME/../remote.git\"' fixture\n[url \"ssh://fixture/repo\"]\ninsteadOf = {URL}\n"
        ),
    )
    .unwrap();
    fs::write(
        project.join("ks.toml"),
        format!("[dependencies]\nwork = {{ git = '{URL}' }}\n"),
    )
    .unwrap();
    project
}

fn assert_root_skill_refusal((status, document): (Option<i32>, Value)) {
    assert_eq!(status, Some(1), "{document}");
    assert_eq!(
        document["error"],
        json!({
            "headline": "cannot read executable parts for package \"work\"",
            "cause": ["cannot read plugin parts at SKILL.md: plugin components cannot be symlinks"],
            "help": ["fix the reported component in the package source, then run `ks lock`"],
            "code": 1
        })
    );
}

#[test]
fn commands_reject_a_linked_root_skill_with_the_sync_diagnostic() {
    let repo = Fixture::new();
    repo.commit_files(&[("ks.toml", MANIFEST, false), ("body.md", SKILL, false)]);
    repo.add_symlink("SKILL.md", b"body.md");
    let commit = repo.commit_index();
    repo.run_at(repo.work(), ["checkout-index", "--force", "--all"]);
    let project = git_project(&repo);
    let root = repo.work().parent().unwrap();
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\nwork = { path = 'work' }\n",
    )
    .unwrap();

    let sync = run(&repo, &project, "sync-cache", "sync");
    let fresh_git_lock = run(&repo, &project, "git-lock-cache", "lock");
    let lock_path = project.join("ks.lock");
    assert!(!lock_path.exists());

    // An older lock can exist even after its materialized tree is evicted.
    let digest = checksum(Domain::Tree, &entries_from_dir(repo.work()).unwrap()).unwrap();
    let store = Store::open(root.join("git-lock-cache")).unwrap();
    fs::rename(store.tree_path(&digest), root.join("evicted-tree")).unwrap();
    let lock = Lock::new(vec![LockedPackage {
        name: "work".into(),
        version: None,
        source: SourceId::parse_git(URL, None).unwrap(),
        via: None,
        commit: Some(commit.to_string()),
        checksum: digest,
        dependencies: Vec::new(),
        without: Vec::new(),
        agents: Vec::new(),
        approvals: Vec::new(),
        agent_trust: Default::default(),
    }]);
    let old_lock = lock.write().unwrap();
    fs::write(&lock_path, &old_lock).unwrap();
    fs::rename(repo.remote(), root.join("offline-remote.git")).unwrap();

    for result in [
        sync,
        fresh_git_lock,
        run(&repo, &project, "git-lock-cache", "lock"),
        run(&repo, root, "path-lock-cache", "lock"),
        run(&repo, repo.work(), "check-cache", "check"),
    ] {
        assert_root_skill_refusal(result);
    }
    assert_eq!(fs::read_to_string(lock_path).unwrap(), old_lock);
    assert!(!store.contains(&lock.packages[0].checksum));
    assert!(!root.join("ks.lock").exists());
}

#[test]
fn commands_reject_a_linked_root_skill_file_in_a_plugin() {
    let repo = Fixture::new();
    repo.commit_files(&[
        ("ks.toml", MANIFEST, false),
        (
            ".claude-plugin/plugin.json",
            br#"{"name":"work","version":"0.1.0"}"#,
            false,
        ),
        ("body.md", SKILL, false),
    ]);
    repo.add_symlink("SKILL.md", b"body.md");
    repo.commit_index();
    repo.run_at(repo.work(), ["checkout-index", "--force", "--all"]);
    let project = git_project(&repo);

    for result in [
        run(&repo, repo.work(), "check-cache", "check"),
        run(&repo, &project, "git-lock-cache", "lock"),
        run(&repo, &project, "sync-cache", "sync"),
    ] {
        assert_root_skill_refusal(result);
    }
    assert!(!project.join("ks.lock").exists());
}

#[test]
fn plugin_still_rejects_a_linked_nested_skill() {
    let repo = Fixture::new();
    repo.commit_files(&[
        ("ks.toml", MANIFEST, false),
        (".claude-plugin/plugin.json", br#"{"name":"work"}"#, false),
        ("skills/work/body.md", SKILL, false),
    ]);
    repo.add_symlink("skills/work/SKILL.md", b"body.md");
    repo.commit_index();
    repo.run_at(repo.work(), ["checkout-index", "--force", "--all"]);
    let project = git_project(&repo);

    for (command, cwd) in [
        ("lock", project.as_path()),
        ("sync", &project),
        ("check", repo.work()),
    ] {
        let result = run(&repo, cwd, command, command);
        assert_eq!(result.0, Some(1), "ks {command}: {}", result.1);
        let causes = result.1["error"]["cause"].to_string();
        assert!(
            causes.contains("skills/work/SKILL.md")
                && causes.contains("cannot copy plugin symlink"),
            "ks {command}: {}",
            result.1
        );
    }
}
