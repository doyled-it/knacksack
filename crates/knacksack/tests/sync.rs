use assert_cmd::cargo::cargo_bin_cmd;
use predicates::prelude::PredicateBooleanExt;
use predicates::str::contains;
use std::{fs, path::Path};

fn command(root: &Path) -> assert_cmd::Command {
    // Windows derives the temporary folder from the profile folder when TEMP is unset.
    fs::create_dir_all(root.join("home")).unwrap();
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
fn add_creates_and_edits_a_project_and_failed_add_preserves_its_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("pkg")).unwrap();
    fs::write(
        root.join("pkg/ks.toml"),
        "[package]\nname='demo'\nversion='2.1.0'\n",
    )
    .unwrap();
    fs::write(root.join("pkg/SKILL.md"), "Demo skill.\n").unwrap();
    command(root)
        .args(["add", "demo", "--path", "pkg", "--agent", "claude"])
        .assert()
        .success()
        .stderr(contains("created"));
    let manifest = fs::read_to_string(root.join("ks.toml")).unwrap();
    assert!(manifest.contains("path"));
    assert!(manifest.contains("claude"));
    command(root)
        .args(["add", "demo@*"])
        .assert()
        .success()
        .stderr(contains("updated dependency"));
    let manifest = fs::read(root.join("ks.toml")).unwrap();
    let lock = fs::read(root.join("ks.lock")).unwrap();
    command(root)
        .args(["add", "missing", "--path", "absent"])
        .assert()
        .code(1);
    assert_eq!(fs::read(root.join("ks.toml")).unwrap(), manifest);
    assert_eq!(fs::read(root.join("ks.lock")).unwrap(), lock);
    command(root)
        .args(["add", "x", "y", "--path", "pkg"])
        .assert()
        .code(2);
    command(root)
        .args(["update", "--dry-run"])
        .assert()
        .success();
    assert_eq!(fs::read(root.join("ks.lock")).unwrap(), lock);
    command(root).args(["remove", "demo"]).assert().success();
    let lock =
        knacksack::lock::Lock::parse(&fs::read_to_string(root.join("ks.lock")).unwrap()).unwrap();
    assert!(lock.packages.is_empty());
}

#[test]
fn add_refuses_a_package_folder_and_can_create_the_global_manifest() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("ks.toml"),
        "[package]\nname='package'\nversion='1.0.0'\n",
    )
    .unwrap();
    command(root)
        .args(["add", "demo"])
        .assert()
        .code(1)
        .stderr(contains("run ks add in the project that uses this package"));
    fs::create_dir_all(root.join("config/pkg")).unwrap();
    fs::write(root.join("config/pkg/SKILL.md"), "Demo.\n").unwrap();
    command(root)
        .args(["add", "-g", "demo", "--path", "pkg"])
        .assert()
        .success();
    assert!(root.join("config/ks.toml").is_file());
    assert!(root.join("config/ks.lock").is_file());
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
    fs::create_dir_all(root.join("home/.codex")).unwrap();
    fs::create_dir_all(root.join("bin")).unwrap();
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
  "plugin list --json --marketplace="*) printf '{"installed":[]}\n' ;;
  *) exit 2 ;;
esac
"#,
        ),
    ] {
        let path = root.join("bin").join(agent);
        knacksack::exec_support::write_executable(&path, script);
    }
}

#[cfg(unix)]
#[test]
fn piped_add_prints_summary_and_package_without_live_progress() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    scripted_agents(root);
    fs::create_dir(root.join("demo")).unwrap();
    fs::write(root.join("demo/SKILL.md"), "Fixture skill.\n").unwrap();
    let command = command(root)
        .args(["add", "demo", "--path", "demo", "--agent", "claude"])
        .assert()
        .success();
    let output = std::str::from_utf8(&command.get_output().stderr).unwrap();
    let lines: Vec<_> = output.lines().collect();
    assert!(lines[0].starts_with("Resolved 1 package in "), "{output}");
    assert!(lines[1].starts_with("Installed 1 package in "), "{output}");
    assert_eq!(lines[2], " + demo (Claude Code)");
    assert_eq!(lines[3], "");
    assert_eq!(lines[4], "Next  restart Claude Code to load the changes");
    assert!(!output.contains("Applying"), "{output}");
    assert!(!output.contains('\r'), "{output}");
}

#[cfg(unix)]
#[test]
fn sync_reports_a_duplicate_mcp_loader_key_with_package_diagnostic() {
    use predicates::prelude::PredicateBooleanExt;

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    scripted_agents(root);
    fs::create_dir_all(root.join(".git")).unwrap();
    fs::create_dir_all(root.join("plugin")).unwrap();
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\ndemo={path='plugin'}\n",
    )
    .unwrap();
    fs::write(root.join("plugin/.mcp.json"), br#"{"demo":{},"demo":{}}"#).unwrap();
    seed_demo_path_lock(root);
    let before = fs::read(root.join("ks.lock")).unwrap();
    command(root)
        .args(["sync", "--agent", "claude"])
        .assert()
        .failure()
        .stderr(
            contains("error: cannot read executable parts for package \"demo\"")
                .and(contains("cause:"))
                .and(contains(".mcp.json"))
                .and(contains("duplicate"))
                .and(contains("help:")),
        );
    assert_eq!(fs::read(root.join("ks.lock")).unwrap(), before);
}

#[cfg(unix)]
#[test]
fn sync_refuses_a_duplicate_hook_key_even_when_hooks_are_excluded() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    scripted_agents(root);
    fs::create_dir_all(root.join("plugin/hooks")).unwrap();
    fs::write(
        root.join("plugin/hooks/hooks.json"),
        r#"{"hooks":{"Stop":[],"Stop":[]}}"#,
    )
    .unwrap();
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\ndemo={path='plugin',without=['hooks']}\n",
    )
    .unwrap();
    let result = command(root)
        .args(["sync", "--agent", "claude", "--json"])
        .assert()
        .code(1);
    let json: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert!(
        json["error"]["cause"]
            .as_array()
            .unwrap()
            .iter()
            .any(|cause| {
                cause
                    .as_str()
                    .unwrap()
                    .contains(r#"cannot read loader "hooks/hooks.json": duplicate JSON key "Stop""#)
            }),
        "{json}"
    );
    assert!(!root.join("ks.lock").exists());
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
        br#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo fixture"},{"type":"prompt","prompt":"fixture"}]}]}}"#,
    )
    .unwrap();
    fs::write(
        root.join("plugin/.mcp.json"),
        br#"{"servers":{"command":"fixture-server","args":["-y","two words"],"env":{"TOKEN":"never-print-this-secret"}}}"#,
    )
    .unwrap();
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\ndemo={path='plugin'}\n",
    )
    .unwrap();
    command(root).arg("lock").assert().success();
    let before = fs::read(root.join("ks.lock")).unwrap();
    command(root)
        .args(["sync", "--dry-run", "--agent", "claude", "-v"])
        .assert()
        .success()
        .stdout(
            contains("echo fixture")
                .and(contains("fixture-server -y \"two words\""))
                .and(contains("env keys: TOKEN"))
                .and(contains("is a `prompt` hook that ks cannot show"))
                .and(contains("never-print-this-secret").not()),
        );
    assert_eq!(fs::read(root.join("ks.lock")).unwrap(), before);
    assert!(!root.join("state/trust").exists());
    let preview = command(root)
        .args(["sync", "--dry-run", "--json"])
        .assert()
        .success();
    let json: serde_json::Value = serde_json::from_slice(&preview.get_output().stdout).unwrap();
    assert_eq!(json["needed"].as_array().unwrap().len(), 3);
    assert_eq!(
        json["needed"][0]["agents"],
        serde_json::json!(["claude", "codex"])
    );
    let result = command(root)
        .args(["sync", "--agent", "claude", "--json"])
        .assert()
        .code(1);
    let output: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(
        output["error"]["help"],
        serde_json::json!(["run `ks sync` in a terminal, or run `ks sync --trust`"])
    );
    assert_eq!(output["needed"].as_array().unwrap().len(), 3);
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
    assert_eq!(lock.packages[0].approvals.len(), 3);
    let approved_lock = fs::read(root.join("ks.lock")).unwrap();
    let other_state = root.join("other-state");
    command(root)
        .env("KNACKSACK_STATE_DIR", &other_state)
        .args(["sync", "--locked", "--agent", "claude"])
        .assert()
        .code(1)
        .stderr(contains("need confirmation on this machine"))
        .stderr(contains("matches ks.lock").not());
    let unconfirmed = command(root)
        .env("KNACKSACK_STATE_DIR", &other_state)
        .args(["sync", "--locked", "--agent", "claude", "--json"])
        .assert()
        .code(1)
        .stderr(contains("matches ks.lock").not());
    let json: serde_json::Value = serde_json::from_slice(&unconfirmed.get_output().stdout).unwrap();
    let needed = json["needed"].as_array().unwrap();
    assert_eq!(needed.len(), 3);
    assert!(
        needed
            .iter()
            .all(|part| part["case"] == "local" && part["history"] == "new")
    );
    assert!(!other_state.join("trust/local-approvals.json").exists());
    assert_eq!(fs::read(root.join("ks.lock")).unwrap(), approved_lock);
    let calls = fs::read(root.join("home/calls")).unwrap();
    command(root)
        .args(["sync", "--locked", "--agent", "claude"])
        .assert()
        .success();
    assert_eq!(fs::read(root.join("home/calls")).unwrap(), calls);
}

#[cfg(unix)]
fn scripted_codex_hook(root: &Path) {
    scripted_agents(root);
    fs::create_dir_all(root.join("config/plugin/hooks")).unwrap();
    fs::write(
        root.join("config/ks.toml"),
        "[dependencies]\ndemo={path='plugin',agents=['codex']}\n",
    )
    .unwrap();
    fs::write(
        root.join("config/plugin/hooks/hooks.json"),
        br#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"/bin/echo fixture"}]}]}}"#,
    )
    .unwrap();
    let script = r#"#!/bin/sh
set -eu
printf '%s\n' "$*" >> "$HOME/calls"
config="$HOME/.codex/config.toml"
cache="$HOME/.codex/plugins/cache/ks-global/demo/1.0.0"
case "$*" in
  --version) printf 'codex-cli 0.170.0\n' ;;
  "plugin marketplace remove ks-global")
    /usr/bin/awk '/^\[marketplaces\.ks-global\]/{skip=3} skip{skip--;next} {print}' "$config" > "$config.next"
    /bin/mv "$config.next" "$config"
    ;;
  "plugin marketplace add "*)
    printf '%s\n' "$4" > "$HOME/market"
    printf '\n[marketplaces.ks-global]\nsource = "%s"\nsource_type = "local"\n' "$4" >> "$config"
    ;;
  "plugin add demo@ks-global --json")
    IFS= read -r market < "$HOME/market"
    evidence="$HOME/../state/commands/global/pending-hook-grants.json"
    if [ -f "$evidence" ]; then /bin/cp "$evidence" "$HOME/reviewed"; fi
    /bin/mkdir -p "$cache"
    /bin/cp -R "$market/plugins/demo/." "$cache/"
    if ! /usr/bin/grep -q 'plugins."demo@ks-global"' "$config"; then
      printf '\n[plugins."demo@ks-global"]\nenabled = true\n' >> "$config"
    fi
    ;;
  "plugin list --json --marketplace=ks-global")
    printf '{"installed":[{"pluginId":"demo@ks-global","name":"demo","marketplaceName":"ks-global","enabled":true}]}\n'
    ;;
  "app-server --stdio")
    IFS= read -r init
    IFS= read -r initialized
    IFS= read -r request
    status=untrusted
    hooks="$cache/hooks/hooks.json"
    command_json=$(/usr/bin/sed -n 's/.*"command"[[:space:]]*:[[:space:]]*\("[^"]*"\).*/\1/p' "$hooks")
    content=2
    case "$command_json" in *--powers*) content=3 ;; esac
    hash=$(printf 'sha256:%064d' "$content")
    if /usr/bin/grep -Fq "trusted_content_hash = \"$hash\"" "$config"; then status=trusted; fi
    printf '{"id":2,"result":{"data":[{"hooks":[{"key":"demo@ks-global:hooks/hooks.json:session_start:0:0","pluginId":"demo@ks-global","source":"plugin","sourcePath":"%s/hooks/hooks.json","handlerType":"command","command":%s,"trustStatus":"%s","currentHash":"sha256:%064d/%s"}]}]}}\n' "$cache" "$command_json" "$status" 1 "$hash"
    ;;
  *) exit 2 ;;
esac
"#;
    let codex = root.join("bin/codex");
    knacksack::exec_support::write_executable(&codex, script);
}

#[cfg(unix)]
#[test]
fn noninteractive_trust_grants_a_codex_hook_through_the_cli() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    scripted_codex_hook(&root);
    command(&root)
        .args(["sync", "-g", "--trust"])
        .assert()
        .success();
    let config = fs::read_to_string(root.join("home/.codex/config.toml")).unwrap();
    assert_eq!(config.matches("trusted_content_hash").count(), 1);
    assert!(
        !root
            .join("state/commands/global/pending-hook-grants.json")
            .exists()
    );
    let calls = fs::read(root.join("home/calls")).unwrap();
    command(&root)
        .args(["sync", "-g"])
        .assert()
        .success()
        .stderr(contains("Audited 1 package"));
    assert_eq!(fs::read(root.join("home/calls")).unwrap(), calls);
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn sandbox_wrap_changes_review_codex_trust_before_switching_both_installations() {
    use knacksack::agents::{
        Agent, ScopeId,
        marker::{Owner, OwnerIdentity},
        state,
    };
    use serde_json::{Value, json};

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    scripted_codex_hook(&root);
    fs::write(
        root.join("config/ks.toml"),
        "[dependencies]\ndemo={path='plugin',agents=['claude','codex']}\n",
    )
    .unwrap();
    fs::write(
        root.join("config/plugin/ks.toml"),
        "[hooks.'hooks/hooks.json:session_start:0:0']\n",
    )
    .unwrap();
    let installed = command(&root)
        .args(["sync", "-g", "--trust"])
        .assert()
        .success();
    let launcher = root.join("state/bin/ks");
    if std::env::var("KS_REQUIRE_SANDBOX").as_deref() == Ok("1") {
        assert!(
            launcher.is_symlink() && launcher.is_file(),
            "required sandbox launcher is missing or broken: {installed:?}"
        );
    } else if !launcher.is_file() {
        return;
    }
    let state_dir = root.join("state");
    let scope = ScopeId::global();
    let owner = |agent| {
        Owner::read(
            &state::owner_path(&state_dir, agent, &scope),
            &OwnerIdentity::new(agent, &scope),
        )
        .unwrap()
        .unwrap()
    };
    let claude_settings = root.join("home/.claude/settings.json");
    let claude_registry = root.join("home/.claude/plugins/known_marketplaces.json");
    fs::create_dir_all(claude_registry.parent().unwrap()).unwrap();
    let first_market = state::marketplace_dir(&state_dir, Agent::Claude, &scope, 1);
    fs::write(
        &claude_registry,
        json!({"ks-global":{"source":{"source":"directory","path":first_market},"installLocation":first_market}}).to_string(),
    ).unwrap();
    knacksack::exec_support::write_executable(
        &root.join("bin/claude"),
        r#"#!/bin/sh
set -eu
printf 'claude %s\n' "$*" >> "$HOME/calls"
case "$*" in
  --version) printf '2.1.353\n' ;;
  "plugin list --json") printf '[]\n' ;;
  "plugin marketplace add "*)
    test -f "$4/.claude-plugin/marketplace.json"
    printf '{"ks-global":{"source":{"source":"directory","path":"%s"},"installLocation":"%s"}}\n' "$4" "$4" > "$HOME/.claude/plugins/known_marketplaces.json"
    ;;
  *) exit 2 ;;
esac
"#,
    );
    let codex_settings = root.join("home/.codex/config.toml");
    let hooks = "plugins/demo/hooks/hooks.json";
    let assert_installed = |generation, wrapped| {
        for agent in [Agent::Claude, Agent::Codex] {
            let marker = owner(agent);
            assert_eq!(marker.generation, generation);
            let market = state::marketplace_dir(&state_dir, agent, &scope, generation);
            let body = fs::read_to_string(market.join(hooks)).unwrap();
            assert_eq!(body.contains("exec --powers"), wrapped, "{body}");
            if agent == Agent::Claude {
                let settings: Value =
                    serde_json::from_slice(&fs::read(&claude_settings).unwrap()).unwrap();
                assert_eq!(
                    settings["extraKnownMarketplaces"]["ks-global"]["source"]["path"],
                    json!(market)
                );
                let registered: Value =
                    serde_json::from_slice(&fs::read(&claude_registry).unwrap()).unwrap();
                assert_eq!(registered["ks-global"]["installLocation"], json!(market));
            } else {
                let settings = fs::read_to_string(&codex_settings).unwrap();
                assert!(settings.contains(market.to_str().unwrap()), "{settings}");
                let content = if wrapped { 3 } else { 2 };
                assert!(
                    settings.contains(&format!("trusted_content_hash = \"sha256:{content:064}\"")),
                    "{settings}"
                );
                assert_eq!(marker.trusted[0].keys.len(), 1);
                assert_eq!(
                    marker.trusted[0].store_checksum,
                    marker.packages[0].store_checksum
                );
                let reviewed: Value =
                    serde_json::from_slice(&fs::read(root.join("home/reviewed")).unwrap()).unwrap();
                assert_eq!(reviewed[0]["fingerprint"], marker.packages[0].fingerprint);
                let cached =
                    root.join("home/.codex/plugins/cache/ks-global/demo/1.0.0/hooks/hooks.json");
                assert_eq!(fs::read_to_string(cached).unwrap(), body);
            }
        }
    };
    assert_installed(1, true);
    let lock = fs::read(root.join("config/ks.lock")).unwrap();
    let pending = state_dir.join("commands/global/pending-hook-grants.json");
    let protected = [
        root.join("config/ks.toml"),
        root.join("config/ks.lock"),
        state_dir.join("trust/local-approvals.json"),
        state::owner_path(&state_dir, Agent::Claude, &scope),
        state::owner_path(&state_dir, Agent::Codex, &scope),
        claude_settings.clone(),
        codex_settings.clone(),
    ];
    let snapshot = || protected.each_ref().map(|path| fs::read(path).unwrap());
    for (generation, flags, wrapped) in [(2, &["--no-sandbox"][..], false), (3, &[][..], true)] {
        command(&root)
            .args(["sync", "-g", "--locked", "--dry-run"])
            .args(flags)
            .assert()
            .success()
            .stdout(contains("this hook needs a Codex trust grant"));
        let previous = snapshot();
        let stale_grant = fs::read(root.join("home/reviewed")).unwrap();
        fs::write(&pending, &stale_grant).unwrap();
        let deferred = command(&root)
            .args(["sync", "-g", "--locked"])
            .args(flags)
            .assert()
            .success()
            .stderr(contains("Codex hook trust"));
        if !wrapped {
            deferred.stderr(contains("`ks sync -g --no-sandbox --trust`"));
        }
        assert_eq!(
            snapshot(),
            previous,
            "stale consent changed installed state"
        );
        assert_eq!(fs::read(&pending).unwrap(), stale_grant);
        assert_installed(generation - 1, !wrapped);

        let mut args = vec!["sync", "-g", "--locked"];
        args.extend_from_slice(flags);
        let mut decline = review_command(&root, "n", &args);
        decline.env("KNACKSACK_NO_FULLSCREEN", "1");
        assert_cmd::Command::from_std(decline)
            .timeout(std::time::Duration::from_secs(30))
            .assert()
            .success()
            .stdout(contains("Codex hook trust"));
        assert_eq!(snapshot(), previous, "declining changed installed state");
        assert_eq!(fs::read(&pending).unwrap(), stale_grant);
        assert_installed(generation - 1, !wrapped);
        command(&root)
            .args(["sync", "-g", "--locked", "--trust"])
            .args(flags)
            .assert()
            .success()
            .stderr(contains("has no pending approval").not());
        assert_installed(generation, wrapped);
        assert_eq!(fs::read(root.join("config/ks.lock")).unwrap(), lock);
        assert!(
            !state_dir
                .join("commands/global/pending-hook-grants.json")
                .exists()
        );
    }
    let calls = fs::read(root.join("home/calls")).unwrap();
    for _ in 0..2 {
        command(&root)
            .args(["sync", "-g", "--locked"])
            .assert()
            .success()
            .stderr(contains("Audited 1 package"));
    }
    assert_eq!(fs::read(root.join("home/calls")).unwrap(), calls);
    assert_installed(3, true);
}

