//! Hermetic bare remote and working clone for Git source tests.

use std::ffi::OsStr;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::{CacheRepo, Commit, FetchUrl, Git, GitEnv};
use crate::source::SourceId;

/// Owns a scratch HOME, bare remote, working clone and isolated cache root.
pub(crate) struct Fixture {
    root: tempfile::TempDir,
    env: GitEnv,
    remote: PathBuf,
    work: PathBuf,
}

impl Fixture {
    pub(crate) fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let config = root.path().join("gitconfig");
        std::fs::create_dir(&home).unwrap();
        std::fs::write(&config, "").unwrap();
        let env = GitEnv::isolated(home, config);
        let remote = root.path().join("remote.git");
        let work = root.path().join("work");
        let fixture = Self {
            root,
            env,
            remote,
            work,
        };
        std::fs::create_dir(&fixture.remote).unwrap();
        fixture.run_at(
            &fixture.remote,
            [
                "init",
                "--bare",
                "--initial-branch=main",
                "--object-format=sha1",
            ],
        );
        fixture.run_at(
            fixture.root.path(),
            [
                OsStr::new("clone"),
                OsStr::new("--"),
                fixture.remote.as_os_str(),
                fixture.work.as_os_str(),
            ],
        );
        fixture.run_at(&fixture.work, ["config", "core.autocrlf", "false"]);
        fixture.run_at(&fixture.work, ["config", "core.symlinks", "true"]);
        fixture
    }

    pub(crate) fn work(&self) -> &Path {
        &self.work
    }

    pub(crate) fn remote(&self) -> &Path {
        &self.remote
    }

    /// Stage files and explicitly record executable bits independently of the OS.
    pub(crate) fn commit_files(&self, files: &[(&str, &[u8], bool)]) -> Commit {
        for &(path, bytes, executable) in files {
            let full = self.work.join(path);
            std::fs::create_dir_all(full.parent().unwrap()).unwrap();
            std::fs::write(&full, bytes).unwrap();
            let mode = if executable { "100755" } else { "100644" };
            let oid = self.run(&self.work, ["hash-object", "-w", "--stdin"], Some(bytes));
            self.cacheinfo(mode, oid.trim(), path);
        }
        self.commit_index()
    }

    pub(crate) fn add_symlink(&self, path: &str, target: &[u8]) {
        let oid = self.run(&self.work, ["hash-object", "-w", "--stdin"], Some(target));
        self.cacheinfo("120000", oid.trim(), path);
    }

    pub(crate) fn add_submodule(&self, path: &str, commit: &Commit) {
        self.cacheinfo("160000", commit.as_str(), path);
    }

    fn cacheinfo(&self, mode: &str, oid: &str, path: &str) {
        let entry = format!("{mode},{oid},{path}");
        self.run_at(&self.work, ["update-index", "--add", "--cacheinfo", &entry]);
    }

    pub(crate) fn commit_index(&self) -> Commit {
        self.run_at(&self.work, ["commit", "--allow-empty", "-m", "fixture"]);
        self.run_at(&self.work, ["rev-parse", "HEAD"])
            .trim()
            .parse()
            .unwrap()
    }

    pub(crate) fn tag(&self, name: &str, annotated: bool) {
        if annotated {
            self.run_at(
                &self.work,
                ["tag", "--force", "-a", "-m", "fixture", "--", name],
            );
        } else {
            self.run_at(&self.work, ["tag", "--force", "--", name]);
        }
    }

    pub(crate) fn branch(&self, name: &str) {
        self.run_at(&self.work, ["branch", "--", name]);
    }

    pub(crate) fn publish(&self) {
        self.run_at(&self.work, ["push", "--force", "--all", "origin"]);
        self.run_at(&self.work, ["push", "--force", "--tags", "origin"]);
    }

    pub(crate) fn cache(&self) -> (CacheRepo, FetchUrl) {
        let id = SourceId::parse_git("https://example.org/fixture", None).unwrap();
        let git = Git::default().with_env(self.env.clone());
        (
            CacheRepo::new(&self.root.path().join("cache"), &id, git),
            FetchUrl::Local(self.remote.clone()),
        )
    }

    /// Run fixture setup commands with fixed identities, dates and config.
    pub(crate) fn run_at<S: AsRef<OsStr>>(
        &self,
        dir: &Path,
        args: impl IntoIterator<Item = S>,
    ) -> String {
        self.run(dir, args, None)
    }

    pub(super) fn run<S: AsRef<OsStr>>(
        &self,
        dir: &Path,
        args: impl IntoIterator<Item = S>,
        input: Option<&[u8]>,
    ) -> String {
        let mut git = Command::new("git");
        self.env.apply(&mut git);
        let mut child = git
            .current_dir(dir)
            .env("GIT_AUTHOR_NAME", "Fixture Author")
            .env("GIT_COMMITTER_NAME", "Fixture Committer")
            .env("GIT_AUTHOR_EMAIL", "author@example.test")
            .env("GIT_COMMITTER_EMAIL", "committer@example.test")
            .env("GIT_AUTHOR_DATE", "2000-01-01T00:00:00Z")
            .env("GIT_COMMITTER_DATE", "2000-01-01T00:00:00Z")
            .env("GIT_ALLOW_PROTOCOL", "file")
            .env("GIT_TEMPLATE_DIR", "")
            .env("LC_ALL", "C")
            .args(args)
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        if let Some(input) = input {
            child.stdin.take().unwrap().write_all(input).unwrap();
        }
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{git:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }
}
