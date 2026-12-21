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
            (
                "KNACKSACK_STATE_DIR",
                self.scratch.path().join("state").into_os_string(),
            ),
            (
                "KNACKSACK_CONFIG_DIR",
                self.scratch.path().join("config").into_os_string(),
            ),
            (
                "KNACKSACK_CACHE_DIR",
                self.scratch.path().join("cache").into_os_string(),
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
            .env("COLUMNS", "100")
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

    fn commit_after_creating_file(&self) {
        fs::write(self.root.join("README.md"), "new commit").unwrap();
        self.commit();
    }

    fn skill(&self) -> PathBuf {
        self.ks(&self.root, &["new", "--skill", "hello"])
            .assert()
            .success();
        self.root.join("hello")
    }
}

#[test]
fn refuses_to_release_a_marketplace_that_depends_on_a_local_folder_marketplace() {
    let repo = Repo::new();
    repo.ks(&repo.root, &["new", "--marketplace", "example-org"])
        .assert()
        .success();
    let market = repo.root.join("example-org");
    repo.ks(&market, &["new", "--plugin", "roadmap"])
        .assert()
        .success();
    let path = market.join("ks.toml");
    let text = fs::read_to_string(&path).unwrap();
    fs::write(&path, format!("{text}\n[marketplaces]\nwork = {{ path = '../other' }}\n[dependencies]\nhelper = {{ marketplace = 'work' }}\n")).unwrap();
    repo.ks(&market, &["marketplace", "build"])
        .assert()
        .success();
    repo.ks(&market, &["check"])
        .assert()
        .success()
        .stderr(contains("uses the local marketplace"));
    repo.commit();
    repo.ks(&market, &["release", "--plugin", "roadmap", "--no-push"])
        .assert()
        .code(1)
        .stderr(contains("uses the local marketplace"));
    assert!(repo.git(["tag"]).is_empty());
}

#[test]
fn marketplace_check_warns_about_a_folder_only_source_kind() {
    let repo = Repo::new();
    repo.ks(&repo.root, &["new", "--marketplace", "example-org"])
        .assert()
        .success();
    let market = repo.root.join("example-org");
    let file = market.join(".claude-plugin/marketplace.json");
    let mut catalog: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    catalog["plugins"] = serde_json::json!([{
        "name": "roadmap",
        "source": {"source": "git", "url": "https://example.org/skills.git"}
    }]);
    fs::write(file, serde_json::to_vec(&catalog).unwrap()).unwrap();
    repo.ks(&market, &["check"]).assert().stderr(contains(
        "source kind `git`, which is rejected when published",
    ));
}

#[test]
fn refuses_to_release_a_plugin_using_its_parent_folder_alias() {
    let repo = Repo::new();
    repo.ks(&repo.root, &["new", "--marketplace", "example-org"])
        .assert()
        .success();
    let market = repo.root.join("example-org");
    repo.ks(&market, &["new", "--plugin", "roadmap"])
        .assert()
        .success();
    for (path, addition) in [
        (
            "ks.toml",
            "\n[marketplaces]\nwork = { path = '../other' }\n",
        ),
        (
            "plugins/roadmap/ks.toml",
            "\n[dependencies]\nhelper = { marketplace = 'work' }\n",
        ),
    ] {
        let path = market.join(path);
        let text = fs::read_to_string(&path).unwrap();
        fs::write(path, format!("{text}{addition}")).unwrap();
    }
    repo.ks(&market, &["marketplace", "build"])
        .assert()
        .success();
    repo.ks(&market, &["check"])
        .assert()
        .success()
        .stderr(contains("uses the local marketplace"));
    repo.ks(&market.join("plugins/roadmap"), &["check"])
        .assert()
        .success()
        .stderr(contains("uses the local marketplace"));
    repo.commit();
    repo.ks(&market, &["release", "--plugin", "roadmap", "--no-push"])
        .assert()
        .code(1)
        .stderr(contains("uses the local marketplace"));
    assert!(repo.git(["tag"]).is_empty());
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
    let manifest = marketplace.join("ks.toml");
    let scaffold = fs::read_to_string(&manifest).unwrap();
    fs::write(&manifest, format!("{scaffold}\n[[marketplace.plugin]]\nname = 'remote'\ngit = 'https://example.org/tools'\nunpinned = true\n")).unwrap();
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
    repo.ks(&package, &["release", "--dry-run", "--host", "github"])
        .assert()
        .code(1)
        .stderr(contains("different commit"));
    assert_eq!(repo.git(["tag"]), "");
}

