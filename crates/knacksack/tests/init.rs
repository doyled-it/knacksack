use std::{
    fs,
    path::{Path, PathBuf},
};

use assert_cmd::{Command, cargo::cargo_bin_cmd};
use predicates::{
    prelude::PredicateBooleanExt,
    str::{contains, is_empty},
};
use tempfile::{TempDir, tempdir};

struct Sandbox {
    _root: TempDir,
    home: PathBuf,
    project: PathBuf,
    config: PathBuf,
}

fn sandbox() -> Sandbox {
    let root = tempdir().unwrap();
    // Windows reports a resolved path with a `\\?\` prefix that ks does not print.
    let base = PathBuf::from(
        root.path()
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .trim_start_matches(r"\\?\")
            .to_owned(),
    );
    let home = base.join("home");
    let project = home.join("project");
    fs::create_dir_all(project.join(".git")).unwrap();
    Sandbox {
        config: base.join("config"),
        home,
        project,
        _root: root,
    }
}

impl Sandbox {
    fn ks(&self, dir: &Path) -> Command {
        let mut command = cargo_bin_cmd!("ks");
        command
            .env_clear()
            .env("HOME", &self.home)
            .env("USERPROFILE", &self.home)
            .env("KNACKSACK_CONFIG_DIR", &self.config)
            .current_dir(dir)
            .arg("init");
        #[cfg(windows)]
        if let Some(system_root) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", system_root);
        }
        command
    }

    fn manifest(&self) -> PathBuf {
        self.project.join("ks.toml")
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut found: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    found.sort();
    found
}

#[test]
fn creates_an_empty_project_manifest_and_nothing_else() {
    let sandbox = sandbox();
    sandbox
        .ks(&sandbox.project)
        .assert()
        .success()
        .stdout(is_empty())
        .stderr(contains("Created ks.toml in "))
        .stderr(contains("next: run `ks add <package>` to install one"));
    let text = fs::read_to_string(sandbox.manifest()).unwrap();
    assert_eq!(
        text,
        "# Packages this project installs. Add one with `ks add <name>`.\n[dependencies]\n"
    );
    let manifest = knacksack::manifest::parse(&text).unwrap();
    assert!(manifest.package.is_none());
    assert_eq!(names(&sandbox.project), [".git", "ks.toml"]);
}

#[cfg(unix)]
#[test]
fn the_manifest_is_not_private_to_its_owner() {
    use std::os::unix::fs::PermissionsExt;
    let sandbox = sandbox();
    sandbox.ks(&sandbox.project).assert().success();
    let mode = fs::metadata(sandbox.manifest())
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    let probe = sandbox.project.join("probe");
    fs::write(&probe, "").unwrap();
    let expected = fs::metadata(&probe).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, expected, "same mode as a file the shell would create");
}

#[test]
fn a_new_project_is_found_by_later_commands() {
    let sandbox = sandbox();
    sandbox.ks(&sandbox.project).assert().success();
    let mut list = cargo_bin_cmd!("ks");
    list.env_clear()
        .env("HOME", &sandbox.home)
        .env("USERPROFILE", &sandbox.home)
        .env("KNACKSACK_CONFIG_DIR", &sandbox.config)
        .current_dir(&sandbox.project)
        .args(["why", "nothing"])
        .assert()
        .stderr(contains("no ks.toml found").not());
}

#[test]
fn never_overwrites_an_existing_manifest() {
    let sandbox = sandbox();
    let original = "# mine\n[dependencies]\nroadmap = \"^1\"\n";
    fs::write(sandbox.manifest(), original).unwrap();
    sandbox
        .ks(&sandbox.project)
        .assert()
        .code(1)
        .stdout(is_empty())
        .stderr(contains("error: ks.toml already exists"))
        .stderr(contains("never changes an existing manifest"))
        .stderr(contains("run `ks add <package>`"));
    assert_eq!(fs::read_to_string(sandbox.manifest()).unwrap(), original);
    assert_eq!(names(&sandbox.project), [".git", "ks.toml"]);
}

