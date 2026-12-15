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
    let lock = fs::read(root.join("ks.lock")).unwrap();
    fs::write(root.join("skill/SKILL.md"), "changed bytes").unwrap();
    command(root).args(["sync", "--locked"]).assert().code(4);
    assert_eq!(fs::read(root.join("ks.lock")).unwrap(), lock);
}

#[test]
fn tree_and_why_describe_cycles_and_only_mark_single_node_chains_as_direct() {
    use predicates::prelude::PredicateBooleanExt;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\ndirect={path='direct'}\n",
    )
    .unwrap();
    let mut lock = "version = 1\n".to_owned();
    for (name, deps) in [
        ("direct", "dependencies = ['child path+child']\n"),
        ("child", "dependencies = ['direct path+direct']\n"),
        ("stray", ""),
    ] {
        lock.push_str(&format!(
            "[[package]]\nname='{name}'\nsource='path+{name}'\nchecksum='sha256:{}'\n{deps}",
            "a".repeat(64)
        ));
    }
    fs::write(root.join("ks.lock"), lock).unwrap();
    command(root)
        .arg("tree")
        .assert()
        .success()
        .stdout(contains("(*)"));
    command(root)
        .args(["why", "direct"])
        .assert()
        .success()
        .stdout(contains("direct requirement in ks.toml"));
    command(root)
        .args(["why", "child"])
        .assert()
        .success()
        .stdout(contains("direct -> child").and(contains("direct requirement").not()));
    command(root)
        .args(["why", "stray"])
        .assert()
        .code(1)
        .stderr(contains("stray"));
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
    if [ -f "$HOME/interrupt" ]; then exit 3; fi
    key=${4%/*}
    key=ks-${key##*/}
    printf '\n[marketplaces."%s"]\nsource = "%s"\nsource_type = "local"\n' "$key" "$4" >> "$HOME/.codex/config.toml"
    ;;
  "plugin add "*)
    case "$3" in bad@*) if [ -f "$HOME/fail-bad" ]; then exit 3; fi ;; esac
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
fn executable_package_requires_approval_and_trust_records_it_in_locked_order() {
    use predicates::prelude::PredicateBooleanExt;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    scripted_agents(root);
    fs::create_dir_all(root.join("plugin/hooks")).unwrap();
    fs::write(
        root.join("plugin/hooks/hooks.json"),
        br#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo fixture"}]}]}}"#,
    )
    .unwrap();
    fs::write(
        root.join("plugin/.mcp.json"),
        br#"{"servers":{"command":"fixture-server"}}"#,
    )
    .unwrap();
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\ndemo={path='plugin',agents=['claude']}\n",
    )
    .unwrap();
    command(root).arg("lock").assert().success();
    let before = fs::read(root.join("ks.lock")).unwrap();
    command(root)
        .args(["sync", "--dry-run", "--agent", "claude"])
        .assert()
        .success()
        .stdout(contains("echo fixture").and(contains("fixture-server")));
    assert_eq!(fs::read(root.join("ks.lock")).unwrap(), before);
    assert!(!root.join("state/trust").exists());
    let result = command(root)
        .args(["sync", "--agent", "claude", "--json"])
        .assert()
        .code(1)
        .stderr(contains("or pass `--trust`"));
    let output: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(output["needed"].as_array().unwrap().len(), 2);
    assert_eq!(output["needed"][0]["case"], "new");
    assert_eq!(fs::read(root.join("ks.lock")).unwrap(), before);
    assert!(!root.join("state/trust/local-approvals.json").exists());
    command(root)
        .args(["sync", "--locked", "--agent", "claude", "--trust"])
        .assert()
        .code(4);
    assert_eq!(fs::read(root.join("ks.lock")).unwrap(), before);
    command(root)
        .args(["sync", "--agent", "claude", "--trust"])
        .assert()
        .success()
        .stderr(contains("echo fixture").not());
    assert!(root.join("state/trust/local-approvals.json").is_file());
    let lock =
        knacksack::lock::Lock::parse(&fs::read_to_string(root.join("ks.lock")).unwrap()).unwrap();
    assert_eq!(lock.packages[0].approvals.len(), 2);
    let calls = fs::read(root.join("home/calls")).unwrap();
    command(root)
        .args(["sync", "--locked", "--agent", "claude"])
        .assert()
        .success();
    assert_eq!(fs::read(root.join("home/calls")).unwrap(), calls);
}