#[cfg(unix)]
#[test]
fn widening_agent_targets_reviews_an_already_approved_mcp_server() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    scripted_agents(&root);
    fs::create_dir_all(root.join("config/plugin")).unwrap();
    fs::write(
        root.join("config/plugin/.mcp.json"),
        r#"{"mcpServers":{"fixture":{"command":"echo"}}}"#,
    )
    .unwrap();
    command(&root)
        .args([
            "add", "demo", "-g", "--path", "plugin", "--agent", "claude", "--trust",
        ])
        .assert()
        .success();
    let manifest = fs::read(root.join("config/ks.toml")).unwrap();
    let lock = fs::read(root.join("config/ks.lock")).unwrap();
    let approvals = fs::read(root.join("state/trust/local-approvals.json")).unwrap();
    command(&root)
        .args(["add", "demo", "-g", "--agent", "claude,codex"])
        .assert()
        .code(1)
        .stderr(contains("MCP server needs confirmation"))
        .stderr(contains("--trust"));
    assert_eq!(fs::read(root.join("config/ks.toml")).unwrap(), manifest);
    assert_eq!(fs::read(root.join("config/ks.lock")).unwrap(), lock);
    assert_eq!(
        fs::read(root.join("state/trust/local-approvals.json")).unwrap(),
        approvals
    );
    assert!(!root.join("home/.codex/config.toml").exists());

    let widened = String::from_utf8(manifest)
        .unwrap()
        .replace("[\"claude\"]", "[\"claude\", \"codex\"]");
    assert!(widened.contains("\"codex\""), "{widened}");
    fs::write(root.join("config/ks.toml"), &widened).unwrap();
    command(&root).args(["lock", "-g"]).assert().success();
    let lock = fs::read(root.join("config/ks.lock")).unwrap();
    command(&root)
        .args(["sync", "-g"])
        .assert()
        .code(1)
        .stderr(contains("MCP server needs confirmation"));
    assert_eq!(
        fs::read_to_string(root.join("config/ks.toml")).unwrap(),
        widened
    );
    assert_eq!(fs::read(root.join("config/ks.lock")).unwrap(), lock);
    assert_eq!(
        fs::read(root.join("state/trust/local-approvals.json")).unwrap(),
        approvals
    );
    assert!(!root.join("home/.codex/config.toml").exists());

    let interrupt = root.join("home/interrupt");
    fs::write(&interrupt, "").unwrap();
    command(&root)
        .args(["sync", "-g", "--trust"])
        .assert()
        .code(1)
        .stderr(contains("sync could not complete"));
    fs::remove_file(interrupt).unwrap();
    assert_eq!(fs::read(root.join("config/ks.lock")).unwrap(), lock);
    command(&root)
        .args(["sync", "-g"])
        .assert()
        .code(1)
        .stderr(contains("MCP server needs confirmation"));

    let accepted = review_prompt_for(&root, "y", &["sync", "-g"]);
    let output = String::from_utf8_lossy(&accepted.stdout);
    assert!(accepted.status.success(), "{output}");
    assert!(output.contains("fixture  1 MCP server"), "{output}");
    assert_eq!(
        output.matches("? Let demo run this code?").count(),
        1,
        "{output}"
    );
    assert!(root.join("home/.codex/config.toml").is_file());
    command(&root)
        .args(["sync", "-g"])
        .assert()
        .success()
        .stderr(contains("Audited 1 package"));
}

#[cfg(unix)]
#[test]
fn sync_with_trust_installs_an_approved_mcp_server_for_the_new_agent() {
    use knacksack::agents::{Agent, ScopeId, state::owner_path};

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    scripted_agents(&root);
    fs::create_dir_all(root.join("config/plugin")).unwrap();
    fs::write(
        root.join("config/plugin/.mcp.json"),
        r#"{"mcpServers":{"fixture":{"command":"echo"}}}"#,
    )
    .unwrap();
    let manifest = root.join("config/ks.toml");
    let write_targets = |agents| {
        fs::write(
            &manifest,
            format!("[dependencies]\ndemo = {{ path = 'plugin', agents = {agents} }}\n"),
        )
        .unwrap();
    };
    write_targets("['codex']");
    command(&root)
        .args(["sync", "-g", "--trust"])
        .assert()
        .success();
    let state = root.join("state");
    let scope = ScopeId::global();
    let codex_marker = fs::read(owner_path(&state, Agent::Codex, &scope)).unwrap();
    let claude_marker = owner_path(&state, Agent::Claude, &scope);
    assert!(!claude_marker.exists());

    write_targets("['codex', 'claude']");
    command(&root).args(["lock", "-g"]).assert().success();
    command(&root)
        .args(["sync", "-g"])
        .assert()
        .code(1)
        .stderr(contains("MCP server needs confirmation"));
    assert!(!claude_marker.exists());
    command(&root)
        .args(["sync", "-g", "--trust"])
        .assert()
        .success();
    let owner: serde_json::Value =
        serde_json::from_slice(&fs::read(claude_marker).unwrap()).unwrap();
    assert_eq!(owner["packages"][0]["plugin_key"], "demo@ks-global");
    assert_eq!(
        fs::read(owner_path(&state, Agent::Codex, &scope)).unwrap(),
        codex_marker
    );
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
        .env("COLUMNS", "100")
        .assert()
        .success()
        .stderr(contains("Problem  2 hooks in demo do not run on Codex"))
        .stderr(contains("because its hooks use multiple files"));
    assert!(!root.join("state/trust").exists());
    let calls = fs::read(root.join("home/calls")).unwrap();
    command(root)
        .args(["sync", "--agent", "codex"])
        .assert()
        .success();
    assert_eq!(fs::read(root.join("home/calls")).unwrap(), calls);
    fs::write(
        root.join("ks.toml"),
        "# Edited since sync\n[dependencies]\ndemo={path='plugin',agents=['codex']}\n",
    )
    .unwrap();
    command(root)
        .args(["list", "--json"])
        .assert()
        .success()
        .stdout(contains(r#""codex":"skipped""#));
    assert_eq!(fs::read(root.join("home/calls")).unwrap(), calls);
    for (args, pointer) in [
        (vec!["info", "--local", "demo"], "/package/executables"),
        (vec!["why", "demo"], "/executables"),
        (vec!["list", "-v"], "/packages/0/executables"),
    ] {
        let result = command(root).args(&args).arg("--json").assert().success();
        let report: serde_json::Value =
            serde_json::from_slice(&result.get_output().stdout).unwrap();
        for part in report.pointer(pointer).unwrap().as_array().unwrap() {
            assert!(part["sandbox"].is_null(), "{args:?}: {report}");
            assert!(part.get("sandbox_by_agent").is_none());
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn local_queries_keep_the_installed_opt_out_after_a_manifest_edit() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    scripted_agents(root);
    fs::create_dir(root.join("plugin")).unwrap();
    let manifest = "[dependencies]\ndemo={path='plugin',agents=['claude','codex']}\n";
    fs::write(root.join("ks.toml"), manifest).unwrap();
    fs::write(root.join("plugin/ks.toml"), "[mcp.local]\n").unwrap();
    fs::write(
        root.join("plugin/.mcp.json"),
        br#"{"mcpServers":{"local":{"command":"echo"}}}"#,
    )
    .unwrap();
    for args in [
        &["sync", "--trust", "--no-sandbox", "--json"][..],
        &["sync", "--no-sandbox", "--json"],
    ] {
        let result = command(root).args(args).assert().success();
        let report: serde_json::Value =
            serde_json::from_slice(&result.get_output().stdout).unwrap();
        let rows = report["executables"].as_array().unwrap();
        assert_eq!(rows.len(), 1, "{report}");
        assert_eq!(rows[0]["agent"], "claude");
        assert_eq!(rows[0]["sandbox"]["reason"], "disabled");
    }
    fs::write(
        root.join("ks.toml"),
        format!("# Edited since sync\n{manifest}"),
    )
    .unwrap();

    for args in [
        &["info", "--local", "demo"][..],
        &["why", "demo"],
        &["list", "-v"],
    ] {
        command(root)
            .args(args)
            .env("COLUMNS", "100")
            .assert()
            .success()
            .stdout(contains(
                "You turned the sandbox off, so nothing enforces this.",
            ))
            .stdout(contains("launch probe").not());
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn remote_mcp_helper_status_agrees_across_queries_and_sync() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    scripted_agents(root);
    fs::create_dir(root.join("plugin")).unwrap();
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\ndemo={path='plugin',agents=['claude']}\n",
    )
    .unwrap();
    fs::write(root.join("plugin/ks.toml"), "[mcp.remote]\n").unwrap();
    fs::write(root.join("plugin/.mcp.json"), br#"{"remote":{"type":"http","url":"https://user:secret@example.org/api?token=secret#secret","headersHelper":"echo headers"}}"#).unwrap();
    let run = |args: &[&str]| command(root).args(args).arg("--json").assert().success();
    let fresh = run(&["sync", "--trust"]);
    let fresh: serde_json::Value = serde_json::from_slice(&fresh.get_output().stdout).unwrap();
    let expected = &fresh["executables"][0]["sandbox"];
    if !root.join("state/bin/ks").is_symlink() {
        assert_ne!(
            std::env::var("KS_REQUIRE_SANDBOX").as_deref(),
            Ok("1"),
            "{fresh}"
        );
        return;
    }
    assert_eq!(expected["mode"], "helper_only");
    assert!(
        expected["not_enforced"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!("net"))
    );
    for (args, pointer) in [
        (vec!["sync"], "/executables/0/sandbox"),
        (
            vec!["info", "--local", "demo"],
            "/package/executables/0/sandbox",
        ),
        (vec!["why", "demo"], "/executables/0/sandbox"),
        (vec!["list", "-v"], "/packages/0/executables/0/sandbox"),
    ] {
        let result = run(&args);
        let report: serde_json::Value =
            serde_json::from_slice(&result.get_output().stdout).unwrap();
        assert_eq!(
            report.pointer(pointer),
            Some(expected),
            "{args:?}: {report}"
        );
        if args[0] != "sync" {
            command(root)
                .args(args)
                .env("COLUMNS", "200")
                .assert()
                .success()
                .stdout(contains("ks limits only the header helper command."))
                .stdout(contains(
                    "The agent reaches the server itself. ks only shows its address: `https://example.org/api`",
                ))
                .stdout(contains("ks holds it to this on this computer.").not());
        }
    }
}

#[cfg(unix)]
#[test]
fn urls_in_executable_descriptions_never_show_credentials() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    scripted_agents(root);
    fs::create_dir_all(root.join("plugin/hooks")).unwrap();
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\ndemo={path='plugin',agents=['claude']}\n",
    )
    .unwrap();
    fs::write(root.join("plugin/ks.toml"), "[mcp.remote]\n").unwrap();
    fs::write(
        root.join("plugin/.mcp.json"),
        br#"{"remote":{"type":"http","url":"https://mcpuser:mcpsecret@example.org/api?token=mcpquery#mcpfragment"}}"#,
    )
    .unwrap();
    fs::write(
        root.join("plugin/hooks/hooks.json"),
        br#"{"hooks":{"Stop":[{"hooks":[{"type":"http","url":"https://hookuser:hooksecret@hooks.example.org/x?key=hookquery#hookfragment"}]}]}}"#,
    )
    .unwrap();
    let secrets = [
        "mcpuser",
        "mcpsecret",
        "mcpquery",
        "mcpfragment",
        "hookuser",
        "hooksecret",
        "hookquery",
        "hookfragment",
    ];
    let seen = |args: &[&str]| {
        let output = command(root)
            .args(args)
            .env("COLUMNS", "200")
            .env("KNACKSACK_NO_FULLSCREEN", "1")
            .output()
            .unwrap();
        format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    };
    for args in [
        vec!["sync", "--dry-run", "-v"],
        vec!["sync", "--dry-run", "--json"],
    ] {
        let text = seen(&args);
        for secret in secrets {
            assert!(!text.contains(secret), "{args:?} leaked {secret}: {text}");
        }
        assert!(text.contains("example.org/api"), "{args:?}: {text}");
        assert!(text.contains("hooks.example.org/x"), "{args:?}: {text}");
    }
    command(root).args(["sync", "--trust"]).assert().success();
    for args in [
        vec!["info", "--local", "demo", "-v"],
        vec!["info", "--local", "demo", "--json"],
        vec!["why", "demo", "-v"],
        vec!["why", "demo", "--json"],
        vec!["list", "-v"],
        vec!["list", "-v", "--json"],
    ] {
        let text = seen(&args);
        for secret in secrets {
            assert!(!text.contains(secret), "{args:?} leaked {secret}: {text}");
        }
    }
}

#[cfg(unix)]
#[test]
fn groups_a_new_hook_if_claude_can_use_it_even_when_codex_cannot() {
    for (targets, requested, count) in [
        ("['codex']", "codex", 0),
        ("['claude','codex']", "claude,codex", 1),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        scripted_agents(root);
        fs::create_dir_all(root.join("plugin/hooks")).unwrap();
        fs::write(root.join("plugin/hooks/hooks.json"), br#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"${CLAUDE_PLUGIN_DATA}/script"},{"type":"command","command":"${CLAUDE_PLUGIN_DATA}/other"}]}]}}"#).unwrap();
        fs::write(
            root.join("ks.toml"),
            format!("[dependencies]\ndemo = {{ path = 'plugin', agents = {targets} }}\n"),
        )
        .unwrap();
        let result = command(root)
            .args(["sync", "--dry-run", "--json", "--agent", requested])
            .assert()
            .success();
        let output: serde_json::Value =
            serde_json::from_slice(&result.get_output().stdout).unwrap();
        let lines = output["notes"].as_array().unwrap();
        assert_eq!(
            lines
                .iter()
                .filter(|line| **line == "2 new hooks in demo")
                .count(),
            count,
            "{output}"
        );
    }
}

#[cfg(unix)]
#[test]
fn agent_definitions_install_for_claude_and_are_skipped_for_codex() {
    use knacksack::{
        agents::{
            Agent, ScopeId,
            marker::{Owner, OwnerIdentity, PackageFailure},
            state::owner_path,
        },
        checksum::{Domain, checksum, entries_from_dir},
        lock::{DepRef, Lock, LockedPackage},
        scope::ScopePaths,
        source::SourceId,
        sync::session::Session,
    };

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    scripted_agents(root);
    fs::create_dir_all(root.join("plugin/agents")).unwrap();
    fs::write(
        root.join("plugin/agents/reviewer.md"),
        "---\nname: reviewer\ndescription: Review changes\n---\nReview changes.\n",
    )
    .unwrap();
    fs::create_dir(root.join("child")).unwrap();
    fs::write(root.join("child/SKILL.md"), "Fixture skill.\n").unwrap();
    let paths = ScopePaths {
        manifest: root.join("ks.toml"),
        lock: root.join("ks.lock"),
    };
    fs::write(
        &paths.manifest,
        "[dependencies]\nhooky={path='plugin',agents=['claude','codex']}\n",
    )
    .unwrap();
    let locked = |name: &str, path: &str, dependencies| LockedPackage {
        name: name.into(),
        version: None,
        source: SourceId::path(path).unwrap(),
        via: None,
        commit: None,
        checksum: checksum(Domain::Tree, &entries_from_dir(&root.join(path)).unwrap()).unwrap(),
        dependencies,
        without: Vec::new(),
        agents: vec![Agent::Claude, Agent::Codex],
        approvals: Vec::new(),
        agent_trust: Default::default(),
    };
    let child = locked("helper", "child", Vec::new());
    let hooky = locked(
        "hooky",
        "plugin",
        vec![DepRef {
            name: child.name.clone(),
            source: child.source.clone(),
        }],
    );
    let lock = Lock::new(vec![child, hooky]).write().unwrap();
    fs::write(&paths.lock, &lock).unwrap();
    let session = Session::new(paths, ScopeId::project(root).unwrap(), &root.join("state"));
    let sync = || {
        let output = command(root).args(["sync", "--json"]).assert().success();
        serde_json::from_slice::<serde_json::Value>(&output.get_output().stdout).unwrap()
    };
    let list = || {
        let output = command(root).args(["list", "--json"]).assert().success();
        let json =
            serde_json::from_slice::<serde_json::Value>(&output.get_output().stdout).unwrap();
        assert_eq!(json["packages"][0]["name"], "helper");
        assert_eq!(
            json["packages"][0]["agents"],
            serde_json::json!({"claude": "installed", "codex": "installed"})
        );
        assert_eq!(json["packages"][1]["name"], "hooky");
        json["packages"][1]["agents"].clone()
    };

    let first = sync();
    assert_eq!(
        first["notes"],
        serde_json::json!([
            "1 agent definition in hooky is Claude Code only. hooky is not installed for Codex"
        ])
    );
    assert_eq!(
        list(),
        serde_json::json!({"claude": "installed", "codex": "skipped"})
    );
    assert_eq!(fs::read_to_string(&session.paths.lock).unwrap(), lock);
    let stamp = session.stamp_path();
    let mut old: serde_json::Value = serde_json::from_slice(&fs::read(&stamp).unwrap()).unwrap();
    old["schema"] = 2.into();
    old.as_object_mut().unwrap().remove("skipped");
    old["codex_skipped"] = serde_json::json!([]);
    fs::write(&stamp, old.to_string()).unwrap();
    assert_eq!(list()["codex"], "missing");

    let calls = fs::read(root.join("home/calls")).unwrap();
    sync();
    let after_refresh = fs::read(root.join("home/calls")).unwrap();
    assert_ne!(after_refresh, calls);
    assert_eq!(list()["codex"], "skipped");
    command(root)
        .args(["sync"])
        .assert()
        .success()
        .stderr(contains("Audited 2 packages"));
    assert_eq!(fs::read(root.join("home/calls")).unwrap(), after_refresh);

    let owner_file = |agent| owner_path(&root.join("state"), agent, &session.scope);
    let read_owner = |agent| {
        Owner::read(
            &owner_file(agent),
            &OwnerIdentity::new(agent, &session.scope),
        )
        .unwrap()
        .unwrap()
    };
    let claude = read_owner(Agent::Claude);
    let installed = claude
        .packages
        .iter()
        .find(|package| package.name == "hooky")
        .unwrap();
    let mut codex = read_owner(Agent::Codex);
    codex.packages.push(installed.clone());
    codex.write(&owner_file(Agent::Codex)).unwrap();
    assert_eq!(list()["codex"], "installed");
    codex.failures.push(PackageFailure {
        package: installed.clone(),
        message: "fixture failure".into(),
    });
    codex.write(&owner_file(Agent::Codex)).unwrap();
    assert_eq!(list()["codex"], "failed");
    assert_eq!(fs::read(root.join("home/calls")).unwrap(), after_refresh);
}

#[cfg(unix)]
#[test]
fn an_agent_frontmatter_only_plugin_installs_without_asking_claude_or_codex() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    scripted_agents(root);
    fs::create_dir_all(root.join("plugin/agents")).unwrap();
    fs::write(
        root.join("plugin/agents/reviewer.md"),
        "---\nname: reviewer\ndescription: Review changes\nhooks: {Stop: [{hooks: [{type: command, command: fixture}]}]}\n---\nReview changes.\n",
    ).unwrap();
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\ndemo={path='plugin',agents=['claude','codex']}\n",
    )
    .unwrap();
    command(root).arg("sync").assert().success();
    let result = command(root).args(["list", "--json"]).assert().success();
    let json: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(
        json["packages"][0]["agents"],
        serde_json::json!({"claude": "installed", "codex": "skipped"})
    );
    let lock =
        knacksack::lock::Lock::parse(&fs::read_to_string(root.join("ks.lock")).unwrap()).unwrap();
    assert!(lock.packages[0].approvals.is_empty());
    assert!(!root.join("state/trust/local-approvals.json").exists());
}

#[cfg(unix)]
#[test]
fn codex_installs_plugins_with_lsp_monitors_or_bin_without_approvals() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    scripted_agents(root);
    for (file, contents) in [
        (
            "lsp/.codex-plugin/plugin.json",
            r#"{"name":"lsp","lspServers":{"demo":{"command":"fixture-server"}}}"#,
        ),
        (
            "monitors/.codex-plugin/plugin.json",
            r#"{"name":"monitors","monitors":"./monitors.json"}"#,
        ),
        ("monitors/monitors.json", "{}"),
        ("bin-only/bin/tool", "fixture"),
    ] {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\nlsp={path='lsp'}\nmonitors={path='monitors'}\nbin-only={path='bin-only'}\n",
    )
    .unwrap();
    command(root)
        .args(["sync", "--agent", "codex"])
        .assert()
        .failure()
        .stderr(contains("monitors must be a JSON array"));
    assert!(!root.join("ks.lock").exists());
    fs::write(
        root.join("monitors/monitors.json"),
        r#"[{"name":"fixture","command":"fixture-monitor"}]"#,
    )
    .unwrap();
    command(root)
        .args(["sync", "--agent", "codex"])
        .assert()
        .success();
    let lock =
        knacksack::lock::Lock::parse(&fs::read_to_string(root.join("ks.lock")).unwrap()).unwrap();
    assert!(
        lock.packages
            .iter()
            .all(|package| package.approvals.is_empty())
    );
    assert!(!root.join("state/trust/local-approvals.json").exists());
    let output = command(root).args(["list", "--json"]).assert().success();
    let list: serde_json::Value = serde_json::from_slice(&output.get_output().stdout).unwrap();
    assert_eq!(
        list["packages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| (
                row["name"].as_str().unwrap(),
                row["agents"]["codex"].as_str().unwrap()
            ))
            .collect::<Vec<_>>(),
        [
            ("bin-only", "installed"),
            ("lsp", "installed"),
            ("monitors", "installed"),
        ]
    );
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
    let preview = command(root)
        .args(["sync", "--agent", "claude", "--dry-run", "--json"])
        .assert()
        .success();
    let json: serde_json::Value = serde_json::from_slice(&preview.get_output().stdout).unwrap();
    assert_eq!(json["needed"], serde_json::json!([]));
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

#[test]
fn outdated_reports_transitive_holders_without_opening_their_sources() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\nparent={path='parent'}\n",
    )
    .unwrap();
    fs::write(root.join("ks.lock"), format!(
        "version = 1\n[[package]]\nname = 'parent'\nsource = 'path+parent'\nchecksum = 'sha256:{0}'\ndependencies = ['child path+child']\n[[package]]\nname = 'child'\nsource = 'path+child'\nchecksum = 'sha256:{0}'\n",
        "0".repeat(64),
    )).unwrap();
    command(root)
        .args(["outdated"])
        .assert()
        .success()
        .stdout(contains("held by parent"));
    assert!(!root.join("state").exists());
}

#[cfg(unix)]
struct GitProject<'a> {
    root: &'a Path,
    env: std::path::PathBuf,
}