#[test]
fn no_push_uses_tracking_refs_without_contacting_the_remote() {
    let repo = Repo::new();
    let package = repo.skill();
    repo.publish_main();
    repo.git([
        OsStr::new("remote"),
        OsStr::new("set-url"),
        OsStr::new("origin"),
        repo.scratch.path().join("missing.git").as_os_str(),
    ]);
    repo.ks(&package, &["release", "--no-push"])
        .assert()
        .success()
        .stderr(contains("Tagged v0.1.0"));
    assert_eq!(repo.git_at(&repo.bare, ["tag"]), "");
}

#[test]
fn remote_credentials_are_excluded_from_status_json_and_diagnostics() {
    let repo = Repo::new();
    let package = repo.skill();
    repo.publish_main();
    repo.git([
        "remote",
        "set-url",
        "origin",
        "https://user:secret@example.org/x.git",
    ]);

    for (args, code) in [
        (&["release", "--no-push", "--dry-run"][..], 0),
        (&["release", "--no-push", "--dry-run", "--json"][..], 0),
        (&["release", "--dry-run", "--json"][..], 1),
        (
            &["release", "--dry-run", "--host", "github", "--json"][..],
            1,
        ),
        (&["release", "--no-push"][..], 0),
    ] {
        let output = repo.ks(&package, args).assert().code(code);
        let output = output.get_output();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!stdout.contains("secret") && !stderr.contains("secret"));
        if args.contains(&"--no-push") || !args.contains(&"--host") {
            assert!(
                stdout.contains("https://example.org/x.git")
                    || stderr.contains("https://example.org/x.git")
            );
        }
        if code == 0 && args.contains(&"--json") {
            let document: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(document["remote_url"], "https://example.org/x.git");
        }
    }
}

#[test]
fn head_must_be_in_the_selected_remotes_tracking_refs() {
    let repo = Repo::new();
    let package = repo.skill();
    repo.publish_main();
    repo.commit_after_creating_file();
    let other = repo.scratch.path().join("other.git");
    fs::create_dir(&other).unwrap();
    repo.git_at(&other, ["init", "--bare"]);
    repo.git([
        OsStr::new("remote"),
        OsStr::new("add"),
        OsStr::new("other"),
        other.as_os_str(),
    ]);
    repo.git(["push", "other", "main"]);
    repo.ks(&package, &["release", "--no-push"])
        .assert()
        .code(1)
        .stderr(contains("origin"))
        .stderr(contains("git push"));
    assert_eq!(repo.git(["tag"]), "");
}

#[test]
fn rejects_invalid_tag_from_the_listed_package_name_before_the_remote_probe() {
    let repo = Repo::new();
    repo.ks(&repo.root, &["new", "--marketplace", "market"])
        .assert()
        .success();
    let marketplace = repo.root.join("market");
    repo.ks(&marketplace, &["new", "--plugin", "hello..world"])
        .assert()
        .success();
    repo.publish_main();
    repo.git([
        OsStr::new("remote"),
        OsStr::new("set-url"),
        OsStr::new("origin"),
        repo.scratch.path().join("missing.git").as_os_str(),
    ]);
    repo.ks(
        &marketplace,
        &["release", "--plugin", "hello..world", "--host", "github"],
    )
    .assert()
    .code(1)
    .stderr(contains("invalid release tag"))
    .stderr(contains("hello..world--v0.1.0"))
    .stderr(contains("rename the package"));
    assert_eq!(repo.git(["tag"]), "");
}

