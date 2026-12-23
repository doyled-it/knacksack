use std::{
    fs::{self, File, FileTimes},
    path::{Path, PathBuf},
    time::SystemTime,
};

use assert_cmd::{Command, cargo::cargo_bin_cmd};
use knacksack::{
    checksum::{Domain, checksum, entries_from_dir},
    lock::Lock,
};
use predicates::{
    prelude::PredicateBooleanExt,
    str::{contains, is_empty},
};
use serde_json::{Value, json};
use tempfile::TempDir;

const LOCAL: &str = "[dependencies]\nlocal = {path = 'pkg'}\n";
const REMOTE: &str = "https://127.0.0.1:1/o/r";

struct Project {
    _temp: TempDir,
    root: PathBuf,
    home: PathBuf,
}

impl Project {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("project");
        let home = temp.path().join("home");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&home).unwrap();
        fs::create_dir(root.join(".git")).unwrap();
        Self {
            _temp: temp,
            root,
            home,
        }
    }

    fn write(&self, relative: &str, text: &str) {
        let path = self.root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn command(&self) -> Command {
        let mut command = cargo_bin_cmd!("ks");
        command
            .env_clear()
            .env("HOME", &self.home)
            .env("USERPROFILE", &self.home)
            .env("KNACKSACK_CONFIG_DIR", self.root.join("global"))
            .env("KNACKSACK_CACHE_DIR", self.root.join("cache"))
            .env("KNACKSACK_STATE_DIR", self.root.join("state"))
            .env("COLUMNS", "100")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(&self.root)
            .arg("lock");
        if let Some(path) = std::env::var_os("PATH") {
            command.env("PATH", path);
        }
        #[cfg(windows)]
        if let Some(system_root) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", system_root);
        }
        command
    }

    fn lock_text(&self) -> String {
        fs::read_to_string(self.root.join("ks.lock")).unwrap()
    }
}

fn tree_checksum(directory: &Path) -> String {
    checksum(Domain::Tree, &entries_from_dir(directory).unwrap())
        .unwrap()
        .to_string()
}

#[test]
fn piped_lock_keeps_status_and_json_streams_free_of_progress() {
    let project = Project::new();
    project.write("ks.toml", LOCAL);
    project.write("pkg/ks.toml", "[package]\nname = 'local'\n");

    let normal = project.command().assert().success().stdout(is_empty());
    let stderr = String::from_utf8_lossy(&normal.get_output().stderr);
    let lines: Vec<_> = stderr.lines().collect();
    assert_eq!(lines.len(), 3, "{stderr}");
    assert!(lines[0].starts_with("Resolved 1 package in "), "{stderr}");
    assert!(lines[1].starts_with("Locked 1 package in "), "{stderr}");
    assert_eq!(lines[2], " + local");
    assert!(!stderr.contains('\r'), "{stderr:?}");

    project
        .command()
        .arg("--quiet")
        .assert()
        .success()
        .stdout(is_empty())
        .stderr(is_empty());
    let json = project
        .command()
        .arg("--json")
        .assert()
        .success()
        .stderr(is_empty());
    let stdout = &json.get_output().stdout;
    assert_eq!(
        serde_json::from_slice::<Value>(stdout).unwrap()["status"],
        "ok"
    );
}

#[test]
fn locks_a_path_dependency_chain_at_the_project_root() {
    let project = Project::new();
    project.write("ks.toml", "[dependencies]\nparent = {path = 'pkg'}\n");
    project.write(
        "pkg/ks.toml",
        "[package]\nname = 'parent'\nversion = '2.0.0'\n[dependencies]\nleaf = {path = 'leaf'}\n",
    );
    project.write("pkg/leaf/ks.toml", "[package]\nname = 'leaf'\n");
    project.write("pkg/leaf/data", "leaf content\n");
    fs::create_dir(project.root.join("child")).unwrap();

    project
        .command()
        .current_dir(project.root.join("child"))
        .assert()
        .success()
        .stdout(is_empty())
        .stderr(contains("Locked 2 packages in "));
    assert!(!project.root.join("child/ks.lock").exists());

    let lock = Lock::parse(&project.lock_text()).unwrap();
    let [leaf, parent] = lock.packages.as_slice() else {
        panic!("expected two path packages");
    };
    for (package, name, relative) in [(leaf, "leaf", "pkg/leaf"), (parent, "parent", "pkg")] {
        assert_eq!(package.name, name);
        assert_eq!(package.source.as_str(), format!("path+{relative}"));
        assert_eq!(package.version, None);
        assert_eq!(package.commit, None);
        assert_eq!(
            package.checksum.to_string(),
            tree_checksum(&project.root.join(relative))
        );
    }
    assert_eq!(parent.dependencies.len(), 1);
    assert_eq!(parent.dependencies[0].name, "leaf");
    assert_eq!(parent.dependencies[0].source, leaf.source);
}