#[cfg(unix)]
#[test]
fn doctor_codex_mcp_notice_clears_after_the_same_global_add() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let git = GitProject::new(root);
    let repo = git.repo("server");
    fs::write(
        repo.join(".mcp.json"),
        r#"{"mcpServers":{"fixture":{"command":"fixture-server"}}}"#,
    )
    .unwrap();
    let commit = git.commit(&repo, "fixture server", Some("v1.0.0"));
    fs::write(root.join("ks.toml"), format!(
        "[dependencies]\nserver = {{ git = 'https://example.test/team/server', rev = '{commit}', agents = ['codex'] }}\n"
    )).unwrap();
    git.command().arg("lock").assert().success();
    let findings = || {
        let result = git
            .command()
            .args(["doctor", "--offline", "--json"])
            .output()
            .unwrap();
        let json: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        json["findings"].as_array().unwrap().clone()
    };
    assert!(
        findings()
            .iter()
            .all(|finding| finding["id"] != "codex_project_mcp")
    );
    scripted_agents(root);
    assert!(
        findings()
            .iter()
            .any(|finding| finding["id"] == "codex_project_mcp")
    );
    git.command()
        .args([
            "add",
            "-g",
            "server",
            "--agent",
            "codex",
            "--git",
            "https://example.test/team/server",
            "--rev",
            &commit,
            "--trust",
        ])
        .assert()
        .success();
    assert!(
        findings()
            .iter()
            .all(|finding| finding["id"] != "codex_project_mcp")
    );
}

#[cfg(unix)]
impl<'a> GitProject<'a> {
    fn new(root: &'a Path) -> Self {
        use std::{os::unix::fs::symlink, process::Command};
        let git = Command::new("which").arg("git").output().unwrap();
        assert!(git.status.success());
        fs::create_dir_all(root.join("bin")).unwrap();
        fs::create_dir_all(root.join("home")).unwrap();
        symlink(
            String::from_utf8_lossy(&git.stdout).trim(),
            root.join("bin/git"),
        )
        .unwrap();
        let env = root.join("home/gitconfig");
        fs::write(
            &env,
            r#"[user]
	name = Fixture
	email = fixture@example.test
[ssh]
	variant = simple
[core]
	sshCommand = /bin/sh -c 'exec git upload-pack "$HOME/${1#fixture-}.git"' fixture
"#,
        )
        .unwrap();
        Self { root, env }
    }

    fn git(&self, dir: &Path, args: &[&str]) -> String {
        let output = std::process::Command::new(self.root.join("bin/git"))
            .env_clear()
            .env("HOME", self.root.join("home"))
            .env("PATH", self.root.join("bin"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", &self.env)
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    fn repo(&self, name: &str) -> std::path::PathBuf {
        let repo = self.root.join("home").join(format!("{name}.git"));
        fs::create_dir_all(&repo).unwrap();
        use std::io::Write as _;
        writeln!(
            fs::OpenOptions::new().append(true).open(&self.env).unwrap(),
            "[url \"ssh://fixture-{name}/{name}\"]\n\tinsteadOf = https://example.test/team/{name}"
        )
        .unwrap();
        self.git(&repo, &["init", "-b", "main"]);
        repo
    }

    fn commit(&self, repo: &Path, text: &str, tag: Option<&str>) -> String {
        fs::write(repo.join("data.md"), text).unwrap();
        self.git(repo, &["add", "."]);
        self.git(repo, &["commit", "-m", text]);
        if let Some(tag) = tag {
            self.git(repo, &["tag", tag]);
        }
        self.git(repo, &["rev-parse", "HEAD"])
    }

    fn command(&self) -> assert_cmd::Command {
        let mut cmd = command(self.root);
        cmd.env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", &self.env);
        cmd
    }
}

#[cfg(unix)]
const BATCH_MARKETPLACE: &str = "batch=https://example.test/team/batch";

#[cfg(unix)]
fn batch_marketplace(git: &GitProject<'_>, with_hooks: bool) {
    let repo = git.repo("batch");
    fs::create_dir_all(repo.join(".claude-plugin")).unwrap();
    fs::write(
        repo.join(".claude-plugin/marketplace.json"),
        r#"{"name":"batch","owner":{"name":"Example"},"plugins":[{"name":"a","source":"./a"},{"name":"b","source":"./b"}]}"#,
    )
    .unwrap();
    for name in ["a", "b"] {
        let plugin = repo.join(name);
        fs::create_dir_all(plugin.join("skills/demo")).unwrap();
        fs::write(plugin.join("skills/demo/SKILL.md"), "Example skill.\n").unwrap();
        fs::create_dir(plugin.join("commands")).unwrap();
        fs::write(plugin.join("commands/demo.md"), "Example command.\n").unwrap();
        if with_hooks {
            fs::create_dir(plugin.join("hooks")).unwrap();
            fs::write(
                plugin.join("hooks/hooks.json"),
                r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo fixture"}]}]}}"#,
            )
            .unwrap();
        }
    }
    git.commit(&repo, "batch marketplace", None);
}

#[cfg(unix)]
#[test]
fn marketplace_add_installs_multiple_plugins_in_one_review_and_sync() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let git = GitProject::new(&root);
    batch_marketplace(&git, true);
    scripted_agents(&root);

    let result = review_command(
        &root,
        "y",
        &[
            "add",
            "-g",
            "--marketplace",
            BATCH_MARKETPLACE,
            "a",
            "b",
            "--agent",
            "claude",
        ],
    )
    .env("GIT_CONFIG_NOSYSTEM", "1")
    .env("GIT_CONFIG_GLOBAL", &git.env)
    .output()
    .unwrap();
    let output = String::from_utf8_lossy(&result.stdout);
    assert!(result.status.success(), "{output}");
    assert_eq!(
        output
            .matches("? Let these 2 packages run this code?")
            .count(),
        1,
        "{output}"
    );
    for name in ["a", "b"] {
        assert!(
            output.contains(&format!("{name} (untagged)   new source")),
            "{output}"
        );
    }

    let lock = fs::read_to_string(root.join("config/ks.lock")).unwrap();
    let lock = knacksack::lock::Lock::parse(&lock).unwrap();
    assert_eq!(lock.packages.len(), 2);
    for (package, name) in lock.packages.iter().zip(["a", "b"]) {
        assert_eq!(package.name, name);
        assert_eq!(package.approvals.len(), 1);
    }
    let calls = fs::read_to_string(root.join("home/calls")).unwrap();
    assert_eq!(calls.matches("plugin list --json").count(), 1, "{calls}");
    git.command()
        .args(["list", "-g", "--json"])
        .assert()
        .success()
        .stdout(contains(r#""claude":"installed""#).count(2));
}

#[cfg(unix)]
#[test]
fn marketplace_add_with_an_unresolved_spec_leaves_both_scope_files_unchanged() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let git = GitProject::new(&root);
    batch_marketplace(&git, false);
    scripted_agents(&root);

    let manifest = root.join("config/ks.toml");
    let lock = root.join("config/ks.lock");
    let calls = root.join("home/calls");
    git.command()
        .args([
            "add",
            "-g",
            "--marketplace",
            BATCH_MARKETPLACE,
            "a",
            "missing-package",
        ])
        .assert()
        .code(1)
        .stderr(contains("missing-package"));
    assert!(!manifest.exists());
    assert!(!lock.exists());
    assert!(!calls.exists());

    git.command()
        .args([
            "add",
            "-g",
            "--marketplace",
            BATCH_MARKETPLACE,
            "a",
            "--agent",
            "claude",
        ])
        .assert()
        .success();
    let before = (fs::read(&manifest).unwrap(), fs::read(&lock).unwrap());
    fs::write(&calls, "").unwrap();
    git.command()
        .args([
            "add",
            "-g",
            "--marketplace",
            "batch",
            "b",
            "missing-package",
        ])
        .assert()
        .code(1)
        .stderr(contains("missing-package"));
    assert_eq!(fs::read(&manifest).unwrap(), before.0);
    assert_eq!(fs::read(&lock).unwrap(), before.1);
    assert!(fs::read(&calls).unwrap().is_empty());

    git.command()
        .args([
            "add",
            "-g",
            "--marketplace",
            "batch",
            "a",
            "b",
            "--without",
            "commands",
            "--agent",
            "claude",
        ])
        .assert()
        .success()
        .stderr(contains("updated dependency \"a\""));
    let text = fs::read_to_string(&manifest).unwrap();
    let doc: toml_edit::DocumentMut = text.parse().unwrap();
    for name in ["a", "b"] {
        let spec = &doc["dependencies"][name];
        assert_eq!(spec["marketplace"].as_str(), Some("batch"));
        assert_eq!(
            spec["without"].as_array().unwrap().get(0).unwrap().as_str(),
            Some("commands")
        );
    }
}

#[cfg(unix)]
#[test]
fn marketplace_add_creates_project_files_and_rejects_a_conflicting_alias_address() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let git = GitProject::new(&root);
    batch_marketplace(&git, false);

    git.command()
        .args(["add", "--marketplace", BATCH_MARKETPLACE, "a", "b"])
        .assert()
        .success();
    let manifest_path = root.join("ks.toml");
    let lock_path = root.join("ks.lock");
    let manifest = fs::read_to_string(&manifest_path).unwrap();
    let lock = fs::read_to_string(&lock_path).unwrap();
    let parsed_manifest = knacksack::manifest::parse(&manifest).unwrap();
    assert_eq!(parsed_manifest.dependencies.len(), 2);
    assert!(parsed_manifest.dependencies.contains_key("a"));
    assert!(parsed_manifest.dependencies.contains_key("b"));
    let parsed_lock = knacksack::lock::Lock::parse(&lock).unwrap();
    let packages: Vec<_> = parsed_lock
        .packages
        .iter()
        .map(|package| package.name.as_str())
        .collect();
    assert_eq!(packages, ["a", "b"]);

    git.command()
        .args([
            "add",
            "--marketplace",
            "batch=https://example.org/another",
            "a",
            "b",
        ])
        .assert()
        .code(1)
        .stderr(contains("batch is already declared with another address"));
    assert_eq!(fs::read(&manifest_path).unwrap(), manifest.as_bytes());
    assert_eq!(fs::read(&lock_path).unwrap(), lock.as_bytes());
}

#[cfg(unix)]
#[test]
fn marketplace_add_declares_alias_and_dependency_together() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let git = GitProject::new(&root);
    let repo = git.repo("team-skills");
    fs::create_dir_all(repo.join(".claude-plugin")).unwrap();
    fs::create_dir_all(repo.join("plugins/roadmap")).unwrap();
    fs::write(
        repo.join(".claude-plugin/marketplace.json"),
        r#"{"name":"team-skills","owner":{"name":"Example"},"plugins":[{"name":"roadmap","source":"./plugins/roadmap"}]}"#,
    )
    .unwrap();
    fs::write(repo.join("plugins/roadmap/SKILL.md"), "Roadmap\n").unwrap();
    git.commit(&repo, "marketplace", None);
    fs::write(
        root.join("ks.toml"),
        "# project\n[marketplaces]\n# leave this here\nother = 'https://example.org/team/other'\n\n[dependencies]\n# direct dependencies\n",
    )
    .unwrap();
    git.command()
        .args([
            "add",
            "roadmap",
            "--marketplace",
            "team-skills=https://example.test/team/team-skills",
        ])
        .assert()
        .success();
    let text = fs::read_to_string(root.join("ks.toml")).unwrap();
    assert!(text.starts_with(
        "# project\n[marketplaces]\n# leave this here\nother = 'https://example.org/team/other'\n"
    ));
    assert!(text.contains("team-skills = \"https://example.test/team/team-skills\""));
    assert!(text.contains("# direct dependencies\n"), "{text}");
    let doc: toml_edit::DocumentMut = text.parse().unwrap();
    assert_eq!(
        doc["dependencies"]["roadmap"]["marketplace"].as_str(),
        Some("team-skills")
    );
    for (url, code) in [
        ("https://example.test/team/team-skills", 0),
        ("https://example.test/team/another", 1),
    ] {
        let result = git
            .command()
            .args([
                "add",
                "roadmap",
                "--marketplace",
                &format!("team-skills={url}"),
            ])
            .assert()
            .code(code);
        if code == 1 {
            result.stderr(contains(
                "team-skills is already declared with another address",
            ));
        }
        assert_eq!(fs::read_to_string(root.join("ks.toml")).unwrap(), text);
    }
}

#[test]
fn undeclared_marketplace_names_the_alias_and_declaration_command() {
    let temp = tempfile::tempdir().unwrap();
    command(temp.path())
        .args(["add", "-g", "roadmap", "--marketplace", "example-org-skills"])
        .assert()
        .code(1)
        .stderr(predicates::str::contains("error: example-org-skills is not declared"))
        .stderr(predicates::str::contains("help: `ks add -g roadmap --marketplace example-org-skills=https://github.com/example-org/example-org-skills`"));
}

#[test]
fn undeclared_marketplace_help_keeps_every_requested_spec() {
    let temp = tempfile::tempdir().unwrap();
    command(temp.path())
        .args(["add", "-g", "--marketplace", "nodecl", "b@1", "a"])
        .assert()
        .code(1)
        .stderr(contains("error: nodecl is not declared"))
        .stderr(contains(
            "help: `ks add -g b@^1 a --marketplace nodecl=https://github.com/example-org/nodecl`",
        ));
}

#[test]
fn global_lock_and_sync_keep_scope_in_marketplace_declaration_help() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::create_dir(root.join("config")).unwrap();
    fs::write(
        root.join("config/ks.toml"),
        "[dependencies]\nroadmap = { marketplace = 'example-org-skills' }\n",
    )
    .unwrap();
    for subcommand in ["lock", "sync"] {
        command(root).args([subcommand, "-g"]).assert().code(1)
            .stderr(contains("`ks add -g roadmap --marketplace example-org-skills=https://github.com/example-org/example-org-skills`"));
    }
}

#[test]
fn local_marketplaces_and_path_dependencies_have_actionable_help() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    for url in ["./catalog", "file:///catalog"] {
        command(root)
            .args(["add", "roadmap", "--marketplace", &format!("tools={url}")])
            .assert()
            .code(1)
            .stderr(contains("local paths and file:// repositories"))
            .stderr(contains("push the branch and use its HTTPS Git URL"));
        assert!(!root.join("ks.toml").exists());
    }
    command(root)
        .args(["add", "roadmap", "--marketplace", "tools=github.com/o/r"])
        .assert()
        .code(1)
        .stderr(contains("requires an HTTPS or"))
        .stderr(predicates::prelude::PredicateBooleanExt::not(contains(
            "local paths",
        )));
    fs::create_dir(root.join("plugin")).unwrap();
    fs::write(
        root.join("plugin/ks.toml"),
        "[dependencies]\nroadmap = '*'\n",
    )
    .unwrap();
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\ndemo = { path = 'plugin' }\n",
    )
    .unwrap();
    command(root)
        .arg("lock")
        .assert()
        .code(1)
        .stderr(contains("declare the marketplace that lists roadmap"))
        .stderr(contains("`ks add roadmap --marketplace <alias>=<url>`"));

    fs::write(
        root.join("plugin/ks.toml"),
        "[dependencies]\nroadmap = { marketplace = 'example-org-skills' }\n",
    )
    .unwrap();
    command(root).arg("lock").assert().code(1)
        .stderr(contains("example-org-skills is not declared"))
        .stderr(contains("`ks add roadmap --marketplace example-org-skills=https://github.com/example-org/example-org-skills`"));
}

#[cfg(unix)]
#[test]
fn lock_reports_when_cache_clean_interrupts_a_manifest_read() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let git = GitProject::new(&root);
    let repo = git.repo("demo");
    fs::write(
        repo.join("ks.toml"),
        "[package]\nname = 'demo'\nversion = '1.0.0'\n",
    )
    .unwrap();
    git.commit(&repo, "demo", Some("v1.0.0"));
    git.command().arg("init").assert().success();
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\ndemo = { git = 'https://example.test/team/demo' }\n",
    )
    .unwrap();
    git.command().arg("lock").assert().success();
    let old_lock = fs::read(root.join("ks.lock")).unwrap();
    git.commit(&repo, "updated demo", Some("v1.1.0"));

    let shim = root.join("bin/git");
    let real_git = fs::read_link(&shim).unwrap();
    fs::remove_file(&shim).unwrap();
    knacksack::exec_support::write_executable(
        &shim,
        r#"#!/bin/sh
set -eu
[ -n "${FIXTURE_GIT:-}" ] || exit 0
case " $* " in
  *" ls-tree "*":(top,literal)ks.toml "*)
    printf '%s\n' "$PWD" > "$HOME/interrupted"
    (cd "$HOME"; "$FIXTURE_KS" cache clean) >&2
    ;;
esac
exec "$FIXTURE_GIT" "$@"
"#,
    );
    fs::remove_file(root.join("ks.lock")).unwrap();
    for (args, retry) in [
        (&["lock"][..], "ks lock"),
        (&["sync"], "ks sync"),
        (
            &["add", "demo", "--git", "https://example.test/team/demo"],
            "ks add demo --git https://example.test/team/demo",
        ),
        (&["update", "demo"], "ks update demo"),
    ] {
        if args[0] == "update" {
            fs::write(root.join("ks.lock"), &old_lock).unwrap();
        }
        let result = git
            .command()
            .env("FIXTURE_GIT", &real_git)
            .env("FIXTURE_KS", env!("CARGO_BIN_EXE_ks"))
            .args(args)
            .assert()
            .code(1);
        let cached = fs::read_to_string(root.join("home/interrupted")).unwrap_or_else(|error| {
            panic!(
                "{error}: {}",
                String::from_utf8_lossy(&result.get_output().stderr)
            )
        });
        assert!(!Path::new(cached.trim()).join("objects").exists());
        fs::remove_file(root.join("home/interrupted")).unwrap();
        result
            .stderr(contains(
                "error: the package cache changed while ks was reading it",
            ))
            .stderr(contains(
                "another ks command (for example ks cache clean) changed",
            ))
            .stderr(contains(format!("help: run `{retry}` again")));
    }
}

