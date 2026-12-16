use std::{fs, path::Path, time::Instant};

use assert_cmd::{Command, cargo::cargo_bin_cmd};
use knacksack::lock::Lock;
use predicates::str::contains;

const CATALOG: &str = r#"{"name":"example-org","plugins":[{"name":"roadmap","source":"./plugins/roadmap"},{"name":"helper","source":"./plugins/helper"}]}"#;
const MANIFEST: &str = "[marketplaces]\nwork = { path = '../skills' }\n[dependencies]\nroadmap = { marketplace = 'work' }\n";

struct Fixture {
    scratch: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let fixture = Self {
            scratch: tempfile::tempdir().unwrap(),
        };
        for folder in [
            "home",
            "project",
            "skills/.claude-plugin",
            "skills/plugins/roadmap",
            "skills/plugins/helper",
        ] {
            fs::create_dir_all(fixture.root().join(folder)).unwrap();
        }
        fixture.write("project/ks.toml", MANIFEST);
        fixture.write("skills/.claude-plugin/marketplace.json", CATALOG);
        fixture.write(
            "skills/plugins/roadmap/ks.toml",
            "[dependencies]\nhelper = '*'\n",
        );
        fixture.write("skills/plugins/helper/README.md", "helper");
        fixture
    }

    fn root(&self) -> &Path {
        self.scratch.path()
    }

    fn write(&self, path: &str, text: &str) {
        fs::write(self.root().join(path), text).unwrap();
    }

    fn ks(&self) -> Command {
        let mut command = cargo_bin_cmd!("ks");
        command
            .env_clear()
            .current_dir(self.root().join("project"))
            .env("PATH", self.root().join("bin"))
            .env("HOME", self.root().join("home"))
            .env("USERPROFILE", self.root().join("home"))
            .env("KNACKSACK_CONFIG_DIR", self.root().join("config"))
            .env("KNACKSACK_STATE_DIR", self.root().join("state"))
            .env("KNACKSACK_CACHE_DIR", self.root().join("cache"))
            .env("NO_COLOR", "1");
        #[cfg(windows)]
        command.env("SystemRoot", std::env::var_os("SystemRoot").unwrap());
        command
    }
}

#[cfg(unix)]
#[test]
fn warns_once_about_ignored_files_inside_selected_plugins() {
    use std::process::Command as Process;

    let fixture = Fixture::new();
    let path = std::env::var_os("PATH").unwrap();
    let git_dir = std::env::split_paths(&path)
        .find(|dir| dir.join("git").is_file())
        .unwrap();
    let bin = fixture.root().join("bin");
    fs::create_dir(&bin).unwrap();
    knacksack::exec_support::write_executable(&bin.join("claude"), b"#!/bin/sh\necho '2.1.121'\n");
    let path = std::env::join_paths([bin, git_dir]).unwrap();
    fixture.write("skills/.gitignore", "*.local\n");
    fixture.write("skills/plugins/helper/ignored.local", "copied");
    fixture.write("skills/other.local", "not copied");
    assert!(
        Process::new("git")
            .env_clear()
            .env("PATH", &path)
            .env("HOME", fixture.root().join("home"))
            .current_dir(fixture.root().join("skills"))
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success()
    );

    let mut command = fixture.ks();
    let result = command
        .env("PATH", &path)
        .args(["sync", "--agent", "claude", "--dry-run", "-v"])
        .assert()
        .success();
    let stderr = String::from_utf8_lossy(&result.get_output().stderr);
    assert_eq!(
        stderr
            .matches("1 Git-ignored file will be installed")
            .count(),
        1,
        "{stderr}"
    );
    assert!(stderr.contains("plugins/helper/ignored.local"), "{stderr}");
    assert!(!stderr.contains("other.local"), "{stderr}");
}