#[test]
fn leaves_an_unchanged_lock_on_disk() {
    let project = Project::new();
    project.write("ks.toml", LOCAL);
    project.write("pkg/data", "original");
    project.command().assert().success();

    let path = project.root.join("ks.lock");
    let file = File::options().write(true).open(&path).unwrap();
    file.set_times(FileTimes::new().set_modified(SystemTime::UNIX_EPOCH))
        .unwrap();
    drop(file);
    let modified = path.metadata().unwrap().modified().unwrap();
    let original = project.lock_text();
    project
        .command()
        .assert()
        .success()
        .stderr(contains("Resolved 1 package in "));
    assert_eq!(project.lock_text(), original);
    assert_eq!(path.metadata().unwrap().modified().unwrap(), modified);
}

#[test]
fn locked_preserves_an_approval_carried_across_a_path_skill_edit() {
    use knacksack::{
        checksum::Checksum,
        executable::{EntryFiles, executable_parts},
        lock::{Approval, ApprovalKind, powers_digest},
    };

    let project = Project::new();
    project.write("ks.toml", LOCAL);
    project.write(
        "pkg/hooks/hooks.json",
        r#"{"hooks":{"SessionStart":[{"hooks":[{"command":"setup"}]}]}}"#,
    );
    project.write("pkg/skills/demo/SKILL.md", "original");
    project.command().assert().success();
    let mut lock = Lock::parse(&project.lock_text()).unwrap();
    let entries = entries_from_dir(&project.root.join("pkg")).unwrap();
    let parts = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
    let part = &parts.parts[0];
    let approval = Approval {
        kind: ApprovalKind::Hook,
        id: part.id.clone(),
        digest: Checksum::from_digest(part.digest),
        powers: powers_digest(&Default::default()),
    };
    lock.packages[0].approvals.push(approval.clone());
    project.write("ks.lock", &lock.write().unwrap());

    project.write("pkg/skills/demo/SKILL.md", "edited");
    project.command().assert().success();
    let carried = project.lock_text();
    let refreshed = Lock::parse(&carried).unwrap();
    assert_ne!(lock.packages[0].checksum, refreshed.packages[0].checksum);
    assert_eq!(refreshed.packages[0].approvals, [approval]);
    project.command().arg("--locked").assert().success();
    assert_eq!(project.lock_text(), carried);
}