#[cfg(unix)]
#[test]
fn git_add_merges_flags_and_named_update_and_outdated_use_local_refs() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let project = GitProject::new(&root);
    let foo = project.repo("foo");
    let bar = project.repo("bar");
    let late = project.repo("late");
    let start = project.commit(&bar, "start", None);
    project.commit(&late, "untagged", None);
    fs::create_dir(foo.join("hooks")).unwrap();
    fs::write(
        foo.join("hooks/hooks.json"),
        br#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo fixture"}]}]}}"#,
    )
    .unwrap();
    project.commit(&foo, "first", Some("v2.0.0"));
    project
        .command()
        .args([
            "add",
            "foo",
            "--git",
            "https://example.test/team/foo",
            "--without",
            "hooks",
        ])
        .assert()
        .success();
    let manifest = fs::read_to_string(root.join("ks.toml")).unwrap();
    assert!(manifest.contains("^2.0.0"));
    project.command().args(["add", "foo@^2"]).assert().success();
    let manifest = fs::read_to_string(root.join("ks.toml")).unwrap();
    assert!(manifest.contains("hooks") && manifest.contains("https://example.test/team/foo"));
    project
        .command()
        .args([
            "add",
            "bar",
            "--git",
            "https://example.test/team/bar",
            "--branch",
            "main",
        ])
        .assert()
        .success();

    project
        .command()
        .args(["add", "late", "--git", "https://example.test/team/late"])
        .assert()
        .success();
    let late_tip = project.commit(&late, "first tag", Some("v1.0.0"));
    project.commit(&foo, "compatible", Some("v2.1.0"));
    project.commit(&foo, "latest", Some("v3.0.0"));
    let next = project.commit(&bar, "next", None);
    let old_lock = fs::read(root.join("ks.lock")).unwrap();
    project
        .command()
        .args(["outdated", "--json"])
        .assert()
        .success()
        .stdout(contains(r#""compatible":"2.1.0""#))
        .stdout(contains(r#""latest":"3.0.0""#))
        .stdout(contains(format!(r#""newer_commit":"{}""#, &next[..7])))
        .stdout(contains(format!(r#""newer_commit":"{}""#, &late_tip[..7])));
    let snapshot = || {
        ["state", "cache"]
            .map(|dir| knacksack::checksum::entries_from_dir(&root.join(dir)).unwrap())
    };
    let before_preview = snapshot();
    project
        .command()
        .args(["update", "foo", "--dry-run"])
        .assert()
        .success()
        .stdout(contains("foo 2.0.0 -> 2.1.0"));
    assert_eq!(fs::read(root.join("ks.lock")).unwrap(), old_lock);
    assert_eq!(snapshot(), before_preview);
    project
        .command()
        .args(["update", "foo"])
        .assert()
        .success()
        .stderr(contains("Updated 1 package"));
    let updated = fs::read_to_string(root.join("ks.lock")).unwrap();
    assert!(updated.contains(&start) && updated.contains("2.1.0"));
    project
        .command()
        .arg("update")
        .assert()
        .success()
        .stdout(contains(format!("bar {} -> {}", &start[..7], &next[..7])));
    let updated = fs::read_to_string(root.join("ks.lock")).unwrap();
    assert!(updated.contains(&next));
    let missing = root.join("home/bar-unavailable");
    fs::rename(&bar, &missing).unwrap();
    project
        .command()
        .arg("outdated")
        .assert()
        .success()
        .stdout(contains("unreachable").and(contains("3.0.0")));
    project.command().arg("update").assert().code(1);
    assert_eq!(fs::read_to_string(root.join("ks.lock")).unwrap(), updated);
}

#[cfg(unix)]
#[test]
fn removal_prunes_transitives_and_recovers_from_a_cleaned_cache() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    scripted_agents(&root);
    let project = GitProject::new(&root);
    let child = project.repo("child");
    let parent = project.repo("parent");
    project.commit(&child, "child", Some("v1.0.0"));
    fs::write(
        parent.join("ks.toml"),
        "[package]\nname='parent'\n[dependencies]\nchild={git='https://example.test/team/child'}\n",
    )
    .unwrap();
    project.commit(&parent, "parent", Some("v1.0.0"));
    for name in ["parent", "child"] {
        project
            .command()
            .args([
                "add",
                name,
                "--git",
                &format!("https://example.test/team/{name}"),
                "--agent",
                "claude",
            ])
            .assert()
            .success();
    }
    fs::remove_dir_all(root.join("cache")).unwrap();
    project
        .command()
        .args(["remove", "child", "--agent", "claude"])
        .assert()
        .success()
        .stderr(contains(
            "child stays installed because it is required by parent",
        ));
    project
        .command()
        .args(["remove", "child"])
        .assert()
        .code(1)
        .stderr(contains("required by parent"));
    fs::remove_file(root.join("bin/claude")).unwrap();
    project
        .command()
        .args(["remove", "parent", "--agent", "claude"])
        .assert()
        .success();
    let lock =
        knacksack::lock::Lock::parse(&fs::read_to_string(root.join("ks.lock")).unwrap()).unwrap();
    assert!(lock.packages.is_empty());
    assert!(
        !fs::read_to_string(root.join(".claude/settings.local.json"))
            .unwrap_or_default()
            .contains("parent@")
    );
}

#[cfg(unix)]
#[test]
fn removal_persists_pruned_scope_when_an_uncached_survivor_is_unavailable() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let project = GitProject::new(&root);
    let gone = project.repo("gone");
    let keep = project.repo("keep");
    project.commit(&gone, "gone", None);
    project.commit(&keep, "keep", None);
    for name in ["gone", "keep"] {
        project
            .command()
            .args([
                "add",
                name,
                "--git",
                &format!("https://example.test/team/{name}"),
            ])
            .assert()
            .success();
    }
    fs::remove_dir_all(root.join("cache")).unwrap();
    fs::rename(keep, root.join("home/hidden")).unwrap();
    project
        .command()
        .args(["remove", "gone"])
        .assert()
        .code(1)
        .stderr(contains("the removal was saved").and(contains("ks sync")));
    let manifest = fs::read_to_string(root.join("ks.toml")).unwrap();
    assert!(!manifest.contains("gone"));
    let lock =
        knacksack::lock::Lock::parse(&fs::read_to_string(root.join("ks.lock")).unwrap()).unwrap();
    assert_eq!(
        lock.packages
            .iter()
            .map(|package| package.name.as_str())
            .collect::<Vec<_>>(),
        ["keep"]
    );
}

#[test]
fn add_refuses_to_create_a_project_in_home_or_global_config() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for folder in ["home", "config/child"] {
        fs::create_dir_all(root.join(folder)).unwrap();
        command(root)
            .current_dir(root.join(folder))
            .args(["add", "demo"])
            .assert()
            .code(1)
            .stderr(contains("run ks add -g"));
        assert!(!root.join(folder).join("ks.toml").exists());
    }
}

#[cfg(unix)]
#[test]
fn adds_requiring_trust_preserve_existing_files_and_update_previews_show_approval_changes() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    scripted_agents(&root);
    let project = GitProject::new(&root);
    let plugin = project.repo("plugin");
    fs::create_dir(plugin.join("hooks")).unwrap();
    let hook = plugin.join("hooks/hooks.json");
    fs::write(
        &hook,
        br#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo fixture"}]}]}}"#,
    )
    .unwrap();
    project.commit(&plugin, "first", Some("v1.0.0"));
    fs::write(
        root.join("ks.toml"),
        "# keep this comment\n[dependencies]\n",
    )
    .unwrap();
    project.command().arg("lock").assert().success();
    let manifest = fs::read(root.join("ks.toml")).unwrap();
    let lock = fs::read(root.join("ks.lock")).unwrap();
    let add = [
        "add",
        "plugin",
        "--git",
        "https://example.test/team/plugin",
        "--agent",
        "claude",
    ];
    project
        .command()
        .args(add)
        .assert()
        .code(1)
        .stderr(contains("plugin's hook needs confirmation on this machine"))
        .stderr(contains("--trust"));
    assert_eq!(fs::read(root.join("ks.toml")).unwrap(), manifest);
    assert_eq!(fs::read(root.join("ks.lock")).unwrap(), lock);
    project
        .command()
        .args(add)
        .arg("--trust")
        .assert()
        .success()
        .stderr(contains("note: 1 new hook in plugin"));
    let lock = fs::read(root.join("ks.lock")).unwrap();

    project.commit(&plugin, "second", Some("v1.1.0"));
    let calls = fs::read(root.join("home/calls")).unwrap();
    project
        .command()
        .args(["update", "--dry-run"])
        .assert()
        .success()
        .stdout(contains("plugin 1.0.0 -> 1.1.0"))
        .stdout(contains("is unchanged since").not())
        .stdout(contains("Hooks and MCP servers that need your confirmation").not());
    project
        .command()
        .args(["update", "--dry-run", "-v"])
        .assert()
        .success()
        .stdout(contains("is unchanged since 1.0.0"));
    assert_eq!(fs::read(root.join("ks.lock")).unwrap(), lock);
    assert_eq!(fs::read(root.join("home/calls")).unwrap(), calls);
    // The hook did not change, so the previous version cannot run once more.
    project
        .command()
        .arg("update")
        .assert()
        .success()
        .stdout(contains("is unchanged since").not())
        .stderr(contains("restart Claude Code to load the changes"))
        .stderr(contains("may run once more").not())
        .stderr(contains("two restarts").not());
    let lock = fs::read(root.join("ks.lock")).unwrap();

    fs::write(
        &hook,
        br#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo changed"}]}]}}"#,
    )
    .unwrap();
    project.commit(&plugin, "third", Some("v1.2.0"));
    project
        .command()
        .args(["update", "--dry-run"])
        .assert()
        .success()
        .stdout(contains(
            "plugin's hook: session_start (hooks/hooks.json) (the definition changed since you approved 1.1.0)",
        ))
        .stdout(contains("Hooks and MCP servers that need your confirmation"))
        .stdout(contains("plugin 1.2.0   known source"))
        .stdout(contains("added approval").not())
        .stdout(contains("dropped approval").not());

    let blocked = project
        .command()
        .args(["update", "plugin", "--json"])
        .assert()
        .code(1);
    let output: serde_json::Value = serde_json::from_slice(&blocked.get_output().stdout).unwrap();
    assert_eq!(
        output["error"]["help"],
        serde_json::json!([
            "run `ks update plugin` in a terminal, or run `ks update plugin --trust`"
        ])
    );
    assert_eq!(fs::read(root.join("ks.lock")).unwrap(), lock);
    // The hook definition changed, so the previous hook may run once more.
    project
        .command()
        .args(["update", "--trust"])
        .assert()
        .success()
        .stderr(contains(
            "the previous version of a hook or MCP server may run once more",
        ))
        .stderr(contains(
            "two restarts may be needed to load the new version",
        ));
}

#[test]
fn add_uses_an_existing_ancestor_before_creating_a_manifest() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join(".git")).unwrap();
    fs::create_dir_all(root.join("nested/child")).unwrap();
    fs::create_dir(root.join("pkg")).unwrap();
    fs::write(root.join("ks.toml"), "[dependencies]\n").unwrap();
    fs::write(root.join("pkg/SKILL.md"), "fixture").unwrap();
    command(root)
        .current_dir(root.join("nested/child"))
        .args(["add", "demo", "--path", "pkg"])
        .assert()
        .success();
    assert!(
        fs::read_to_string(root.join("ks.toml"))
            .unwrap()
            .contains("demo")
    );
    assert!(!root.join("nested/child/ks.toml").exists());
}

#[cfg(unix)]
#[test]
fn review_add_keeps_git_pins_and_the_existing_requirement() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let project = GitProject::new(&root);
    let repo = project.repo("foo");
    let rev = project.commit(&repo, "first", Some("v1.0.0"));
    let url = "https://example.test/team/foo";
    for (flag, pin) in [
        ("--tag", "v1.0.0"),
        ("--rev", rev.as_str()),
        ("--branch", "main"),
    ] {
        project
            .command()
            .args(["add", "foo", "--git", url, flag, pin])
            .assert()
            .success();
        project.command().args(["add", "foo"]).assert().success();
        let text = fs::read_to_string(root.join("ks.toml")).unwrap();
        assert!(text.contains(pin) && !text.contains("^1.0.0"), "{text}");
    }
    fs::write(
        root.join("ks.toml"),
        format!("[dependencies]\nfoo = {{ git = '{url}', version = '~1.0' }}\n"),
    )
    .unwrap();
    project.command().args(["add", "foo"]).assert().success();
    assert!(
        fs::read_to_string(root.join("ks.toml"))
            .unwrap()
            .contains("~1.0")
    );
}

#[test]
fn review_add_diagnoses_the_arguments_when_the_manifest_is_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let manifest = b"# original\n[dependencies]\n";
    fs::write(root.join("ks.toml"), manifest).unwrap();
    command(root)
        .args([
            "add",
            "foo@^1",
            "--git",
            "https://example.test/team/foo",
            "--tag",
            "v1.0.0",
        ])
        .assert()
        .code(1)
        .stderr(contains("invalid arguments"))
        .stderr(contains("--tag"));
    command(root)
        .args(["add", "foo", "--path", "missing"])
        .assert()
        .code(1)
        .stderr(contains("invalid arguments"))
        .stderr(contains("missing"));
    assert_eq!(fs::read(root.join("ks.toml")).unwrap(), manifest);
    assert!(!root.join("ks.lock").exists());
}

#[test]
fn review_remove_re_resolves_hand_edited_dependencies_before_stamping() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for name in ["a", "b", "c"] {
        fs::create_dir(root.join(name)).unwrap();
        fs::write(root.join(name).join("SKILL.md"), name).unwrap();
    }
    let text = "[dependencies]\na = { path = 'a' }\nb = { path = 'b' }\n";
    fs::write(root.join("ks.toml"), text).unwrap();
    command(root).arg("sync").assert().success();
    fs::write(
        root.join("ks.toml"),
        format!("{text}c = {{ path = 'c' }}\n"),
    )
    .unwrap();
    command(root).args(["remove", "b"]).assert().success();
    let lock =
        knacksack::lock::Lock::parse(&fs::read_to_string(root.join("ks.lock")).unwrap()).unwrap();
    assert_eq!(
        lock.packages
            .iter()
            .map(|pkg| pkg.name.as_str())
            .collect::<Vec<_>>(),
        ["a", "c"]
    );
    command(root)
        .arg("sync")
        .assert()
        .success()
        .stderr(contains("Audited 2 packages"));
}

#[cfg(unix)]
#[test]
fn review_remove_trust_accepts_remaining_hook_packages() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    scripted_agents(root);
    fs::create_dir_all(root.join("keep/hooks")).unwrap();
    fs::write(
        root.join("keep/hooks/hooks.json"),
        br#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo fixture"}]}]}}"#,
    )
    .unwrap();
    fs::create_dir(root.join("gone")).unwrap();
    fs::write(root.join("gone/SKILL.md"), "fixture").unwrap();
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\nkeep = { path = 'keep', agents = ['claude'] }\ngone = { path = 'gone' }\n",
    )
    .unwrap();
    command(root).arg("lock").assert().success();
    command(root)
        .args(["remove", "gone"])
        .assert()
        .code(1)
        .stderr(contains("--trust"));
    command(root)
        .args(["remove", "gone", "--trust"])
        .assert()
        .success();
    assert!(
        !fs::read_to_string(root.join("ks.toml"))
            .unwrap()
            .contains("gone")
    );
}

#[test]
fn review_lock_without_agent_state_and_with_an_unusable_state_folder() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("ks.toml"), "[dependencies]\n").unwrap();
    command(root)
        .env_remove("HOME")
        .env_remove("USERPROFILE")
        .env_remove("KNACKSACK_STATE_DIR")
        .arg("lock")
        .assert()
        .success()
        .stderr(contains("Locked 0 packages"));
    fs::write(root.join("blocked"), "a regular file").unwrap();
    command(root)
        .env("KNACKSACK_STATE_DIR", root.join("blocked"))
        .arg("lock")
        .assert()
        .success();
    command(root)
        .env("KNACKSACK_STATE_DIR", root.join("blocked"))
        .arg("sync")
        .assert()
        .code(1);
}

#[test]
fn review_lock_waits_for_scope_and_releases_the_command_lock() {
    use knacksack::agents::{ScopeId, state::ScopeLock};
    use std::time::Duration;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    fs::write(root.join("ks.toml"), "[dependencies]\n").unwrap();
    let scope = ScopeId::project(&root).unwrap();
    let lock_dir = root.join("state/commands").join(scope.key());
    let held = ScopeLock::acquire(&lock_dir, Duration::ZERO).unwrap();
    command(&root)
        .arg("lock")
        .assert()
        .code(1)
        .stderr(contains("another ks command is using this scope"))
        .stderr(predicates::function::function(|text: &str| {
            // Windows spells the same folder with a verbatim prefix and another drive case.
            let root = root.to_string_lossy();
            let root = root.trim_start_matches(r"\\?\").to_lowercase();
            text.to_lowercase().contains(&root)
        }));
    assert!(!root.join("ks.lock").exists());
    drop(held);
    command(&root).arg("lock").assert().success();
    assert!(ScopeLock::acquire(&lock_dir, Duration::ZERO).is_ok());
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\nbad = { path = 'missing' }\n",
    )
    .unwrap();
    command(&root).arg("lock").assert().code(1);
    assert!(ScopeLock::acquire(&lock_dir, Duration::ZERO).is_ok());
}

#[test]
fn review_add_refuses_global_config_even_when_it_has_a_manifest() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let config = root.join("config");
    fs::create_dir_all(config.join("pkg")).unwrap();
    fs::create_dir(config.join("nested")).unwrap();
    fs::write(config.join("pkg/SKILL.md"), "fixture").unwrap();
    fs::write(config.join("ks.toml"), "[dependencies]\n").unwrap();
    for cwd in [&config, &config.join("nested")] {
        command(root)
            .current_dir(cwd)
            .args(["add", "foo", "--path", "pkg"])
            .assert()
            .code(1)
            .stderr(contains("run ks add -g"));
    }
    assert!(!config.join("ks.lock").exists());
}

#[test]
fn rehearsal_edits_without_agents_report_the_written_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("pkg")).unwrap();
    fs::write(root.join("pkg/SKILL.md"), "fixture").unwrap();
    fs::write(root.join("ks.toml"), "[dependencies]\n").unwrap();
    for (color, args, status, reset, next) in [
        (
            "never",
            &["add", "foo", "--path", "pkg"][..],
            "Wrote ks.toml and ks.lock. No agent was available to sync the dependency.",
            "",
            "next",
        ),
        (
            "never",
            &["add", "foo", "--path", "pkg"][..],
            "Kept ks.toml and ks.lock unchanged. No agent was available to sync the dependency.",
            "",
            "next",
        ),
        (
            "always",
            &["remove", "foo"][..],
            "\x1b[1m\x1b[32mWrote\x1b[0m ks.toml and ks.lock. No agent was available to apply the change.",
            "\x1b[0m",
            "\x1b[1m\x1b[36mnext",
        ),
    ] {
        command(root)
            .args(["--color", color])
            .args(args)
            .assert()
            .success()
            .stderr(format!(
                "{status}\n  {next}{reset}: run `ks sync` once an agent is available\n"
            ));
        let manifest = fs::read_to_string(root.join("ks.toml")).unwrap();
        let lock = fs::read_to_string(root.join("ks.lock")).unwrap();
        assert_eq!(manifest.contains("foo"), args[0] == "add");
        assert_eq!(lock.contains("foo"), args[0] == "add");
    }
}

#[test]
fn review_add_and_update_status_describe_the_actual_changes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("pkg")).unwrap();
    fs::write(root.join("pkg/SKILL.md"), "fixture").unwrap();
    fs::write(root.join("ks.toml"), "[dependencies]\n").unwrap();
    command(root)
        .arg("update")
        .assert()
        .code(1)
        .stderr(contains("run `ks lock`"));
    assert!(!root.join("ks.lock").exists());
    command(root)
        .args(["add", "foo", "--path", "pkg"])
        .assert()
        .success()
        .stderr(contains(
            "Wrote ks.toml and ks.lock. No agent was available to sync the dependency.",
        ));
    command(root)
        .arg("update")
        .assert()
        .success()
        .stderr(contains("Up to date"));
}

#[test]
fn review_add_preserves_crlf_comments() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("pkg")).unwrap();
    fs::write(root.join("pkg/SKILL.md"), "fixture").unwrap();
    fs::write(
        root.join("ks.toml"),
        "# keep heading\r\n[dependencies] # keep section\r\n",
    )
    .unwrap();
    command(root)
        .args(["add", "foo", "--path", "pkg"])
        .assert()
        .success();
    let text = fs::read_to_string(root.join("ks.toml")).unwrap();
    assert!(text.starts_with("# keep heading\r\n[dependencies] # keep section\r\n"));
    assert!(!text.replace("\r\n", "").contains('\n'));
}

#[test]
fn review_remove_unknown_name_lists_direct_dependencies() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("pkg")).unwrap();
    fs::write(root.join("pkg/SKILL.md"), "fixture").unwrap();
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\nfoo = { path = 'pkg' }",
    )
    .unwrap();
    command(root).arg("lock").assert().success();
    command(root)
        .args(["remove", "unknown"])
        .assert()
        .code(1)
        .stderr(contains("direct dependencies: foo"));
}

#[cfg(unix)]
#[test]
fn review_add_apply_failure_saves_intent() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    scripted_agents(&root);
    fs::write(root.join("home/fail-bad"), "fixture").unwrap();
    fs::create_dir(root.join("bad")).unwrap();
    fs::write(root.join("bad/SKILL.md"), "fixture").unwrap();
    command(&root)
        .args(["add", "bad", "--path", "bad", "--agent", "codex"])
        .assert()
        .code(1)
        .stderr(contains("run `ks sync`"));
    assert!(
        fs::read_to_string(root.join("ks.toml"))
            .unwrap()
            .contains("bad")
    );
    assert!(
        fs::read_to_string(root.join("ks.lock"))
            .unwrap()
            .contains("bad")
    );
}

#[cfg(unix)]
#[test]
fn review_add_fetch_failure_preserves_old_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let project = GitProject::new(&root);
    let foo = project.repo("foo");
    project.commit(&foo, "one", Some("v1.0.0"));
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\nfoo = { git = 'https://example.test/team/foo' }\n",
    )
    .unwrap();
    project.command().arg("lock").assert().success();
    let manifest = fs::read(root.join("ks.toml")).unwrap();
    let lock = fs::read(root.join("ks.lock")).unwrap();
    fs::remove_dir_all(root.join("cache")).unwrap();
    fs::rename(foo, root.join("home/unavailable")).unwrap();
    project
        .command()
        .args(["add", "foo"])
        .assert()
        .code(1)
        .stderr(contains("could not fetch locked packages"));
    assert_eq!(fs::read(root.join("ks.toml")).unwrap(), manifest);
    assert_eq!(fs::read(root.join("ks.lock")).unwrap(), lock);
}

#[cfg(unix)]
#[test]
fn registry_opt_out_reports_unchecked_packages_and_rejects_cached_tampering() {
    use knacksack::{
        checksum::{Domain, Entry, EntryKind, checksum},
        lock::{Lock, LockedPackage},
        store::{Limits, NamePolicy, Store},
    };
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let store = Store::open(root.join("cache")).unwrap();
    let skill = Entry {
        path: "SKILL.md".into(),
        kind: EntryKind::File,
        bytes: b"fixture\n".to_vec(),
    };
    let digest = checksum(Domain::Tree, std::slice::from_ref(&skill)).unwrap();
    store
        .add_tree(&[skill], &digest, NamePolicy::Host, Limits::default())
        .unwrap();
    let packages = ["alpha", "beta"]
        .into_iter()
        .map(|name| LockedPackage {
            name: name.into(),
            version: Some("1.0.0".parse().unwrap()),
            source: format!("git+https://github.com/team/{name}")
                .parse()
                .unwrap(),
            via: Some(format!("registry:team/{name}")),
            commit: Some("a".repeat(40)),
            checksum: digest.clone(),
            dependencies: vec![],
            without: vec![],
            agents: vec![],
            approvals: vec![],
            agent_trust: Default::default(),
        })
        .collect();
    let lock = Lock::new(packages).write().unwrap();
    let manifest = "[dependencies]\nalpha={registry='team/alpha'}\nbeta={registry='team/beta'}\n";
    fs::write(root.join("ks.toml"), manifest).unwrap();
    fs::write(root.join("ks.lock"), &lock).unwrap();

    scripted_agents(root);
    fs::remove_file(root.join("bin/codex")).unwrap();
    fs::remove_dir_all(root.join("home/.codex")).unwrap();
    fs::write(store.tree_path(&digest).join("SKILL.md"), "tampered").unwrap();
    command(root)
        .args(["sync", "--skip-registry-check"])
        .assert()
        .code(1);
    assert_eq!(fs::read_to_string(root.join("ks.lock")).unwrap(), lock);
    fs::write(store.tree_path(&digest).join("SKILL.md"), "fixture\n").unwrap();
    let result = command(root)
        .args(["sync", "--skip-registry-check", "--json"])
        .assert()
        .success();
    let output: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    let warnings = output["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|warning| warning["headline"] == "registry recheck skipped")
        .collect::<Vec<_>>();
    assert_eq!(warnings.len(), 1);
    assert_eq!(
        warnings[0]["cause"],
        serde_json::json!(["not checked for yanks: alpha, beta"])
    );
}

#[test]
fn add_without_project_boundary_ignores_outer_manifests() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let cwd = root.join("a/b/c");
    let original = "# outer\n[dependencies]\n";
    fs::create_dir_all(cwd.join("skill")).unwrap();
    fs::write(cwd.join("skill/SKILL.md"), "fixture").unwrap();
    fs::create_dir(root.join("skill")).unwrap();
    fs::write(root.join("skill/SKILL.md"), "outer").unwrap();
    fs::write(root.join("ks.toml"), original).unwrap();
    command(root)
        .current_dir(&cwd)
        .args(["add", "demo", "--path", "skill"])
        .assert()
        .success();
    assert_eq!(fs::read_to_string(root.join("ks.toml")).unwrap(), original);
    assert!(
        fs::read_to_string(cwd.join("ks.toml"))
            .unwrap()
            .contains("demo")
    );
}