#[cfg(unix)]
mod hosting {
    use super::*;

    fn run(repo: &Repo, root: &Path, args: &[&str], scripts: &str) -> Command {
        let bin = repo.scratch.path().join("bin");
        fs::create_dir_all(&bin).unwrap();
        for cli in ["gh", "glab"] {
            let path = bin.join(cli);
            knacksack::exec_support::write_executable(
                &path,
                format!(
                    "#!/bin/sh\nprintf '%s\\n' \"${{0##*/}}\" \"$@\" >>\"$CALLS\"\n{scripts}\n"
                ),
            );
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
        let args = ["release", "--host", "github", "--notes=- Example's notes"];
        run(&repo, &package, &args, "exit 1").assert().code(1);
        assert_eq!(
            repo.git_at(&repo.bare, ["cat-file", "-t", "v1.2.0-rc.1"]),
            "tag"
        );
        let first = fs::read_to_string(repo.scratch.path().join("calls")).unwrap();
        assert_eq!(
            first,
            "gh\nrelease\ncreate\nv1.2.0-rc.1\n--verify-tag\n--title\nv1.2.0-rc.1\n--notes=- Example's notes\n--prerelease\n"
        );
        repo.git(["tag", "-d", "v1.2.0-rc.1"]);
        run(
            &repo,
            &package,
            &args,
            "if [ \"$2\" = view ]; then echo 'release not found' >&2; exit 1; fi",
        )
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
            &["release", "--host", "gitlab", "--notes=- Example notes"],
            "exit 0",
        )
        .assert()
        .success();
        let calls = fs::read_to_string(repo.scratch.path().join("calls")).unwrap();
        assert_eq!(
            calls,
            "glab\nrelease\ncreate\nv0.1.0\n--notes=- Example notes\n--no-update\n"
        );
    }

    #[test]
    fn dry_run_displays_the_resume_probe_without_running_a_hosting_cli() {
        let repo = Repo::new();
        let package = repo.skill();
        repo.publish_main();
        repo.git(["tag", "v0.1.0"]);
        repo.git(["push", "origin", "v0.1.0"]);
        for (host, program) in [("github", "gh"), ("gitlab", "glab")] {
            run(
                &repo,
                &package,
                &["release", "--dry-run", "--host", host],
                "exit 99",
            )
            .assert()
            .success()
            .stderr(contains(format!("{program} release view v0.1.0")))
            .stderr(contains(format!("{program} release create v0.1.0")));
            assert!(!repo.scratch.path().join("calls").exists());
        }
    }

    #[test]
    fn resumes_with_lightweight_remote_tag_and_an_unrelated_local_tag() {
        let repo = Repo::new();
        let package = repo.skill();
        repo.publish_main();
        let previous = repo.git(["rev-parse", "HEAD"]);
        repo.commit_after_creating_file();
        repo.git(["push"]);
        repo.git(["tag", "v0.1.0"]);
        repo.git(["push", "origin", "v0.1.0"]);
        repo.git(["tag", "-f", "v0.1.0", &previous]);

        run(
            &repo,
            &package,
            &["release", "--host", "gitlab"],
            "if [ \"$2\" = view ]; then echo 'HTTP 404 Not Found' >&2; exit 1; fi",
        )
        .assert()
        .success();
        assert_eq!(repo.git(["rev-parse", "v0.1.0"]), previous);
        assert_eq!(
            repo.git_at(&repo.bare, ["rev-parse", "v0.1.0"]),
            repo.git(["rev-parse", "HEAD"])
        );
        let calls = fs::read_to_string(repo.scratch.path().join("calls")).unwrap();
        assert!(calls.starts_with("glab\nrelease\nview\nv0.1.0\nglab\nrelease\ncreate\n"));
    }