#[test]
fn lock_reports_invalid_loaders_when_it_rechecks_existing_approvals() {
    for (path, contents, cause) in [
        (".mcp.json", r#"{"server":{},"server":{}}"#, "duplicate"),
        (
            ".mcp.json",
            r#"{"server":{"value":1.5}}"#,
            "signed 64-bit JSON integer",
        ),
        (
            ".claude-plugin/plugin.json",
            r#"{"name":"local","hooks":"missing.json"}"#,
            "missing.json",
        ),
    ] {
        let project = Project::new();
        project.write("ks.toml", LOCAL);
        project.write(
            "pkg/hooks/hooks.json",
            r#"{"hooks":{"SessionStart":[{"hooks":[{"command":"setup"}]}]}}"#,
        );
        project.command().assert().success();
        let mut original = Lock::parse(&project.lock_text()).unwrap();
        let package = &mut original.packages[0];
        package.approvals.push(knacksack::lock::Approval {
            kind: knacksack::lock::ApprovalKind::Hook,
            id: "hooks/hooks.json:session_start:0:0".into(),
            digest: package.checksum.clone(),
            powers: package.checksum.clone(),
        });
        let original = original.write().unwrap();
        project.write("ks.lock", &original);
        project.write(&format!("pkg/{path}"), contents);
        project.command().assert().failure().stderr(
            contains("local")
                .and(contains("cause:"))
                .and(contains(cause))
                .and(contains("help:")),
        );
        assert_eq!(project.lock_text(), original);
    }
}

#[test]
fn lock_validates_loaders_without_recording_new_approvals() {
    let project = Project::new();
    project.write("ks.toml", LOCAL);
    project.write("pkg/skills/demo/SKILL.md", "skill content");
    project.write(
        "pkg/.claude-plugin/plugin.json",
        r#"{"name":"local","description":"one","description":"two"}"#,
    );
    project
        .command()
        .assert()
        .failure()
        .stderr(contains("duplicate JSON key \"description\""));
    assert!(!project.root.join("ks.lock").exists());

    project.write(
        "pkg/.claude-plugin/plugin.json",
        r#"{"name":"local","description":"one"}"#,
    );
    project.write("pkg/.mcp.json", r#"{"sample":{"command":"fixture"}}"#);
    project.command().assert().success();
    assert!(
        Lock::parse(&project.lock_text()).unwrap().packages[0]
            .approvals
            .is_empty()
    );
}

#[test]
fn locked_refuses_a_changed_checksum_and_a_regular_run_refreshes_it() {
    let project = Project::new();
    project.write("ks.toml", LOCAL);
    project.write("pkg/data", "original");
    project.command().assert().success();
    let original = project.lock_text();
    project.command().arg("--locked").assert().success();

    project.write("pkg/data", "updated");
    project
        .command()
        .args(["--locked", "--json"])
        .assert()
        .code(4)
        .stderr(contains("ks.lock is out of date"))
        .stderr(contains("changed checksum for `local`"))
        .stderr(contains("run `ks lock`"))
        .stdout(contains("\"status\":\"error\""));
    assert_eq!(project.lock_text(), original);

    project.command().assert().success();
    let updated = project.lock_text();
    assert_ne!(original, updated);
    assert_eq!(
        Lock::parse(&updated).unwrap().packages[0]
            .checksum
            .to_string(),
        tree_checksum(&project.root.join("pkg"))
    );
    project.command().arg("--locked").assert().success();
}

#[test]
fn locked_lists_at_most_five_package_differences_without_writing() {
    let project = Project::new();
    project.write("ks.toml", LOCAL);
    project.write("pkg/data", "local");
    project.command().assert().success();
    let original = project.lock_text();
    for name in ["a", "b", "c", "d", "e", "z"] {
        project.write(&format!("{name}/data"), name);
    }
    project.write(
        "ks.toml",
        "[dependencies]\na = {path='a'}\nb = {path='b'}\nc = {path='c'}\n\
         d = {path='d'}\ne = {path='e'}\nz = {path='z'}\n",
    );
    let result = project
        .command()
        .args(["--locked", "--json"])
        .assert()
        .code(4);
    let json: Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(
        json["error"]["cause"],
        json!([
            "added `a`",
            "added `b`",
            "added `c`",
            "added `d`",
            "added `e`"
        ])
    );
    assert_eq!(project.lock_text(), original);
}

#[test]
fn locked_reuses_a_satisfying_git_lock_without_a_remote() {
    let project = Project::new();
    project.write(
        "ks.toml",
        &format!("[dependencies]\nremote = {{git = '{REMOTE}', version = '^1'}}\n"),
    );
    project.write(
        "ks.lock",
        "version = 1\n[[package]]\nname = 'remote'\nversion = '1.2.3'\n\
         source = 'git+https://127.0.0.1:1/o/r'\n\
         commit = '0123456789abcdef0123456789abcdef01234567'\n\
         checksum = 'sha256:0000000000000000000000000000000000000000000000000000000000000000'\n",
    );
    let prior = project.lock_text();
    project
        .command()
        .args(["--locked", "--quiet"])
        .assert()
        .success()
        .stderr(is_empty())
        .stdout(is_empty());
    assert_eq!(project.lock_text(), prior);
}

#[test]
fn emits_one_json_document_for_each_success() {
    let project = Project::new();
    project.write("ks.toml", LOCAL);
    project.write("pkg/data", "local");
    for changed in [true, false] {
        let result = project
            .command()
            .arg("--json")
            .assert()
            .success()
            .stderr(is_empty());
        let actual: Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
        assert_eq!(
            actual,
            json!({
                "status": "ok",
                "changed": changed,
                "written": changed,
                "packages": [{
                    "name": "local",
                    "version": null,
                    "source": "path+pkg",
                    "commit": null,
                    "checksum": tree_checksum(&project.root.join("pkg")),
                }],
                "warnings": [],
                "notes": [],
            })
        );
    }
}

#[test]
fn global_quiet_locks_the_config_manifest_without_status() {
    let project = Project::new();
    project.write("global/ks.toml", LOCAL);
    project.write("global/pkg/data", "global");
    project
        .command()
        .args(["-g", "-q"])
        .assert()
        .success()
        .stdout(is_empty())
        .stderr(is_empty());
    let lock =
        Lock::parse(&fs::read_to_string(project.root.join("global/ks.lock")).unwrap()).unwrap();
    assert_eq!(
        lock.packages[0].checksum.to_string(),
        tree_checksum(&project.root.join("global/pkg"))
    );
    assert!(!project.root.join("ks.lock").exists());
}

#[test]
fn diagnoses_missing_invalid_and_future_inputs() {
    let project = Project::new();
    project
        .command()
        .arg("-q")
        .assert()
        .code(1)
        .stderr(contains("no ks.toml found"))
        .stderr(contains("create a ks.toml with a [dependencies] table"));
    project.write("ks.toml", "[dependencies\n");
    project
        .command()
        .assert()
        .code(1)
        .stderr(contains("invalid ks.toml manifest"));
    project.write("ks.toml", "dependencies = false\n");
    project
        .command()
        .assert()
        .code(1)
        .stderr(contains("invalid ks.toml manifest"));
    project.write("ks.toml", "[dependencies]\n");
    project.write("ks.lock", "version = 999\n");
    project
        .command()
        .assert()
        .code(1)
        .stderr(contains("unsupported ks.lock format"))
        .stderr(contains("run `ks self update`"));
    assert_eq!(project.lock_text(), "version = 999\n");
}

#[test]
fn explains_unreachable_git_and_missing_sources() {
    let project = Project::new();
    project.write(
        "ks.toml",
        &format!("[dependencies]\nremote = {{git = '{REMOTE}'}}\n"),
    );
    project
        .command()
        .assert()
        .code(1)
        .stderr(contains("could not read the repository"))
        .stderr(contains(format!("run `git ls-remote {REMOTE}`")));
    project.write("ks.toml", "[dependencies]\nunknown = '*'\n");
    project
        .command()
        .env("KNACKSACK_REGISTRY_ROOT_KEYS", "")
        .assert()
        .code(1)
        .stderr(contains("`unknown` has no source"))
        .stderr(contains("no registry is configured"))
        .stderr(contains("`git =` or `marketplace =`"));
    assert!(!project.root.join("ks.lock").exists());
}

#[test]
fn explicit_registry_dependency_reports_how_to_configure_the_registry() {
    let project = Project::new();
    project.write(
        "ks.toml",
        "[dependencies]\nalpha = { registry = 'team/alpha' }\n",
    );
    project
        .command()
        .args(["--json", "--locked"])
        .env("KNACKSACK_REGISTRY_ROOT_KEYS", "")
        .assert()
        .code(1)
        .stdout(contains("\"headline\":\"no registry is configured\""))
        .stdout(contains(
            "\"help\":[\"`unset KNACKSACK_REGISTRY_ROOT_KEYS`\"",
        ))
        .stderr(contains("help: `unset KNACKSACK_REGISTRY_ROOT_KEYS`"));
    assert!(!project.root.join("ks.lock").exists());
}

#[test]
fn configured_registry_is_used_only_when_the_lock_needs_resolution() {
    let project = Project::new();
    project.write(
        "ks.toml",
        "[dependencies]\nalpha = { registry = 'team/alpha' }\n",
    );
    project.write(
        "global/registry.toml",
        "url = 'https://127.0.0.1:1'\nroot_keys = [{key_id = 'root', public = 'iojj3XQJ8ZX9UtstPLpdcspnCb8dlBIb83SIAbQPb1w='}]\n",
    );
    project
        .command()
        .assert()
        .code(1)
        .stderr(contains("error: could not reach the registry"))
        .stderr(contains("could not fetch registry file v1/keys.json"))
        .stderr(contains("help: check the registry URL in registry.toml"));
    // Serial floors live in the scratch state folder, on every platform.
    assert!(project.root.join("state").join("registry").is_dir());
    let locked = concat!(
        "version = 1\n[[package]]\n",
        "name = 'alpha'\nversion = '1.0.0'\n",
        "source = 'git+https://github.com/team/repo'\nvia = 'registry:team/alpha'\n",
        "commit = 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa'\n",
        "checksum = 'sha256:0000000000000000000000000000000000000000000000000000000000000000'\n",
    );
    project.write("ks.lock", locked);
    project.write("global/registry.toml", "invalid_option = true\n");
    project.command().arg("--locked").assert().success();
    assert_eq!(project.lock_text(), locked);
}

#[test]
fn diagnoses_path_package_content_errors() {
    let project = Project::new();
    project.write("ks.toml", LOCAL);
    project
        .command()
        .assert()
        .code(1)
        .stderr(contains("cannot read path package `pkg`"))
        .stderr(contains("directory not found"))
        .stderr(contains("create the folder `pkg`"));
    project.write("pkg/ks.toml", "[dependencies\n");
    project
        .command()
        .assert()
        .code(1)
        .stderr(contains("cannot read path package `pkg`"))
        .stderr(contains("its ks.toml is invalid:"))
        .stderr(contains("fix `pkg/ks.toml`"))
        .stderr(contains("commit 0000000").not())
        .stderr(contains("no version of your dependencies").not());
    assert!(!project.root.join("ks.lock").exists());
}

#[test]
fn refuses_a_path_that_escapes_the_project() {
    let project = Project::new();
    project.write("ks.toml", "[dependencies]\noutside = {path = '../home'}\n");
    project
        .command()
        .assert()
        .code(1)
        .stderr(contains("invalid ks.toml manifest"))
        .stderr(contains(
            "set `path` to a path inside the manifest directory",
        ));
    assert!(!project.root.join("ks.lock").exists());
}

fn conflicting_path_project() -> Project {
    let project = Project::new();
    project.write(
        "ks.toml",
        "[dependencies]\na = { path = 'a' }\nb = { path = 'b' }\n",
    );
    for package in ["a", "b"] {
        project.write(
            &format!("{package}/ks.toml"),
            "[dependencies]\nx = { path = 'x' }\n",
        );
        project.write(&format!("{package}/x/plugin.json"), "{\"name\":\"x\"}\n");
    }
    project
}

#[test]
fn a_same_name_conflict_between_path_packages_is_summarised() {
    let project = conflicting_path_project();
    let output = project.command().assert().failure().code(1);
    let stderr = String::from_utf8(output.get_output().stderr.clone()).unwrap();
    assert_eq!(
        stderr.replace("\r\n", "\n"),
        "error: no version of your dependencies satisfies the requirements\n\
         \x20 cause: your requirements need `a`, which needs `x` (a/x)\n\
         \x20 cause: your requirements need `b`, which needs `x` (b/x)\n\
         \x20 help: change the dependent that asks for the other source for `x` or require the same source from\n\
         \x20       both; there is no override table\n\
         \x20 help: re-run with `-v` to see the full derivation\n\
         \x20 help: run `ks lock` after changing a requirement\n"
    );
}

#[test]
fn verbose_path_conflicts_show_the_derivation_without_placeholder_commits() {
    let project = conflicting_path_project();
    let output = project.command().arg("-v").assert().failure().code(1);
    let stderr = String::from_utf8(output.get_output().stderr.clone()).unwrap();
    let stderr = stderr.replace("\r\n", "\n");
    assert!(!stderr.contains("0000000"), "{stderr}");
    assert!(!stderr.contains("commit"), "{stderr}");
    assert!(!stderr.contains("no versions other than"), "{stderr}");
    assert!(
        stderr.contains("Because `a` (path a) depends on `x` from a/x, we can conclude"),
        "{stderr}"
    );
    assert!(
        stderr.contains("And because `b` (path b) depends on `x` from b/x"),
        "{stderr}"
    );
    assert!(!stderr.contains("re-run with `-v`"), "{stderr}");
}