#[test]
fn audit_succeeds_when_the_scope_lock_cannot_be_opened() {
    use knacksack::agents::ScopeId;

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("ks.toml"), "[dependencies]\n").unwrap();
    command(root).arg("sync").assert().success();
    let scope = ScopeId::project(root).unwrap();
    let guard = root
        .join("state/commands")
        .join(scope.key())
        .join("scope.lock");
    #[cfg(unix)]
    let permissions = {
        use std::os::unix::fs::PermissionsExt;
        let directory = guard.parent().unwrap();
        let saved = (
            fs::metadata(directory).unwrap().permissions(),
            fs::metadata(&guard).unwrap().permissions(),
        );
        fs::set_permissions(&guard, fs::Permissions::from_mode(0o444)).unwrap();
        fs::set_permissions(directory, fs::Permissions::from_mode(0o555)).unwrap();
        if fs::OpenOptions::new().write(true).open(&guard).is_ok() {
            fs::set_permissions(directory, saved.0).unwrap();
            fs::set_permissions(&guard, saved.1).unwrap();
            None
        } else {
            Some(saved)
        }
    };
    #[cfg(not(unix))]
    let permissions: Option<(fs::Permissions, fs::Permissions)> = None;
    if permissions.is_none() {
        // An unopenable lock path also exercises this case as root.
        fs::remove_file(&guard).unwrap();
        fs::create_dir(&guard).unwrap();
    }
    let fast = command(root).arg("sync").assert();
    fs::write(root.join("ks.toml"), "# changed\n[dependencies]\n").unwrap();
    let slow = command(root).arg("sync").assert();
    if let Some((directory, file)) = permissions {
        fs::set_permissions(guard.parent().unwrap(), directory).unwrap();
        fs::set_permissions(&guard, file).unwrap();
    }
    fast.success().stderr(contains("Audited"));
    slow.code(1);
}

#[cfg(unix)]
#[test]
fn noninteractive_add_help_retains_the_invoked_source() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    scripted_agents(root);
    fs::remove_file(root.join("bin/codex")).unwrap();
    fs::remove_dir_all(root.join("home/.codex")).unwrap();
    fs::create_dir_all(root.join("hooky/hooks")).unwrap();
    fs::write(
        root.join("hooky/hooks/hooks.json"),
        br#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo fixture"}]}]}}"#,
    )
    .unwrap();
    let result = command(root)
        .args(["add", "hooky", "--path", "hooky", "--json"])
        .assert()
        .code(1);
    let output: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(
        output["error"]["help"],
        serde_json::json!([
            "run `ks add hooky --path hooky` in a terminal, or run `ks add hooky --path hooky --trust`"
        ])
    );
}

#[test]
fn registry_opt_out_flag_is_accepted_by_every_mutating_command() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::create_dir(root.join("skill")).unwrap();
    fs::write(root.join("skill/SKILL.md"), "fixture").unwrap();
    fs::write(root.join("ks.toml"), "[dependencies]\n").unwrap();
    for args in [
        &["lock"][..],
        &["add", "demo", "--path", "skill"][..],
        &["update", "demo"][..],
        &["remove", "demo"][..],
    ] {
        command(root)
            .args(args)
            .arg("--skip-registry-check")
            .assert()
            .success();
    }
}

#[cfg(unix)]
#[test]
fn restart_and_codex_mcp_warnings_are_per_agent_and_only_when_they_apply() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    scripted_agents(root);
    fs::create_dir_all(root.join("plugin/hooks")).unwrap();
    let hook = |command: &str| {
        format!(
            r#"{{"hooks":{{"SessionStart":[{{"hooks":[{{"type":"command","command":"{command}"}}]}}]}}}}"#
        )
    };
    fs::write(root.join("plugin/hooks/hooks.json"), hook("echo one")).unwrap();
    fs::write(
        root.join("plugin/.mcp.json"),
        br#"{"mcpServers":{"demo-mcp":{"command":"fixture-server"}}}"#,
    )
    .unwrap();
    fs::create_dir_all(root.join("skill")).unwrap();
    fs::write(root.join("skill/SKILL.md"), "A skill\n").unwrap();
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\ndemo = { path = 'plugin' }\n",
    )
    .unwrap();
    let warnings = |args: &[&str]| -> Vec<serde_json::Value> {
        // The scripted Codex cannot answer `app-server`, so a run may end in a failure after
        // the warnings are decided; only the warnings matter here.
        let output = command(root).args(args).arg("--json").output().unwrap();
        let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        json["warnings"].as_array().unwrap().clone()
    };
    let headlines = |warnings: &[serde_json::Value]| -> Vec<String> {
        warnings
            .iter()
            .map(|warning| warning["headline"].as_str().unwrap().to_owned())
            .collect()
    };
    let once_more = "the previous version of a hook or MCP server may run once more";

    let first = warnings(&["sync", "--trust"]);
    let first_names = headlines(&first);
    for expected in [
        "restart Claude Code to load the changes",
        "restart Codex to load the changes",
        "Codex does not start MCP servers from project plugins",
    ] {
        assert_eq!(
            first_names.iter().filter(|name| *name == expected).count(),
            1,
            "{expected}: {first_names:?}"
        );
    }
    assert!(
        !first_names
            .iter()
            .any(|name| name == "restart the agent to load the changes")
    );
    // A first install has no earlier hook that could run once more.
    assert!(
        !first
            .iter()
            .any(|warning| warning["cause"] == serde_json::json!([once_more]))
    );
    let codex = first
        .iter()
        .find(|warning| {
            warning["headline"] == "Codex does not start MCP servers from project plugins"
        })
        .unwrap();
    assert_eq!(
        codex["cause"],
        serde_json::json!(["demo-mcp from demo will not run in Codex"])
    );

    // A skill-only add leaves the hook package alone: restarts, but no executable cause and
    // no repeat of the Codex MCP warning.
    let skill = warnings(&["add", "skill", "--path", "skill"]);
    let skill_names = headlines(&skill);
    assert_eq!(
        skill_names
            .iter()
            .filter(|name| *name == "restart Claude Code to load the changes")
            .count(),
        1,
        "{skill:?}"
    );

    assert!(
        !skill
            .iter()
            .any(|warning| warning["cause"] == serde_json::json!([once_more]))
    );
    assert!(
        !skill_names
            .iter()
            .any(|name| name.starts_with("Codex does not start"))
    );

    let removed = warnings(&["remove", "skill"]);
    assert!(
        headlines(&removed).contains(&"restart Claude Code to stop the removed plugins".into())
    );
    assert!(
        !removed
            .iter()
            .any(|warning| warning["cause"] == serde_json::json!([once_more]))
    );
    assert!(
        !headlines(&removed)
            .iter()
            .any(|name| name.starts_with("Codex does not start"))
    );

    // Changing the hook replaces an installed one: the cause appears (the scripted Codex
    // cannot finish a run, so Claude is the agent checked here).
    fs::write(root.join("plugin/hooks/hooks.json"), hook("echo two")).unwrap();
    let changed = warnings(&["sync", "--trust"]);
    let claude = changed
        .iter()
        .find(|warning| warning["headline"] == "restart Claude Code to load the changes")
        .unwrap_or_else(|| panic!("{changed:?}"));
    assert_eq!(claude["cause"], serde_json::json!([once_more]));
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\ndemo = { path = 'plugin' }\nskill = { path = 'skill' }\n",
    )
    .unwrap();
    command(root)
        .args(["sync", "--trust", "--agent", "claude"])
        .assert()
        .success();
    fs::write(root.join("skill/SKILL.md"), "Updated skill\n").unwrap();
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\nskill = { path = 'skill' }\n",
    )
    .unwrap();
    let removed = warnings(&["sync", "--agent", "claude"]);
    let claude = removed
        .iter()
        .find(|warning| warning["headline"] == "restart Claude Code to stop the removed plugins")
        .unwrap_or_else(|| panic!("{removed:?}"));
    assert_eq!(claude["cause"], serde_json::json!([]));
    let names = headlines(&removed);
    for headline in [
        "restart Claude Code to stop the removed plugins",
        "restart Claude Code to load the changes",
    ] {
        assert_eq!(names.iter().filter(|name| *name == headline).count(), 1);
    }
    assert!(
        !removed
            .iter()
            .any(|warning| warning["cause"] == serde_json::json!([once_more]))
    );
}

#[cfg(unix)]
#[test]
fn changing_a_hook_or_mcp_after_cache_eviction_keeps_the_restart_cause() {
    for (file, before, after) in [
        (
            "hooks/hooks.json",
            r#"{"hooks":{"Stop":[{"hooks":[{"command":"fixture-one"}]}]}}"#,
            r#"{"hooks":{"Stop":[{"hooks":[{"command":"fixture-two"}]}]}}"#,
        ),
        (
            ".mcp.json",
            r#"{"demo":{"command":"fixture-one"}}"#,
            r#"{"demo":{"command":"fixture-two"}}"#,
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        scripted_agents(root);
        let path = root.join("plugin").join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, before).unwrap();
        fs::write(
            root.join("ks.toml"),
            "[dependencies]\ndemo={path='plugin',agents=['claude']}\n",
        )
        .unwrap();
        command(root).args(["sync", "--trust"]).assert().success();
        // The cache clean subcommand is a stub. Evict the real scratch cache in its place.
        fs::remove_dir_all(root.join("cache")).unwrap();
        fs::write(&path, after).unwrap();
        let result = command(root)
            .args(["update", "demo", "--trust", "--json"])
            .assert()
            .success();
        let json: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
        let warning = json["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|warning| warning["headline"] == "restart Claude Code to load the changes")
            .unwrap_or_else(|| panic!("missing restart warning for {file}: {json}"));
        assert_eq!(
            warning["cause"],
            serde_json::json!(["the previous version of a hook or MCP server may run once more"]),
            "{file}"
        );
    }
}

#[test]
fn why_groups_code_findings_and_returns_full_json_for_the_queried_package() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    review_fixture(
        root,
        &[(
            "hooks/hooks.json",
            r#"{"hooks":{
            "SessionStart":[{"hooks":[{"type":"command","command":"sh \"${CLAUDE_PLUGIN_ROOT}/code/ready.sh\""}]}],
            "Stop":[{"hooks":[{"type":"command","command":"sh \"${CLAUDE_PLUGIN_ROOT}/code/ready.sh\""}]}]
        }}"#,
            "",
            "",
        )],
    );
    let script = (1..=6).fold("#!/bin/sh\n".to_owned(), |mut script, n| {
        script.push_str(&format!("curl https://h{n}.example.org\n"));
        script
    });
    fs::write(root.join("plugin/code/ready.sh"), script).unwrap();
    command(root).arg("lock").assert().success();
    let text = command(root)
        .args(["why", "demo"])
        .assert()
        .success()
        .stderr("");
    let stdout = String::from_utf8_lossy(&text.get_output().stdout);
    assert_eq!(stdout.matches("  ks cannot verify this code.\n").count(), 1);
    assert_eq!(stdout.matches("    contacts:").count(), 1);
    assert!(
        stdout
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .contains("1 more, run again with -v"),
        "{stdout}"
    );
    assert!(!stdout.contains("h6.example.org"));
    command(root)
        .args(["why", "demo", "-v"])
        .assert()
        .success()
        .stdout(contains("`h6.example.org`").and(contains("code/ready.sh:7")));
    let result = command(root)
        .args(["why", "demo", "--json"])
        .assert()
        .success();
    let document: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    let parts = document["executables"].as_array().unwrap();
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[0]["kind"], "hook");
    assert_eq!(parts[0]["id"], "hooks/hooks.json:session_start:0:0");
    assert_eq!(parts[0]["path"], "hooks/hooks.json");
    for part in parts {
        assert_eq!(part["code"]["hosts"].as_array().unwrap().len(), 6);
        assert_eq!(part["sandbox"]["mode"], "unsandboxed");
    }
}

#[test]
fn why_shows_summary_and_reserves_detail_for_verbose() {
    use knacksack::{
        checksum::{Domain, Entry, EntryKind, checksum},
        lock::{Lock, LockedPackage},
        store::{Limits, NamePolicy, Store},
    };

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let entries = [
        Entry {
            path: ".mcp.json".into(),
            kind: EntryKind::File,
            bytes: br#"{"demo":{"command":"git"},"other":{"command":"git"}}"#.to_vec(),
        },
        Entry {
            path: "ks.toml".into(),
            kind: EntryKind::File,
            bytes: b"[mcp.demo]\nexec=['git']\n".to_vec(),
        },
    ];
    let checksum = checksum(Domain::Tree, &entries).unwrap();
    Store::open(root.join("cache"))
        .unwrap()
        .add_tree(&entries, &checksum, NamePolicy::Host, Limits::default())
        .unwrap();
    let lock = Lock::new(vec![LockedPackage {
        name: "demo".into(),
        version: None,
        source: "path+demo".parse().unwrap(),
        via: None,
        commit: None,
        checksum,
        dependencies: vec![],
        without: vec![],
        agents: vec![],
        approvals: vec![],
        agent_trust: Default::default(),
    }]);
    fs::write(root.join("ks.toml"), "[dependencies]\ndemo={path='demo'}\n").unwrap();
    fs::write(root.join("ks.lock"), lock.write().unwrap()).unwrap();

    let head = "demo (direct requirement in ks.toml)\n  MCP server: demo\n    runs `git`\n";
    let declared = "    The publisher says it only runs `git`.\n";
    let findings = "  ks cannot verify this code.\n    starts: `git` .mcp.json:1\n";
    for verbose in [false, true] {
        let mut cmd = command(root);
        cmd.args(["why", "demo"]);
        if verbose {
            cmd.arg("-v");
        }
        let result = cmd.assert().success();
        let output = String::from_utf8_lossy(&result.get_output().stdout);
        assert!(output.starts_with(&format!("{head}{declared}")), "{output}");
        assert_eq!(output.contains("Declared entries:"), verbose, "{output}");
        assert!(
            output.contains("Not declared. The publisher does not say, and ks does not limit it."),
            "{output}"
        );
        assert!(output.ends_with(findings), "{output}");
    }
}

#[test]
fn why_warns_when_an_edited_skill_no_longer_matches_the_lock() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let skill = root.join("skill");
    fs::create_dir(&skill).unwrap();
    let skill_file = skill.join("SKILL.md");
    fs::write(&skill_file, "---\nname: demo\n---\nOriginal.\n").unwrap();
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\ndemo = { path = 'skill' }\n",
    )
    .unwrap();
    command(root).arg("lock").assert().success();
    command(root)
        .args(["why", "demo"])
        .assert()
        .success()
        .stdout("demo (direct requirement in ks.toml)\n");
    fs::write(&skill_file, "---\nname: demo\n---\nEdited.\n").unwrap();
    command(root)
        .args(["why", "demo", "--color", "always"])
        .assert()
        .success()
        .stdout(concat!(
            "demo (direct requirement in ks.toml)\n",
            "  \x1b[1m\x1b[33mcould not read this package to list the parts that run code\x1b[0m\n",
        ));
    let result = command(root)
        .args(["why", "demo", "--json"])
        .assert()
        .success();
    let document: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert!(document.get("executables").is_none());
}

#[cfg(unix)]
#[test]
fn why_warns_when_the_git_package_cache_has_been_cleaned() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let project = GitProject::new(&root);
    let repo = project.repo("demo");
    fs::write(repo.join("SKILL.md"), "---\nname: demo\n---\nOriginal.\n").unwrap();
    project.commit(&repo, "skill only", Some("v1.0.0"));
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\ndemo = { git = 'https://example.test/team/demo' }\n",
    )
    .unwrap();
    scripted_agents(&root);
    project
        .command()
        .args(["sync", "--agent", "claude"])
        .assert()
        .success();
    let lock_before = fs::read(root.join("ks.lock")).unwrap();
    let calls_before = fs::read(root.join("home/calls")).unwrap();
    command(&root)
        .args(["why", "demo"])
        .assert()
        .success()
        .stdout("demo (direct requirement in ks.toml)\n");
    project
        .command()
        .args(["cache", "clean"])
        .assert()
        .success();
    command(&root)
        .arg("tree")
        .assert()
        .success()
        .stdout("demo 1.0.0\n")
        .stderr("");
    command(&root)
        .args(["why", "demo", "--color", "never"])
        .assert()
        .success()
        .stdout(concat!(
            "demo (direct requirement in ks.toml)\n",
            "  could not read this package to list the parts that run code\n",
        ))
        .stderr(contains("run `ks lock --restore-cache`"))
        .stderr(contains("rerun `ks why demo`"));
    project
        .command()
        .args(["lock", "--restore-cache"])
        .assert()
        .success();
    assert_eq!(fs::read(root.join("ks.lock")).unwrap(), lock_before);
    assert_eq!(fs::read(root.join("home/calls")).unwrap(), calls_before);
    command(&root)
        .args(["why", "demo"])
        .assert()
        .success()
        .stdout("demo (direct requirement in ks.toml)\n")
        .stderr("");
}

#[cfg(unix)]
#[test]
fn restore_cache_uses_the_global_lock_and_reports_json() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let project = GitProject::new(&root);
    let repo = project.repo("demo");
    fs::write(repo.join("SKILL.md"), "---\nname: demo\n---\n").unwrap();
    project.commit(&repo, "global skill", Some("v1.0.0"));
    fs::create_dir(root.join("config")).unwrap();
    let manifest = "[dependencies]\ndemo = { git = 'https://example.test/team/demo' }\n";
    fs::write(root.join("config/ks.toml"), manifest).unwrap();
    fs::write(root.join("ks.toml"), "[dependencies]\n").unwrap();
    project.command().args(["lock", "-g"]).assert().success();
    let lock_path = root.join("config/ks.lock");
    let lock = fs::read(&lock_path).unwrap();
    project
        .command()
        .args(["cache", "clean"])
        .assert()
        .success();

    for restored in [1, 0] {
        let output = project
            .command()
            .args(["lock", "-g", "--restore-cache", "--json"])
            .assert()
            .success()
            .stderr("");
        let json: serde_json::Value = serde_json::from_slice(&output.get_output().stdout).unwrap();
        assert_eq!(json["status"], "ok");
        assert_eq!(json["restored"], restored);
        assert_eq!(json["warnings"], serde_json::json!([]));
    }
    command(&root)
        .args(["why", "-g", "demo"])
        .assert()
        .success()
        .stdout(contains("demo (direct requirement in ks.toml)"))
        .stderr("");
    assert_eq!(fs::read(lock_path).unwrap(), lock);
    assert!(!root.join("ks.lock").exists());
}

#[cfg(unix)]
#[test]
fn outdated_names_its_retry_when_cache_clean_interrupts_a_marketplace_read() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let git = GitProject::new(&root);
    batch_marketplace(&git, false);
    scripted_agents(&root);
    fs::write(
        root.join("ks.toml"),
        "[marketplaces]\nbatch = 'https://example.test/team/batch'\n[dependencies]\na = { marketplace = 'batch' }\n",
    )
    .unwrap();
    git.command()
        .args(["sync", "--agent", "claude"])
        .assert()
        .success();
    git.command().args(["cache", "clean"]).assert().success();
    let real_git = interrupt_git_marketplace_read(&root);
    git.command()
        .env("FIXTURE_GIT", &real_git)
        .env("FIXTURE_KS", env!("CARGO_BIN_EXE_ks"))
        .arg("outdated")
        .assert()
        .success()
        .stderr(contains("run `ks outdated` again"));
    git.command()
        .env("FIXTURE_GIT", real_git)
        .arg("outdated")
        .assert()
        .success()
        .stdout(contains("unreachable").not())
        .stderr("");
}