    #[test]
    fn stops_on_hosting_probe_failures_other_than_a_missing_release() {
        let repo = Repo::new();
        let package = repo.skill();
        repo.publish_main();
        repo.git(["tag", "v0.1.0"]);
        repo.git(["push", "origin", "v0.1.0"]);
        for (host, program) in [("github", "gh"), ("gitlab", "glab")] {
            run(
                &repo,
                &package,
                &["release", "--host", host],
                "if [ \"$2\" = view ]; then echo 'HTTP 401: authentication failed' >&2; exit 1; fi",
            )
            .assert()
            .code(1)
            .stderr(contains(format!("{program} release view v0.1.0")))
            .stderr(contains("HTTP 401: authentication failed"));
        }
        let calls = fs::read_to_string(repo.scratch.path().join("calls")).unwrap();
        assert_eq!(
            calls,
            "gh\nrelease\nview\nv0.1.0\nglab\nrelease\nview\nv0.1.0\n"
        );
    }

    #[test]
    fn strips_credentials_from_git_transport_errors() {
        let repo = Repo::new();
        let package = repo.skill();
        repo.publish_main();
        let remote_url = "https://user:secret@example.org/x.git";
        repo.git(["remote", "set-url", "origin", remote_url]);

        for phase in ["ls-remote", "push"] {
            let mut command = run(
                &repo,
                &package,
                &["release", "--host", "github", "--json"],
                "exit 99",
            );
            let git = repo.scratch.path().join("bin/git");
            let real_git = fs::canonicalize(&git).unwrap();
            fs::remove_file(&git).unwrap();
            knacksack::exec_support::write_executable(
                &git,
                r#"#!/bin/sh
case "$1" in
    ls-remote)
        test "$3" = "$REMOTE_URL" || exit 99
        test "$PHASE" = ls-remote || exit 0
        ;;
    push) ;;
    *) exec "$REAL_GIT" "$@" ;;
esac
printf "fatal: cannot access '%s'\n" "$REMOTE_URL" >&2
exit 1
"#,
            );
            let output = command
                .env("REAL_GIT", real_git)
                .env("PHASE", phase)
                .env("REMOTE_URL", remote_url)
                .assert()
                .code(1);
            let output = output.get_output();
            for stream in [&output.stdout, &output.stderr] {
                let rendered = String::from_utf8_lossy(stream);
                assert!(rendered.contains("https://example.org/x.git"));
                assert!(!rendered.contains("secret"));
            }
            assert!(!repo.scratch.path().join("calls").exists());
            fs::remove_file(git).unwrap();
        }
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

