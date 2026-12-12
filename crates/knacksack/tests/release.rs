use std::{
    env,
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    process::{Command as Process, Output},
};

use assert_cmd::{Command, cargo::cargo_bin_cmd};
use predicates::str::contains;
use tempfile::{TempDir, tempdir};

struct Repo {
    scratch: TempDir,
    root: PathBuf,
    bare: PathBuf,
}

impl Repo {
    fn new() -> Self {
        let scratch = tempdir().unwrap();
        let repo = Self {
            root: scratch.path().join("repo"),
            bare: scratch.path().join("origin.git"),
            scratch,
        };
        fs::create_dir(&repo.root).unwrap();
        fs::create_dir(&repo.bare).unwrap();
        repo.git_at(&repo.bare, ["init", "--bare"]);
        repo.git(["init", "-b", "main"]);
        repo.git([
            OsStr::new("remote"),
            OsStr::new("add"),
            OsStr::new("origin"),
            repo.bare.as_os_str(),
        ]);
        repo
    }

    fn env(&self) -> Vec<(&'static str, std::ffi::OsString)> {
        let mut entries = vec![
            ("HOME", self.scratch.path().as_os_str().to_owned()),
            ("USERPROFILE", self.scratch.path().as_os_str().to_owned()),
            (
                "XDG_CONFIG_HOME",
                self.scratch.path().as_os_str().to_owned(),
            ),
            ("GIT_CONFIG_NOSYSTEM", "1".into()),
            ("GIT_AUTHOR_NAME", "Example Author".into()),
            ("GIT_AUTHOR_EMAIL", "author@example.org".into()),
            ("GIT_COMMITTER_NAME", "Example Author".into()),
            ("GIT_COMMITTER_EMAIL", "author@example.org".into()),
            ("GIT_TERMINAL_PROMPT", "0".into()),
            ("GIT_ALLOW_PROTOCOL", "file".into()),
        ];
        for name in ["PATH", "SystemRoot", "ComSpec"] {
            if let Some(value) = env::var_os(name) {
                entries.push((name, value));
            }
        }
        entries
    }

    fn ks(&self, root: &Path, args: &[&str]) -> Command {
        let mut command = cargo_bin_cmd!("ks");
        command
            .env_clear()
            .envs(self.env())
            .current_dir(root)
            .args(args);
        command
    }

    fn git_at(&self, root: &Path, args: impl IntoIterator<Item: AsRef<OsStr>>) -> String {
        let Output {
            status,
            stdout,
            stderr,
        } = Process::new("git")
            .env_clear()
            .envs(self.env())
            .current_dir(root)
            .args(args)
            .output()
            .unwrap();
        assert!(status.success(), "{}", String::from_utf8_lossy(&stderr));
        String::from_utf8(stdout).unwrap().trim().to_owned()
    }

    fn git(&self, args: impl IntoIterator<Item: AsRef<OsStr>>) -> String {
        self.git_at(&self.root, args)
    }

    fn publish_main(&self) {
        self.commit();
        self.git(["push", "-u", "origin", "main"]);
    }

    fn commit(&self) {
        self.git(["add", "."]);
        self.git(["commit", "-m", "Record packages"]);
    }

    fn skill(&self) -> PathBuf {
        self.ks(&self.root, &["new", "--skill", "hello"])
            .assert()
            .success();
        self.root.join("hello")
    }
}

#[test]
fn dry_run_prints_the_plan_and_unknown_host_needs_an_override() {
    let repo = Repo::new();
    let package = repo.skill();
    repo.publish_main();
    repo.ks(&package, &["release", "--dry-run"])
        .assert()
        .code(1)
        .stderr(contains("--host github"));
    repo.ks(&package, &["release", "--dry-run", "--host", "github"])
        .assert()
        .success()
        .stderr(contains("Would release v0.1.0"))
        .stderr(contains("origin"))
        .stderr(contains("git tag -a v0.1.0"))
        .stderr(contains("git push"))
        .stderr(contains(
            "gh release create v0.1.0 --verify-tag --title v0.1.0 --generate-notes",
        ));
    assert_eq!(repo.git(["tag"]), "");
    assert_eq!(repo.git_at(&repo.bare, ["tag"]), "");
}

