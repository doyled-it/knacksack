use std::{fs, path::Path, time::Instant};

use assert_cmd::{Command, cargo::cargo_bin_cmd};
use knacksack::lock::Lock;
#[cfg(unix)]
use predicates::prelude::PredicateBooleanExt;
use predicates::{Predicate, function::function, str::contains};

const CATALOG: &str = r#"{"name":"example-org","plugins":[{"name":"roadmap","source":"./plugins/roadmap"},{"name":"helper","source":"./plugins/helper"}]}"#;
const MANIFEST: &str = "[marketplaces]\nwork = { path = '../skills' }\n[dependencies]\nroadmap = { marketplace = 'work' }\n";

fn contains_words(expected: &'static str) -> impl Predicate<str> {
    function(move |text: &str| {
        text.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .contains(expected)
    })
    .fn_name(expected)
}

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
    for i in 0..25 {
        fixture.write(
            &format!("skills/plugins/helper/ignored-{i:02}.local"),
            "copied",
        );
    }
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
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .matches("25 Git-ignored files will be installed")
            .count(),
        1,
        "{stderr}"
    );
    assert_eq!(
        stderr.matches("plugins/helper/ignored-").count(),
        20,
        "{stderr}"
    );
    assert!(!stderr.contains("ignored-20.local"), "{stderr}");
    assert!(!stderr.contains("other.local"), "{stderr}");

    fs::rename(
        fixture.root().join("skills/.git"),
        fixture.root().join("saved-git"),
    )
    .unwrap();
    fixture.write("skills/.git", "gitdir: absent");
    fixture
        .ks()
        .env("PATH", &path)
        .args(["sync", "--agent", "claude", "--dry-run"])
        .assert()
        .success()
        .stderr(contains_words("could not count Git-ignored files"))
        .stderr(
            contains_words("cause: fatal: not a git repository").or(contains_words(
                "cause: fatal: gitfile does not point to a valid repository",
            )),
        );
}

#[cfg(unix)]
#[test]
fn failed_ignored_file_scan_redacts_git_credentials_before_rendering() {
    let fixture = Fixture::new();
    let bin = fixture.root().join("bin");
    fs::create_dir(&bin).unwrap();
    fixture.write("skills/.git", "gitdir: absent");
    knacksack::exec_support::write_executable(&bin.join("claude"), b"#!/bin/sh\necho '2.1.347'\n");
    knacksack::exec_support::write_executable(
        &bin.join("git"),
        r#"#!/bin/sh
case " $* " in
  *" --version "*) echo 'git version 2.45.0' ;;
  *" ls-files "*)
    printf 'fatal: could not read https://fixture-user:fixture-\033password@example.invalid/repo?token=fixture-token#fragment\007\n' >&2
    exit 128
    ;;
  *) exit 1 ;;
esac
"#,
    );

    let output = fixture
        .ks()
        .args(["sync", "--agent", "claude", "--dry-run"])
        .assert()
        .success()
        .stderr(contains_words(
            "cause: fatal: could not read https://example.invalid/repo",
        ));
    let stderr = String::from_utf8_lossy(&output.get_output().stderr);
    for hidden in [
        "fixture-user",
        "fixture-password",
        "fixture-token",
        "#fragment",
        "\x1b",
        "\x07",
    ] {
        assert!(!stderr.contains(hidden), "{stderr}");
    }
}