#[cfg(unix)]
#[test]
fn switching_to_git_requests_fresh_approval_for_the_same_hook_and_server() {
    use std::process::Command as Process;

    let fixture = Fixture::new();
    let path = std::env::var_os("PATH").unwrap();
    let bin = fixture.root().join("bin");
    fs::create_dir(&bin).unwrap();
    knacksack::exec_support::write_executable(
        &bin.join("claude"),
        b"#!/bin/sh\ncase \"$*\" in --version) echo '2.1.347';; 'plugin list --json') echo '[]';; *) exit 2;; esac\n",
    );
    let path =
        std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(&path))).unwrap();
    fs::create_dir(fixture.root().join("skills/plugins/roadmap/hooks")).unwrap();
    fixture.write(
        "skills/plugins/roadmap/hooks/hooks.json",
        r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo example"}]}]}}"#,
    );
    fixture.write(
        "skills/plugins/roadmap/.mcp.json",
        r#"{"mcpServers":{"example-server":{"command":"echo","args":["example"]}}}"#,
    );
    let git = |args: &[&str]| {
        let output = Process::new("git")
            .env_clear()
            .env("PATH", &path)
            .env("HOME", fixture.root().join("home"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(fixture.root().join("skills"))
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["add", "-A"]);
    git(&[
        "-c",
        "user.name=Fixture",
        "-c",
        "user.email=fixture@example.org",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-qm",
        "fixture",
    ]);
    git(&["clone", "-q", "--bare", ".", "../home/fixture.git"]);
    fixture
        .ks()
        .env("PATH", &path)
        .args(["sync", "--agent", "claude", "--trust"])
        .assert()
        .success();

    let locked = || {
        Lock::parse(&fs::read_to_string(fixture.root().join("project/ks.lock")).unwrap()).unwrap()
    };
    let before = locked();
    assert_eq!(
        before
            .packages
            .iter()
            .find(|package| package.name == "roadmap")
            .unwrap()
            .approvals
            .len(),
        2
    );
    fixture.write("home/.gitconfig",
        "[ssh]\nvariant = simple\n[core]\nsshCommand = sh -c 'exec git upload-pack \"$HOME/fixture.git\"'\n[url \"ssh://example.org/fixture\"]\ninsteadOf = https://example.org/example-org/skills.git\n");
    fixture.write(
        "project/ks.toml",
        &MANIFEST.replace(
            "{ path = '../skills' }",
            "'https://example.org/example-org/skills.git'",
        ),
    );
    fixture
        .ks()
        .env("PATH", &path)
        .arg("lock")
        .assert()
        .success();
    let after = locked();
    assert!(after.path_marketplaces.is_empty());
    assert!(
        after
            .packages
            .iter()
            .all(|package| package.commit.is_some() && package.approvals.is_empty())
    );
    for (local, git) in before.packages.iter().zip(&after.packages) {
        assert_eq!(local.name, git.name);
        assert_eq!(local.checksum, git.checksum);
    }
    let mut command = fixture.ks();
    let result = command
        .env("PATH", &path)
        .args(["sync", "--agent", "claude", "--dry-run", "--json"])
        .assert()
        .success();
    let document: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    let needed = document["needed"].as_array().unwrap();
    assert_eq!(needed.len(), 2, "{document}");
    assert!(
        needed.iter().any(|part| part["id"] == "example-server"),
        "{document}"
    );
    assert!(
        needed
            .iter()
            .any(|part| part["id"] == "hooks/hooks.json:session_start:0:0"),
        "{document}"
    );
    fixture
        .ks()
        .env("PATH", &path)
        .args(["sync", "--agent", "claude", "--trust"])
        .assert()
        .success();
    fixture
        .ks()
        .args(["list", "--json"])
        .assert()
        .success()
        .stdout(contains(r#""claude":"installed""#));
}

#[test]
fn path_marketplace_lock_is_portable_and_bare_dependencies_use_the_same_folder() {
    let fixture = Fixture::new();
    fixture.ks().arg("lock").assert().success();
    let bytes = fs::read_to_string(fixture.root().join("project/ks.lock")).unwrap();
    let lock = Lock::parse(&bytes).unwrap();
    assert_eq!(lock.write().unwrap(), bytes);
    assert!(bytes.contains("path = \"../skills\""));
    assert_eq!(lock.packages.len(), 2);
    let roadmap = lock
        .packages
        .iter()
        .find(|package| package.name == "roadmap")
        .unwrap();
    assert_eq!(roadmap.source.as_str(), "path+../skills/plugins/roadmap");
    assert!(roadmap.commit.is_none());
    assert_eq!(
        roadmap.dependencies[0].source.as_str(),
        "path+../skills/plugins/helper"
    );
    fixture
        .ks()
        .args(["why", "roadmap"])
        .assert()
        .success()
        .stdout(contains("../skills"))
        .stdout(contains(
            fixture
                .root()
                .join("skills")
                .canonicalize()
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/")
                .trim_start_matches("//?/"),
        ));
    fixture.ks().args(["lock", "--locked"]).assert().success();
    fixture.ks().arg("sync").assert().success();
    let start = Instant::now();
    fixture
        .ks()
        .arg("sync")
        .assert()
        .success()
        .stderr(contains("Audited 2 packages"));
    eprintln!(
        "unchanged folder marketplace sync took {:?}",
        start.elapsed()
    );
}

#[test]
fn missing_folder_fails_lock_and_sync_and_drift_uses_exit_four() {
    let fixture = Fixture::new();
    fixture.ks().arg("lock").assert().success();
    fixture.write("skills/plugins/helper/README.md", "changed");
    fixture.ks().args(["lock", "--locked"]).assert().code(4);
    fixture.ks().arg("lock").assert().success();
    fixture.write(
        "skills/.claude-plugin/marketplace.json",
        &format!("{CATALOG}\n"),
    );
    fixture.ks().args(["lock", "--locked"]).assert().code(4);
    fs::rename(
        fixture.root().join("skills"),
        fixture.root().join("elsewhere"),
    )
    .unwrap();
    for args in [&["lock", "--locked"][..], &["sync", "--locked"], &["sync"]] {
        fixture
            .ks()
            .args(args)
            .assert()
            .code(1)
            .stderr(contains("the marketplace folder ../skills does not exist"))
            .stderr(contains("ks.toml"))
            .stderr(contains(
                "check it out there or remove the marketplace from ks.toml",
            ));
    }
}

#[test]
fn project_check_warns_about_absolute_paths_and_global_lock_requires_one() {
    let fixture = Fixture::new();
    let folder = fixture.root().join("skills").canonicalize().unwrap();
    let folder = folder.to_string_lossy().replace('\\', "/");
    let folder = folder.trim_start_matches("//?/");
    fixture.write("project/ks.toml", &MANIFEST.replace("../skills", folder));
    fixture
        .ks()
        .arg("check")
        .assert()
        .success()
        .stderr(contains("is machine specific"));
    fixture.ks().arg("lock").assert().success();
    fs::create_dir(fixture.root().join("config")).unwrap();
    fixture.write("config/ks.toml", MANIFEST);
    fixture
        .ks()
        .args(["lock", "-g"])
        .assert()
        .code(1)
        .stderr(contains(
            "a global folder marketplace requires an absolute path",
        ));
    fixture.write("config/ks.toml", &MANIFEST.replace("../skills", folder));
    fixture.ks().args(["lock", "-g"]).assert().success();
}

#[test]
fn folder_marketplace_rejects_escaping_entries() {
    let fixture = Fixture::new();
    for path in [
        "../outside",
        "/absolute",
        "C:/absolute",
        "./plugins/../roadmap",
    ] {
        fixture.write(
            "skills/.claude-plugin/marketplace.json",
            &CATALOG.replace("./plugins/roadmap", path),
        );
        fixture
            .ks()
            .arg("lock")
            .assert()
            .code(1)
            .stderr(contains("invalid marketplace plugin"));
    }
}

#[test]
fn folder_marketplaces_in_package_manifests_are_ignored() {
    let fixture = Fixture::new();
    fixture.write(
        "skills/plugins/roadmap/ks.toml",
        "[marketplaces]\nwork = { path = '../missing' }\n[dependencies]\nhelper = '*'\n",
    );
    fixture.ks().arg("lock").assert().success();
}

#[cfg(unix)]
#[test]
fn folder_marketplace_refuses_manifest_directory_and_tree_symlinks() {
    use std::os::unix::fs::symlink;

    let fixture = Fixture::new();
    let root = fixture.root();
    symlink("README.md", root.join("skills/plugins/helper/alias")).unwrap();
    fixture
        .ks()
        .arg("lock")
        .assert()
        .code(1)
        .stderr(contains("symlink"));
    fs::remove_file(root.join("skills/plugins/helper/alias")).unwrap();
    fs::rename(
        root.join("skills/plugins/helper"),
        root.join("skills/helper"),
    )
    .unwrap();
    symlink("../helper", root.join("skills/plugins/helper")).unwrap();
    fixture
        .ks()
        .arg("lock")
        .assert()
        .code(1)
        .stderr(contains("symlink"));
    fs::rename(root.join("skills/.claude-plugin"), root.join("descriptor")).unwrap();
    symlink("../descriptor", root.join("skills/.claude-plugin")).unwrap();
    fixture
        .ks()
        .arg("lock")
        .assert()
        .code(1)
        .stderr(contains("symlink"));
}