#[cfg(unix)]
#[test]
fn doctor_names_its_repair_retry_when_cache_clean_interrupts_a_marketplace_read() {
    use knacksack::agents::{Agent, ScopeId, state};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let git = GitProject::new(&root);
    batch_marketplace(&git, false);
    scripted_agents(&root);
    fs::write(
        root.join("ks.toml"),
        "[marketplaces]\nbatch = 'https://example.test/team/batch'\n[dependencies]\na = { marketplace = 'batch', agents = ['claude'] }\n",
    )
    .unwrap();
    git.command()
        .args(["sync", "--agent", "claude"])
        .assert()
        .success();
    let scope = ScopeId::project(&root).unwrap();
    let marketplace = state::marketplace_dir(&root.join("state"), Agent::Claude, &scope, 1);
    fs::rename(marketplace.join("plugins/a"), root.join("previous-copy")).unwrap();
    git.command().args(["cache", "clean"]).assert().success();

    let real_git = interrupt_git_marketplace_read(&root);
    git.command()
        .env("FIXTURE_GIT", &real_git)
        .env("FIXTURE_KS", env!("CARGO_BIN_EXE_ks"))
        .args(["doctor", "--fix", "--yes"])
        .assert()
        .code(1)
        .stderr(contains("run `ks doctor --fix --yes` again"))
        .stderr(contains("run `ks lock`").not());
    git.command()
        .env("FIXTURE_GIT", real_git)
        .args(["doctor", "--fix", "--yes"])
        .assert()
        .success()
        .stderr(contains("Rebuilt the managed installation"));
    git.command()
        .args(["doctor", "--json"])
        .assert()
        .success()
        .stdout(contains(r#""status":"ok""#));
}

#[cfg(unix)]
fn interrupt_git_marketplace_read(root: &Path) -> std::path::PathBuf {
    let shim = root.join("bin/git");
    let real_git = fs::read_link(&shim).unwrap();
    fs::remove_file(&shim).unwrap();
    knacksack::exec_support::write_executable(
        &shim,
        r#"#!/bin/sh
set -eu
case " $* " in
  *" ls-tree "*".claude-plugin/marketplace.json "*) if [ -n "${FIXTURE_KS:-}" ]; then
    (cd "$HOME"; "$FIXTURE_KS" cache clean) >&2
    fi ;;
esac
exec "$FIXTURE_GIT" "$@"
"#,
    );
    real_git
}

#[test]
fn why_reads_the_locked_path_package_without_a_cached_tree() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("plugin")).unwrap();
    fs::write(
        root.join("plugin/.mcp.json"),
        br#"{"demo":{"command":"git"}}"#,
    )
    .unwrap();
    let manifest = root.join("plugin/ks.toml");
    fs::write(&manifest, "[mcp.demo]\nexec=['git']\n").unwrap();
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\ndemo={path='plugin'}\n",
    )
    .unwrap();
    command(root).arg("lock").assert().success();
    let result = command(root).args(["why", "demo"]).assert().success();
    let output = String::from_utf8_lossy(&result.get_output().stdout);
    assert!(
        output.starts_with(concat!(
            "demo (direct requirement in ks.toml)\n",
            "  MCP server: demo\n",
            "    runs `git`\n",
            "    The publisher says it only runs `git`.\n",
        )),
        "{output}"
    );
    assert!(
        output.ends_with("  ks cannot verify this code.\n    starts: `git` .mcp.json:1\n"),
        "{output}"
    );
    fs::write(&manifest, "[mcp.demo]\nexec=['other']\n").unwrap();
    for remove in [false, true] {
        if remove {
            fs::remove_dir_all(root.join("plugin")).unwrap();
        }
        command(root)
            .args(["why", "demo", "--color", "always"])
            .assert()
            .success()
            .stdout(concat!(
                "demo (direct requirement in ks.toml)\n",
                "  \x1b[1m\x1b[33mcould not read this package to list the parts that run code\x1b[0m\n",
            ));
    }
}

#[cfg(unix)]
#[test]
fn update_highlights_a_dropped_powers_declaration_without_claiming_reduced_access() {
    use predicates::prelude::PredicateBooleanExt;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    scripted_agents(&root);
    let project = GitProject::new(&root);
    let plugin = project.repo("plugin");
    fs::create_dir(plugin.join("hooks")).unwrap();
    fs::write(
        plugin.join("hooks/hooks.json"),
        br#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo fixture"}]}]}}"#,
    )
    .unwrap();
    let declaration = plugin.join("ks.toml");
    fs::write(
        &declaration,
        "[hooks.'hooks/hooks.json:session_start:0:0']\nfs.write=['~/.cache/x']\n",
    )
    .unwrap();
    project.commit(&plugin, "declared", Some("v1.0.0"));
    project
        .command()
        .args([
            "add",
            "plugin",
            "--git",
            "https://example.test/team/plugin",
            "--agent",
            "claude",
            "--trust",
        ])
        .assert()
        .success();
    fs::remove_file(&declaration).unwrap();
    project.commit(&plugin, "undeclared", Some("v1.1.0"));
    project.command().args(["update", "--dry-run", "--color", "always"])
        .assert().success()
        .stdout(contains("  \x1b[1m\x1b[33mthe update removes the powers declaration: assume it can read and write anything and reach any server\x1b[0m"))
        .stdout(contains("no longer writes").not());
}

const REVIEW_FIXTURES: &[(&str, &str, &str, &str)] = &[
    (
        ".lsp.json",
        r#"{"pyright-lsp":{"command":"pyright","args":["--stdio"]}}"#,
        "lsp",
        "pyright-lsp  1 language server",
    ),
    (
        "monitors/monitors.json",
        r#"[{"name":"proof-monitor","command":"watch-project"}]"#,
        "monitor",
        "proof-monitor  1 monitor",
    ),
    (
        "hooks/hooks.json",
        r#"{"modules":["../code/mod.js"],"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"loader-hook"}]}]}}"#,
        "module",
        "code/mod.js  1 module",
    ),
    (
        "settings.json",
        r#"{"statusLine":{"type":"command","command":"show-status"}}"#,
        "setting",
        "statusLine  1 status line",
    ),
    (
        "skills/fm-skill/SKILL.md",
        "---\nhooks: {PreToolUse: [{hooks: [{type: command, command: skill-hook}]}]}\n---\nReview changes.\n",
        "hook",
        "skill fm-skill  1 hook, leaving it out removes the skill",
    ),
    (
        ".mcp.json",
        r#"{"example":{"command":"mcp-server"}}"#,
        "mcp",
        "example  1 MCP server",
    ),
];

fn review_fixture(root: &Path, fixtures: &[(&str, &str, &str, &str)]) {
    #[cfg(unix)]
    scripted_agents(root);
    #[cfg(windows)]
    {
        // A local binary answers the version probe without requiring an agent
        // or a shell. Claude's verification reads the installed files.
        fs::create_dir_all(root.join("bin")).unwrap();
        let executable = root.join("bin/claude.exe");
        fs::copy(env!("CARGO_BIN_EXE_ks"), &executable).unwrap();
        knacksack::exec_support::wait_until_executable(&executable);
    }
    let plugin = root.join("plugin");
    fs::create_dir_all(plugin.join("code")).unwrap();
    fs::write(plugin.join("code/mod.js"), "export {};").unwrap();
    for (file, content, _, _) in fixtures {
        let path = plugin.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\ndemo={path='plugin'}\n",
    )
    .unwrap();
}

#[test]
fn every_executable_kind_appears_in_one_review_and_in_json() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    review_fixture(root, REVIEW_FIXTURES);
    let result = command(root)
        .args(["sync", "--dry-run", "--agent", "claude"])
        .assert()
        .success();
    let output = String::from_utf8_lossy(&result.get_output().stdout);
    println!("{output}");
    assert_eq!(
        output
            .lines()
            .filter(|line| *line == "demo (untagged)   new source")
            .count(),
        1
    );
    for (_, _, _, line) in REVIEW_FIXTURES {
        assert!(
            output
                .lines()
                .any(|candidate| candidate == format!("  {line}")),
            "{output}"
        );
    }
    for action in [
        "runs `pyright --stdio`",
        "runs `watch-project`",
        "runs `show-status`",
        "runs `mcp-server`",
    ] {
        assert!(output.contains(action), "{output}");
    }
    // The module's capability line already says it runs inside the agent.
    assert!(!output.contains("loads `code/mod.js`"), "{output}");
    let verbose = command(root)
        .args(["sync", "--dry-run", "--agent", "claude", "-v"])
        .assert()
        .success();
    let verbose = String::from_utf8_lossy(&verbose.get_output().stdout);
    assert!(
        verbose.contains("loads `code/mod.js` into Claude Code"),
        "{verbose}"
    );
    let result = command(root)
        .args(["sync", "--dry-run", "--agent", "claude", "--json"])
        .assert()
        .success();
    let document: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    let parts = document["needed"].as_array().unwrap();
    for (kind, id, command) in [
        ("lsp", "pyright-lsp", "pyright --stdio"),
        ("monitor", "proof-monitor", "watch-project"),
        ("module", "code/mod.js", "loads code into Claude Code"),
        ("setting", "statusLine", "show-status"),
        (
            "hook",
            "skills/fm-skill/SKILL.md:pre_tool_use:0:0",
            "skill-hook",
        ),
    ] {
        assert!(
            parts
                .iter()
                .any(|part| part["kind"] == kind && part["id"] == id && part["command"] == command),
            "{document}"
        );
    }
}

#[test]
fn review_flags_unpinned_launchers_and_remote_mcp_servers() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    review_fixture(root, &[]);
    for (command, args, warned) in [
        ("npx", &["-y", "pkg"][..], true),
        ("npx", &["-y", "pkg@1.2.3"][..], false),
        ("npx", &["-y", "pkg@^1.2.3"][..], true),
        ("npx", &["@scope/pkg@1.2.3"][..], false),
        ("npx", &["pkg", "other@1.2.3"][..], true),
        ("uvx", &["pkg"][..], true),
        ("uvx", &["pkg==1.2.3"][..], false),
        ("bunx", &["pkg"][..], true),
        ("pnpm", &["dlx", "pkg"][..], true),
        ("pnpm", &["exec", "pkg"][..], true),
        ("pipx", &["run", "pkg"][..], true),
        ("server", &["--from=pkg@latest"][..], true),
    ] {
        let mcp = serde_json::json!({"demo": {"command": command, "args": args}});
        fs::write(root.join("plugin/.mcp.json"), mcp.to_string()).unwrap();
        let result = command_for_launch_review(root, "always");
        let output = String::from_utf8_lossy(&result.stdout);
        assert_eq!(
            output.contains(
                "\x1b[1m\x1b[33mfetches and runs code that is not pinned to a version\x1b[0m"
            ),
            warned,
            "{command} {args:?}\n{output}"
        );
    }
    for (url, remote, unencrypted) in [
        ("https://example.org/mcp", true, false),
        ("http://example.org/mcp", true, true),
        ("http://127.0.0.1/mcp", false, false),
    ] {
        let mcp = serde_json::json!({"demo": {"url": url}});
        fs::write(root.join("plugin/.mcp.json"), mcp.to_string()).unwrap();
        let result = command_for_launch_review(root, "never");
        let output = String::from_utf8_lossy(&result.stdout);
        assert!(output.contains(&format!("connects to `{url}`")), "{output}");
        assert_eq!(
            output.contains("talks to a server it does not control"),
            remote,
            "{output}"
        );
        assert_eq!(output.contains("not encrypted"), unencrypted, "{output}");
    }
}

fn command_for_launch_review(root: &Path, colour: &str) -> std::process::Output {
    command(root)
        .args(["sync", "--dry-run", "--agent", "claude", "--color", colour])
        .assert()
        .success()
        .get_output()
        .clone()
}

#[test]
fn lsp_only_review_names_the_server() {
    let dir = tempfile::tempdir().unwrap();
    review_fixture(dir.path(), &REVIEW_FIXTURES[..1]);
    let result = command(dir.path())
        .args(["sync", "--dry-run", "--agent", "claude"])
        .assert()
        .success();
    let output = String::from_utf8_lossy(&result.get_output().stdout);
    assert!(
        output
            .lines()
            .any(|line| line == "Parts that run code and need your confirmation"),
        "{output}"
    );
    println!("{output}");
    assert!(
        output
            .lines()
            .any(|line| line == format!("  {}", REVIEW_FIXTURES[0].3)),
        "{output}"
    );
}

#[cfg(unix)]
#[test]
fn codex_only_add_does_not_review_claude_parts() {
    let dir = tempfile::tempdir().unwrap();
    review_fixture(dir.path(), &REVIEW_FIXTURES[..1]);
    fs::rename(dir.path().join("ks.toml"), dir.path().join("fixture.toml")).unwrap();
    let result = command(dir.path())
        .args(["add", "demo", "--path", "plugin", "--agent", "codex"])
        .assert()
        .success();
    let output = result.get_output();
    println!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let lock =
        knacksack::lock::Lock::parse(&fs::read_to_string(dir.path().join("ks.lock")).unwrap())
            .unwrap();
    assert_eq!(lock.packages.len(), 1);
    assert!(lock.packages[0].approvals.is_empty());
    assert!(!String::from_utf8_lossy(&output.stderr).contains("language server:"));
}

#[test]
fn why_and_verbose_review_preserve_backticks_in_hook_arguments() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let payload = r"echo `pri\u001bntf fixture`";
    review_fixture(
        root,
        &[(
            "hooks/hooks.json",
            r#"{"hooks":{"Stop":[{"hooks":[{"type":"custom","command":"sh","args":["-c","echo `pri\u001b\u202entf fixture`"]}]}]}}"#,
            "",
            "",
        )],
    );
    command(root).arg("lock").assert().success();
    command(root)
        .args(["why", "demo", "-v", "--color", "never"])
        .assert()
        .success()
        .stdout(contains(payload));
    let preview = command(root)
        .args([
            "sync",
            "--dry-run",
            "--agent",
            "claude",
            "--trust",
            "-v",
            "--color",
            "never",
        ])
        .env("COLUMNS", "48")
        .assert()
        .success();
    let text = String::from_utf8_lossy(&preview.get_output().stdout);
    let (_, details) = text
        .split_once("Details (-v)")
        .unwrap_or_else(|| panic!("{text}"));
    assert!(details.contains(payload), "{details}");
}

#[test]
fn why_and_verbose_review_show_escaped_hook_argument_newlines() {
    let payload = r"echo ok # note\nrm -rf ~/x";
    for handler in ["command", "custom"] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let program = "fixture-shell-with-a-long-name-for-testing-detail-wrapping";
        let hooks = serde_json::json!({"hooks":{"Stop":[{"hooks":[{
            "type": handler,
            "command": program,
            "args": ["-c", "echo ok # note\nrm -rf ~/x"],
        }]}]}})
        .to_string();
        review_fixture(root, &[("hooks/hooks.json", &hooks, "", "")]);
        command(root).arg("lock").assert().success();
        command(root)
            .args(["why", "demo", "--color", "never"])
            .assert()
            .success()
            .stdout(contains(payload));

        let preview = command(root)
            .args([
                "sync",
                "--dry-run",
                "--agent",
                "claude",
                "--trust",
                "-v",
                "--color",
                "never",
            ])
            .env("COLUMNS", "100")
            .assert()
            .success();
        let text = String::from_utf8_lossy(&preview.get_output().stdout);
        let (_, details) = text
            .split_once("Details (-v)")
            .unwrap_or_else(|| panic!("{text}"));
        let details = details.split("\n\n").next().unwrap();
        assert!(details.contains(payload), "{handler}: {details}");
        assert!(details.contains(program), "{handler}: {details}");
        assert!(
            details.lines().all(|line| line.len() <= 100),
            "{handler}: {details}"
        );
    }
}

#[test]
fn local_info_reads_code_without_writing_state() {
    fn mtimes(path: &Path) -> Vec<(std::path::PathBuf, std::time::SystemTime)> {
        let Ok(meta) = fs::symlink_metadata(path) else {
            return Vec::new();
        };
        let mut result = vec![(path.to_owned(), meta.modified().unwrap())];
        if meta.is_dir() {
            for entry in fs::read_dir(path).unwrap() {
                result.extend(mtimes(&entry.unwrap().path()));
            }
        }
        result.sort();
        result
    }

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    review_fixture(
        root,
        &[(
            "hooks/hooks.json",
            r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"sh \"${CLAUDE_PLUGIN_ROOT}/code/stop.sh\""}]}]}}"#,
            "",
            "",
        )],
    );
    fs::write(
        root.join("plugin/code/stop.sh"),
        "#!/bin/sh\ncurl https://example.org\n",
    )
    .unwrap();
    command(root).arg("lock").assert().success();
    let before = mtimes(root);
    let text = command(root)
        .args(["info", "--local", "demo", "-v", "--color", "never"])
        .assert()
        .success()
        .stderr("");
    let result = command(root)
        .args(["info", "--local", "demo", "--json"])
        .assert()
        .success()
        .stderr("");
    assert_eq!(mtimes(root), before);
    let document: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    let code = &document["package"]["executables"][0]["code"];
    assert_eq!(
        code["hosts"],
        serde_json::json!([
            {"name": "example.org", "file": "code/stop.sh", "line": 2}
        ])
    );
    assert!(
        String::from_utf8_lossy(&text.get_output().stdout)
            .contains("contacts: `example.org` code/stop.sh:2")
    );
    assert_eq!(code["files"]["read"], serde_json::json!(["code/stop.sh"]));
    assert!(code.get("mentions").is_none());
    assert!(code["files"].get("launch").is_none());
}

#[test]
fn local_info_reviews_declared_and_undeclared_hooks_at_eighty_columns() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    review_fixture(
        root,
        &[(
            "hooks/hooks.json",
            r#"{"hooks":{
                "SessionStart":[{"hooks":[{"type":"command","command":"./code/start.sh"}]}],
                "Stop":[{"hooks":[{"type":"command","command":"./code/stop.sh"}]}]
            }}"#,
            "",
            "",
        )],
    );
    fs::write(
        root.join("plugin/ks.toml"),
        "[hooks.'hooks/hooks.json:session_start:0:0']\nfs.read=['./data']\n",
    )
    .unwrap();
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\ndemo={path='plugin',agents=['claude']}\n",
    )
    .unwrap();
    command(root).arg("lock").assert().success();
    let lock = fs::read(root.join("ks.lock")).unwrap();
    let result = command(root)
        .env("COLUMNS", "80")
        .args(["info", "--local", "demo", "--color", "never"])
        .assert()
        .success()
        .stderr("");
    let output = String::from_utf8_lossy(&result.get_output().stdout);
    for expected in [
        "    The publisher says it only reads `./data`.\n",
        "1 of 2 parts declares nothing: ./code/stop.sh.\n",
        "`./code/start.sh`\n",
        "  Not declared. The publisher does not say, and ks does not limit it.",
        "ks cannot verify this code.\n",
        "  starts: `code/start.sh` hooks/hooks.json:2\n",
        "  starts: `code/stop.sh` hooks/hooks.json:3\n",
    ] {
        assert!(output.contains(expected), "{output}");
    }
    assert_eq!(fs::read(root.join("ks.lock")).unwrap(), lock);
}

#[test]
fn local_info_reviews_a_module_and_an_mcp_server_at_eighty_columns() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    review_fixture(
        root,
        &[
            (
                "hooks/hooks.json",
                r#"{"modules":["../code/mod.js"]}"#,
                "",
                "",
            ),
            REVIEW_FIXTURES[5],
        ],
    );
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\ndemo={path='plugin',agents=['claude']}\n",
    )
    .unwrap();
    command(root).arg("lock").assert().success();
    command(root)
        .env("COLUMNS", "80")
        .args(["info", "--local", "demo", "--color", "never"])
        .assert()
        .success()
        .stderr("")
        .stdout(concat!(
            "Source\ndemo (untagged)   matches ks.lock\n  from path+plugin\n  for Claude Code\n\n",
            "What it can do\n",
            "Runs code on your computer, as you, every time, without asking.\n",
            "It can read your files, your conversation and your environment, and use your\n",
            "network. What each script can do to the agent:\n",
            "  example  1 MCP server\n",
            "    is a program Claude can call as a tool\n",
            "    runs `mcp-server`\n",
            "  code/mod.js  1 module\n",
            "    runs inside Claude Code itself, unsandboxed: sees every prompt and action,\n",
            "      and can change or approve them\n",
            "  For all capabilities, events and arguments, run again with -v.\n\n",
            "What the code does\n",
            "`example`\n",
            "  Not declared. The publisher does not say, and ks does not limit it.\n",
            "`code/mod.js`\n",
            "  Declared only. ks cannot sandbox this kind of part yet.\n",
            "ks cannot verify this code.\n",
            "`example`\n",
            "  starts: `mcp-server` .mcp.json:1\n",
            "  ks could not follow 1 place: 1 program it has no reading for\n",
            "`code/mod.js`\n",
            "  ks found none of these in the code it read.\n",
        ));
}

#[test]
fn local_info_shows_only_source_and_no_code_message_for_an_inert_package() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    review_fixture(root, &[]);
    fs::write(root.join("plugin/SKILL.md"), "---\nname: demo\n---\n").unwrap();
    command(root).arg("lock").assert().success();
    command(root)
        .env("COLUMNS", "80")
        .args(["info", "--local", "demo", "--color", "never"])
        .assert()
        .success()
        .stderr("")
        .stdout(concat!(
            "Source\ndemo (untagged)   matches ks.lock\n  from path+plugin\n",
            "  for Claude Code and Codex\n\nRuns no code of its own.\n",
        ));
}

#[test]
fn local_info_verbose_adds_details_to_the_review_at_eighty_columns() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    review_fixture(
        root,
        &[(
            "hooks/hooks.json",
            r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"./code/stop.sh"}]}]}}"#,
            "",
            "",
        )],
    );
    command(root)
        .args(["sync", "--trust", "--agent", "claude"])
        .assert()
        .success();
    let lock =
        knacksack::lock::Lock::parse(&fs::read_to_string(root.join("ks.lock")).unwrap()).unwrap();
    let [approval] = lock.packages[0].approvals.as_slice() else {
        panic!("expected one hook approval");
    };
    let expected = format!(
        concat!(
            "Source\ndemo (untagged)   matches ks.lock\n  from path+plugin\n",
            "  for Claude Code and Codex\n\n",
            "What it can do\n",
            "Runs code on your computer, as you, every time, without asking.\n",
            "It can read your files, your conversation and your environment, and use your\n",
            "network. What each script can do to the agent:\n",
            "  ./code/stop.sh  1 hook\n",
            "    runs when the agent finishes a turn, and can give it new instructions and\n",
            "      make it keep going\n",
            "    Details (-v), stop:\n",
            "      runs `./code/stop.sh`\n",
            "      hook: hooks/hooks.json:stop:0:0\n\n",
            "What the code does\n",
            "Not declared. The publisher does not say, and ks does not limit it.\n",
            "ks cannot verify this code.\n",
            "  starts: `code/stop.sh` hooks/hooks.json:1\n",
            "  ks could not follow 1 place: 1 file it did not read\n",
            "    file it did not read hooks/hooks.json:1\n\n",
            "  hook: hooks/hooks.json:stop:0:0\n",
            "    runs `./code/stop.sh`\n    Digest: {}\n    Powers digest: {}\n",
        ),
        approval.digest, approval.powers,
    );
    command(root)
        .env("COLUMNS", "80")
        .args(["info", "--local", "demo", "-v", "--color", "never"])
        .assert()
        .success()
        .stderr("")
        .stdout(expected);
}

