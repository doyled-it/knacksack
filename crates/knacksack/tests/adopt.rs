use assert_cmd::cargo::cargo_bin_cmd;
use std::{fs, path::Path};

fn command(root: &Path) -> assert_cmd::Command {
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
fn nothing_to_adopt_returns_one_json_document_and_creates_no_manifest() {
    let dir = tempfile::tempdir().unwrap();
    let result = command(dir.path())
        .args(["adopt", "--dry-run", "--json"])
        .assert()
        .success();
    let value: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(
        value,
        serde_json::json!({"status":"ok","adopted":[],"removed":[],"skipped":[]})
    );
    assert!(!dir.path().join("ks.toml").exists());
}

#[test]
fn explicitly_requested_missing_plugin_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let result = command(dir.path())
        .args(["adopt", "--json", "-g", "missing"])
        .assert()
        .code(1);
    let value: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(value["status"], "problems");
    assert_eq!(value["skipped"][0]["plugin"], "missing");
}

#[cfg(unix)]
mod unix {
    use super::*;
    use predicates::str::contains;
    use std::{os::unix::fs::PermissionsExt, process::Command};

    fn fixture(root: &Path) -> String {
        let git = Command::new("which").arg("git").output().unwrap();
        fs::create_dir_all(root.join("bin")).unwrap();
        std::os::unix::fs::symlink(
            String::from_utf8_lossy(&git.stdout).trim(),
            root.join("bin/git"),
        )
        .unwrap();
        let repo = root.join("home/market.git");
        fs::create_dir_all(repo.join(".claude-plugin")).unwrap();
        fs::create_dir_all(repo.join("demo/.claude-plugin")).unwrap();
        fs::write(repo.join(".claude-plugin/marketplace.json"),
            r#"{"name":"native","owner":{"name":"Fixture"},"plugins":[{"name":"demo","source":"./demo"},{"name":"alternate","source":"./demo"}]}"#).unwrap();
        fs::write(
            repo.join("demo/.claude-plugin/plugin.json"),
            r#"{"name":"demo","version":"1.4.0"}"#,
        )
        .unwrap();
        fs::write(
            root.join("home/.gitconfig"),
            r#"[user]
    name = Fixture
    email = fixture@example.test
[url "ssh://fixture/market"]
    insteadOf = https://example.test/team/market
[ssh]
    variant = simple
[core]
    sshCommand = /bin/sh -c 'exec git upload-pack "$HOME/market.git"' fixture
"#,
        )
        .unwrap();
        let git = |args: &[&str]| {
            let output = Command::new(root.join("bin/git"))
                .env_clear()
                .env("PATH", root.join("bin"))
                .env("HOME", root.join("home"))
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .current_dir(&repo)
                .args(args)
                .output()
                .unwrap();
            assert!(output.status.success(), "{args:?}: {output:?}");
            String::from_utf8(output.stdout).unwrap().trim().to_owned()
        };
        git(&["init", "-b", "main"]);
        git(&["add", "."]);
        git(&["commit", "-m", "Fixture"]);
        git(&["tag", "v1.4.0"]);
        git(&["rev-parse", "HEAD"])
    }

    fn claude(root: &Path, commit: &str, validate: bool, version: &str) {
        claude_with(root, commit, validate, version, "local", None);
    }

    fn claude_with(
        root: &Path,
        commit: &str,
        validate: bool,
        version: &str,
        scope: &str,
        install: Option<&Path>,
    ) {
        fs::create_dir_all(root.join("bin")).unwrap();
        let home = root.join("home");
        fs::create_dir_all(home.join(".claude/plugins")).unwrap();
        let row = serde_json::json!({
            "id":"demo@native","scope":scope,"version":version,
            "enabled":true,"projectPath":root,"installPath":install
        });
        let record = serde_json::json!({"plugins":{"demo@native":[{
            "scope":scope, "projectPath":root, "gitCommitSha":commit,
            "entryDeclarations":{"relativeSource":"./demo"}
        }]}});
        fs::write(
            home.join(".claude/plugins/installed_plugins.json"),
            record.to_string(),
        )
        .unwrap();
        let path = root.join("bin/claude");
        fs::write(
            &path,
            format!(
                r#"#!/bin/sh
case "$*" in
  --version) printf '2.1.347\n' ;;
  "plugin list --json")
    if [ -f "$HOME/removed" ]; then printf '[]\n'; else printf '%s\n' '[{row}]'; fi ;;
  "plugin marketplace list --json")
    printf '%s\n' '[{{"name":"native","source":"git","url":"https://example.test/team/market"}}]' ;;
  "plugin validate "*) exit {} ;;
  "plugin uninstall demo@native --scope {scope} --keep-data --json")
    [ -f "$HOME/../state/adopt-journal.jsonl" ] || exit 8
    if [ "{scope}" = project ]; then printf '{{}}\n' > .claude/settings.json; fi
    printf '%s' "$*" > "$HOME/removed"; printf '{{}}\n' ;;
  *) exit 2 ;;