#[test]
fn an_empty_file_or_a_broken_manifest_is_never_replaced() {
    let sandbox = sandbox();
    for original in ["", "this is = = not toml\n"] {
        fs::write(sandbox.manifest(), original).unwrap();
        sandbox
            .ks(&sandbox.project)
            .assert()
            .code(1)
            .stderr(contains("ks.toml already exists"));
        assert_eq!(fs::read_to_string(sandbox.manifest()).unwrap(), original);
    }
}

#[test]
fn a_package_manifest_gets_its_own_advice() {
    let sandbox = sandbox();
    let original = "[package]\nname = \"sample\"\nversion = \"0.1.0\"\n";
    fs::write(sandbox.manifest(), original).unwrap();
    sandbox
        .ks(&sandbox.project)
        .assert()
        .code(1)
        .stderr(contains("error: ks.toml already exists"))
        .stderr(contains("holds a package you author"));
    assert_eq!(fs::read_to_string(sandbox.manifest()).unwrap(), original);
}

#[cfg(unix)]
#[test]
fn a_dangling_symlink_or_a_directory_blocks_the_command() {
    let sandbox = sandbox();
    let target = sandbox.project.join("missing");
    std::os::unix::fs::symlink(&target, sandbox.manifest()).unwrap();
    sandbox
        .ks(&sandbox.project)
        .assert()
        .code(1)
        .stderr(contains("ks.toml already exists"));
    assert!(!target.exists(), "the link target must not be created");
    assert!(
        fs::symlink_metadata(sandbox.manifest())
            .unwrap()
            .file_type()
            .is_symlink()
    );
    fs::remove_file(sandbox.manifest()).unwrap();

    fs::create_dir(sandbox.manifest()).unwrap();
    sandbox
        .ks(&sandbox.project)
        .assert()
        .code(1)
        .stderr(contains("ks.toml already exists"));
    assert!(sandbox.manifest().is_dir());
}

#[test]
fn refuses_inside_a_parent_project_without_creating_a_file() {
    let sandbox = sandbox();
    fs::write(sandbox.manifest(), "[dependencies]\n").unwrap();
    let nested = sandbox.project.join("tools");
    fs::create_dir(&nested).unwrap();
    sandbox
        .ks(&nested)
        .assert()
        .code(1)
        .stderr(contains("error: this folder is already inside a project"))
        .stderr(contains(sandbox.manifest().display().to_string()))
        .stderr(contains("run `ks add <package>`"));
    assert!(names(&nested).is_empty());
}

#[test]
fn refuses_inside_a_parent_project_with_a_broken_manifest() {
    let sandbox = sandbox();
    fs::write(sandbox.manifest(), "[dependencies]\nbroken = [\n").unwrap();
    let nested = sandbox.project.join("tools");
    fs::create_dir(&nested).unwrap();
    sandbox
        .ks(&nested)
        .assert()
        .code(1)
        .stderr(contains("already inside a project"));
    assert!(names(&nested).is_empty());
}

#[test]
fn a_package_manifest_in_a_parent_does_not_block_a_new_project() {
    let sandbox = sandbox();
    fs::write(
        sandbox.manifest(),
        "[package]\nname = \"p\"\nversion = \"1.0.0\"\n",
    )
    .unwrap();
    let nested = sandbox.project.join("app");
    fs::create_dir(&nested).unwrap();
    sandbox.ks(&nested).assert().success();
    assert!(nested.join("ks.toml").is_file());
}

#[test]
fn refuses_in_the_home_folder() {
    let sandbox = sandbox();
    sandbox
        .ks(&sandbox.home)
        .assert()
        .code(1)
        .stderr(contains("error: cannot create a project manifest here"))
        .stderr(contains("run `ks init -g`"));
    assert!(!sandbox.home.join("ks.toml").exists());
}

#[test]
fn refuses_inside_the_config_folder_without_global() {
    let sandbox = sandbox();
    fs::create_dir_all(&sandbox.config).unwrap();
    sandbox
        .ks(&sandbox.config)
        .assert()
        .code(1)
        .stderr(contains(
            "error: cannot create a project manifest in the global config folder",
        ))
        .stderr(contains("run `ks init -g`"));
    assert!(names(&sandbox.config).is_empty());
}

#[test]
fn refuses_when_a_lock_is_left_without_its_manifest() {
    let sandbox = sandbox();
    fs::write(sandbox.project.join("ks.lock"), "version = 1\n").unwrap();
    sandbox
        .ks(&sandbox.project)
        .assert()
        .code(1)
        .stderr(contains("error: ks.lock exists without ks.toml"));
    assert!(!sandbox.manifest().exists());
}

