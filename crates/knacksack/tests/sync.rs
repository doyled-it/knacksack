use assert_cmd::cargo::cargo_bin_cmd;
use predicates::str::contains;
use std::{fs, path::Path};

fn command(root: &Path) -> assert_cmd::Command {
    let mut cmd = cargo_bin_cmd!("ks");
    cmd.env_clear()
        .current_dir(root)
        .env("HOME", root.join("home"))
        .env("USERPROFILE", root.join("home"))
        .env("KNACKSACK_CONFIG_DIR", root.join("config"))
        .env("KNACKSACK_CACHE_DIR", root.join("cache"))
        .env("KNACKSACK_STATE_DIR", root.join("state"))
        .env("PATH", root.join("bin"));
    #[cfg(windows)]
    if let Some(system_root) = std::env::var_os("SystemRoot") {
        cmd.env("SystemRoot", system_root);
    }
    cmd
}

#[test]
fn sync_lock_and_offline_queries() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::create_dir(root.join("skill")).unwrap();
    fs::write(root.join("skill/SKILL.md"), "---\nname: demo\n---\n").unwrap();
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\ndemo = { path = 'skill' }\n",
    )
    .unwrap();
    command(root)
        .args(["sync", "--agent", "codex"])
        .assert()
        .code(1)
        .stderr(contains("codex was not found"));
    command(root).args(["sync", "--locked"]).assert().code(4);
    command(root).args(["sync"]).assert().success();
    command(root)
        .args(["tree"])
        .assert()
        .success()
        .stdout(contains("demo"));
    command(root)
        .args(["why", "demo"])
        .assert()
        .success()
        .stdout(contains("ks.toml"));
    command(root)
        .args(["list", "--json"])
        .assert()
        .success()
        .stdout(contains("\"name\":\"demo\""));
    command(root)
        .args(["sync"])
        .assert()
        .success()
        .stderr(contains("Audited 1 package"));
}

#[cfg(unix)]
fn scripted_agents(root: &Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::create_dir_all(root.join("home/.codex")).unwrap();
    fs::create_dir(root.join("bin")).unwrap();
    for (agent, script) in [
        (
            "claude",
            r#"#!/bin/sh
printf 'claude %s\n' "$*" >> "$HOME/calls"
case "$*" in
  --version) printf '2.1.347\n' ;;
  "plugin list --json") printf '[]\n' ;;
  *) exit 2 ;;
esac
"#,
        ),
        (
            "codex",
            r#"#!/bin/sh
printf 'codex %s\n' "$*" >> "$HOME/calls"
case "$*" in
  --version) printf 'codex-cli 0.170.0\n' ;;
  "plugin marketplace add "*)
    key=${4%/*}
    key=ks-${key##*/}
    printf '\n[marketplaces."%s"]\nsource = "%s"\nsource_type = "local"\n' "$key" "$4" >> "$HOME/.codex/config.toml"
    ;;
  "plugin add "*)
    printf '\n[plugins."%s"]\nenabled = true\n' "$3" >> "$HOME/.codex/config.toml"
    ;;
  "plugin list --json") printf '{"installed":[]}\n' ;;
  *) exit 2 ;;
esac
"#,
        ),
    ] {
        let path = root.join("bin").join(agent);
        fs::write(&path, script).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[cfg(unix)]
#[test]
fn real_adapters_use_fake_clis_on_install_and_stay_offline_after_cache_clean() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    scripted_agents(root);
    fs::create_dir(root.join("skill")).unwrap();
    fs::write(root.join("skill/SKILL.md"), "A bare skill.\n").unwrap();
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\ndemo = { path = 'skill' }\n",
    )
    .unwrap();

    command(root)
        .args(["sync", "--agent", "claude", "--dry-run"])
        .assert()
        .success()
        .stdout(contains("claude (project)"));
    assert!(!root.join("ks.lock").exists());
    assert!(!root.join("state").exists());
    assert!(!root.join("cache").exists());
    command(root)
        .args(["sync", "--agent", "claude"])
        .assert()
        .success()
        .stderr(contains("Installed 1 package"));
    command(root)
        .args(["list", "--json"])
        .assert()
        .success()
        .stdout(contains("\"claude\":\"installed\",\"codex\":\"missing\""));

    command(root)
        .args(["sync"])
        .assert()
        .success()
        .stderr(contains("Installed 1 package"));
    command(root)
        .args(["list", "--json"])
        .assert()
        .success()
        .stdout(contains("\"claude\":\"installed\",\"codex\":\"installed\""));
    let calls = fs::read_to_string(root.join("home/calls")).unwrap();
    assert!(calls.contains("claude --version"));
    assert!(calls.contains("codex plugin add demo@ks-"));

    fs::remove_dir_all(root.join("cache")).unwrap();
    command(root)
        .args(["sync"])
        .assert()
        .success()
        .stderr(contains("Audited 1 package"));
    assert_eq!(fs::read_to_string(root.join("home/calls")).unwrap(), calls);
    assert!(!root.join("cache").exists());

    fs::remove_file(root.join("bin/claude")).unwrap();
    fs::write(root.join("ks.toml"), "[dependencies]\n").unwrap();
    command(root)
        .args(["sync", "--agent", "claude"])
        .assert()
        .success()
        .stderr(contains("Removed 1 package"));
    assert_eq!(fs::read_to_string(root.join("home/calls")).unwrap(), calls);
}