esac
"#,
                u8::from(!validate)
            ),
        )
        .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn adopts_claude_local_and_journals_before_safe_removal() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let commit = fixture(&root);
        claude(&root, &commit, true, "1.0.0");
        command(&root)
            .args(["adopt", "--dry-run"])
            .assert()
            .success()
            .stdout(contains("1.0.0 -> 1.4.0"));
        assert!(!root.join("ks.toml").exists());
        command(&root)
            .args(["adopt", "--yes"])
            .assert()
            .success()
            .stderr(contains("Removed 1 native copy"));
        let manifest = fs::read_to_string(root.join("ks.toml")).unwrap();
        assert!(manifest.contains(&commit));
        assert!(
            fs::read_to_string(root.join("home/removed"))
                .unwrap()
                .contains("--keep-data")
        );
        let journal = fs::read_to_string(root.join("state/adopt-journal.jsonl")).unwrap();
        assert!(journal.contains("claude plugin install demo@native --scope local"));
    }

    #[test]
    fn failed_validation_leaves_native_installed_then_rerun_removes_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let commit = fixture(&root);
        claude(&root, &commit, false, "1.4.0");
        command(&root).args(["adopt", "--yes"]).assert().code(1);
        let lock = fs::read(root.join("ks.lock")).unwrap();
        assert!(!root.join("home/removed").exists());
        assert!(!root.join("state/adopt-journal.jsonl").exists());
        claude(&root, &commit, true, "1.4.0");
        command(&root).args(["adopt", "--yes"]).assert().success();
        assert_eq!(fs::read(root.join("ks.lock")).unwrap(), lock);
        assert!(root.join("home/removed").exists());
    }

    #[test]
    fn resumes_an_adoption_with_only_the_manifest_published() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let commit = fixture(&root);
        claude(&root, &commit, true, "1.4.0");
        let manifest = format!(
            "[dependencies]\ndemo = {{ marketplace = 'native', rev = '{commit}', agents = ['claude'] }}\n[marketplaces]\nnative = 'https://example.test/team/market'\n"
        );
        fs::write(root.join("ks.toml"), &manifest).unwrap();
        command(&root).args(["adopt", "--yes"]).assert().success();
        assert_eq!(fs::read_to_string(root.join("ks.toml")).unwrap(), manifest);
        assert!(root.join("ks.lock").exists());
        assert!(root.join("home/removed").exists());
    }

    #[test]
    fn modified_native_copy_is_kept_without_a_separate_confirmation() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let commit = fixture(&root);
        let installed = root.join("installed");
        fs::create_dir_all(installed.join(".claude-plugin")).unwrap();
        fs::write(
            installed.join(".claude-plugin/plugin.json"),
            r#"{"name":"demo","version":"1.4.0","description":"Local edit"}"#,
        )
        .unwrap();
        claude_with(&root, &commit, true, "1.4.0", "local", Some(&installed));
        command(&root)
            .args(["adopt", "--yes"])
            .assert()
            .code(1)
            .stderr(contains("local edits and removal was not confirmed"));
        assert!(root.join("ks.lock").exists());
        assert!(!root.join("home/removed").exists());
        assert!(!root.join("state/adopt-journal.jsonl").exists());
    }

    #[test]
    fn shared_project_removal_requires_its_own_flag() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let commit = fixture(&root);
        claude_with(&root, &commit, true, "1.4.0", "project", None);
        let settings = root.join(".claude/settings.json");
        fs::create_dir_all(settings.parent().unwrap()).unwrap();
        fs::write(&settings, r#"{"enabledPlugins":{"demo@native":true}}"#).unwrap();
        command(&root)
            .args(["adopt", "--yes"])
            .assert()
            .code(1)
            .stderr(contains(".claude/settings.json"));
        assert!(!root.join("home/removed").exists());
        assert!(
            fs::read_to_string(&settings)
                .unwrap()
                .contains("demo@native")
        );
        command(&root)
            .args(["adopt", "--yes", "--remove-project-scope"])
            .assert()
            .success();
        assert!(
            fs::read_to_string(root.join("home/removed"))
                .unwrap()
                .contains("--scope project --keep-data")
        );
        assert_eq!(fs::read_to_string(settings).unwrap(), "{}\n");
    }

    #[test]
    fn project_adoption_leaves_the_same_native_key_at_user_scope() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let commit = fixture(&root);
        claude(&root, &commit, true, "1.4.0");
        let agent = root.join("bin/claude");
        let user = r#"{"id":"demo@native","scope":"user","version":"1.4.0","enabled":true}"#;
        let script = fs::read_to_string(&agent)
            .unwrap()
            .replace("'[]\n'", &format!("'[{user}]\n'"))
            .replace("'%s\n' '[", &format!("'%s\n' '[{user},"));
        fs::write(
            agent,
            script.replace(
                &format!("[{user},{{\"name\":\"native\""),
                "[{\"name\":\"native\"",
            ),
        )
        .unwrap();
        fs::write(root.join(".git"), "").unwrap();
        fs::create_dir(root.join("nested")).unwrap();
        command(&root)
            .current_dir(root.join("nested"))
            .args(["adopt", "--yes"])
            .assert()
            .success()
            .stderr(contains("Removed 1 native copy"));
        assert!(root.join("ks.toml").is_file());
        let removal = fs::read_to_string(root.join("home/removed")).unwrap();
        assert!(removal.contains("--scope local --keep-data"));
        assert!(!removal.contains("--scope user"));
    }

    #[test]
    fn alias_collision_blocks_resolution() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        claude(&root, &"a".repeat(40), true, "1.4.0");
        fs::write(
            root.join("ks.toml"),
            "[dependencies]\n[marketplaces]\nnative='https://example.test/other/market'\n",
        )
        .unwrap();
        command(&root)
            .args(["adopt", "--dry-run"])
            .assert()
            .code(1)
            .stdout(contains("alias points to different sources"));
        assert!(!root.join("ks.lock").exists());
    }

    #[test]
    fn credentialed_and_unregistered_marketplaces_are_blocked() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        claude(&root, &"a".repeat(40), true, "1.4.0");
        let agent = root.join("bin/claude");
        let script = fs::read_to_string(&agent).unwrap();
        fs::write(
            &agent,
            script.replace(
                "https://example.test/",
                "https://fixture-secret@example.test/",
            ),
        )
        .unwrap();
        let output = command(&root)
            .args(["adopt", "--dry-run", "--json"])
            .assert()
            .code(1);
        let json = String::from_utf8_lossy(&output.get_output().stdout);
        assert!(json.contains("contains credentials"));
        assert!(!json.contains("fixture-secret"));
        fs::write(
            &agent,
            script.replace("\"name\":\"native\"", "\"name\":\"moved\""),
        )
        .unwrap();
        command(&root)
            .args(["adopt", "--dry-run"])
            .assert()
            .code(1)
            .stderr(contains("claude plugin marketplace add"));
        assert!(!root.join("ks.toml").exists());
    }

    fn codex(root: &Path, source: &str) {
        fs::create_dir_all(root.join("bin")).unwrap();
        fs::create_dir_all(root.join("home/.codex")).unwrap();
        let path = root.join("bin/codex");
        let script = r#"#!/bin/sh
set -eu
printf '%s\n' "$*" >> "$HOME/codex-calls"
config="$HOME/.codex/config.toml"
case "$*" in
  --version) printf 'codex-cli 0.170.0\n' ;;
  "plugin marketplace add "*)
    printf '%s\n' "$4" > "$HOME/market"
    printf '\n[marketplaces.ks-global]\nsource = "%s"\nsource_type = "local"\n' "$4" >> "$config" ;;
  "plugin add demo@ks-global --json")
    printf '\n[plugins."demo@ks-global"]\nenabled = true\n' >> "$config"
    printf installed > "$HOME/managed"
    printf '{}\n' ;;
  "plugin list --json")
    printf '{"installed":['
    if [ ! -f "$HOME/codex-removed" ]; then
      printf '%s' '{"pluginId":"demo@native","name":"demo","marketplaceName":"native","version":"1.4.0","enabled":true,"marketplaceSource":{"sourceType":"git","source":"@SOURCE@"}}'
      if [ -f "$HOME/managed" ]; then printf ','; fi
    fi
    if [ -f "$HOME/managed" ]; then
      printf '%s' '{"pluginId":"demo@ks-global","name":"demo","marketplaceName":"ks-global","version":"1.4.0","enabled":true}'
    fi
    printf ']}\n' ;;
  "app-server --stdio")
    IFS= read -r init
    IFS= read -r initialized
    IFS= read -r request
    printf '{"id":2,"result":{"data":[]}}\n' ;;
  "plugin remove demo@native --json")
    [ -f "$HOME/../state/adopt-journal.jsonl" ] || exit 8
    printf removed > "$HOME/codex-removed"
    printf '{}\n' ;;
  *) exit 2 ;;