#[test]
fn global_init_writes_the_global_manifest_with_its_own_comment() {
    let sandbox = sandbox();
    sandbox
        .ks(&sandbox.project)
        .arg("-g")
        .assert()
        .success()
        .stderr(contains("Created ks.toml in "))
        .stderr(contains("next: run `ks add -g <package>` to install one"));
    let manifest = sandbox.config.join("ks.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    assert!(!text.contains("this project"), "{text}");
    assert_eq!(
        text,
        "# Packages installed for your user account, in every project. Add one with `ks add -g <name>`.\n[dependencies]\n"
    );
    assert!(knacksack::manifest::parse(&text).unwrap().package.is_none());
    assert_eq!(names(&sandbox.config), ["ks.toml"]);
    assert!(!sandbox.project.join("ks.toml").exists());

    sandbox
        .ks(&sandbox.project)
        .arg("--global")
        .assert()
        .code(1)
        .stderr(contains("ks.toml already exists"))
        .stderr(contains(manifest.display().to_string()))
        .stderr(contains("`ks add -g <package>`"))
        .stderr(contains("`ks lock -g`"));
    assert_eq!(fs::read_to_string(&manifest).unwrap(), text);
}

#[test]
fn an_existing_manifest_names_the_scope_in_its_next_steps() {
    let sandbox = sandbox();
    fs::create_dir_all(&sandbox.config).unwrap();
    fs::write(sandbox.config.join("ks.toml"), "[dependencies]\n").unwrap();
    let assert = sandbox.ks(&sandbox.project).arg("-g").assert().code(1);
    let stderr = String::from_utf8_lossy(&assert.get_output().stderr).into_owned();
    assert!(!stderr.contains("`ks add <package>`"), "{stderr}");
    assert!(stderr.contains("`ks lock -g`"), "{stderr}");
    assert!(stderr.contains("`ks add -g <package>`"), "{stderr}");
    fs::write(sandbox.project.join("ks.toml"), "[dependencies]\n").unwrap();
    sandbox
        .ks(&sandbox.project)
        .assert()
        .code(1)
        .stderr(contains("`ks add <package>`"))
        .stderr(contains("`ks lock`"));
}

#[test]
fn json_reports_the_path_and_scope() {
    let sandbox = sandbox();
    let output = sandbox
        .ks(&sandbox.project)
        .arg("--json")
        .assert()
        .success()
        .stderr(is_empty())
        .get_output()
        .stdout
        .clone();
    let document: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(document["status"], "ok");
    assert_eq!(document["scope"], "project");
    assert_eq!(document["created"], true);
    assert_eq!(
        document["path"],
        sandbox.manifest().to_string_lossy().as_ref()
    );

    let failure = sandbox
        .ks(&sandbox.project)
        .arg("--json")
        .assert()
        .code(1)
        .get_output()
        .stdout
        .clone();
    let document: serde_json::Value = serde_json::from_slice(&failure).unwrap();
    assert_eq!(document["status"], "error");
    assert_eq!(document["error"]["headline"], "ks.toml already exists");
}

#[test]
fn quiet_hides_the_status_line() {
    let sandbox = sandbox();
    sandbox
        .ks(&sandbox.project)
        .arg("-q")
        .assert()
        .success()
        .stderr(is_empty());
    assert!(sandbox.manifest().is_file());
}

#[test]
fn only_one_of_several_simultaneous_runs_succeeds() {
    let sandbox = sandbox();
    let runs: Vec<_> = (0..6)
        .map(|_| {
            let mut command = sandbox.ks(&sandbox.project);
            std::thread::spawn(move || command.output().unwrap().status.code().unwrap())
        })
        .collect();
    let codes: Vec<_> = runs.into_iter().map(|run| run.join().unwrap()).collect();
    assert_eq!(
        codes.iter().filter(|&&code| code == 0).count(),
        1,
        "{codes:?}"
    );
    assert!(
        codes.iter().all(|&code| code == 0 || code == 1),
        "{codes:?}"
    );
    assert_eq!(names(&sandbox.project), [".git", "ks.toml"]);
}