#[test]
fn upstream_of_current_branch_takes_precedence() {
    let repo = Repo::new();
    let package = repo.skill();
    repo.commit();
    repo.git([
        OsStr::new("remote"),
        OsStr::new("add"),
        OsStr::new("upstream"),
        repo.bare.as_os_str(),
    ]);
    repo.git(["push", "-u", "upstream", "main"]);
    let output = repo
        .ks(
            &package,
            &["release", "--dry-run", "--host", "github", "--json"],
        )
        .assert()
        .success()
        .stderr("");
    let json: serde_json::Value = serde_json::from_slice(&output.get_output().stdout).unwrap();
    assert_eq!(json["remote"], "upstream");
}

#[test]
fn tag_only_checks_tracked_changes_repo_wide_and_untracked_changes_in_the_package() {
    let repo = Repo::new();
    let package = repo.skill();
    let readme = repo.root.join("README.md");
    fs::write(&readme, "examples").unwrap();
    repo.publish_main();
    fs::write(&readme, "changed").unwrap();
    repo.ks(&package, &["release", "--no-push"])
        .assert()
        .code(1)
        .stderr(contains("git status"));
    repo.git(["restore", "README.md"]);
    let local = package.join("scratch");
    fs::write(&local, "package scratch").unwrap();
    repo.ks(&package, &["release", "--no-push"])
        .assert()
        .code(1)
        .stderr(contains("scratch"));
    fs::remove_file(local).unwrap();
    fs::write(repo.root.join("untracked"), "outside the package").unwrap();
    repo.ks(&package, &["release", "--no-push"])
        .assert()
        .success()
        .stderr(contains("Tagged v0.1.0"));
    assert_eq!(repo.git(["cat-file", "-t", "v0.1.0"]), "tag");
    assert_eq!(
        repo.git(["rev-list", "-n", "1", "v0.1.0"]),
        repo.git(["rev-parse", "HEAD"])
    );
    assert_eq!(repo.git_at(&repo.bare, ["tag"]), "");
}

#[test]
fn refuses_unpushed_head_and_invalid_package() {
    let repo = Repo::new();
    let package = repo.skill();
    repo.publish_main();
    fs::write(package.join("SKILL.md"), "broken").unwrap();
    repo.commit();
    repo.ks(&package, &["release", "--no-push"])
        .assert()
        .code(1)
        .stderr(contains("ks check"));
    repo.git(["revert", "--no-edit", "HEAD"]);
    repo.ks(&package, &["release", "--no-push"])
        .assert()
        .code(1)
        .stderr(contains("git push"));
    assert_eq!(repo.git(["tag"]), "");
}

#[test]
fn tags_only_listed_plugins_with_the_package_name() {
    let repo = Repo::new();
    repo.ks(&repo.root, &["new", "--marketplace", "market"])
        .assert()
        .success();
    let marketplace = repo.root.join("market");
    repo.ks(&marketplace, &["new", "--plugin", "hello"])
        .assert()
        .success();
    repo.ks(&marketplace, &["marketplace", "build"])
        .assert()
        .success();
    let listed = marketplace.join("plugins/hello");
    repo.ks(&marketplace.join("plugins"), &["new", "--plugin", "other"])
        .assert()
        .success();
    repo.publish_main();
    for (root, args) in [
        (listed.as_path(), &["release", "--dry-run", "--no-push"][..]),
        (
            marketplace.as_path(),
            &["release", "--dry-run", "--no-push", "--plugin", "hello"][..],
        ),
    ] {
        repo.ks(root, args)
            .assert()
            .success()
            .stderr(contains("hello--v0.1.0"));
    }
    repo.ks(
        &marketplace.join("plugins/other"),
        &["release", "--no-push"],
    )
    .assert()
    .success()
    .stderr(contains("Tagged v0.1.0"));
}