esac
"#;
        fs::write(&path, script.replace("@SOURCE@", source)).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn codex_uses_verified_global_install_and_keeps_the_marketplace() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fixture(&root);
        codex(&root, "https://example.test/team/market");
        command(&root)
            .args(["adopt", "--dry-run"])
            .assert()
            .success()
            .stderr(contains("ks adopt -g --agent codex"));
        command(&root)
            .args(["adopt", "-g", "--yes"])
            .assert()
            .success();
        let calls = fs::read_to_string(root.join("home/codex-calls")).unwrap();
        assert!(calls.contains("plugin remove demo@native --json"));
        assert!(!calls.contains("marketplace remove"));
        assert!(
            fs::read_to_string(root.join("state/adopt-journal.jsonl"))
                .unwrap()
                .contains("codex plugin add demo@native")
        );
    }

    #[test]
    fn two_agents_with_different_urls_for_the_alias_are_both_blocked() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        claude_with(&root, &"a".repeat(40), true, "1.4.0", "user", None);
        codex(&root, "https://example.test/other/market");
        let output = command(&root)
            .args(["adopt", "-g", "--dry-run", "--json"])
            .assert()
            .code(1);
        let value: serde_json::Value = serde_json::from_slice(&output.get_output().stdout).unwrap();
        assert_eq!(value["skipped"].as_array().unwrap().len(), 2);
        assert!(!root.join("config/ks.toml").exists());
    }

    #[test]
    fn one_failed_native_removal_keeps_both_copies_and_the_other_removal_runs() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let commit = fixture(&root);
        claude_with(&root, &commit, true, "1.4.0", "user", None);
        codex(&root, "https://example.test/team/market.git");
        let script = root.join("bin/claude");
        fs::write(
            &script,
            fs::read_to_string(&script)
                .unwrap()
                .replace("printf '%s' \"$*\" > \"$HOME/removed\"", "exit 9"),
        )
        .unwrap();
        let result = command(&root)
            .args(["adopt", "-g", "--yes", "--json"])
            .assert()
            .code(1);
        let value: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
        assert_eq!(value["adopted"], serde_json::json!(["demo"]));
        assert_eq!(
            value["removed"],
            serde_json::json!([{"agent":"codex","plugin":"demo@native","scope":"user"}])
        );
        let manifest = fs::read_to_string(root.join("config/ks.toml")).unwrap();
        assert!(!manifest.contains("agents"), "{manifest}");
        assert!(root.join("home/managed").exists());
        assert!(!root.join("home/removed").exists());
        assert!(root.join("home/codex-removed").exists());
        assert_eq!(
            fs::read_to_string(root.join("state/adopt-journal.jsonl"))
                .unwrap()
                .lines()
                .count(),
            2
        );
    }

    #[test]
    fn a_native_copy_that_cannot_resolve_does_not_block_the_other_agent() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let commit = fixture(&root);
        claude_with(&root, &commit, true, "1.4.0", "user", None);
        codex(&root, "https://example.test/team/market");
        let script = root.join("bin/codex");
        fs::write(
            &script,
            fs::read_to_string(&script).unwrap().replace(
                r#""marketplaceName":"native","version":"1.4.0""#,
                r#""marketplaceName":"native","version":"3.0.0""#,
            ),
        )
        .unwrap();
        let result = command(&root)
            .args(["adopt", "-g", "--yes", "--json"])
            .assert()
            .code(1);
        let value: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
        assert_eq!(
            value["removed"],
            serde_json::json!([{"agent":"claude","plugin":"demo@native","scope":"user"}])
        );
        assert!(
            value["skipped"][0]["reason"]
                .as_str()
                .unwrap()
                .contains("tag could not be confirmed")
        );
        assert!(!root.join("home/codex-removed").exists());
    }

    #[test]
    fn a_native_copy_changed_while_verifying_is_left_installed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let commit = fixture(&root);
        claude(&root, &commit, true, "1.4.0");
        let script = root.join("bin/claude");
        let original = fs::read_to_string(&script).unwrap();
        let edited = original
            .replace("exit 0 ;;", "printf updated > \"$HOME/native-updated\" ;;")
            .replace(
                "if [ -f \"$HOME/removed\" ];",
                "if [ -f \"$HOME/native-updated\" ]; then printf '%s\\n' '[{\"id\":\"demo@native\",\"scope\":\"local\",\"version\":\"2.0.0\",\"enabled\":true,\"projectPath\":\"@ROOT@\"}]';\n    elif [ -f \"$HOME/removed\" ];",
            ).replace("@ROOT@", &root.to_string_lossy());
        fs::write(&script, edited).unwrap();
        command(&root)
            .args(["adopt", "--yes"])
            .assert()
            .code(1)
            .stderr(contains("native installation changed"));
        assert!(!root.join("home/removed").exists());
    }

    #[test]
    fn the_same_source_under_two_native_names_becomes_one_dependency() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let commit = fixture(&root);
        claude_with(&root, &commit, true, "1.4.0", "user", None);
        codex(&root, "https://example.test/team/market");
        let script = root.join("bin/codex");
        fs::write(
            &script,
            fs::read_to_string(&script)
                .unwrap()
                .replace("demo@native", "alternate@native")
                .replace(
                    r#""name":"demo","marketplaceName":"native""#,
                    r#""name":"alternate","marketplaceName":"native""#,
                ),
        )
        .unwrap();
        command(&root)
            .args(["adopt", "-g", "--yes"])
            .assert()
            .success()
            .stderr(contains("Removed 2 native copies"));
        let manifest = fs::read_to_string(root.join("config/ks.toml")).unwrap();
        assert!(!manifest.contains("agents"), "{manifest}");
        assert!(!manifest.contains("alternate"), "{manifest}");
    }
}