#[cfg(unix)]
fn clone_git_fixture(fixture: &Fixture, path: &std::ffi::OsStr) {
    use std::process::Command as Process;

    let git = |args: &[&str]| {
        let output = Process::new("git")
            .env_clear()
            .env("PATH", path)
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
    fixture.write("home/.gitconfig",
        "[ssh]\nvariant = simple\n[core]\nsshCommand = sh -c 'exec git upload-pack \"$HOME/fixture.git\"'\n[url \"ssh://example.org/fixture\"]\ninsteadOf = https://example.org/example-org/skills.git\n");
}

#[cfg(unix)]
#[test]
fn remote_entry_uses_its_folder_catalog_but_remote_manifest_cannot_use_a_folder_alias() {
    let fixture = Fixture::new();
    fixture.write("skills/plugins/roadmap/ks.toml", "");
    let path = std::env::var_os("PATH").unwrap();
    clone_git_fixture(&fixture, &path);
    let remote = CATALOG.replace(
        r#""source":"./plugins/roadmap""#,
        r#""source":{"source":"git-subdir","url":"https://example.org/example-org/skills.git","path":"plugins/roadmap"},"dependencies":["helper"]"#,
    );
    fixture.write("skills/.claude-plugin/marketplace.json", &remote);
    fixture
        .ks()
        .env("PATH", &path)
        .arg("lock")
        .assert()
        .success();
    let lock =
        Lock::parse(&fs::read_to_string(fixture.root().join("project/ks.lock")).unwrap()).unwrap();
    assert!(lock.packages.iter().any(|p| {
        p.name == "roadmap"
            && p.commit.is_some()
            && p.dependencies
                .iter()
                .map(|d| d.name.as_str())
                .eq(["helper"])
    }));
    assert!(
        lock.packages
            .iter()
            .any(|p| p.name == "helper" && p.commit.is_none())
    );
    fixture
        .ks()
        .env("PATH", &path)
        .args(["lock", "--locked"])
        .assert()
        .success();

    fixture.write(
        "skills/.claude-plugin/marketplace.json",
        &remote.replace(
            r#""dependencies":["helper"]"#,
            r#""dependencies":["missing"]"#,
        ),
    );
    fixture
        .ks()
        .env("PATH", &path)
        .arg("lock")
        .assert()
        .code(1)
        .stderr(contains_words("folder catalog entry"))
        .stderr(contains_words(
            "`roadmap` in `../skills/.claude-plugin/marketplace.json`",
        ))
        .stderr(contains_words("remove it from the folder catalog entry"));

    let fixture = Fixture::new();
    fixture.write(
        "skills/plugins/roadmap/ks.toml",
        "[dependencies]\nhelper = { marketplace = 'work' }\n",
    );
    clone_git_fixture(&fixture, &path);
    fixture.write("skills/.claude-plugin/marketplace.json", &remote);
    fixture
        .ks()
        .env("PATH", &path)
        .args(["lock", "--json"])
        .assert()
        .code(1)
        .stdout(contains("unknown marketplace"));
}

#[cfg(unix)]
#[test]
fn install_review_shows_one_resolved_folder_line_per_package_in_both_scopes() {
    let fixture = Fixture::new();
    let folder = fixture.root().join("team skills");
    fs::rename(fixture.root().join("skills"), &folder).unwrap();
    let resolved = folder.canonicalize().unwrap();
    let bin = fixture.root().join("bin");
    fs::create_dir(&bin).unwrap();
    knacksack::exec_support::write_executable(&bin.join("claude"), b"#!/bin/sh\necho '2.1.347'\n");
    for plugin in ["roadmap", "helper"] {
        let hooks = folder.join("plugins").join(plugin).join("hooks");
        fs::create_dir(&hooks).unwrap();
        fs::write(
            hooks.join("hooks.json"),
            r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo example"}]}]}}"#,
        ).unwrap();
    }
    fs::create_dir(fixture.root().join("config")).unwrap();
    fixture.write(
        "project/ks.toml",
        &MANIFEST.replace("../skills", "../team skills"),
    );
    fixture.write(
        "config/ks.toml",
        &MANIFEST.replace("../skills", resolved.to_str().unwrap()),
    );
    for (scope, declared) in [
        (&[][..], "../team skills"),
        (&["-g"][..], resolved.to_str().unwrap()),
    ] {
        let mut command = fixture.ks();
        let result = command
            .env("COLUMNS", "25")
            .args(["sync", "--agent", "claude", "--dry-run"])
            .args(scope)
            .assert()
            .success();
        let stdout = String::from_utf8_lossy(&result.get_output().stdout);
        let expected = format!(
            "  from the folder {} (declared as {declared})",
            resolved.display()
        );
        let lines: Vec<_> = stdout.lines().collect();
        for plugin in ["roadmap", "helper"] {
            let header = format!("{plugin} (untagged)   new source");
            assert!(
                lines
                    .iter()
                    .copied()
                    .skip_while(|line| *line != header)
                    .skip(1)
                    .take_while(|line| line.starts_with(' '))
                    .any(|line| line == expected),
                "{stdout}"
            );
        }
        assert_eq!(
            lines
                .iter()
                .filter(|line| line.starts_with("  from the folder "))
                .copied()
                .collect::<Vec<_>>(),
            [expected.as_str(), expected.as_str()]
        );
    }
}

#[cfg(unix)]
#[test]
fn switching_to_git_requests_fresh_approval_for_the_same_hook_and_server() {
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
    clone_git_fixture(&fixture, &path);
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
    {
        use predicates::prelude::PredicateBooleanExt;

        fixture
            .ks()
            .env("PATH", &path)
            .args(["sync", "--agent", "claude", "--dry-run"])
            .assert()
            .success()
            .stdout(contains("roadmap (untagged)   new source"))
            .stdout(contains("from the folder").not());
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
        .stderr(contains_words("Audited 2 packages"));
    assert!(start.elapsed() < std::time::Duration::from_secs(2));
}

#[test]
fn missing_folder_fails_lock_and_sync_and_drift_uses_exit_four() {
    let fixture = Fixture::new();
    fixture.ks().arg("sync").assert().success();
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
    fn snapshot(root: &Path) -> Vec<(std::path::PathBuf, knacksack::checksum::Checksum)> {
        use knacksack::checksum::{Domain, checksum, entries_from_dir};
        ["state", "project"]
            .into_iter()
            .filter_map(|name| {
                let path = root.join(name);
                path.is_dir().then(|| {
                    let entries = entries_from_dir(&path).unwrap();
                    (path, checksum(Domain::Tree, &entries).unwrap())
                })
            })
            .collect()
    }
    let before = snapshot(fixture.root());
    let project = fixture.root().join("project");
    let manifest = fs::read(project.join("ks.toml")).unwrap();
    let lock = fs::read(project.join("ks.lock")).unwrap();
    for args in [
        &["lock", "--locked"][..],
        &["sync", "--locked"],
        &["sync"],
        &["doctor"],
        &["outdated"],
    ] {
        fixture
            .ks()
            .args(args)
            .assert()
            .code(1)
            .stderr(contains_words(
                "the marketplace folder ../skills does not exist",
            ))
            .stderr(contains("ks.toml"))
            .stderr(contains_words(
                "check it out there or remove the marketplace from ks.toml",
            ));
        assert_eq!(snapshot(fixture.root()), before);
        assert_eq!(fs::read(project.join("ks.toml")).unwrap(), manifest);
        assert_eq!(fs::read(project.join("ks.lock")).unwrap(), lock);
    }
}

#[test]
fn doctor_reports_a_missing_marketplace_folder_separately_from_a_bad_lock() {
    let fixture = Fixture::new();
    fixture.ks().arg("lock").assert().success();
    fs::rename(
        fixture.root().join("skills"),
        fixture.root().join("elsewhere"),
    )
    .unwrap();
    let output = fixture
        .ks()
        .args(["doctor", "--offline", "--json"])
        .assert()
        .code(1);
    let json: serde_json::Value = serde_json::from_slice(&output.get_output().stdout).unwrap();
    let findings = json["findings"].as_array().unwrap();
    let missing = findings
        .iter()
        .find(|finding| finding["id"] == "marketplace_folder_missing")
        .unwrap_or_else(|| panic!("{json}"));
    assert_eq!(missing["headline"], "marketplace folder is missing");
    assert!(missing["causes"][0].as_str().unwrap().contains("../skills"));
    assert!(
        findings
            .iter()
            .all(|finding| finding["id"] != "lock_unreadable")
    );

    fixture.write("project/ks.lock", "malformed lock");
    fixture
        .ks()
        .args(["doctor", "--offline", "--json"])
        .assert()
        .code(1)
        .stdout(contains(r#""id":"lock_unreadable""#));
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
        .stderr(contains_words("is machine specific"));
    fixture.ks().arg("lock").assert().success();
    fs::create_dir(fixture.root().join("config")).unwrap();
    fixture.write("config/ks.toml", MANIFEST);
    fixture
        .ks()
        .args(["lock", "-g"])
        .assert()
        .code(1)
        .stderr(contains_words(
            "a global folder marketplace requires an absolute path",
        ));
    fixture.write("config/ks.toml", &MANIFEST.replace("../skills", folder));
    fixture.ks().args(["lock", "-g"]).assert().success();
    fixture
        .ks()
        .args(["lock", "-g", "--locked"])
        .assert()
        .success();
    fixture
        .ks()
        .args(["sync", "-g", "--locked"])
        .assert()
        .success();
}

#[test]
fn folder_marketplace_rejects_escaping_entries() {
    let fixture = Fixture::new();
    for path in [
        "../outside",
        "/absolute",
        "C:/absolute",
        "./plugins/../roadmap",
        "./plugins/road\u{202e}map",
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
            .stderr(contains_words("invalid marketplace plugin"));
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

#[test]
fn folder_aliases_cannot_repeat_a_normalized_path() {
    let fixture = Fixture::new();
    for (a, b) in [
        ("../skills", "../skills/"),
        ("./skills", ".//skills"),
        ("c:/work", "C:/work"),
    ] {
        fixture.write("project/ks.toml", &format!(
            "[marketplaces]\none = {{ path = '{a}' }}\ntwo = {{ path = '{b}' }}\n[dependencies]\n"
        ));
        fixture
            .ks()
            .arg("lock")
            .assert()
            .code(1)
            .stderr(contains_words("same marketplace folder"));
    }
    fixture.write("project/ks.toml", MANIFEST);
    fixture.ks().arg("lock").assert().success();
    let text = fs::read_to_string(fixture.root().join("project/ks.lock")).unwrap();
    let mut lock = Lock::parse(&text).unwrap();
    let mut duplicate = lock.path_marketplaces[0].clone();
    duplicate.path.push('/');
    lock.path_marketplaces.push(duplicate);
    assert!(Lock::parse(&lock.write().unwrap()).is_err());
}

#[test]
fn marketplace_folder_must_be_a_directory_and_rejects_format_characters() {
    let fixture = Fixture::new();
    fixture.write("file", "not a folder");
    fixture.write("project/ks.toml", &MANIFEST.replace("../skills", "../file"));
    fixture
        .ks()
        .env("COLUMNS", "25")
        .arg("lock")
        .assert()
        .code(1)
        .stderr(contains_words("must be a directory"));
    fixture.write(
        "project/ks.toml",
        &MANIFEST.replace("../skills", "../sk\u{202e}ills"),
    );
    fixture
        .ks()
        .arg("lock")
        .assert()
        .code(1)
        .stderr(contains_words("invalid marketplace folder path"));
}

#[test]
fn a_path_package_cannot_name_a_root_folder_alias() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.root().join("project/roadmap")).unwrap();
    fixture.write(
        "project/ks.toml",
        &MANIFEST.replace("marketplace = 'work'", "path = './roadmap'"),
    );
    fixture.write(
        "project/roadmap/ks.toml",
        "[dependencies]\nhelper = { marketplace = 'work' }\n",
    );
    fixture
        .ks()
        .arg("lock")
        .assert()
        .code(1)
        .stderr(contains_words("unknown marketplace"));
}