#[cfg(unix)]
#[test]
fn codex_skips_multi_file_hooks_without_prompting() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    scripted_agents(root);
    fs::create_dir_all(root.join("plugin/.claude-plugin")).unwrap();
    fs::create_dir_all(root.join("plugin/hooks")).unwrap();
    fs::write(
        root.join("plugin/.claude-plugin/plugin.json"),
        r#"{"name":"demo","hooks":"./other.json"}"#,
    )
    .unwrap();
    let hooks =
        br#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo fixture"}]}]}}"#;
    fs::write(root.join("plugin/hooks/hooks.json"), hooks).unwrap();
    fs::write(root.join("plugin/other.json"), hooks).unwrap();
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\ndemo={path='plugin',agents=['codex']}\n",
    )
    .unwrap();
    command(root)
        .args(["sync", "--agent", "codex"])
        .assert()
        .success()
        .stderr(contains("because its hooks use multiple files"));
    assert!(!root.join("state/trust").exists());
    let calls = fs::read(root.join("home/calls")).unwrap();
    command(root)
        .args(["sync", "--agent", "codex"])
        .assert()
        .success();
    assert_eq!(fs::read(root.join("home/calls")).unwrap(), calls);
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
        .stdout(contains("claude (project)"))
        .stderr(contains("approvals were not checked"));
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

    let scope = knacksack::agents::ScopeId::project(root).unwrap();
    let marker = knacksack::agents::state::owner_path(
        &root.join("state"),
        knacksack::agents::Agent::Claude,
        &scope,
    );
    let mut owner: knacksack::agents::marker::Owner =
        serde_json::from_slice(&fs::read(&marker).unwrap()).unwrap();
    owner.pending = Some(knacksack::agents::marker::Pending {
        claude_settings: Vec::new(),
        generation: owner.generation + 1,
        external: owner.external.clone(),
    });
    owner.write(&marker).unwrap();
    command(root).args(["sync"]).assert().success();
    let recovered_calls = fs::read_to_string(root.join("home/calls")).unwrap();
    assert!(
        recovered_calls
            .strip_prefix(&calls)
            .unwrap()
            .contains("claude --version")
    );

    fs::remove_dir_all(root.join("cache")).unwrap();
    command(root)
        .args(["sync"])
        .assert()
        .success()
        .stderr(contains("Audited 1 package"));
    assert_eq!(
        fs::read_to_string(root.join("home/calls")).unwrap(),
        recovered_calls
    );
    assert!(!root.join("cache").exists());

    fs::remove_file(root.join("bin/claude")).unwrap();
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\nnew = { path = 'skill' }\n",
    )
    .unwrap();
    command(root)
        .args(["sync", "--agent", "claude"])
        .assert()
        .success()
        .stderr(contains("Installed 1, removed 1"));
    assert_eq!(
        fs::read_to_string(root.join("home/calls")).unwrap(),
        recovered_calls
    );
    command(root)
        .args(["list", "--json"])
        .assert()
        .success()
        .stdout(contains("\"name\":\"new\""));
}

#[cfg(unix)]
#[test]
fn partial_apply_failure_preserves_other_packages_and_pending_apply_retries() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    scripted_agents(root);
    for name in ["good", "bad"] {
        fs::create_dir(root.join(name)).unwrap();
        fs::write(root.join(name).join("SKILL.md"), "A bare skill.\n").unwrap();
    }
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\ngood = {path='good'}\nbad = {path='bad'}\n",
    )
    .unwrap();
    fs::write(root.join("home/interrupt"), "").unwrap();
    command(root)
        .args(["sync", "--agent", "codex"])
        .assert()
        .code(1);
    let scope = knacksack::agents::ScopeId::project(root).unwrap();
    let marker = knacksack::agents::state::owner_path(
        &root.join("state"),
        knacksack::agents::Agent::Codex,
        &scope,
    );
    let owner: serde_json::Value = serde_json::from_slice(&fs::read(&marker).unwrap()).unwrap();
    assert!(owner["pending"].is_object());
    fs::remove_file(root.join("home/interrupt")).unwrap();
    fs::write(root.join("home/fail-bad"), "").unwrap();
    command(root)
        .args(["sync", "--agent", "codex"])
        .assert()
        .code(1)
        .stderr(contains("could not sync \"bad\""));
    let list = command(root).args(["list", "--json"]).assert().success();
    let json: serde_json::Value = serde_json::from_slice(&list.get_output().stdout).unwrap();
    assert_eq!(json["packages"][0]["agents"]["codex"], "failed");
    assert_eq!(json["packages"][1]["agents"]["codex"], "installed");
    fs::remove_file(root.join("home/fail-bad")).unwrap();
    command(root)
        .args(["sync", "--agent", "codex"])
        .assert()
        .success();
}

#[cfg(unix)]
#[test]
fn newly_present_agents_are_detected_and_installs_are_counted_by_package() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::create_dir(root.join("skill")).unwrap();
    fs::write(root.join("skill/SKILL.md"), "Skill.\n").unwrap();
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\ndemo={path='skill'}\n",
    )
    .unwrap();
    command(root).args(["sync"]).assert().success();
    scripted_agents(root);
    command(root)
        .args(["sync"])
        .assert()
        .success()
        .stderr(contains("Installed 1 package"));
    let calls = fs::read_to_string(root.join("home/calls")).unwrap();
    assert!(calls.contains("claude --version"));
    assert!(calls.contains("codex --version"));
}

#[cfg(unix)]
#[test]
fn absent_agent_is_reported_only_on_a_nonquiet_slow_path() {
    use predicates::prelude::PredicateBooleanExt;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    scripted_agents(root);
    fs::remove_file(root.join("bin/codex")).unwrap();
    fs::remove_dir(root.join("home/.codex")).unwrap();
    fs::create_dir(root.join("skill")).unwrap();
    fs::write(root.join("skill/SKILL.md"), "Skill.\n").unwrap();
    let manifest = root.join("ks.toml");
    let text = "[dependencies]\ndemo={path='skill'}\n";
    fs::write(&manifest, text).unwrap();
    command(root)
        .arg("sync")
        .assert()
        .success()
        .stderr(contains("agents not found: codex"));
    let calls = fs::read_to_string(root.join("home/calls")).unwrap();
    command(root)
        .arg("sync")
        .assert()
        .success()
        .stderr(contains("agents not found").not());
    assert_eq!(fs::read_to_string(root.join("home/calls")).unwrap(), calls);
    fs::write(manifest, format!("{text}# comment\n")).unwrap();
    command(root)
        .args(["sync", "--quiet"])
        .assert()
        .success()
        .stderr(contains("agents not found").not());
    assert!(
        fs::read_to_string(root.join("home/calls"))
            .unwrap()
            .strip_prefix(&calls)
            .unwrap()
            .contains("claude --version")
    );
}