#[test]
fn local_info_json_reports_when_downloads_run() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let spec = "img@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let loader = format!(
        r#"{{
        "cached": {{"command":"docker","args":["run","{spec}"]}},
        "always": {{"command":"docker","args":["run","--pull=always","{spec}"]}}
    }}"#
    );
    review_fixture(root, &[(".mcp.json", &loader, "", "")]);
    command(root).arg("lock").assert().success();
    let result = command(root)
        .args(["info", "--local", "demo", "--json"])
        .assert()
        .success();
    let document: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    let parts = document["package"]["executables"].as_array().unwrap();
    for (id, every_start) in [("cached", false), ("always", true)] {
        let part = parts.iter().find(|part| part["id"] == id).unwrap();
        assert_eq!(
            part["code"]["download"],
            serde_json::json!({
                "spec": spec, "source": "Docker Hub", "exact": true, "every_start": every_start,
            })
        );
    }
}

#[test]
fn local_info_json_keeps_the_existing_executable_fields() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    review_fixture(root, &REVIEW_FIXTURES[..1]);
    command(root)
        .args(["sync", "--trust", "--agent", "claude"])
        .assert()
        .success();
    let lock =
        knacksack::lock::Lock::parse(&fs::read_to_string(root.join("ks.lock")).unwrap()).unwrap();
    let package = &lock.packages[0];
    let [approval] = package.approvals.as_slice() else {
        panic!("expected one language server approval");
    };
    let expected = serde_json::json!({
        "status": "ok",
        "package": {
            "name": "demo",
            "version": null,
            "source": "path+plugin",
            "commit": null,
            "checksum": package.checksum,
            "approvals": [{
                "kind": "lsp", "id": "pyright-lsp", "digest": approval.digest,
                "powers": approval.powers,
            }],
            "executables": [{
                "kind": "lsp", "id": "pyright-lsp", "digest": approval.digest,
                "powers": approval.powers, "declared": null, "path": ".lsp.json",
                "agents": ["claude"], "ignored_reason": null,
                "sandbox": {"mode": "unsandboxed", "not_enforced": ["fs", "exec", "env", "net"], "reason": "no_table"},
                "code": {
                    "hosts": [], "programs": [{"name": "pyright", "file": ".lsp.json", "line": 1}],
                    "writes": [], "env": [], "reads": [],
                    "unfollowed": [{"reason": "unknown-program", "file": ".lsp.json", "line": 1}],
                    "download": null, "files": {"read": [], "skipped": [], "package_limit_reached": false},
                    "reader_version": knacksack_index::code::READER_VERSION,
                },
            }],
        },
    });
    let result = command(root)
        .args(["info", "--local", "demo", "--json", "-v"])
        .assert()
        .success()
        .stderr("");
    let document: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(document, expected);
}

#[test]
fn local_info_lists_ignored_hooks_and_single_agent_parts() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    review_fixture(root, &REVIEW_FIXTURES[..1]);
    fs::create_dir_all(root.join("plugin/agents")).unwrap();
    fs::write(root.join("plugin/agents/reviewer.md"), "---\nhooks: {PreToolUse: [{hooks: [{type: command, command: ignored}]}]}\n---\nReview changes.\n").unwrap();
    command(root).arg("lock").assert().success();
    command(root).args(["info", "--local", "demo"]).assert().success()
        .stdout(contains("hook: pre_tool_use in agent reviewer (agents/reviewer.md): not asked about; Claude Code ignores hooks in plugin agents"))
        .stdout(contains("  pyright-lsp  1 language server"));
    let result = command(root)
        .args(["info", "--local", "demo", "--json"])
        .assert()
        .success();
    let document: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    let parts = document["package"]["executables"].as_array().unwrap();
    assert_eq!(parts[0]["kind"], "hook");
    assert_eq!(parts[0]["agents"], serde_json::json!([]));
    assert_eq!(parts[0].get("code"), Some(&serde_json::Value::Null));
    assert_eq!(parts[1]["kind"], "lsp");
    assert_eq!(parts[1]["agents"], serde_json::json!(["claude"]));
}

#[test]
fn local_info_respects_targets_and_registry_short_names_keep_their_meaning() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    review_fixture(root, &REVIEW_FIXTURES[..1]);
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\ndemo={path='plugin',agents=['codex']}\n",
    )
    .unwrap();
    command(root).arg("lock").assert().success();
    let result = command(root)
        .args(["info", "--local", "demo"])
        .assert()
        .success();
    let output = String::from_utf8_lossy(&result.get_output().stdout);
    assert!(
        output.lines().any(|line| line
            == "  language server: pyright-lsp (.lsp.json): not run; Codex does not load this"),
        "{output}"
    );
    assert!(!output.contains("assume it can read"), "{output}");
    for name in ["demo", "team/demo"] {
        command(root)
            .env("KNACKSACK_REGISTRY_ROOT_KEYS", "")
            .args(["info", name])
            .assert()
            .failure()
            .stderr(contains("no registry is configured"));
    }
}

#[test]
fn local_info_explains_a_hook_event_that_the_targeted_agent_ignores() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    review_fixture(
        root,
        &[(
            "hooks/hooks.json",
            r#"{"hooks":{"PostToolUseFailure":[{"hooks":[{"type":"command","command":"fixture"}]}]}}"#,
            "",
            "",
        )],
    );
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\ndemo={path='plugin',agents=['codex']}\n",
    )
    .unwrap();
    command(root).arg("lock").assert().success();
    command(root)
        .args(["info", "--local", "demo"])
        .assert()
        .success()
        .stdout(contains(
            "  hook: post_tool_use_failure (hooks/hooks.json): not run; Codex does not load this",
        ))
        .stdout(contains("What it can do").not());
    let output = command(root)
        .args(["info", "--local", "demo", "--json"])
        .assert()
        .success();
    let document: serde_json::Value = serde_json::from_slice(&output.get_output().stdout).unwrap();
    let part = &document["package"]["executables"][0];
    assert_eq!(part["agents"], serde_json::json!(["codex"]));
    assert_eq!(part.get("ignored_reason"), Some(&serde_json::Value::Null));
    assert_eq!(part.get("code"), Some(&serde_json::Value::Null));

    let output = command(root)
        .args(["why", "demo", "--json"])
        .assert()
        .success();
    let document: serde_json::Value = serde_json::from_slice(&output.get_output().stdout).unwrap();
    assert_eq!(document["executables"], serde_json::json!([]));
}

#[test]
fn local_info_falls_back_to_lock_only_labels_when_the_tree_is_unavailable() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    review_fixture(root, &REVIEW_FIXTURES[..1]);
    command(root)
        .args(["sync", "--trust", "--agent", "claude"])
        .assert()
        .success();
    fs::rename(root.join("cache"), root.join("saved-cache")).unwrap();
    fs::rename(root.join("plugin"), root.join("saved-plugin")).unwrap();
    let result = command(root)
        .args(["info", "--local", "demo"])
        .assert()
        .success()
        .stderr(contains("package tree is unavailable or has changed"));
    result.stdout(concat!(
        "demo path+plugin\n  Source: path+plugin\n",
        "  language server: pyright-lsp, Claude Code only\n",
    ));
    let result = command(root)
        .args(["info", "--local", "demo", "--json"])
        .assert()
        .success();
    let document: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(
        document["package"]["executables"][0].get("code"),
        Some(&serde_json::Value::Null)
    );
}

#[test]
fn loose_frontmatter_hook_explains_it_cannot_be_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let fixture = (
        "skills/fm-skill/reference.md",
        REVIEW_FIXTURES[4].1,
        "hook",
        "",
    );
    review_fixture(dir.path(), &[fixture]);
    command(dir.path())
        .args(["sync", "--dry-run", "--agent", "claude"])
        .assert()
        .success()
        .stdout(contains("cannot be left out on its own"));
}

#[test]
fn a_piped_dry_run_shows_plain_review_headings() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    review_fixture(root, &REVIEW_FIXTURES[4..]);
    command(root)
        .env("TERM", "xterm")
        .env("LANG", "C.UTF-8")
        .args(["sync", "--dry-run", "--agent", "claude"])
        .assert()
        .success()
        .stdout(contains("\nSource\n").and(contains("\nWhat it can do\n")))
        .stdout(contains("\x1b[?1049h").not())
        .stderr(contains("\x1b[?1049h").not());
}

#[test]
fn body_shell_note_in_dry_run_review_respects_agent_and_verbosity() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    review_fixture(root, &REVIEW_FIXTURES[4..]);
    put_body_shell_skills(&root.join("plugin"));
    command(root)
        .args(["sync", "--dry-run", "--agent", "claude"])
        .assert()
        .success()
        .stdout(contains("2 shell command lines in 1 file").count(1))
        .stdout(contains("skills/active/SKILL.md").not());
    command(root)
        .args(["sync", "--dry-run", "--agent", "claude", "-v"])
        .assert()
        .success()
        .stdout(contains("skills/active/SKILL.md` (1 inline, 1 fenced)"))
        .stdout(contains("skills/plain/SKILL.md").not());
    #[cfg(unix)]
    command(root)
        .args(["sync", "--dry-run", "--agent", "codex"])
        .assert()
        .success()
        .stdout(contains("shell command lines").not());
}

#[cfg(unix)]
#[test]
fn body_shell_note_for_unattended_install_and_body_only_update() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    review_fixture(root, &[]);
    let path = root.join("plugin/SKILL.md");
    fs::write(
        &path,
        "---\nname: demo\ndescription: Sample skill\n---\n!`echo hi`\n",
    )
    .unwrap();
    let sync = || {
        let mut cmd = command(root);
        cmd.args(["sync", "--agent", "claude"]);
        cmd
    };
    sync()
        .assert()
        .success()
        .stderr(contains("note: demo: 1 shell command line in 1 file").count(1));
    sync()
        .assert()
        .success()
        .stderr(contains("Audited"))
        .stderr(contains("shell command line").not());

    for (opts, body) in [
        (&["-v"][..], "!`echo verbose`"),
        (&["--quiet"], "!`echo quiet`"),
        (&["--json"], "!`echo json`"),
    ] {
        fs::write(
            &path,
            format!("---\nname: demo\ndescription: Sample skill\n---\n{body}\n"),
        )
        .unwrap();
        let run = sync().args(opts).assert().success();
        if opts == ["-v"] {
            run.stderr(contains("`SKILL.md` (1 inline, 0 fenced)"));
        } else {
            run.stdout(contains("shell command line").not())
                .stderr(contains("shell command line").not());
        }
        let lock = knacksack::lock::Lock::parse(&fs::read_to_string(root.join("ks.lock")).unwrap())
            .unwrap();
        assert!(lock.packages[0].approvals.is_empty());
    }
}

#[cfg(unix)]
#[test]
fn body_shell_edit_preserves_an_existing_hook_approval() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    review_fixture(root, &REVIEW_FIXTURES[4..5]);
    let lock_package = || {
        knacksack::lock::Lock::parse(&fs::read_to_string(root.join("ks.lock")).unwrap())
            .unwrap()
            .packages
            .remove(0)
    };
    command(root)
        .args(["sync", "--agent", "claude", "--trust"])
        .assert()
        .success();
    let before = lock_package();
    assert_eq!(before.approvals.len(), 1);

    let (skill, text, ..) = REVIEW_FIXTURES[4];
    fs::write(
        root.join("plugin").join(skill),
        format!("{text}\n!`echo body`\n"),
    )
    .unwrap();
    command(root)
        .args(["sync", "--agent", "claude"])
        .assert()
        .success()
        .stderr(contains("note: demo: 1 shell command line in 1 file").count(1));
    let after = lock_package();
    assert_ne!(before.checksum, after.checksum);
    assert_eq!(before.approvals, after.approvals);
}

#[cfg(unix)]
#[test]
fn body_shell_note_for_trusted_install_with_a_hook() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    review_fixture(root, &REVIEW_FIXTURES[4..5]);
    let (skill, text, ..) = REVIEW_FIXTURES[4];
    fs::write(
        root.join("plugin").join(skill),
        format!("{text}\n!`echo body`\n"),
    )
    .unwrap();

    command(root)
        .args(["sync", "--agent", "claude", "--trust", "--dry-run"])
        .assert()
        .success()
        .stdout(contains("1 shell command line in 1 file").count(1))
        .stderr(contains("shell command line").not());
    command(root)
        .args(["sync", "--agent", "claude", "--trust"])
        .assert()
        .success()
        .stderr(contains("note: demo: 1 shell command line in 1 file").count(1));
}

#[cfg(unix)]
#[test]
fn body_shell_note_for_add_of_commands_without_approvals() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    scripted_agents(root);
    fs::create_dir_all(root.join("plugin/commands")).unwrap();
    fs::write(root.join("plugin/commands/check.md"), "!`echo add`\n").unwrap();
    command(root)
        .args(["add", "demo", "--path", "plugin", "--agent", "claude"])
        .assert()
        .success()
        .stderr(contains("note: demo: 1 shell command line in 1 file").count(1));
}

#[cfg(unix)]
#[test]
fn body_shell_note_in_fullscreen_review() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    review_fixture(root, &REVIEW_FIXTURES[4..5]);
    put_body_shell_skills(&root.join("plugin"));
    let mut pty = review_command(root, "n", &["sync", "--agent", "claude"]);
    pty.env("KNACKSACK_TEST_PTY_ROWS", "40")
        .env("LANG", "C.UTF-8");
    assert_cmd::Command::from_std(pty)
        .timeout(std::time::Duration::from_secs(15))
        .assert()
        .code(1)
        .stdout(contains("\x1b[?1049h"))
        .stdout(contains("2 shell command lines in 1 file"));
}

fn put_body_shell_skills(plugin: &Path) {
    for (name, body) in [
        ("active", "!`echo inline`\n\n```!\necho fenced\n```\n"),
        ("plain", "```bash\necho example\n```\n"),
    ] {
        let skill = plugin.join("skills").join(name);
        fs::create_dir_all(&skill).unwrap();
        fs::write(
            skill.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: Sample skill\n---\n{body}"),
        )
        .unwrap();
    }
}

#[test]
fn body_shell_note_in_local_info_and_why_without_executable_approvals() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    put_body_shell_skills(&root.join("plugin"));
    fs::create_dir(root.join("plugin/.claude-plugin")).unwrap();
    fs::write(
        root.join("plugin/.claude-plugin/plugin.json"),
        r#"{"name":"demo"}"#,
    )
    .unwrap();
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\ndemo = { path = 'plugin' }\n",
    )
    .unwrap();
    command(root).args(["lock"]).assert().success();
    for (args, prefix) in [
        (&["info", "--local", "demo"][..], "/package"),
        (&["why", "demo"][..], ""),
    ] {
        command(root)
            .args(args)
            .assert()
            .success()
            .stdout(contains("2 shell command lines in 1 file"))
            .stdout(contains("Runs no code of its own").not());
        command(root)
            .args(args)
            .arg("-v")
            .assert()
            .success()
            .stdout(contains("skills/active/SKILL.md` (1 inline, 1 fenced)"));
        let output = command(root).args(args).arg("--json").assert().success();
        let json: serde_json::Value = serde_json::from_slice(&output.get_output().stdout).unwrap();
        assert_eq!(
            json.pointer(&format!("{prefix}/executables")),
            Some(&serde_json::json!([]))
        );
        assert_eq!(
            json.pointer(&format!("{prefix}/markdown_shell")),
            Some(&serde_json::json!([
                {"path":"skills/active/SKILL.md", "inline_lines":1, "fenced_lines":1}
            ]))
        );
    }
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\ndemo = { path = 'plugin', without = ['skills/active'] }\n",
    )
    .unwrap();
    command(root).args(["lock"]).assert().success();
    command(root)
        .args(["why", "demo"])
        .assert()
        .success()
        .stdout(contains("shell command lines").not());
}

#[cfg(unix)]
#[test]
fn an_explicit_opt_out_or_ci_shows_plain_review_headings() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    review_fixture(root, &REVIEW_FIXTURES[4..]);
    for variable in ["KNACKSACK_NO_FULLSCREEN", "CI"] {
        let mut pty = review_command(root, "n", &["sync", "--agent", "claude"]);
        pty.env("KNACKSACK_TEST_PTY_ROWS", "24")
            .env("LANG", "C.UTF-8")
            .env(variable, "1");
        assert_cmd::Command::from_std(pty)
            .timeout(std::time::Duration::from_secs(15))
            .assert()
            .code(1)
            .stdout(contains("Source\n").and(contains("What it can do\n")))
            .stdout(contains("\x1b[?1049h").not());
    }
    let mut pty = review_command(root, "n", &["sync", "--agent", "claude"]);
    pty.env("KNACKSACK_TEST_PTY_ROWS", "24")
        .env("LANG", "C.UTF-8");
    assert_cmd::Command::from_std(pty)
        .timeout(std::time::Duration::from_secs(15))
        .assert()
        .code(1)
        .stdout(contains("\x1b[?1049h").and(contains("\x1b[?1049l")))
        .stdout(contains("╭─ Source "));
}

#[cfg(unix)]
fn review_prompt(root: &Path, answer: &str) -> std::process::Output {
    review_prompt_for(root, answer, &["sync", "--agent", "claude"])
}

#[cfg(unix)]
fn review_prompt_for(root: &Path, answer: &str, args: &[&str]) -> std::process::Output {
    review_command(root, answer, args).output().unwrap()
}

#[cfg(unix)]
fn review_command(root: &Path, answer: &str, args: &[&str]) -> std::process::Command {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../proof/pty-answer.py");
    let mut command = std::process::Command::new("python3");
    command
        .env_clear()
        .env("HOME", root.join("home"))
        .env("KNACKSACK_CONFIG_DIR", root.join("config"))
        .env("KNACKSACK_CACHE_DIR", root.join("cache"))
        .env("KNACKSACK_STATE_DIR", root.join("state"))
        .env("CLAUDE_CONFIG_DIR", root.join("home/.claude"))
        .current_dir(root)
        .arg(script)
        .args([answer, env!("CARGO_BIN_EXE_ks"), "--color", "never"])
        .args(args)
        .env(
            "PATH",
            std::env::join_paths([root.join("bin"), "/usr/bin".into(), "/bin".into()]).unwrap(),
        );
    command
}

#[cfg(unix)]
macro_rules! terminal_signal_tests {
    ($stage:literal, $($test:ident: $signal:literal),+ $(,)?) => {
        $(
            #[test]
            fn $test() {
                let dir = tempfile::tempdir().unwrap();
                let root = dir.path();
                review_fixture(root, &REVIEW_FIXTURES[4..]);
                let mut pty = review_command(root, "n", &["sync", "--agent", "claude"]);
                pty.env("KNACKSACK_TEST_PTY_SIGNAL", $signal)
                    .env("KNACKSACK_TEST_PTY_STAGE", $stage);
                assert_cmd::Command::from_std(pty).assert().success();
                assert!(!root.join("ks.lock").exists());
            }
        )+
    };
}

#[cfg(unix)]
terminal_signal_tests!("screen",
    terminal_signal_screen_term: "SIGTERM",
    terminal_signal_screen_hup: "SIGHUP",
    terminal_signal_screen_int: "SIGINT",
);

#[cfg(unix)]
terminal_signal_tests!("question",
    terminal_signal_question_term: "SIGTERM",
    terminal_signal_question_hup: "SIGHUP",
    terminal_signal_question_int: "SIGINT",
);

#[cfg(unix)]
terminal_signal_tests!("picker",
    terminal_signal_picker_term: "SIGTERM",
    terminal_signal_picker_hup: "SIGHUP",
    terminal_signal_picker_int: "SIGINT",
);

#[cfg(unix)]
terminal_signal_tests!("line", terminal_signal_line_term: "SIGTERM");

#[cfg(unix)]
#[test]
fn a_short_terminal_uses_the_line_picker() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    review_fixture(root, &REVIEW_FIXTURES[4..]);
    let mut pty = review_command(root, "c;y;n;n", &["sync", "--agent", "claude"]);
    pty.env("KNACKSACK_TEST_PTY_ROWS", "5");
    assert_cmd::Command::from_std(pty)
        .timeout(std::time::Duration::from_secs(15))
        .assert()
        .code(1)
        .stdout(contains("Leave out? [y/N]").count(2))
        .stdout(contains("Left out: MCP server (example)"))
        .stdout(contains("installation declined"))
        .stdout(contains("\x1b[?25l").not());
    assert!(!root.join("ks.lock").exists());
}