#[cfg(unix)]
#[test]
fn checks_remote_refs_in_a_local_bare_repository() {
    let repo = Repo::new();
    fs::write(repo.root.join("example"), "test\n").unwrap();
    repo.publish_main();
    let old_head = repo.git(["rev-parse", "HEAD"]);
    repo.git(["commit", "--allow-empty", "-m", "Second commit"]);
    let annotated_tip = repo.git(["rev-parse", "HEAD"]);
    repo.git(["tag", "-a", "v1", "-m", "First release"]);
    repo.git(["commit", "--allow-empty", "-m", "Third commit"]);
    repo.git(["push", "origin", "main"]);
    let tip = repo.git(["rev-parse", "HEAD"]);
    repo.git(["tag", "v2"]);
    repo.git(["push", "origin", "--tags"]);

    let root = repo.scratch.path().join("catalog");
    fs::create_dir(&root).unwrap();
    let url = "https://example.org/tools";
    let missing = "https://example.org/missing";
    let path = root.join("ks.toml");
    let check = || {
        let mut cmd = repo.ks(&root, &["check", "--json", "--remote"]);
        cmd.env("GIT_CONFIG_COUNT", "2")
            .env(
                "GIT_CONFIG_KEY_0",
                format!("url.{}.insteadOf", repo.bare.display()),
            )
            .env("GIT_CONFIG_VALUE_0", url)
            .env(
                "GIT_CONFIG_KEY_1",
                format!(
                    "url.{}.insteadOf",
                    repo.scratch.path().join("missing.git").display()
                ),
            )
            .env("GIT_CONFIG_VALUE_1", missing);
        cmd
    };
    for (url, pins, status, diagnostic) in [
        (url, format!("rev = '{annotated_tip}'\ntag = 'v1'"), 0, None),
        (url, format!("rev = '{tip}'\ntag = 'v2'"), 0, None),
        (
            url,
            format!("rev = '{tip}'\ntag = 'v1'"),
            0,
            Some("tag points to a different commit than rev"),
        ),
        (
            url,
            format!("rev = '{annotated_tip}'\ntag = 'v2'"),
            0,
            Some("tag points to a different commit than rev"),
        ),
        (
            url,
            "unpinned = true".into(),
            0,
            Some("follows the default branch"),
        ),
        (
            url,
            format!("rev = '{old_head}'"),
            0,
            Some("could not confirm rev"),
        ),
        (
            url,
            format!("rev = '{tip}'\ntag = 'missing'"),
            1,
            Some("could not find tag"),
        ),
        (
            missing,
            "unpinned = true".into(),
            1,
            Some("https://example.org/missing"),
        ),
    ] {
        fs::write(&path, format!("[marketplace]\nname = 'shop'\nowner = 'Example'\n[[marketplace.plugin]]\nname = 'tools'\ngit = '{url}'\n{pins}\n")).unwrap();
        repo.ks(&root, &["marketplace", "build"]).assert().success();
        let output = check().assert().code(status);
        let stdout = String::from_utf8_lossy(&output.get_output().stdout);
        let stderr = String::from_utf8_lossy(&output.get_output().stderr);
        assert!(!stdout.contains("secret") && !stderr.contains("secret"));
        if let Some(diagnostic) = diagnostic {
            assert!(stdout.contains(diagnostic), "{stdout}");
            assert!(stderr.contains("tools"), "{stderr}");
        } else {
            assert!(stderr.is_empty(), "{stderr}");
        }
    }
}

#[test]
fn version_and_release_refuse_remote_plugin_selections() {
    let root = tempdir().unwrap();
    fs::write(root.path().join("ks.toml"), "[marketplace]\nname = 'shop'\nowner = 'Example'\n[[marketplace.plugin]]\nname = 'tools'\ngit = 'https://example.org/tools'\nunpinned = true\n").unwrap();
    for args in [
        &["version", "patch", "--plugin", "tools"][..],
        &["release", "--no-push", "--plugin", "tools"][..],
    ] {
        let mut cmd = cargo_bin_cmd!("ks");
        cmd.env_clear()
            .env("HOME", root.path())
            .current_dir(root.path())
            .args(args);
        #[cfg(windows)]
        if let Some(system_root) = env::var_os("SystemRoot") {
            cmd.env("SystemRoot", system_root);
        }
        cmd.assert()
            .code(1)
            .stderr(contains("remote plugin `tools`"))
            .stderr(contains("help:"));
    }
}
#[test]
fn registry_publish_dry_run_uses_the_local_peeled_tag_and_github_origin() {
    let repo = Repo::new();
    let package = repo.skill();
    repo.commit();
    repo.git(["tag", "-a", "v0.1.0", "-m", "release"]);
    let tagged = repo.git(["rev-parse", "HEAD"]);
    repo.commit_after_creating_file();
    repo.git([
        "remote",
        "set-url",
        "origin",
        "git@github.com:Team/Packages.git",
    ]);
    let output = repo
        .ks(&package, &["publish", "--dry-run", "--json"])
        .assert()
        .success()
        .stderr("");
    let json: serde_json::Value = serde_json::from_slice(&output.get_output().stdout).unwrap();
    assert_eq!(json["request"]["repo"], "team/packages");
    assert_eq!(json["request"]["subdir"], "hello");
    assert_eq!(json["request"]["tag"], "v0.1.0");
    assert_eq!(json["request"]["commit"], tagged);
}