#[test]
fn rejects_remote_annotated_tag_at_a_different_commit() {
    let repo = Repo::new();
    let package = repo.skill();
    repo.publish_main();
    repo.git(["tag", "-a", "v0.1.0", "-m", "older release"]);
    repo.git(["push", "origin", "v0.1.0"]);
    repo.git(["tag", "-d", "v0.1.0"]);
    fs::write(repo.root.join("README.md"), "new commit").unwrap();
    repo.commit();
    repo.git(["push"]);
    repo.ks(&package, &["release", "--no-push"])
        .assert()
        .code(1)
        .stderr(contains("different commit"));
    assert_eq!(repo.git(["tag"]), "");
}

#[cfg(unix)]
mod hosting {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn run(repo: &Repo, root: &Path, args: &[&str], scripts: &str) -> Command {
        let bin = repo.scratch.path().join("bin");
        fs::create_dir_all(&bin).unwrap();
        for cli in ["gh", "glab"] {
            let path = bin.join(cli);
            fs::write(
                &path,
                format!(
                    "#!/bin/sh\nprintf '%s\\n' \"${{0##*/}}\" \"$@\" >>\"$CALLS\"\n{scripts}\n"
                ),
            )
            .unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let git_path = Process::new("/usr/bin/which").arg("git").output().unwrap();
        assert!(git_path.status.success());
        let git_path = String::from_utf8(git_path.stdout).unwrap();
        std::os::unix::fs::symlink(git_path.trim(), bin.join("git")).ok();
        // Only the fake hosting binaries and a link to Git are visible.
        let mut command = repo.ks(root, args);
        command
            .env("PATH", &bin)
            .env("CALLS", repo.scratch.path().join("calls"));
        command
    }

    #[test]
    fn github_creates_a_prerelease_then_checks_before_resuming() {
        let repo = Repo::new();
        let package = repo.skill();
        repo.ks(&package, &["version", "1.2.0-rc.1"])
            .assert()
            .success();
        repo.publish_main();
        let args = ["release", "--host", "github", "--notes", "Example's notes"];
        run(&repo, &package, &args, "exit 1").assert().code(1);
        assert_eq!(
            repo.git_at(&repo.bare, ["cat-file", "-t", "v1.2.0-rc.1"]),
            "tag"
        );
        let first = fs::read_to_string(repo.scratch.path().join("calls")).unwrap();
        assert_eq!(
            first,
            "gh\nrelease\ncreate\nv1.2.0-rc.1\n--verify-tag\n--title\nv1.2.0-rc.1\n--notes\nExample's notes\n--prerelease\n"
        );
        repo.git(["tag", "-d", "v1.2.0-rc.1"]);
        run(&repo, &package, &args, "[ \"$2\" = create ]")
            .assert()
            .success();
        assert_eq!(repo.git(["tag"]), "");
        let calls = fs::read_to_string(repo.scratch.path().join("calls")).unwrap();
        assert!(
            calls[first.len()..]
                .starts_with("gh\nrelease\nview\nv1.2.0-rc.1\ngh\nrelease\ncreate\n")
        );
        run(&repo, &package, &args, "exit 0")
            .assert()
            .code(1)
            .stderr(contains("already exists"));
    }

    #[test]
    fn gitlab_receives_notes_as_one_argument() {
        let repo = Repo::new();
        let package = repo.skill();
        repo.publish_main();
        run(
            &repo,
            &package,
            &["release", "--host", "gitlab", "--notes", "Example notes"],
            "exit 0",
        )
        .assert()
        .success();
        let calls = fs::read_to_string(repo.scratch.path().join("calls")).unwrap();
        assert_eq!(
            calls,
            "glab\nrelease\ncreate\nv0.1.0\n--notes\nExample notes\n--no-update\n"
        );
    }

    #[test]
    fn missing_host_cli_keeps_the_pushed_tag_and_prints_the_manual_command() {
        let repo = Repo::new();
        let package = repo.skill();
        repo.publish_main();
        let args = ["release", "--host", "github"];
        let mut command = run(&repo, &package, &args, "exit 0");
        fs::remove_file(repo.scratch.path().join("bin/gh")).unwrap();
        command
            .assert()
            .code(1)
            .stderr(contains("tag was pushed"))
            .stderr(contains("gh release create v0.1.0 --verify-tag"));
        assert_eq!(repo.git_at(&repo.bare, ["cat-file", "-t", "v0.1.0"]), "tag");
    }
}