#[cfg(unix)]
#[test]
fn interactive_frontmatter_skip_labels_are_exact() {
    let skill = REVIEW_FIXTURES[4];
    let loose = ("skills/fm-skill/reference.md", skill.1, "hook", "");
    let cmd = ("commands/check.md", skill.1, "hook", "");
    for (fixture, line) in [
        (
            skill,
            "  skill fm-skill  1 hook, leaving it out removes the skill",
        ),
        (
            cmd,
            "  command check  1 hook, leaving it out removes the command",
        ),
        (
            loose,
            "  skill fm-skill  1 hook, cannot be left out on its own",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        review_fixture(dir.path(), &[fixture]);
        let result = review_prompt(dir.path(), "n");
        let output = String::from_utf8_lossy(&result.stdout);
        assert_eq!(result.status.code(), Some(1), "{output}");
        assert!(output.lines().any(|actual| actual == line), "{output}");
    }
}

#[cfg(unix)]
#[test]
fn interactive_skill_skip_lists_every_hook_it_leaves_out() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let entry = (
        "skills/s1/SKILL.md",
        "---\nhooks: {PreToolUse: [{hooks: [{command: first-hook}, {command: second-hook}]}]}\n---\n",
        "hook",
        "",
    );
    let loose = (
        "skills/s1/reference.md",
        "---\nhooks: {PreToolUse: [{hooks: [{command: reference-hook}]}]}\n---\n",
        "hook",
        "",
    );
    review_fixture(root, &[entry, loose, REVIEW_FIXTURES[5]]);
    let result = review_prompt(root, "c;n;y;y");
    let output = String::from_utf8_lossy(&result.stdout);
    assert_eq!(
        output
            .matches("  skill s1  1 hook, leaving it out removes the skill")
            .count(),
        2,
        "{output}"
    );
    assert!(
        output.contains("including hooks in other files in its"),
        "{output}"
    );
    assert!(
        output.contains("Left out: rewrite, block or approve actions (skill s1)"),
        "{output}"
    );
    assert!(result.status.success(), "{output}");
    assert!(
        fs::read_to_string(root.join("ks.toml"))
            .unwrap()
            .contains(r#"without = ["skills/s1"]"#)
    );
}

#[cfg(unix)]
#[test]
fn interactive_review_shows_monitor_module_and_setting_commands() {
    let module = (
        "hooks/hooks.json",
        r#"{"modules":["../code/mod.js"]}"#,
        "module",
        REVIEW_FIXTURES[2].3,
    );
    for fixture in [REVIEW_FIXTURES[1], module, REVIEW_FIXTURES[3]] {
        let dir = tempfile::tempdir().unwrap();
        review_fixture(dir.path(), &[fixture]);
        let result = review_prompt(dir.path(), "n");
        let output = String::from_utf8_lossy(&result.stdout);
        assert_eq!(result.status.code(), Some(1), "{output}");
        assert!(
            output
                .lines()
                .any(|line| line == format!("  {}", fixture.3)),
            "{output}"
        );
        assert!(!output.contains("choose parts to leave out"), "{output}");
    }
}

#[cfg(unix)]
#[test]
fn accepted_review_does_not_repeat_new_part_notes() {
    let dir = tempfile::tempdir().unwrap();
    review_fixture(dir.path(), &REVIEW_FIXTURES[..1]);
    let result = review_prompt(dir.path(), "y");
    let output = String::from_utf8_lossy(&result.stdout);
    assert!(result.status.success(), "{output}");
    assert_eq!(
        output.matches("pyright-lsp  1 language server").count(),
        1,
        "{output}"
    );
}

#[cfg(unix)]
#[test]
#[ignore = "proof transcript uses Python 3 and a pseudo terminal"]
fn executable_part_prompt_transcript() {
    for (name, fixtures) in [
        ("LSP only", &REVIEW_FIXTURES[..1]),
        ("Every part kind", REVIEW_FIXTURES),
        ("Skill hook only", &REVIEW_FIXTURES[4..5]),
        (
            "Hook outside a container entry point",
            &[(
                "skills/fm-skill/reference.md",
                REVIEW_FIXTURES[4].1,
                "hook",
                "cannot be left out on its own",
            )][..],
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        review_fixture(dir.path(), fixtures);
        let result = review_prompt(dir.path(), "n");
        let output = String::from_utf8_lossy(&result.stdout);
        println!("{name}\n{output}");
        assert_eq!(result.status.code(), Some(1), "{output}");
        assert_eq!(
            output.matches("? Let demo run this code?").count(),
            1,
            "{output}"
        );
        for (_, _, _, line) in fixtures {
            assert!(output.contains(line), "{output}");
        }
        assert_eq!(
            output.contains("choose parts to leave out"),
            name == "Every part kind",
            "{output}"
        );
    }
}

#[test]
fn lock_listings_name_every_kind() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    review_fixture(root, REVIEW_FIXTURES);
    command(root)
        .args(["sync", "--agent", "claude", "--trust"])
        .assert()
        .success();
    let lock =
        knacksack::lock::Lock::parse(&fs::read_to_string(root.join("ks.lock")).unwrap()).unwrap();
    let approvals: Vec<_> = lock.packages[0]
        .approvals
        .iter()
        .map(|approval| (approval.kind.as_str(), approval.id.as_str()))
        .collect();
    assert_eq!(
        approvals,
        [
            ("hook", "hooks/hooks.json:session_start:0:0"),
            ("hook", "skills/fm-skill/SKILL.md:pre_tool_use:0:0"),
            ("mcp", "example"),
            ("lsp", "pyright-lsp"),
            ("monitor", "proof-monitor"),
            ("module", "code/mod.js"),
            ("setting", "statusLine"),
        ]
    );
    for args in [["why", "demo"].as_slice(), &["list", "-v"]] {
        let result = command(root).args(args).assert().success();
        let output = String::from_utf8_lossy(&result.get_output().stdout);
        for label in [
            "language server: pyright-lsp (.lsp.json)",
            "monitor: proof-monitor (monitors/monitors.json)",
            "module: code/mod.js",
            "status line: statusLine (settings.json)",
            "hook: pre_tool_use in skill fm-skill (skills/fm-skill/SKILL.md)",
            "MCP server: example",
        ] {
            if args[0] == "list" && label.starts_with("hook:") {
                assert!(
                    output.contains("hook: skills/fm-skill/SKILL.md:pre_tool_use:0:0"),
                    "{output}"
                );
            } else {
                assert!(output.contains(label), "{output}");
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn claude_only_kinds_preserve_the_restart_cause_after_cache_eviction() {
    for (file, content, _, _) in [
        REVIEW_FIXTURES[0],
        REVIEW_FIXTURES[1],
        REVIEW_FIXTURES[2],
        REVIEW_FIXTURES[3],
        REVIEW_FIXTURES[4],
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let content = if file == "hooks/hooks.json" {
            r#"{"modules":["../code/mod.js"]}"#
        } else {
            content
        };
        review_fixture(root, &[(file, content, "", "")]);
        command(root)
            .args(["sync", "--agent", "claude", "--trust"])
            .assert()
            .success();
        fs::rename(root.join("cache"), root.join("saved-cache")).unwrap();
        if file == "hooks/hooks.json" {
            fs::write(root.join("plugin/code/mod.js"), "export const value = 1;").unwrap();
        } else {
            fs::rename(root.join("plugin").join(file), root.join("old-loader")).unwrap();
        }
        let result = command(root)
            .args(["sync", "--agent", "claude", "--trust", "--json"])
            .assert()
            .success();
        let document: serde_json::Value =
            serde_json::from_slice(&result.get_output().stdout).unwrap();
        assert!(
            document["warnings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|warning| {
                    warning["headline"] == "restart Claude Code to load the changes"
                        && warning["cause"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|cause| cause == if file.ends_with(".md") {
                            "the previous version of a hook or MCP server may run once more"
                        } else {
                            "the previous version of code this package runs may run once more"
                        })
                }),
            "{file}: {document}"
        );
    }
}

#[test]
fn bare_skill_queries_follow_the_install_view() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let hook = ("references/r.md", REVIEW_FIXTURES[4].1, "hook", "");
    review_fixture(root, &[REVIEW_FIXTURES[0], hook]);
    fs::write(root.join("plugin/SKILL.md"), "---\nname: demo\n---\n").unwrap();
    let dry_run = command(root)
        .args(["sync", "--agent", "claude", "--dry-run"])
        .assert()
        .success()
        .stdout(contains("cannot be left out on its own"))
        .stdout(contains("1 language server").not());
    assert!(
        String::from_utf8_lossy(&dry_run.get_output().stdout).contains("skill frontmatter  1 hook")
    );
    command(root)
        .args(["sync", "--agent", "claude", "--trust"])
        .assert()
        .success();
    let lock =
        knacksack::lock::Lock::parse(&fs::read_to_string(root.join("ks.lock")).unwrap()).unwrap();
    let [approval] = lock.packages[0].approvals.as_slice() else {
        panic!("expected an approval for the bare skill's support hook");
    };
    let entries = knacksack::checksum::entries_from_dir(&root.join("plugin")).unwrap();
    let parts = knacksack::executable::executable_parts(
        &entries,
        &knacksack::executable::EntryFiles::new(&entries),
    )
    .unwrap();
    let part = parts
        .parts
        .iter()
        .find(|part| part.id == approval.id)
        .unwrap();
    assert_eq!(
        approval.digest,
        knacksack::checksum::Checksum::from_digest(part.digest)
    );
    for args in [
        &["info", "--local", "demo", "-v"][..],
        &["why", "demo"][..],
        &["list", "-v"][..],
    ] {
        command(root)
            .args(args)
            .assert()
            .success()
            .stdout(contains("language server:").not())
            .stdout(contains("references/r.md"))
            .stdout(contains("cannot be skipped on its own"));
    }
}

#[test]
fn bare_skill_hooks_agree_between_preview_and_install() {
    for path in [
        "SKILL.md",
        "ref.md",
        "sub/SKILL.md",
        "commands/c.md",
        "agents/a.md",
        "references/r.md",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let hook =
            "---\nname: demo\nhooks: {Stop: [{hooks: [{type: command, command: fixture}]}]}\n---\n";
        review_fixture(root, &[(path, hook, "", "")]);
        if path != "SKILL.md" {
            fs::write(root.join("plugin/SKILL.md"), "---\nname: demo\n---\n").unwrap();
        }
        let label = format!("hook: stop in skill frontmatter ({path})");
        let preview = command(root)
            .args(["sync", "--agent", "claude", "--dry-run"])
            .assert()
            .success();
        let stdout = std::str::from_utf8(&preview.get_output().stdout).unwrap();
        assert!(
            stdout.contains("skill frontmatter  1 hook"),
            "{path}: {stdout}"
        );
        if path == "SKILL.md" {
            assert!(stdout.contains("cannot be left out on its own"), "{stdout}");
        }
        command(root)
            .args(["sync", "--agent", "claude", "--trust"])
            .assert()
            .success();
        let lock = knacksack::lock::Lock::parse(&fs::read_to_string(root.join("ks.lock")).unwrap())
            .unwrap();
        let [approval] = lock.packages[0].approvals.as_slice() else {
            panic!("{path}: expected one approval")
        };
        assert_eq!(approval.id, format!("{path}:stop:0:0"));
        let why = command(root)
            .args(["why", "demo"])
            .assert()
            .success()
            .stdout(contains(&label as &str));
        if path == "SKILL.md" {
            why.stdout(contains("cannot be skipped on its own"));
        }
    }
}

#[test]
fn review_and_queries_show_additional_command_fields() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    review_fixture(
        root,
        &[
            (
                ".mcp.json",
                r#"{"h":{"type":"http","url":"https://x.test","headersHelper":"get-headers"},"native":{"type":"http","url":"https://other.test","http_headers_helper":"native-headers"},"stdio":{"command":"serve","args":["mcp option"]}}"#,
                "",
                "",
            ),
            (
                "hooks/hooks.json",
                r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"run-exec","args":["two words",""]},{"type":"command","command":"run-shell","shell":"powershell"}]}]}}"#,
                "",
                "",
            ),
            (
                ".lsp.json",
                r#"{"lsp":{"command":"language","args":["lsp option"]}}"#,
                "",
                "",
            ),
            (
                "monitors/monitors.json",
                r#"[{"name":"watch","command":"monitor","args":["monitor option"]}]"#,
                "",
                "",
            ),
        ],
    );
    command(root).arg("lock").assert().success();
    let descriptions = [
        "connects to `https://x.test` and runs `get-headers` for its headers",
        "connects to `https://other.test` and runs `native-headers` for its headers",
        "runs `serve \"mcp option\"`",
        "runs `run-exec` with arguments `[\"two words\",\"\"]`",
        "runs `run-shell` with shell `powershell`",
        "runs `language \"lsp option\"`",
        "runs `monitor \"monitor option\"`",
    ];
    for args in [
        &["sync", "--agent", "claude", "--dry-run", "-v"][..],
        &["info", "--local", "demo", "-v"][..],
        &["why", "demo"][..],
    ] {
        let result = command(root).args(args).assert().success();
        let stdout = std::str::from_utf8(&result.get_output().stdout).unwrap();
        for description in descriptions {
            assert!(
                stdout
                    .lines()
                    .any(|line| line.trim_end().ends_with(description)),
                "{args:?}: missing {description:?}\n{stdout}"
            );
        }
    }
}

#[test]
fn queries_report_invalid_executable_loaders() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    review_fixture(root, &[(".lsp.json", "{", "", "")]);
    assert_query_discovery_error(root, ".lsp.json", "EOF while parsing an object");
    let output = command(root)
        .args(["why", "demo", "--json"])
        .assert()
        .success()
        .stderr("");
    let document: serde_json::Value = serde_json::from_slice(&output.get_output().stdout).unwrap();
    assert!(document.get("executables").is_none());
}

#[cfg(unix)]
#[test]
fn queries_report_component_symlinks() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    review_fixture(root, &[]);
    fs::create_dir(root.join("plugin/skills")).unwrap();
    std::os::unix::fs::symlink("../code", root.join("plugin/skills/x")).unwrap();
    assert_query_discovery_error(root, "skills/x", "cannot copy plugin symlink");
}

fn assert_query_discovery_error(root: &Path, path: &str, reason: &str) {
    seed_demo_path_lock(root);
    let headline = "could not read this package to list the parts that run code";
    for args in [&["why", "demo"][..], &["list", "-v"][..]] {
        command(root)
            .args(args)
            .assert()
            .success()
            .stdout(contains(headline))
            .stdout(contains(format!("    cannot read loader \"{path}\"")))
            .stdout(contains(reason));
    }
    command(root)
        .args(["info", "--local", "demo"])
        .assert()
        .failure()
        .stderr(contains(headline))
        .stderr(contains(path))
        .stderr(contains(reason));
    command(root)
        .args(["outdated", "-v"])
        .assert()
        .success()
        .stderr(contains(headline))
        .stderr(contains(path))
        .stderr(contains(reason));

    let lock_path = root.join("ks.lock");
    let mut lock = knacksack::lock::Lock::parse(&fs::read_to_string(&lock_path).unwrap()).unwrap();
    let package = &mut lock.packages[0];
    package.approvals.push(knacksack::lock::Approval {
        kind: knacksack::lock::ApprovalKind::Mcp,
        id: "previously-recorded".into(),
        digest: package.checksum.clone(),
        powers: package.checksum.clone(),
    });
    fs::write(lock_path, lock.write().unwrap()).unwrap();
    command(root)
        .args(["list", "-v"])
        .assert()
        .success()
        .stdout(contains(headline))
        .stdout(contains(reason))
        .stdout(contains("MCP server: previously-recorded"));
}

fn seed_demo_path_lock(root: &Path) {
    use knacksack::{
        checksum::{Domain, checksum, entries_from_dir},
        lock::{Lock, LockedPackage},
    };

    let entries = entries_from_dir(&root.join("plugin")).unwrap();
    let package = LockedPackage {
        name: "demo".into(),
        version: None,
        source: "path+plugin".parse().unwrap(),
        via: None,
        commit: None,
        checksum: checksum(Domain::Tree, &entries).unwrap(),
        dependencies: Vec::new(),
        without: Vec::new(),
        agents: Vec::new(),
        approvals: Vec::new(),
        agent_trust: Default::default(),
    };
    fs::write(
        root.join("ks.lock"),
        Lock::new(vec![package]).write().unwrap(),
    )
    .unwrap();
}

#[test]
fn lock_check_and_sync_refuse_malformed_markdown_in_skill_scope() {
    for (marker, contents) in [
        ("SKILL.md", "---\nname: plugin\ndescription: Fixture\n---\n"),
        (
            ".claude-plugin/plugin.json",
            r#"{"name":"plugin","skills":"./"}"#,
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        review_fixture(
            root,
            &[
                (marker, contents, "", ""),
                (
                    "docs/guide.md",
                    "---\ntitle: {{ site.name }}\nhooks: here\n---\n",
                    "",
                    "",
                ),
            ],
        );
        fs::write(
            root.join("plugin/ks.toml"),
            "[package]\nname='plugin'\nversion='1.0.0'\n",
        )
        .unwrap();
        for args in [
            &["lock"][..],
            &["sync", "--agent", "claude", "--dry-run"][..],
            &["sync", "--agent", "claude", "--trust"][..],
        ] {
            command(root)
                .args(args)
                .assert()
                .failure()
                .stderr(contains("docs/guide.md"))
                .stderr(contains("YAML mapping keys must be scalars"));
        }
        command(root)
            .current_dir(root.join("plugin"))
            .arg("check")
            .assert()
            .failure()
            .stderr(contains("docs/guide.md"))
            .stderr(contains("YAML mapping keys must be scalars"));
        assert!(!root.join("ks.lock").exists());
    }
}

#[test]
fn prompt_and_queries_show_hook_kinds_settings_and_execution_fields() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    review_fixture(
        root,
        &[
            (
                "hooks/hooks.json",
                r#"{"hooks":{"Stop":[{"hooks":[{"type":"http","url":"https://hook.test/x","headers":{"Authorization":"fixture-secret"}},{"type":"prompt","prompt":"fixture"},{"type":"agent","prompt":"fixture"},{"type":"mcp_tool","server":"server","tool":"check"},{"type":"command","command":"hook-cmd","cwd":"hook-dir","envFile":"hook.env","env":{"HOOK_SECRET":"fixture-secret"}}]}]}}"#,
                "",
                "",
            ),
            (
                "settings.json",
                r#"{"statusLine":{"type":"command","command":"sl-cmd"}}"#,
                "",
                "",
            ),
            (
                ".mcp.json",
                r#"{"stdio":{"command":"m-cmd","args":["x",1,{"a":"b"},[2,3],"y z"],"cwd":"work-dir","envFile":"run.env","env":{"MCP_SECRET":"fixture-secret"}}}"#,
                "",
                "",
            ),
        ],
    );
    command(root).arg("lock").assert().success();
    for args in [
        &["sync", "--agent", "claude", "--dry-run", "-v"][..],
        &["why", "demo"][..],
        &["info", "--local", "demo", "-v"][..],
    ] {
        let result = command(root).args(args).assert().success();
        let stdout = std::str::from_utf8(&result.get_output().stdout).unwrap();
        let words = stdout.split_whitespace().collect::<Vec<_>>().join(" ");
        for action in [
            "sends an HTTP request to `https://hook.test/x`",
            "is a `prompt` hook that ks cannot show",
            "is an `agent` hook that ks cannot show",
            "is a `mcp_tool` hook that ks cannot show",
            "runs `sl-cmd`",
            "runs `hook-cmd` with cwd `hook-dir` and envFile `hook.env`",
            "runs `m-cmd x 1 {\"a\":\"b\"} [2,3] \"y z\" (env keys: MCP_SECRET)` with cwd `work-dir` and envFile `run.env`",
        ] {
            assert!(
                words.contains(action),
                "{args:?}: missing {action:?}\n{stdout}"
            );
        }
        assert!(!stdout.contains("fixture-secret"), "{args:?}: {stdout}");
    }
}

#[test]
fn local_info_explains_when_no_parts_can_be_listed() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    review_fixture(root, &[]);
    fs::write(root.join("plugin/SKILL.md"), "---\nname: demo\n---\n").unwrap();
    command(root).arg("lock").assert().success();
    fs::write(root.join("plugin/SKILL.md"), "Changed since the lock.\n").unwrap();
    command(root)
        .args(["info", "--local", "demo"])
        .assert()
        .success()
        .stderr(contains("no executable parts can be listed"))
        .stderr(contains("`ks sync`"));
}

#[cfg(unix)]
#[test]
fn skipping_another_part_still_reviews_frontmatter_under_an_event_exclusion() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let loader = (
        "hooks/hooks.json",
        r#"{"hooks":{"PreToolUse":[{"hooks":[{"type":"command","command":"loader-hook"}]}]}}"#,
        "hook",
        "",
    );
    review_fixture(root, &[REVIEW_FIXTURES[0], REVIEW_FIXTURES[4], loader]);
    fs::rename(root.join("ks.toml"), root.join("fixture.toml")).unwrap();
    let result = review_prompt_for(
        root,
        "c;y;n;y",
        &[
            "add",
            "demo",
            "--path",
            "plugin",
            "--agent",
            "claude",
            "--without",
            "hook:pre_tool_use",
        ],
    );
    let output = String::from_utf8_lossy(&result.stdout);
    assert!(result.status.success(), "{output}");
    assert!(output.contains("skill fm-skill  1 hook"), "{output}");
    assert!(!output.contains("loader-hook"), "{output}");
    let lock =
        knacksack::lock::Lock::parse(&fs::read_to_string(root.join("ks.lock")).unwrap()).unwrap();
    let package = &lock.packages[0];
    assert!(package.without.contains(&"lsp:pyright-lsp".to_owned()));
    assert!(package.without.contains(&"hook:pre_tool_use".to_owned()));
    assert_eq!(package.approvals.len(), 1);
    assert_eq!(
        package.approvals[0].id,
        "skills/fm-skill/SKILL.md:pre_tool_use:0:0"
    );
}
