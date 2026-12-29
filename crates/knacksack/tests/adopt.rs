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
    use predicates::{
        prelude::{Predicate, PredicateBooleanExt},
        str::contains,
    };
    use std::process::Command;

    fn contains_preview_text(expected: String) -> impl Predicate<str> {
        predicates::function::function(move |text: &str| {
            text.replace("\n    ", " ").contains(&expected)
        })
    }

    fn fixture(root: &Path) -> String {
        fixture_with(root, |_| {}, &[])
    }

    fn fixture_git(root: &Path, args: &[&str]) -> String {
        let output = Command::new(root.join("bin/git"))
            .env_clear()
            .env("PATH", root.join("bin"))
            .env("HOME", root.join("home"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(root.join("home/market.git"))
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    fn fixture_with(root: &Path, populate: impl FnOnce(&Path), tags: &[&str]) -> String {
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
        let git = |args: &[&str]| fixture_git(root, args);
        git(&["init", "-b", "main"]);
        populate(&repo);
        git(&["add", "."]);
        git(&["commit", "-m", "Fixture"]);
        git(&["tag", "v1.4.0"]);
        for tag in tags {
            git(&["tag", tag]);
        }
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
        knacksack::exec_support::write_executable(
            &path,
            format!(
                r#"#!/bin/sh
case "$*" in
  --version) printf '2.1.347\n' ;;
  "plugin list --json")
    if [ -f "$HOME/removed" ]; then printf '[]\n'; else printf '%s\n' '[{row}]'; fi ;;
  "plugin marketplace list --json")
    if test -f "$HOME/removed"; then printf 'after-removal\n'; else printf 'before-removal\n'; fi >> "$HOME/marketplace-inventory"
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
        );
    }

    #[test]
    fn adopt_retry_uses_the_same_selection_after_a_cache_interruption() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let commit = fixture(&root);
        claude(&root, &commit, true, "1.4.0");
        let args = ["adopt", "--dry-run", "--agent", "claude", "demo@native"];
        command(&root).args(args).assert().success();
        command(&root).args(["cache", "clean"]).assert().success();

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
        command(&root)
            .env("FIXTURE_GIT", &real_git)
            .env("FIXTURE_KS", env!("CARGO_BIN_EXE_ks"))
            .args(args)
            .assert()
            .code(1)
            .stderr(contains(
                "run `ks adopt --dry-run --agent claude demo@native` again",
            ));
        command(&root)
            .env("FIXTURE_GIT", real_git)
            .args(args)
            .assert()
            .success()
            .stdout(contains("adds    demo"));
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
            .stdout(contains_preview_text(format!(
                "demo@native   Claude Code, local scope, installed version 1.0.0 (revision {revision}), selected version 1.4.0 (revision {revision})",
                revision = &commit[..7],
            )))
            .stdout(contains(
                "    source  installed from Git https://example.test/team/market (demo)\n",
            ))
            .stdout(contains("demo = {"))
            .stdout(contains("rev =").not())
            .stdout(contains("native = \"https://example.test/team/market\""));
        assert!(!root.join("ks.toml").exists());
        fs::write(root.join("home/marketplace-inventory"), "").unwrap();
        command(&root)
            .args(["adopt", "--yes"])
            .assert()
            .success()
            .stderr(contains("restart Claude Code to stop the removed plugins"))
            .stderr(contains("Removed 1 native copy"));
        // The unused-marketplace notice makes one separate read after uninstall.
        assert_eq!(
            fs::read_to_string(root.join("home/marketplace-inventory")).unwrap(),
            "before-removal\nbefore-removal\nafter-removal\n"
        );
        let manifest = fs::read_to_string(root.join("ks.toml")).unwrap();
        assert!(!manifest.contains("rev ="));
        assert!(!manifest.contains("version ="));
        let locked = fs::read_to_string(root.join("ks.lock")).unwrap();
        assert!(locked.contains(&commit));
        command(&root).args(["lock", "--locked"]).assert().success();
        assert!(
            fs::read_to_string(root.join("home/removed"))
                .unwrap()
                .contains("--keep-data")
        );
        let journal = fs::read_to_string(root.join("state/adopt-journal.jsonl")).unwrap();
        assert!(journal.contains("claude plugin install demo@native --scope local"));
    }

    fn wrap_fixture_git(root: &Path, script: &str) {
        let git = root.join("bin/git");
        fs::create_dir(root.join("bin/real")).unwrap();
        fs::rename(&git, root.join("bin/real/git")).unwrap();
        knacksack::exec_support::write_executable(&git, script);
    }

    #[test]
    fn a_marketplace_ref_failure_leaves_the_next_native_copy_eligible() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fixture(&root);
        fs::write(
            root.join("ks.lock"),
            knacksack::lock::Lock::new(Vec::new()).write().unwrap(),
        )
        .unwrap();
        knacksack::exec_support::write_executable(
            &root.join("bin/claude"),
            r#"#!/bin/sh
case "$*" in
  "plugin list --json")
    printf '%s\n' '[{"id":"demo@native","scope":"local","version":"1.4.0","enabled":true,"projectPath":"'"$PWD"'"},{"id":"alternate@native","scope":"local","version":"1.4.0","enabled":true,"projectPath":"'"$PWD"'"}]' ;;
  "plugin marketplace list --json")
    printf '%s\n' '[{"name":"native","source":"git","url":"https://example.test/team/market"}]' ;;
  *) exit 2 ;;
esac
"#,
        );
        wrap_fixture_git(
            &root,
            r#"#!/bin/sh
case " $* " in
  *" ls-remote "*)
    if [ ! -f "$HOME/ref-attempt" ]; then
      : > "$HOME/ref-attempt"
      printf 'temporary ref failure\n' >&2
      exit 1
    fi ;;
esac
exec "${0%/*}/real/git" "$@"
"#,
        );
        command(&root)
            .args(["adopt", "--dry-run"])
            .assert()
            .code(1)
            .stderr(contains("warning: demo@native"))
            .stderr(contains("temporary ref failure"))
            .stdout(contains("alternate = {"));
    }

    #[test]
    fn adoption_sync_reuses_reviewed_refs_and_objects_when_the_marketplace_moves() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let old = fixture(&root);
        claude_with(&root, &old, true, "1.4.0", "user", None);
        fs::write(
            root.join("home/market.git/.claude-plugin/marketplace.json"),
            r#"{"name":"native","owner":{"name":"Fixture"},"plugins":[]}"#,
        )
        .unwrap();
        fixture_git(
            &root,
            &["commit", "-am", "Remove demo from the marketplace"],
        );
        let moved = fixture_git(&root, &["rev-parse", "HEAD"]);
        fixture_git(&root, &["update-ref", "refs/heads/main", &old]);
        fs::write(root.join("home/moved"), &moved).unwrap();
        wrap_fixture_git(
            &root,
            r#"#!/bin/sh
real="${0%/*}/real/git"
case " $* " in
  *" ls-remote "*)
    printf 'refs\n' >> "$HOME/git-trace"
    "$real" "$@" || exit $?
    if [ ! -f "$HOME/ref-moved" ]; then
      IFS= read -r moved < "$HOME/moved" || :
      "$real" -C "$HOME/market.git" update-ref refs/heads/main "$moved" || exit $?
      : > "$HOME/ref-moved"
    fi
    exit 0 ;;
  *" ls-tree "*":(top,literal).claude-plugin/marketplace.json "*)
    printf 'catalog\n' >> "$HOME/git-trace" ;;
  *" cat-file --batch "*)
    printf 'batch\n' >> "$HOME/git-trace" ;;
esac
exec "$real" "$@"
"#,
        );
        command(&root)
            .args(["adopt", "-g", "--yes"])
            .assert()
            .success()
            .stderr(contains("Removed 1 native copy"));
        assert_eq!(fixture_git(&root, &["rev-parse", "HEAD"]), moved);
        let lock = fs::read_to_string(root.join("config/ks.lock")).unwrap();
        assert!(lock.contains(&old), "{lock}");
        assert!(!lock.contains(&moved), "{lock}");
        let trace = fs::read_to_string(root.join("home/git-trace")).unwrap();
        for kind in ["refs", "catalog", "batch"] {
            assert_eq!(
                trace.lines().filter(|line| *line == kind).count(),
                1,
                "{trace}"
            );
        }
    }

    #[test]
    fn adopted_version_stays_locked_and_can_be_updated() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let old = fixture(&root);
        fs::write(
            root.join("home/market.git/demo/.claude-plugin/plugin.json"),
            r#"{"name":"demo","version":"1.5.0"}"#,
        )
        .unwrap();
        fixture_git(&root, &["commit", "-am", "Update"]);
        fixture_git(&root, &["tag", "v1.5.0"]);
        let tip = fixture_git(&root, &["rev-parse", "HEAD"]);
        claude_with(&root, &old, true, "1.4.0", "user", None);
        command(&root)
            .args(["adopt", "-g", "--yes"])
            .assert()
            .success();
        let manifest = fs::read_to_string(root.join("config/ks.toml")).unwrap();
        assert!(!manifest.contains("rev ="));
        assert!(!manifest.contains("version ="));
        let lock = root.join("config/ks.lock");
        let original = fs::read_to_string(&lock).unwrap();
        assert!(original.contains(&old));
        assert!(original.contains("1.4.0"));
        command(&root)
            .args(["lock", "-g", "--locked"])
            .assert()
            .success();
        command(&root)
            .args(["outdated", "-g"])
            .assert()
            .stdout(contains("1.5.0"));
        command(&root).args(["update", "-g"]).assert().success();
        assert!(fs::read_to_string(&lock).unwrap().contains(&tip));
    }

    #[test]
    fn adopted_untagged_commit_stays_locked_and_can_be_updated() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let old = fixture(&root);
        fixture_git(&root, &["tag", "-d", "v1.4.0"]);
        fs::write(root.join("home/market.git/demo/README.md"), "New revision").unwrap();
        fixture_git(&root, &["add", "."]);
        fixture_git(&root, &["commit", "-m", "Update untagged package"]);
        let tip = fixture_git(&root, &["rev-parse", "HEAD"]);
        claude_with(&root, &old, true, "1.4.0", "user", None);
        command(&root)
            .args(["adopt", "-g", "--yes"])
            .assert()
            .code(0);
        let manifest = fs::read_to_string(root.join("config/ks.toml")).unwrap();
        assert!(!manifest.contains("rev ="));
        assert!(!manifest.contains("version ="));
        let lock = root.join("config/ks.lock");
        let original = fs::read_to_string(&lock).unwrap();
        assert!(original.contains(&old));
        assert!(!original.contains(&tip));
        command(&root)
            .args(["outdated", "-g"])
            .assert()
            .code(0)
            .stdout(contains("demo"))
            .stdout(contains(format!("{} -> {}", &old[..7], &tip[..7])));
        command(&root).args(["update", "-g"]).assert().code(0);
        assert!(fs::read_to_string(&lock).unwrap().contains(&tip));
    }

    #[test]
    fn adopts_a_reserved_name_after_the_validator_reports_only_that_name() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let commit = fixture_with(
            &root,
            |repo| {
                fs::write(
                repo.join(".claude-plugin/marketplace.json"),
                r#"{"name":"native","owner":{"name":"Fixture"},"plugins":[{"name":"claude-security","source":"./demo"}]}"#,
            ).unwrap();
                fs::write(
                    repo.join("demo/.claude-plugin/plugin.json"),
                    r#"{"name":"claude-security","version":"1.4.0"}"#,
                )
                .unwrap();
            },
            &[],
        );
        claude(&root, &commit, false, "1.4.0");
        let script = root.join("bin/claude");
        let script_text = fs::read_to_string(&script).unwrap().replace("demo@native", "claude-security@native")
            .replace(
                r#""plugin validate "*) exit 1 ;;"#,
                r#""plugin validate "*) printf '%s\n' '{"manifest":{"errors":[{"path":"name","message":"Plugin name \"claude-security\" is reserved"}]},"contents":[]}'; exit 1 ;;"#,
            );
        knacksack::exec_support::write_executable(&script, script_text);
        let inventory = root.join("home/.claude/plugins/installed_plugins.json");
        let contents = fs::read_to_string(&inventory)
            .unwrap()
            .replace("demo@native", "claude-security@native");
        fs::write(inventory, contents).unwrap();
        command(&root)
            .args(["adopt", "--yes"])
            .assert()
            .code(0)
            .stderr(contains("Claude Code rejects the name claude-security"))
            .stderr(contains("Removed 1 native copy"));
        assert!(root.join("home/removed").is_file());
        assert!(
            fs::read_to_string(root.join("state/adopt-journal.jsonl"))
                .unwrap()
                .contains("claude-security@native")
        );
    }

    #[test]
    fn failed_validation_leaves_native_installed_then_rerun_removes_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let commit = fixture(&root);
        claude(&root, &commit, false, "1.4.0");
        let script = root.join("bin/claude");
        let invalid = fs::read_to_string(&script).unwrap().replace(
            r#""plugin validate "*) exit 1 ;;"#,
            r#""plugin validate "*) printf '%s\n' '{"manifest":{"errors":[{"path":"version","message":"Invalid version metadata"}]},"contents":[]}'; exit 1 ;;"#,
        );
        knacksack::exec_support::write_executable(&script, invalid);
        command(&root)
            .args(["adopt", "--yes"])
            .assert()
            .code(1)
            .stderr(contains("Invalid version metadata"))
            .stderr(contains("doctor --fix").not());
        let lock = fs::read(root.join("ks.lock")).unwrap();
        assert!(!root.join("home/removed").exists());
        assert!(!root.join("state/adopt-journal.jsonl").exists());
        claude(&root, &commit, true, "1.4.0");
        let result = command(&root).args(["adopt", "--yes"]).assert().success();
        assert!(
            String::from_utf8_lossy(&result.get_output().stderr)
                .ends_with("Adopted 1 package\nRemoved 1 native copy\n")
        );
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

        fs::create_dir_all(root.join("config")).unwrap();
        fs::write(root.join("config/ks.toml"), &manifest).unwrap();
        codex(&root, "https://example.test/team/market");
        command(&root)
            .args(["adopt", "-g", "--yes", "demo"])
            .assert()
            .code(1)
            .stdout(contains(
                "the existing pinned dependency does not target this agent",
            ));
        assert_eq!(
            fs::read_to_string(root.join("config/ks.toml")).unwrap(),
            manifest
        );
        assert!(!root.join("home/codex-removed").exists());
    }

    #[test]
    fn resuming_after_publishing_an_unpinned_manifest_keeps_the_native_revision() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let old = fixture(&root);
        fs::write(
            root.join("home/market.git/demo/.claude-plugin/plugin.json"),
            r#"{"name":"demo","version":"1.5.0"}"#,
        )
        .unwrap();
        fixture_git(&root, &["commit", "-am", "Update"]);
        fixture_git(&root, &["tag", "v1.5.0"]);
        claude(&root, &old, true, "1.4.0");
        let manifest = "[dependencies]\ndemo = { marketplace = 'native', agents = ['claude'] }\n[marketplaces]\nnative = 'https://example.test/team/market'\n";
        fs::write(root.join("ks.toml"), manifest).unwrap();
        command(&root).args(["adopt", "--yes"]).assert().success();
        assert_eq!(fs::read_to_string(root.join("ks.toml")).unwrap(), manifest);
        assert!(
            fs::read_to_string(root.join("ks.lock"))
                .unwrap()
                .contains(&old)
        );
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
        fs::create_dir_all(root.join("state")).unwrap();
        let journal = root.join("state/adopt-journal.jsonl");
        fs::write(&journal, "{}\n").unwrap();
        command(&root)
            .args(["adopt", "--yes"])
            .assert()
            .success()
            .stderr(contains("demo@native remains installed"))
            .stderr(contains("ks adopt --remove-project-scope demo@native"))
            .stderr(contains("Reinstall journal:").not());
        assert_eq!(fs::read_to_string(journal).unwrap(), "{}\n");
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
        let link = root.join("project-link");
        std::os::unix::fs::symlink(&root, &link).unwrap();
        let user =
            serde_json::json!({"id":"demo@native","scope":"user","version":"1.4.0","enabled":true});
        let local = serde_json::json!({"id":"demo@native","scope":"local","version":"1.4.0","enabled":true,"projectPath":link});
        let both = serde_json::json!([user, local]);
        let user_only = serde_json::json!([user]);
        let script = fs::read_to_string(&agent).unwrap().lines().map(|line| {
            if line.trim_start().starts_with(r#"if [ -f "$HOME/removed" ]; then printf"#) {
                format!(r#"    if [ -f "$HOME/removed" ]; then printf '%s\n' '{user_only}'; else printf '%s\n' '{both}'; fi ;;"#)
            } else { line.to_owned() }
        }).collect::<Vec<_>>().join("\n");
        knacksack::exec_support::write_executable(&agent, script);
        let inventory = || {
            let output = Command::new(&agent)
                .env_clear()
                .env("HOME", root.join("home"))
                .env("PATH", root.join("bin"))
                .args(["plugin", "list", "--json"])
                .output()
                .unwrap();
            assert!(output.status.success());
            serde_json::from_slice::<Vec<serde_json::Value>>(&output.stdout).unwrap()
        };
        assert_eq!(
            inventory()
                .iter()
                .map(|row| row["scope"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>(),
            ["user", "local"]
        );
        fs::write(root.join(".git"), "").unwrap();
        fs::create_dir(root.join("nested")).unwrap();
        command(&root)
            .current_dir(root.join("nested"))
            .args(["adopt", "--yes"])
            .assert()
            .success()
            .stderr(contains("Removed 1 native copy"))
            .stderr(contains("user-scope copy of demo@native remains installed"));
        assert!(root.join("ks.toml").is_file());
        let removal = fs::read_to_string(root.join("home/removed")).unwrap();
        assert!(removal.contains("--scope local --keep-data"));
        assert!(!removal.contains("--scope user"));
        assert_eq!(inventory()[0]["scope"], "user");
        assert_eq!(inventory().len(), 1);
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
            .stdout(contains(
                "not adopted: the marketplace alias points to different sources",
            ))
            .stderr("note: 1 plugin copy not adopted (reasons above)\n")
            .stderr(contains("alias points to different sources").not());
        command(&root)
            .args(["adopt", "--dry-run", "demo"])
            .assert()
            .code(1);
        assert!(!root.join("ks.lock").exists());
    }

    #[test]
    fn an_unreachable_source_is_a_problem_during_an_unnamed_scan() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let commit = fixture(&root);
        claude(&root, &commit, true, "1.4.0");
        fs::rename(root.join("home/market.git"), root.join("home/unavailable")).unwrap();
        command(&root)
            .args(["adopt", "--dry-run"])
            .assert()
            .code(1)
            .stdout(contains("cannot reach the marketplace"))
            .stderr(contains("Once the marketplace is reachable"));
    }

    #[test]
    fn credentialed_and_unregistered_marketplaces_are_blocked() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        claude(&root, &"a".repeat(40), true, "1.4.0");
        let agent = root.join("bin/claude");
        let script = fs::read_to_string(&agent).unwrap();
        knacksack::exec_support::write_executable(
            &agent,
            script.replace(
                "https://example.test/",
                "https://fixture-secret@example.test/",
            ),
        );
        let output = command(&root)
            .args(["adopt", "--dry-run", "--json"])
            .assert()
            .success();
        let json = String::from_utf8_lossy(&output.get_output().stdout);
        assert!(json.contains("contains credentials"));
        assert!(!json.contains("fixture-secret"));
        knacksack::exec_support::write_executable(
            &agent,
            script.replace("\"name\":\"native\"", "\"name\":\"moved\""),
        );
        command(&root)
            .args(["adopt", "--dry-run"])
            .assert()
            .success()
            .stderr(contains("1 plugin copy not adopted (reasons above)"))
            .stderr(contains("claude plugin marketplace add"));
        command(&root)
            .args(["adopt", "demo", "--dry-run"])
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
  "plugin marketplace remove ks-global")
    /usr/bin/awk '/^\[/ { skip = ($0 == "[marketplaces.ks-global]") } !skip' "$config" > "$config.next"
    /bin/mv "$config.next" "$config" ;;
  "plugin marketplace add "*)
    printf '%s\n' "$4" > "$HOME/market"
    printf '\n[marketplaces.ks-global]\nsource = "%s"\nsource_type = "local"\n' "$4" >> "$config" ;;
  "plugin marketplace list --json")
    if [ -f "$HOME/remote-catalog" ]; then
      printf '{"marketplaces":[{"name":"native"},{"name":"hosted-catalog","marketplaceSource":{"sourceType":"api"}}]}\n'
    else printf '{"marketplaces":[{"name":"native"}]}\n'; fi ;;
  "plugin add demo@ks-global --json")
    if ! /usr/bin/grep -Fq '[plugins."demo@ks-global"]' "$config"; then
      printf '\n[plugins."demo@ks-global"]\nenabled = true\n' >> "$config"
    fi
    printf installed > "$HOME/managed"
    printf '{}\n' ;;
  "plugin list --json --marketplace=native")
    printf '{"installed":['
    if [ ! -f "$HOME/codex-removed" ]; then
      printf '%s' '{"pluginId":"demo@native","name":"demo","marketplaceName":"native","version":"1.4.0","enabled":true,"marketplaceSource":{"sourceType":"git","source":"@SOURCE@"}}'
    fi
    printf ']}\n' ;;
  "plugin list --json --marketplace=ks-global")
    printf '{"installed":['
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
        knacksack::exec_support::write_executable(&path, script.replace("@SOURCE@", source));
    }

    #[test]
    fn preview_failure_points_to_doctor_in_the_adoption_scope() {
        for (scope, doctor) in [(&[][..], "ks doctor"), (&["-g"][..], "ks doctor -g")] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            let commit = fixture(&root);
            let (agent, manifest_dir) = if scope.is_empty() {
                claude(&root, &commit, true, "1.4.0");
                ("claude", root.clone())
            } else {
                codex(&root, "https://example.test/team/market");
                ("codex", root.join("config"))
            };
            let state = root.join("state/trust");
            fs::create_dir_all(&state).unwrap();
            fs::write(state.join("local-approvals.json"), "{").unwrap();
            let help = format!("run `{doctor}` before retrying adoption");

            command(&root)
                .args(["adopt", "--agent", agent, "--dry-run"])
                .args(scope)
                .assert()
                .success()
                .stdout(contains("demo@native"))
                .stderr(contains("warning: could not preview the executable parts"))
                .stderr(contains(&help));
            command(&root)
                .args(["adopt", "--agent", agent, "--yes", "--trust"])
                .args(scope)
                .assert()
                .code(1)
                .stderr(contains("error: cannot parse agent state or settings"))
                .stderr(contains(&help));
            assert!(!manifest_dir.join("ks.toml").exists());
            assert!(!manifest_dir.join("ks.lock").exists());
            assert!(!root.join("state/adopt-journal.jsonl").exists());
        }
    }

    #[test]
    fn adoption_reviews_and_grants_a_hook_for_a_new_target() {
        review_hook_for_a_new_installation(false);
    }

    #[test]
    fn sync_reviews_and_grants_a_hook_after_lock_already_targets_the_agent() {
        review_hook_for_a_new_installation(true);
    }

    fn in_terminal(root: &Path, answer: &str, args: &[&str]) -> std::process::Output {
        let pty = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../proof/pty-answer.py");
        Command::new("python3")
            .env_clear()
            .env("HOME", root.join("home"))
            .env("KNACKSACK_CONFIG_DIR", root.join("config"))
            .env("KNACKSACK_CACHE_DIR", root.join("cache"))
            .env("KNACKSACK_STATE_DIR", root.join("state"))
            .env(
                "PATH",
                std::env::join_paths([root.join("bin"), "/usr/bin".into(), "/bin".into()]).unwrap(),
            )
            .current_dir(root)
            .arg(&pty)
            .args([answer, env!("CARGO_BIN_EXE_ks"), "--color", "never"])
            .args(args)
            .output()
            .unwrap()
    }

    fn codex_hook_fixture(root: &Path) {
        let commit = fixture_with(
            root,
            |repo| {
                let hooks = repo.join("demo/hooks");
                fs::create_dir(&hooks).unwrap();
                fs::write(hooks.join("hooks.json"), r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo fixture"}]}]}}"#).unwrap();
            },
            &[],
        );
        claude_with(root, &commit, true, "1.4.0", "user", None);
        fs::write(root.join("home/removed"), "").unwrap();
        codex(root, "https://example.test/team/market");
        let script = root.join("bin/codex");
        knacksack::exec_support::write_executable(
            &script,
            fs::read_to_string(&script)
                .unwrap()
                .replace(
                    "config=",
                    "cache=\"$HOME/.codex/plugins/cache/ks-global/demo/1.4.0\"\nconfig=",
                )
                .replace(
                    "    printf installed",
                    r#"    IFS= read -r market < "$HOME/market"
    /bin/mkdir -p "$cache"
    /bin/cp -R "$market/plugins/demo/." "$cache/"
    pending="$HOME/../state/commands/global/pending-hook-grants.json"
    if [ -f "$pending" ]; then /bin/cp "$pending" "$HOME/grant-at-install"; fi
    printf installed"#,
                )
                .replace(
                    r#"    printf '{"id":2,"result":{"data":[]}}\n'"#,
                    r#"    if [ -f "$HOME/defer-hook-observation" ]; then
      /bin/rm "$HOME/defer-hook-observation"
      printf '{"id":2,"result":{"data":[]}}\n'
      exit 0
    fi
    status=untrusted
    if [ ! -f "$HOME/report-untrusted" ] && /usr/bin/grep -q trusted_content_hash "$config"; then status=trusted; fi
    pending="$HOME/../state/commands/global/pending-hook-grants.json"
    if [ -f "$pending" ]; then /bin/cp "$pending" "$HOME/grant-at-observation"; fi
    printf '{"id":2,"result":{"data":[{"hooks":[{"key":"demo@ks-global:hooks/hooks.json:session_start:0:0","pluginId":"demo@ks-global","source":"plugin","sourcePath":"%s/hooks/hooks.json","handlerType":"command","command":"echo fixture","trustStatus":"%s","currentHash":"sha256:%064d/sha256:%064d"}]}]}}\n' "$cache" "$status" 1 2"#,
                ),
        );
    }

    const HOOK_SETTINGS: &str = "home/.codex/config.toml";
    const PENDING_GRANTS: &str = "state/commands/global/pending-hook-grants.json";
    const SYNC_GLOBAL: &[&str] = &["sync", "-g"];
    const ADOPT_CODEX: &[&str] = &["adopt", "-g", "--agent", "codex"];

    fn installed_hook_fixture(root: &Path) -> std::path::PathBuf {
        use knacksack::agents::{Agent, ScopeId, state::owner_path};

        codex_hook_fixture(root);
        fs::create_dir_all(root.join("config")).unwrap();
        fs::write(
            root.join("config/ks.toml"),
            "[dependencies]\ndemo = { marketplace = 'native', agents = ['codex'] }\n[marketplaces]\nnative = 'https://example.test/team/market'\n",
        )
        .unwrap();
        command(root)
            .args(SYNC_GLOBAL)
            .arg("--trust")
            .assert()
            .success();
        owner_path(&root.join("state"), Agent::Codex, &ScopeId::global())
    }

    fn stuck_hook_fixture(root: &Path) -> std::path::PathBuf {
        use knacksack::agents::marker::Owner;

        let marker = installed_hook_fixture(root);
        let mut owner: Owner = serde_json::from_slice(&fs::read(&marker).unwrap()).unwrap();
        assert_eq!(owner.trusted.len(), 1);
        owner.trusted.clear();
        owner.external.retain(|entry| entry.path[0] != "hooks");
        fs::write(&marker, serde_json::to_vec(&owner).unwrap()).unwrap();
        let config = root.join(HOOK_SETTINGS);
        let mut settings: toml_edit::DocumentMut =
            fs::read_to_string(&config).unwrap().parse().unwrap();
        settings.remove("hooks").unwrap();
        fs::write(config, settings.to_string()).unwrap();
        fs::remove_file(root.join("home/grant-at-observation")).unwrap();
        assert!(!root.join(PENDING_GRANTS).exists());
        marker
    }

    fn assert_granted(root: &Path) {
        let config = fs::read_to_string(root.join(HOOK_SETTINGS)).unwrap();
        assert_eq!(config.matches("trusted_content_hash").count(), 1);
        let lock =
            knacksack::lock::Lock::parse(&fs::read_to_string(root.join("config/ks.lock")).unwrap())
                .unwrap();
        assert_grant_evidence(
            root,
            "home/grant-at-observation",
            &lock.packages[0].checksum,
        );
        assert!(!root.join(PENDING_GRANTS).exists());
    }

    fn assert_grant_evidence(root: &Path, file: &str, checksum: &knacksack::checksum::Checksum) {
        use knacksack::agents::{Agent, ScopeId, marker::Owner, state::owner_path};

        let grant: serde_json::Value =
            serde_json::from_slice(&fs::read(root.join(file)).unwrap()).unwrap();
        let marker = owner_path(&root.join("state"), Agent::Codex, &ScopeId::global());
        let owner: Owner = serde_json::from_slice(&fs::read(marker).unwrap()).unwrap();
        assert_eq!(
            grant,
            serde_json::json!([{
                "scope": "global",
                "plugin": "demo@ks-global",
                "hook": "hooks/hooks.json:session_start:0:0",
                "checksum": checksum,
                "fingerprint": owner.packages[0].fingerprint,
            }])
        );
    }

    #[test]
    fn sync_reviews_stuck_hook_then_audits_without_agent_calls_and_adopt_removes_copy() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        stuck_hook_fixture(&root);
        let accepted = in_terminal(&root, "y", SYNC_GLOBAL);
        let output = String::from_utf8_lossy(&accepted.stdout);
        assert!(accepted.status.success(), "{output}");
        assert_eq!(
            output
                .matches("? Trust the installed hooks of demo?")
                .count(),
            1,
            "{output}"
        );
        assert!(!output.contains("warning:"), "{output}");
        assert_granted(&root);

        let calls = fs::read(root.join("home/codex-calls")).unwrap();
        fs::rename(root.join("bin/git"), root.join("bin/git-disabled")).unwrap();
        command(&root)
            .args(SYNC_GLOBAL)
            .assert()
            .success()
            .stderr(contains("Audited 1 package").and(contains("warning:").not()));
        fs::rename(root.join("bin/git-disabled"), root.join("bin/git")).unwrap();
        assert_eq!(fs::read(root.join("home/codex-calls")).unwrap(), calls);

        let adopted = in_terminal(&root, "y", ADOPT_CODEX);
        let output = String::from_utf8_lossy(&adopted.stdout);
        assert!(adopted.status.success(), "{output}");
        assert_eq!(output.matches("warning:").count(), 1, "{output}");
        assert!(
            output.contains("restart Codex to stop the removed plugins"),
            "{output}"
        );
        assert!(output.contains("Removed 1 native copy"), "{output}");
        assert!(root.join("home/codex-removed").exists());
    }

    #[test]
    fn stuck_hook_warns_without_writes_when_declined_or_unattended() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let marker = stuck_hook_fixture(&root);
        let paths = [
            marker,
            root.join(HOOK_SETTINGS),
            root.join("config/ks.toml"),
            root.join("config/ks.lock"),
            root.join("state/trust/local-approvals.json"),
            root.join("state/commands/global/synced.json"),
        ];
        let before = paths.each_ref().map(|path| fs::read(path).unwrap());
        let declined = in_terminal(&root, "n", SYNC_GLOBAL);
        let output = String::from_utf8_lossy(&declined.stdout);
        assert!(declined.status.success(), "{output}");
        assert!(
            output.contains("Trust the installed hooks of demo?"),
            "{output}"
        );
        assert!(
            output.contains("Kept installed plugins with hook trust pending"),
            "{output}"
        );
        assert!(
            output.contains("hook: session_start (hooks/hooks.json)"),
            "{output}"
        );
        assert!(output.contains("Problem  demo"), "{output}");
        assert!(output.contains("run `ks sync -g`"), "{output}");
        assert!(output.contains("`ks sync -g --trust`"), "{output}");

        for flags in [&[][..], &["--quiet"][..]] {
            let result = command(&root)
                .args(SYNC_GLOBAL)
                .args(flags)
                .assert()
                .success()
                .stderr(contains("Problem  demo"))
                .stderr(contains("hook: session_start (hooks/hooks.json)"))
                .stderr(contains("run `ks sync -g` in a terminal"))
                .stderr(contains("`ks sync -g --trust`"))
                .stderr(contains("session_start:0:0").not());
            let stderr = String::from_utf8_lossy(&result.get_output().stderr);
            assert_eq!(
                stderr.contains("Kept installed plugins with hook trust pending"),
                flags.is_empty(),
                "{stderr}"
            );
        }
        command(&root)
            .args(SYNC_GLOBAL)
            .arg("-v")
            .assert()
            .success()
            .stderr(contains("hooks/hooks.json:session_start:0:0"));
        let json = command(&root)
            .args(SYNC_GLOBAL)
            .arg("--json")
            .assert()
            .success();
        let report: serde_json::Value = serde_json::from_slice(&json.get_output().stdout).unwrap();
        assert_eq!(report["status"], "ok");
        assert_eq!(report["hook_trust_pending"], true);
        assert_eq!(report["needed"][0]["package"], "demo");
        let warnings = report["warnings"].as_array().unwrap();
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0]["headline"].as_str().unwrap().contains("demo"));
        assert!(
            warnings[0]["cause"]
                .to_string()
                .contains("hooks/hooks.json:session_start:0:0")
        );
        assert!(
            warnings[0]["help"]
                .to_string()
                .contains("`ks sync -g --trust`")
        );
        command(&root)
            .args(ADOPT_CODEX)
            .arg("--yes")
            .assert()
            .code(1)
            .stderr(contains(
                "demo was not adopted: its Codex hook is not trusted yet.",
            ));
        assert_eq!(paths.each_ref().map(|path| fs::read(path).unwrap()), before);
        assert!(!root.join(PENDING_GRANTS).exists());
        assert!(!root.join("home/codex-removed").exists());
    }

    #[test]
    fn add_declining_only_installed_hooks_exits_one() {
        assert_non_sync_recovery_decline(&["add", "-g", "demo"]);
    }

    #[test]
    fn update_declining_only_installed_hooks_exits_one() {
        assert_non_sync_recovery_decline(&["update", "-g", "demo"]);
    }

    fn assert_non_sync_recovery_decline(args: &[&str]) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let marker = stuck_hook_fixture(&root);
        let manifest = root.join("config/ks.toml");
        let text = fs::read_to_string(&manifest).unwrap().replace(
            "marketplace = 'native'",
            "marketplace = 'native', version = \"^1.4.0\"",
        );
        fs::write(&manifest, text).unwrap();
        let paths = [
            manifest,
            root.join("config/ks.lock"),
            marker,
            root.join(HOOK_SETTINGS),
        ];
        let before = paths.each_ref().map(|path| fs::read(path).unwrap());
        let declined = in_terminal(&root, "n", args);
        let output = String::from_utf8_lossy(&declined.stdout);
        assert_eq!(declined.status.code(), Some(1), "{output}");
        assert!(output.contains("review declined"), "{output}");
        assert!(
            output.contains("can add hidden text Codex reads"),
            "{output}"
        );
        assert_eq!(paths.each_ref().map(|path| fs::read(path).unwrap()), before);
        assert!(!root.join(PENDING_GRANTS).exists());
    }

    #[test]
    fn unattended_recovery_with_lock_and_registry_flags_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let marker = stuck_hook_fixture(&root);
        let lock = root.join("config/ks.lock");
        let lock_modified = fs::metadata(&lock).unwrap().modified().unwrap();
        let paths = [
            marker,
            root.join(HOOK_SETTINGS),
            root.join("config/ks.toml"),
            lock.clone(),
            root.join("state/trust/local-approvals.json"),
            root.join("state/commands/global/synced.json"),
        ];
        let before = paths.each_ref().map(|path| fs::read(path).unwrap());
        for flags in [
            &["--locked"][..],
            &["--skip-registry-check"][..],
            &["--locked", "--skip-registry-check"][..],
        ] {
            command(&root)
                .args(SYNC_GLOBAL)
                .args(flags)
                .assert()
                .success()
                .stderr(contains("Problem  demo still needs Codex hook trust"))
                .stderr(contains("hook: session_start (hooks/hooks.json)"));
            assert_eq!(paths.each_ref().map(|path| fs::read(path).unwrap()), before);
            assert_eq!(
                fs::metadata(&lock).unwrap().modified().unwrap(),
                lock_modified
            );
            assert!(!root.join(PENDING_GRANTS).exists());
        }
    }

    #[test]
    fn sync_trust_explicitly_grants_a_stuck_hook() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        stuck_hook_fixture(&root);
        command(&root)
            .args(SYNC_GLOBAL)
            .arg("--trust")
            .assert()
            .success()
            .stderr(contains("has no pending approval").not());
        assert_granted(&root);
    }

    #[test]
    fn doctor_points_to_interactive_sync_for_a_stuck_hook() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        stuck_hook_fixture(&root);
        let checked = in_terminal(&root, "n", &["doctor", "-g"]);
        let output = String::from_utf8_lossy(&checked.stdout);
        assert_eq!(checked.status.code(), Some(1), "{output}");
        assert!(
            output.contains("Codex does not match what ks installed"),
            "{output}"
        );
        assert!(output.contains("`ks sync -g`"), "{output}");
        assert!(!output.contains("--trust"), "{output}");
        command(&root)
            .args(["doctor", "-g"])
            .assert()
            .code(1)
            .stderr(contains("`ks sync -g --trust`"));
    }

    #[test]
    fn adopt_reviews_and_grants_a_stuck_hook_before_native_removal() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        stuck_hook_fixture(&root);
        let declined = in_terminal(&root, "n", ADOPT_CODEX);
        let output = String::from_utf8_lossy(&declined.stdout);
        assert!(declined.status.success(), "{output}");
        assert!(output.contains("Let demo run this code?"), "{output}");
        assert!(output.contains("Nothing changed."), "{output}");
        assert!(!output.contains("Adopted"), "{output}");
        assert!(!root.join(PENDING_GRANTS).exists());
        assert!(!root.join("home/codex-removed").exists());

        let accepted = in_terminal(&root, "y", ADOPT_CODEX);
        let output = String::from_utf8_lossy(&accepted.stdout);
        assert!(accepted.status.success(), "{output}");
        assert_eq!(
            output.matches("? Let demo run this code?").count(),
            1,
            "{output}"
        );
        assert!(!output.contains("Trust the installed hooks"), "{output}");
        assert!(output.contains("Removed 1 native copy"), "{output}");
        assert_eq!(output.matches("warning:").count(), 1, "{output}");
        assert!(
            output.contains("restart Codex to stop the removed plugins"),
            "{output}"
        );
        assert_granted(&root);
    }

    #[test]
    fn revoked_hook_is_audited_until_explicitly_trusted_again() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let marker = installed_hook_fixture(&root);
        let config = root.join(HOOK_SETTINGS);
        let mut settings: toml_edit::DocumentMut =
            fs::read_to_string(&config).unwrap().parse().unwrap();
        settings.remove("hooks").unwrap();
        fs::write(&config, settings.to_string()).unwrap();

        command(&root).args(SYNC_GLOBAL).assert().success();
        let owner: knacksack::agents::marker::Owner =
            serde_json::from_slice(&fs::read(marker).unwrap()).unwrap();
        assert_eq!(owner.revoked.len(), 1);
        let calls = fs::read(root.join("home/codex-calls")).unwrap();
        command(&root)
            .args(SYNC_GLOBAL)
            .assert()
            .success()
            .stderr(contains("Audited 1 package").and(contains("warning:").not()));
        let attended = in_terminal(&root, "n", SYNC_GLOBAL);
        let output = String::from_utf8_lossy(&attended.stdout);
        assert!(attended.status.success(), "{output}");
        assert!(output.contains("Audited 1 package"), "{output}");
        assert!(
            !output.contains("Trust these installed hooks?") && !output.contains("warning:"),
            "{output}"
        );
        assert_eq!(fs::read(root.join("home/codex-calls")).unwrap(), calls);

        let doctor = in_terminal(&root, "n", &["doctor", "-g"]);
        let output = String::from_utf8_lossy(&doctor.stdout);
        assert_eq!(doctor.status.code(), Some(1), "{output}");
        assert!(output.contains("`ks sync -g --trust`"), "{output}");
        assert!(!output.contains("`ks sync -g`"), "{output}");
        command(&root)
            .args(SYNC_GLOBAL)
            .arg("--trust")
            .assert()
            .success();
        assert_granted(&root);
    }

    #[test]
    fn disabled_codex_plugin_with_missing_grant_stays_disabled_and_audits() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        stuck_hook_fixture(&root);
        let config = root.join(HOOK_SETTINGS);
        let disabled = fs::read_to_string(&config)
            .unwrap()
            .replace("enabled = true", "enabled = false");
        fs::write(&config, &disabled).unwrap();
        let calls = fs::read(root.join("home/codex-calls")).unwrap();
        command(&root)
            .args(SYNC_GLOBAL)
            .assert()
            .success()
            .stderr(contains("Audited 1 package"));
        command(&root)
            .args(SYNC_GLOBAL)
            .arg("--trust")
            .assert()
            .success()
            .stderr(contains("Audited 1 package"));
        assert_eq!(fs::read_to_string(&config).unwrap(), disabled);
        assert_eq!(fs::read(root.join("home/codex-calls")).unwrap(), calls);
        assert!(!root.join(PENDING_GRANTS).exists());
    }

    #[test]
    fn removal_gate_names_sync_when_the_hook_grant_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        stuck_hook_fixture(&root);
        let json = command(&root)
            .args(ADOPT_CODEX)
            .args(["--yes", "--json"])
            .assert()
            .code(1)
            .stderr(contains(
                "demo was not adopted: its Codex hook is not trusted yet.",
            ));
        let mut report: serde_json::Value =
            serde_json::from_slice(&json.get_output().stdout).unwrap();
        let reviews = report
            .as_object_mut()
            .unwrap()
            .remove("target_reviews")
            .unwrap();
        assert_eq!(reviews.as_array().unwrap().len(), 1);
        assert_eq!(reviews[0]["package"], "demo");
        assert_eq!(reviews[0]["case"], "codex");
        assert_eq!(
            report,
            serde_json::json!({
                "status": "problems",
                "adopted": [],
                "removed": [],
                "skipped": [{
                    "plugin": "demo@native",
                    "reason": "demo@ks-global:hooks/hooks.json:session_start:0:0 is untrusted"
                }]
            })
        );
        fs::write(root.join("home/defer-hook-observation"), "").unwrap();
        let blocked = in_terminal(&root, "y;y", ADOPT_CODEX);
        let output = String::from_utf8_lossy(&blocked.stdout);
        assert_eq!(blocked.status.code(), Some(1), "{output}");
        let text = output.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(text.contains("demo was not adopted: its Codex hook is not trusted yet. Run `ks sync -g`, then adopt again."), "{output}");
        assert!(root.join(PENDING_GRANTS).exists());
        assert!(!root.join("home/codex-removed").exists());
    }

    #[test]
    fn stale_codex_hook_hash_does_not_offer_an_ineffective_sync() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        installed_hook_fixture(&root);
        fs::write(root.join("home/report-untrusted"), "").unwrap();
        let declined = in_terminal(&root, "n", ADOPT_CODEX);
        let output = String::from_utf8_lossy(&declined.stdout);
        assert!(declined.status.success(), "{output}");
        assert!(output.contains("Nothing changed."), "{output}");

        let blocked = in_terminal(&root, "y", ADOPT_CODEX);
        let output = String::from_utf8_lossy(&blocked.stdout);
        assert_eq!(blocked.status.code(), Some(1), "{output}");
        assert!(output.contains("warning: demo@native"), "{output}");
        assert!(output.contains("is untrusted"), "{output}");
        assert!(!output.contains("`ks sync -g"), "{output}");
        assert!(!output.contains("Adopted 0 packages"), "{output}");
        assert!(!output.contains("Removed 0 native copies"), "{output}");
        assert!(!root.join("home/codex-removed").exists());
        let checked = in_terminal(&root, "n", &["doctor", "-g"]);
        let doctor = String::from_utf8_lossy(&checked.stdout);
        assert_eq!(checked.status.code(), Some(1), "{doctor}");
        assert!(doctor.contains("is untrusted"), "{doctor}");
        assert!(!doctor.contains("`ks sync -g"), "{doctor}");
        let json = command(&root)
            .args(ADOPT_CODEX)
            .args(["--yes", "--json"])
            .assert()
            .code(1);
        let result: serde_json::Value = serde_json::from_slice(&json.get_output().stdout).unwrap();
        assert_eq!(
            result,
            serde_json::json!({
                "status": "problems",
                "adopted": [],
                "removed": [],
                "skipped": [{
                    "plugin": "demo@native",
                    "reason": "demo@ks-global:hooks/hooks.json:session_start:0:0 is untrusted"
                }]
            })
        );
    }

    fn review_hook_for_a_new_installation(prewrite_lock: bool) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        codex_hook_fixture(&root);
        fs::create_dir_all(root.join("config")).unwrap();
        fs::write(
            root.join("config/ks.toml"),
            "[dependencies]\ndemo = { marketplace = 'native', agents = ['claude'] }\n[marketplaces]\nnative = 'https://example.test/team/market'\n",
        )
        .unwrap();
        command(&root)
            .args(["sync", "-g", "--trust"])
            .assert()
            .success();
        // A confirmation for the same hook in another scope is machine-wide.
        use knacksack::{
            agents::{ApprovedTrust, ScopeId, TrustItem, local_trust::LocalTrust},
            lock::Lock,
            store::Store,
            sync::desired::{self, Mode},
        };
        let lock = Lock::parse(&fs::read_to_string(root.join("config/ks.lock")).unwrap()).unwrap();
        assert_eq!(lock.packages[0].agents, [knacksack::agents::Agent::Claude]);
        let store = Store::open(root.join("cache")).unwrap();
        let package = desired::package(&lock.packages[0], &store, &Mode::Full).unwrap();
        let scope = ScopeId::project(&root).unwrap();
        let approval = ApprovedTrust::new(
            &scope,
            &package,
            TrustItem {
                plugin_key: scope.plugin_key(&package.name).unwrap(),
                hook: package.parts.hooks[0].clone(),
                command: "echo fixture".into(),
                store_checksum: package.checksum.clone(),
                needs_reprompt: false,
            },
        )
        .unwrap();
        LocalTrust::open(&root.join("state"))
            .unwrap()
            .confirm_hook(&approval)
            .unwrap();
        let args: &[&str] = if prewrite_lock {
            let path = root.join("config/ks.toml");
            let manifest = fs::read_to_string(&path).unwrap();
            fs::write(path, manifest.replace("['claude']", "['claude', 'codex']")).unwrap();
            command(&root).args(["lock", "-g"]).assert().success();
            &["sync", "-g"]
        } else {
            &["adopt", "-g", "--agent", "codex", "--yes"]
        };
        let paths = [
            "config/ks.toml",
            "config/ks.lock",
            "state/trust/local-approvals.json",
        ];
        let before = paths.map(|path| fs::read(root.join(path)).unwrap());
        let assert_unchanged = || {
            assert_eq!(paths.map(|path| fs::read(root.join(path)).unwrap()), before);
            for path in [
                "home/managed",
                "home/codex-removed",
                "home/.codex/config.toml",
                "state/adopt-journal.jsonl",
                "state/commands/global/pending-hook-grants.json",
            ] {
                assert!(!root.join(path).exists(), "{path}");
            }
        };
        let unattended = command(&root)
            .args(args)
            .assert()
            .stderr(contains("needs confirmation on this machine"))
            .code(1)
            .stderr(contains("--trust"));
        if !prewrite_lock {
            unattended.stdout(contains("\nWhat the code does\n"));
            let result = command(&root)
                .args(["adopt", "-g", "--agent", "codex", "--dry-run", "--json"])
                .assert()
                .success();
            let json: serde_json::Value =
                serde_json::from_slice(&result.get_output().stdout).unwrap();
            assert_eq!(
                json["target_reviews"][0]["agents"],
                serde_json::json!(["codex"])
            );
            assert_eq!(
                json["target_reviews"][0]["id"],
                "hooks/hooks.json:session_start:0:0"
            );
            result.stderr(contains("Executable parts to approve").not());
            command(&root)
                .args(["adopt", "-g", "--agent", "codex", "--dry-run"])
                .assert()
                .success()
                .stdout(contains("\nWhat the code does\n"));
        }
        assert_unchanged();

        let adopt = |answer| in_terminal(&root, answer, args);
        let declined = adopt("n");
        let output = String::from_utf8_lossy(&declined.stdout);
        assert!(!declined.status.success(), "{output}");
        assert!(output.contains("What the code does"), "{output}");
        assert_unchanged();

        if prewrite_lock {
            let accepted = adopt("y");
            let output = String::from_utf8_lossy(&accepted.stdout);
            assert!(accepted.status.success(), "{output}");
            assert_eq!(
                output.matches("? Let demo run this code?").count(),
                1,
                "{output}"
            );
            assert!(!output.contains("has no pending approval"), "{output}");
            assert!(!output.contains("does not match"), "{output}");
        } else {
            let accepted = command(&root)
                .args(args)
                .args(["--trust", "--quiet", "--json"])
                .assert()
                .success()
                .stderr(contains("has no pending approval").not())
                .stderr(contains("does not match").not());
            let stderr = String::from_utf8_lossy(&accepted.get_output().stderr);
            let review = stderr.find("\nWhat the code does\n").unwrap();
            let applied = stderr.find("restart Codex").unwrap();
            assert!(review < applied, "{stderr}");
            let json: serde_json::Value =
                serde_json::from_slice(&accepted.get_output().stdout).unwrap();
            assert_eq!(json["target_reviews"][0]["case"], "new_target");
            assert_eq!(json["removed"][0]["plugin"], "demo@native");
        }
        assert_grant_evidence(&root, "home/grant-at-install", &package.checksum);
        assert!(
            !root
                .join("state/commands/global/pending-hook-grants.json")
                .exists()
        );
        let config = fs::read_to_string(root.join("home/.codex/config.toml")).unwrap();
        assert_eq!(config.matches("trusted_content_hash").count(), 1);
        if !prewrite_lock {
            assert!(root.join("home/codex-removed").is_file());
            command(&root)
                .args(["doctor", "-g"])
                .assert()
                .success()
                .stdout("No problems found\n");
        }
        let calls = fs::read(root.join("home/codex-calls")).unwrap();
        command(&root)
            .args(["sync", "-g"])
            .assert()
            .success()
            .stderr(contains("Audited 1 package"));
        assert_eq!(fs::read(root.join("home/codex-calls")).unwrap(), calls);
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

    fn inventory_failure_fixture(root: &Path) {
        let commit = fixture_with(
            root,
            |repo| {
                fs::create_dir_all(repo.join("alternate/.claude-plugin")).unwrap();
                fs::write(
                    repo.join("alternate/.claude-plugin/plugin.json"),
                    r#"{"name":"alternate","version":"1.4.0"}"#,
                )
                .unwrap();
                let catalog = repo.join(".claude-plugin/marketplace.json");
                let data = fs::read_to_string(&catalog).unwrap();
                fs::write(
                    &catalog,
                    data.replace(
                        r#""alternate","source":"./demo""#,
                        r#""alternate","source":"./alternate""#,
                    ),
                )
                .unwrap();
            },
            &[],
        );
        claude_with(root, &commit, true, "1.4.0", "user", None);
        knacksack::exec_support::write_executable(
            &root.join("bin/claude"),
            r#"#!/bin/sh
case "$*" in
  --version) printf "2.1.347\n" ;;
  "plugin list --json")
    printf "["
    if [ ! -f "$HOME/alternate-removed" ]; then
      printf "%s" '{"id":"alternate@native","scope":"user","version":"1.4.0","enabled":true}'
      if [ ! -f "$HOME/removed" ]; then printf ","; fi
    fi
    if [ ! -f "$HOME/removed" ]; then
      printf "%s" '{"id":"demo@native","scope":"user","version":"1.4.0","enabled":true}'
    fi
    printf "]\n" ;;
  "plugin marketplace list --json")
    printf "%s\n" '[{"name":"native","source":"git","url":"https://example.test/team/market"}]' ;;
  "plugin validate "*) ;;
  "plugin uninstall "*)
    printf "%s\n" "$2 $3" >> "$HOME/uninstall-calls"
    case "$3" in
      alternate@native) printf "removed" > "$HOME/alternate-removed" ;;
      demo@native) printf "removed" > "$HOME/removed" ;;
      *) exit 2 ;;
    esac
    printf "{}\n" ;;
  *) exit 2 ;;
esac
"#,
        );
        knacksack::exec_support::write_executable(
            &root.join("bin/codex"),
            r#"#!/bin/sh
printf '%s\n' "$*" >> "$HOME/codex-calls"
case "$*" in
  --version) printf 'codex-cli 0.170.0\n' ;;
  "plugin marketplace list --json") printf '{"marketplaces":[{"name":"native"}]}\n' ;;
  "plugin list --json --marketplace=native") printf 'command timed out after 30 seconds\n' >&2; exit 1 ;;
  *) exit 2 ;;
esac
"#,
        );
        fs::create_dir(root.join("config")).unwrap();
        fs::write(root.join("config/ks.toml"), "[dependencies]\n").unwrap();
        fs::write(
            root.join("config/ks.lock"),
            knacksack::lock::Lock::new(Vec::new()).write().unwrap(),
        )
        .unwrap();
    }

    fn assert_inventory_failure_preserves_files(
        root: &Path,
        args: &[&str],
    ) -> std::process::Output {
        let paths = [
            "config/ks.toml",
            "config/ks.lock",
            "home/.claude/plugins/installed_plugins.json",
        ];
        let before = paths.map(|path| fs::read(root.join(path)).unwrap());
        let result = command(root).args(args).assert().code(1);
        assert_eq!(paths.map(|path| fs::read(root.join(path)).unwrap()), before);
        assert!(!root.join("home/removed").exists());
        assert!(!root.join("home/alternate-removed").exists());
        assert!(!root.join("home/uninstall-calls").exists());
        assert!(!root.join("state/adopt-journal.jsonl").exists());
        assert_eq!(
            fs::read_to_string(root.join("home/codex-calls")).unwrap(),
            "plugin marketplace list --json\nplugin list --json --marketplace=native\n"
        );
        result.get_output().clone()
    }

    #[test]
    fn failed_native_inventory_leaves_the_scope_and_native_copies_intact() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        inventory_failure_fixture(&root);
        let output = assert_inventory_failure_preserves_files(&root, &["adopt", "-g", "--yes"]);
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(stdout.contains("demo@native"), "{stdout}");
        for text in ["    adds", "[marketplaces]", r#"agents = ["claude"]"#] {
            assert!(!stdout.contains(text), "{stdout}");
        }
        let stderr = String::from_utf8(output.stderr).unwrap();
        for message in [
            "Codex",
            "native plugin list could not be read",
            "Adoption wrote nothing",
            "command timed out after 30 seconds",
            "`ks adopt -g`",
            "`ks adopt -g --agent claude`",
        ] {
            assert!(stderr.contains(message), "{stderr}");
        }
    }

    #[test]
    fn selected_agent_can_adopt_despite_the_other_inventory_failure() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        inventory_failure_fixture(&root);
        command(&root)
            .args(["adopt", "-g", "--yes", "--agent", "claude"])
            .assert()
            .success();
        let manifest = fs::read_to_string(root.join("config/ks.toml")).unwrap();
        for name in ["alternate", "demo"] {
            assert!(
                manifest
                    .lines()
                    .any(|line| line.starts_with(&format!("{name} = "))
                        && line.contains(r#"agents = ["claude"]"#)),
                "{manifest}"
            );
        }
        let calls = fs::read_to_string(root.join("home/codex-calls")).unwrap_or_default();
        assert!(!calls.contains("plugin list --json"), "{calls}");
        assert!(root.join("home/removed").exists());
        assert!(root.join("home/alternate-removed").exists());
    }

    #[test]
    fn dry_run_previews_healthy_copies_and_reports_that_inventory_would_stop_adoption() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        inventory_failure_fixture(&root);
        let output = assert_inventory_failure_preserves_files(&root, &["adopt", "-g", "--dry-run"]);
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(stdout.contains("demo@native"), "{stdout}");
        assert!(stdout.contains("alternate@native"), "{stdout}");
        assert!(stdout.contains("demo = {"), "{stdout}");
        assert!(!stdout.contains(r#"agents = ["claude"]"#), "{stdout}");
        assert!(
            stdout.contains("Proposed entries will not be written"),
            "{stdout}"
        );
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(
            stderr.contains("A real run would stop before writing"),
            "{stderr}"
        );
        assert!(stderr.contains("timed out after 30 seconds"), "{stderr}");
        assert!(stderr.contains("marketplace native"), "{stderr}");
    }

    #[test]
    fn failed_native_inventory_json_keeps_the_error_and_problem_skip() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        inventory_failure_fixture(&root);
        let output =
            assert_inventory_failure_preserves_files(&root, &["adopt", "-g", "--yes", "--json"]);
        let document: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(document["status"], "error");
        assert_eq!(document["error"]["code"], 1);
        assert!(
            document["error"]["headline"]
                .as_str()
                .unwrap()
                .contains("Codex")
        );
        assert!(
            document["error"]["help"]
                .to_string()
                .contains("ks adopt -g --agent claude")
        );
        assert_eq!(document["skipped"][0]["plugin"], "codex");
        assert!(
            document["skipped"][0]["reason"]
                .as_str()
                .unwrap()
                .contains("command timed out after 30 seconds")
        );
    }

    #[test]
    fn failed_inventory_stops_an_unattended_quiet_adoption_with_the_named_retry() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        inventory_failure_fixture(&root);
        let output = assert_inventory_failure_preserves_files(
            &root,
            &["adopt", "-g", "--quiet", "demo", "alternate"],
        );
        assert!(output.stdout.is_empty());
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.contains("Adoption wrote nothing"), "{stderr}");
        assert!(
            !stderr.contains("adoption requires confirmation"),
            "{stderr}"
        );
        assert!(stderr.contains("`ks adopt -g demo alternate`"), "{stderr}");
        assert!(
            stderr.contains("`ks adopt -g --agent claude demo alternate`"),
            "{stderr}"
        );
    }

    #[test]
    fn failed_inventory_preserves_agent_and_quotes_names_in_retry_help() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        inventory_failure_fixture(&root);
        command(&root)
            .args(["adopt", "-g", "--agent", "codex", "two words"])
            .assert()
            .code(1)
            .stderr(contains("`ks adopt -g --agent codex 'two words'`"));
    }

    fn fail_claude_inventory(root: &Path) {
        knacksack::exec_support::write_executable(
            &root.join("bin/claude"),
            "#!/bin/sh\nprintf 'fixture list failed\\n' >&2\nexit 1\n",
        );
    }

    #[test]
    fn failed_inventory_offers_no_alternative_when_other_agent_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("bin")).unwrap();
        fail_claude_inventory(root);
        command(root)
            .args(["adopt", "-g"])
            .assert()
            .code(1)
            .stderr(contains(
                "native plugin list could not be read for Claude Code",
            ))
            .stderr(contains("--agent codex").not());
        assert!(!root.join("config/ks.toml").exists());
    }

    #[test]
    fn failed_inventory_reports_two_agents_without_an_alternative() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        inventory_failure_fixture(&root);
        fail_claude_inventory(&root);
        let output = assert_inventory_failure_preserves_files(&root, &["adopt", "-g", "--json"]);
        let document: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let error = &document["error"];
        let headline = error["headline"].as_str().unwrap();
        assert!(
            headline.contains("Claude Code") && headline.contains("Codex"),
            "{error}"
        );
        assert_eq!(document["skipped"].as_array().unwrap().len(), 2);
        let causes = error["cause"].to_string();
        assert!(causes.contains("fixture list failed"), "{error}");
        assert!(
            causes.contains("command timed out after 30 seconds"),
            "{error}"
        );
        assert!(!error["help"].to_string().contains("--agent"), "{error}");
    }

    #[test]
    fn failed_inventory_json_includes_the_planning_error() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        inventory_failure_fixture(&root);
        fs::write(root.join("config/ks.toml"), "[dependencies\n").unwrap();
        let output = assert_inventory_failure_preserves_files(&root, &["adopt", "-g", "--json"]);
        let document: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let causes = document["error"]["cause"].as_array().unwrap();
        assert!(
            causes
                .iter()
                .any(|cause| cause == "invalid ks.toml manifest"),
            "{document}"
        );
        assert!(
            causes.iter().any(|cause| cause
                .as_str()
                .is_some_and(|text| text.contains("unclosed table"))),
            "{document}"
        );
    }

    #[test]
    fn codex_remote_note_does_not_hide_the_emptied_marketplace() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fixture(&root);
        codex(&root, "https://example.test/team/market");
        fs::write(root.join("home/remote-catalog"), "").unwrap();
        command(&root)
            .env("COLUMNS", "160")
            .args(["adopt", "-g", "--yes", "--agent", "codex"])
            .assert()
            .success()
            .stderr(
                contains("Codex remote catalog plugins are not checked: hosted-catalog.").count(1),
            )
            .stderr(contains("Unused marketplace native in Codex.").count(1));
        let calls = fs::read_to_string(root.join("home/codex-calls")).unwrap();
        assert!(calls.contains("plugin remove demo@native --json"));
        assert!(
            !calls
                .lines()
                .any(|call| call.starts_with("plugin list") && call.ends_with("hosted-catalog"))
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
            .code(1)
            .stderr(contains(
                "note: 2 plugin copies not adopted (reasons above)",
            ));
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
        knacksack::exec_support::write_executable(
            &script,
            fs::read_to_string(&script)
                .unwrap()
                .replace("printf '%s' \"$*\" > \"$HOME/removed\"", "exit 9"),
        );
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
            3
        );
        assert!(
            fs::read_to_string(root.join("state/adopt-journal.jsonl"))
                .unwrap()
                .contains(r#""event":"removal_failed""#)
        );
    }

    #[test]
    fn unmatched_cache_previews_the_source_tip_and_can_be_adopted() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let tip = fixture(&root);
        fixture_git(&root, &["tag", "-d", "v1.4.0"]);
        codex(&root, "https://example.test/team/market");
        command(&root)
            .args(["adopt", "-g", "--dry-run"])
            .assert()
            .success()
            .stdout(contains(format!(
                "user scope, installed version 1.4.0, selected revision {}",
                &tip[..7]
            )));
        command(&root)
            .args(["adopt", "-g", "--yes"])
            .assert()
            .success();
        assert!(root.join("home/codex-removed").exists());
        assert!(
            fs::read_to_string(root.join("config/ks.lock"))
                .unwrap()
                .contains(&tip)
        );
    }

    #[test]
    fn adopts_an_untagged_cache_copy_with_runtime_bytecode_from_the_source_history() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let old = fixture(&root);
        fixture_git(&root, &["tag", "-d", "v1.4.0"]);
        let cache = root.join("home/.codex/plugins/cache/native/demo/1.4.0/.claude-plugin");
        fs::create_dir_all(&cache).unwrap();
        let source = root.join("home/market.git/demo/.claude-plugin/plugin.json");
        fs::copy(&source, cache.join("plugin.json")).unwrap();
        let bytecode = cache.with_file_name("__pycache__");
        fs::create_dir(&bytecode).unwrap();
        fs::write(bytecode.join("sample.pyc"), "runtime").unwrap();
        fs::write(&source, r#"{"name":"demo","version":"1.5.0"}"#).unwrap();
        fixture_git(&root, &["commit", "-am", "Update"]);
        codex(&root, "https://example.test/team/market");
        command(&root)
            .args(["adopt", "-g", "--dry-run"])
            .assert()
            .success()
            .stdout(contains(format!(
                "user scope, installed version 1.4.0 (revision {})\n",
                &old[..7]
            )));
        command(&root)
            .args(["adopt", "-g", "--yes"])
            .assert()
            .success();
        assert!(root.join("home/codex-removed").exists());
        assert!(
            fs::read_to_string(root.join("config/ks.lock"))
                .unwrap()
                .contains(&old)
        );
    }

    #[test]
    fn timed_out_cache_history_previews_why_the_source_tip_was_selected() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let tip = fixture(&root);
        fixture_git(&root, &["tag", "-d", "v1.4.0"]);
        let cache = root.join("home/.codex/plugins/cache/native/demo/1.4.0");
        fs::create_dir_all(&cache).unwrap();
        fs::write(cache.join("unknown.txt"), "No matching revision").unwrap();
        codex(&root, "https://example.test/team/market");
        let git = root.join("bin/git");
        let real_git = fs::read_link(&git).unwrap();
        fs::remove_file(&git).unwrap();
        knacksack::exec_support::write_executable(
            &git,
            format!(
                r#"#!/bin/sh
case " $* " in
  *" --unshallow "*) /usr/bin/touch "$HOME/full-fetch";;
  *" --deepen=200 "*) /bin/sleep 60;;
esac
exec "{}" "$@"
"#,
                real_git.display()
            ),
        );
        command(&root)
            .args(["adopt", "-g", "--dry-run"])
            .assert()
            .code(0)
            .stdout(contains(format!(
                "installed version 1.4.0, selected revision {}",
                &tip[..7]
            )))
            .stdout(contains("the source history check timed out"));
        assert!(!root.join("home/full-fetch").exists());
    }

    #[test]
    fn finds_a_reexported_cache_copy_in_its_upstream_repository() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fixture_with(
            &root,
            |repo| {
                fs::write(repo.join(".claude-plugin/marketplace.json"),
                r#"{"name":"native","owner":{"name":"Fixture"},"plugins":[{"name":"demo","source":{"source":"git-subdir","url":"https://example.test/team/upstream","path":"demo"}}]}"#).unwrap();
            },
            &[],
        );
        let home = root.join("home");
        let upstream = home.join("upstream.git");
        let path = upstream.to_str().unwrap();
        fixture_git(&root, &["clone", ".", path]);
        let git = |args: &[&str]| {
            let mut command = vec!["-C", path];
            command.extend_from_slice(args);
            fixture_git(&root, &command)
        };
        git(&["tag", "-d", "v1.4.0"]);
        let manifest = upstream.join("demo/.claude-plugin/plugin.json");
        fs::write(
            &manifest,
            r#"{"name":"demo","version":"1.4.0","description":"Upstream"}"#,
        )
        .unwrap();
        git(&["commit", "-am", "Publish upstream plugin"]);
        let old = git(&["rev-parse", "HEAD"]);
        let cache = home.join(".codex/plugins/cache/native/demo/1.4.0/.claude-plugin");
        fs::create_dir_all(&cache).unwrap();
        fs::copy(&manifest, cache.join("plugin.json")).unwrap();
        fs::write(&manifest, r#"{"name":"demo","version":"1.5.0"}"#).unwrap();
        git(&["commit", "-am", "Update upstream plugin"]);
        let config = home.join(".gitconfig");
        let original = fs::read_to_string(&config).unwrap();
        let ssh = root.join("bin/ssh-fixture");
        knacksack::exec_support::write_executable(
            &ssh,
            r#"#!/bin/sh
case "$1" in
  fixture-upstream) exec git upload-pack "$HOME/upstream.git";;
  *) exec git upload-pack "$HOME/market.git";;
esac
"#,
        );
        let original = original
            .lines()
            .filter(|line| !line.trim_start().starts_with("sshCommand"))
            .collect::<Vec<_>>()
            .join("\n");
        fs::write(&config, format!(
            "{original}\n    sshCommand = {}\n[url \"ssh://fixture-upstream/upstream\"]\n    insteadOf = https://example.test/team/upstream\n",
            ssh.display(),
        )).unwrap();
        codex(&root, "https://example.test/team/market");
        command(&root)
            .args(["adopt", "-g", "--dry-run"])
            .assert()
            .success()
            .stdout(contains(
                "    source  installed from marketplace native\n            selected Git source https://example.test/team/upstream (demo)\n",
            ));
        command(&root)
            .args(["adopt", "-g", "--yes"])
            .assert()
            .success();
        let lock = fs::read_to_string(root.join("config/ks.lock")).unwrap();
        assert!(lock.contains(&old), "{lock}");
        assert!(
            lock.contains("https://example.test/team/upstream?subdir=demo"),
            "{lock}"
        );
    }

    #[test]
    fn different_native_commits_choose_the_newer_commit_for_both_agents() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let old = fixture(&root);
        let source = root.join("home/market.git/demo/.claude-plugin/plugin.json");
        fs::write(&source, r#"{"name":"demo","version":"1.5.0"}"#).unwrap();
        fixture_git(&root, &["commit", "-am", "Update"]);
        fixture_git(&root, &["tag", "v1.5.0"]);
        let tip = fixture_git(&root, &["rev-parse", "HEAD"]);
        let cache = root.join("home/.codex/plugins/cache/native/demo/1.5.0/.claude-plugin");
        fs::create_dir_all(&cache).unwrap();
        fs::copy(&source, cache.join("plugin.json")).unwrap();
        claude_with(&root, &old, true, "1.4.0", "user", None);
        codex(&root, "https://example.test/team/market");
        let script = root.join("bin/codex");
        let text = fs::read_to_string(&script)
            .unwrap()
            .replace("1.4.0", "1.5.0");
        knacksack::exec_support::write_executable(&script, text);
        command(&root)
            .args(["adopt", "-g", "--dry-run"])
            .assert()
            .success()
            .stdout(contains_preview_text(format!(
                "Claude Code, user scope, installed version 1.4.0 (revision {}), selected version 1.5.0 (revision {})",
                &old[..7], &tip[..7],
            )))
            .stdout(contains(format!("Codex, user scope, installed version 1.5.0 (revision {})\n", &tip[..7])));
        command(&root)
            .args(["adopt", "-g", "--yes"])
            .assert()
            .success();
        assert!(root.join("home/removed").exists());
        assert!(root.join("home/codex-removed").exists());
        assert!(
            fs::read_to_string(root.join("config/ks.lock"))
                .unwrap()
                .contains(&tip)
        );
        assert!(
            !fs::read_to_string(root.join("config/ks.toml"))
                .unwrap()
                .contains("agents")
        );
    }

    #[test]
    fn comparison_timeout_shows_both_native_revisions_and_locks_the_tip() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let old = fixture(&root);
        let source = root.join("home/market.git/demo/.claude-plugin/plugin.json");
        fs::write(&source, r#"{"name":"demo","version":"1.5.0"}"#).unwrap();
        fixture_git(&root, &["commit", "-am", "Installed by the second agent"]);
        let middle = fixture_git(&root, &["rev-parse", "HEAD"]);
        let cache = root.join("home/.codex/plugins/cache/native/demo/1.5.0/.claude-plugin");
        fs::create_dir_all(&cache).unwrap();
        fs::copy(&source, cache.join("plugin.json")).unwrap();
        fs::write(&source, r#"{"name":"demo","version":"1.6.0"}"#).unwrap();
        fixture_git(&root, &["commit", "-am", "Current upstream tip"]);
        let tip = fixture_git(&root, &["rev-parse", "HEAD"]);

        claude_with(&root, &old, true, "1.4.0", "user", None);
        codex(&root, "https://example.test/team/market");
        let script = root.join("bin/codex");
        let text = fs::read_to_string(&script)
            .unwrap()
            .replace("1.4.0", "1.5.0");
        knacksack::exec_support::write_executable(&script, text);

        let git = root.join("bin/git");
        let real_git = fs::read_link(&git).unwrap();
        fs::remove_file(&git).unwrap();
        knacksack::exec_support::write_executable(
            &git,
            r#"#!/bin/sh
for argument do
  case "$argument" in
    --date-order)
      printf 'comparing revisions\n' > "$HOME/comparison"
      /bin/sleep 24
      ;;
    --unshallow)
      printf 'unexpected full history fetch\n' > "$HOME/unshallowed"
      ;;
  esac
done
exec "$FIXTURE_GIT" "$@"
"#,
        );

        command(&root)
            .env("FIXTURE_GIT", real_git)
            .timeout(std::time::Duration::from_secs(90))
            .args(["adopt", "-g", "--yes"])
            .assert()
            .success()
            .stdout(contains("the native revision comparison timed out"))
            .stdout(contains_preview_text(format!(
                "installed version 1.4.0 (revision {}), selected revision {}",
                &old[..7],
                &tip[..7]
            )))
            .stdout(contains_preview_text(format!(
                "installed version 1.5.0 (revision {}), selected revision {}",
                &middle[..7],
                &tip[..7]
            )));
        assert!(root.join("home/comparison").exists());
        assert!(!root.join("home/unshallowed").exists());
        let lock =
            knacksack::lock::Lock::parse(&fs::read_to_string(root.join("config/ks.lock")).unwrap())
                .unwrap();
        assert_eq!(lock.packages[0].commit.as_deref(), Some(tip.as_str()));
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
        knacksack::exec_support::write_executable(&script, edited);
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
        knacksack::exec_support::write_executable(
            &script,
            fs::read_to_string(&script)
                .unwrap()
                .replace("demo@native", "alternate@native")
                .replace(
                    r#""name":"demo","marketplaceName":"native""#,
                    r#""name":"alternate","marketplaceName":"native""#,
                ),
        );
        command(&root)
            .args(["adopt", "-g", "--yes"])
            .assert()
            .success()
            .stderr(contains("Removed 2 native copies"))
            .stderr(contains("claude plugin marketplace remove native"))
            .stderr(contains("codex plugin marketplace remove native"));
        let manifest = fs::read_to_string(root.join("config/ks.toml")).unwrap();
        assert!(!manifest.contains("agents"), "{manifest}");
        assert!(!manifest.contains("alternate"), "{manifest}");
    }

    #[test]
    fn unused_marketplace_notice_only_checks_the_agent_that_removed_a_copy() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let commit = fixture(&root);
        claude_with(&root, &commit, true, "1.4.0", "user", None);
        codex(&root, "https://example.test/team/market");
        fs::write(root.join("home/codex-removed"), "absent").unwrap();
        let report = command(&root)
            .args(["adopt", "-g", "--yes", "--agent", "claude"])
            .assert()
            .success();
        let notes = String::from_utf8_lossy(&report.get_output().stderr);
        assert!(notes.contains("claude plugin marketplace remove native"));
        assert!(
            !notes.contains("codex plugin marketplace remove native"),
            "{notes}"
        );
    }

    #[test]
    fn live_adoption_without_confirmation_has_a_command_error() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let commit = fixture(&root);
        claude(&root, &commit, true, "1.4.0");
        let result = command(&root)
            .args(["adopt", "--json"])
            .assert()
            .code(1)
            .stderr(contains("adoption requires confirmation"));
        let json: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
        assert_eq!(json["status"], "error");
        assert!(json["error"].is_object());
        for path in [
            "ks.toml",
            "ks.lock",
            "state/adopt-journal.jsonl",
            "home/removed",
        ] {
            assert!(!root.join(path).exists(), "{path}");
        }
        command(&root)
            .args(["adopt", "--yes", "--locked", "--json"])
            .assert()
            .code(4)
            .stdout(contains(r#""status":"error""#));
    }

    fn agent_only_plugin(repo: &Path) {
        let agents = repo.join("demo/agents");
        fs::create_dir(&agents).unwrap();
        fs::write(agents.join("review.md"), "Review changes.\n").unwrap();
    }

    #[test]
    fn unsupported_only_native_copy_leaves_the_manifest_and_lock_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fixture_with(&root, agent_only_plugin, &[]);
        assert_unsupported_only(
            &root,
            "Codex cannot load this plugin's agent definitions, so there is nothing to adopt for it.",
        );
    }

    #[test]
    fn unsupported_native_copy_stays_locked_only_as_a_dependency() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let commit = fixture_with(
            &root,
            |repo| {
                fs::write(
                    repo.join(".claude-plugin/marketplace.json"),
                    r#"{"name":"native","owner":{"name":"Fixture"},"plugins":[{"name":"demo","source":"./demo"},{"name":"lib","source":"./lib"}]}"#,
                )
                .unwrap();
                fs::write(
                    repo.join("demo/ks.toml"),
                    "[dependencies]\nlib = { git = 'https://example.test/team/market', subdir = 'lib' }\n",
                )
                .unwrap();
                fs::create_dir_all(repo.join("lib/.claude-plugin")).unwrap();
                fs::write(
                    repo.join("lib/.claude-plugin/plugin.json"),
                    r#"{"name":"lib","version":"1.4.0"}"#,
                )
                .unwrap();
                fs::create_dir(repo.join("lib/agents")).unwrap();
                fs::write(repo.join("lib/agents/review.md"), "Review changes.\n").unwrap();
            },
            &["lib--v1.4.0"],
        );
        let cache = root.join("home/.codex/plugins/cache/native/lib/1.4.0");
        fs::create_dir_all(cache.join(".claude-plugin")).unwrap();
        fs::create_dir(cache.join("agents")).unwrap();
        let lib = root.join("home/market.git/lib");
        for file in [".claude-plugin/plugin.json", "agents/review.md"] {
            fs::copy(lib.join(file), cache.join(file)).unwrap();
        }
        fs::write(
            lib.join(".claude-plugin/plugin.json"),
            r#"{"name":"lib","version":"1.5.0"}"#,
        )
        .unwrap();
        fixture_git(&root, &["commit", "-am", "Update the library"]);
        fixture_git(&root, &["tag", "lib--v1.5.0"]);
        let lib_tip = fixture_git(&root, &["rev-parse", "HEAD"]);
        claude_with(&root, &commit, true, "1.4.0", "user", None);
        codex(&root, "https://example.test/team/market.git");
        let script = root.join("bin/codex");
        knacksack::exec_support::write_executable(
            &script,
            fs::read_to_string(&script).unwrap().replace("demo", "lib"),
        );

        let result = command(&root)
            .args(["adopt", "-g", "--yes", "--json"])
            .assert()
            .success();
        let outcome: serde_json::Value =
            serde_json::from_slice(&result.get_output().stdout).unwrap();
        assert_eq!(
            outcome,
            serde_json::json!({
                "status":"ok",
                "adopted":["demo"],
                "removed":[{"agent":"claude","plugin":"demo@native","scope":"user"}],
                "skipped":[{"plugin":"lib@native","reason":"Codex cannot load this plugin's agent definitions, so there is nothing to adopt for it."}]
            })
        );
        let manifest = fs::read_to_string(root.join("config/ks.toml")).unwrap();
        let dependencies = knacksack::manifest::parse(&manifest).unwrap().dependencies;
        assert_eq!(dependencies.keys().collect::<Vec<_>>(), ["demo"]);
        assert!(manifest.contains("agents = [\"claude\"]"), "{manifest}");
        let lock = fs::read_to_string(root.join("config/ks.lock")).unwrap();
        let lock = knacksack::lock::Lock::parse(&lock).unwrap();
        let [demo, lib] = lock.packages.as_slice() else {
            panic!("expected the direct and transitive package, got {lock:?}");
        };
        assert_eq!(demo.name, "demo");
        assert_eq!(lib.name, "lib");
        assert_eq!(lib.commit.as_deref(), Some(lib_tip.as_str()));
        assert_eq!(demo.dependencies[0].name, lib.name);
        assert_eq!(lib.agents, [knacksack::agents::Agent::Claude]);
        let calls = fs::read_to_string(root.join("home/codex-calls")).unwrap();
        assert!(!calls.contains("plugin add"), "{calls}");
        assert!(!calls.contains("plugin remove"), "{calls}");
        assert!(!root.join("home/codex-removed").exists());
    }

    #[test]
    fn native_copy_with_hooks_in_two_files_is_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fixture_with(
            &root,
            |repo| {
                let plugin = repo.join("demo");
                fs::write(
                    plugin.join(".claude-plugin/plugin.json"),
                    r#"{"name":"demo","version":"1.4.0","hooks":"./other.json"}"#,
                )
                .unwrap();
                fs::create_dir(plugin.join("hooks")).unwrap();
                let hooks = r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo fixture"}]}]}}"#;
                fs::write(plugin.join("hooks/hooks.json"), hooks).unwrap();
                fs::write(plugin.join("other.json"), hooks).unwrap();
            },
            &[],
        );
        assert_unsupported_only(
            &root,
            "This plugin has hooks in more than one file, which Codex cannot load. The native copy was kept.",
        );
    }

    fn assert_unsupported_only(root: &Path, expected: &str) {
        codex(root, "https://example.test/team/market.git");
        let result = command(root)
            .args(["adopt", "-g", "--yes", "--agent", "codex"])
            .assert()
            .success()
            .stdout(contains("    adds    ").not())
            .stderr(contains("note: 1 plugin copy not adopted (reasons above)"));
        let preview = String::from_utf8_lossy(&result.get_output().stdout);
        assert!(
            preview
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .contains(&format!("note not adopted: {expected}")),
            "{preview}"
        );
        assert!(!root.join("config/ks.toml").exists());
        assert!(!root.join("config/ks.lock").exists());

        fs::create_dir_all(root.join("config")).unwrap();
        let manifest = "# Keep this comment\n[dependencies]\n";
        let lock = knacksack::lock::Lock::new(Vec::new()).write().unwrap();
        fs::write(root.join("config/ks.toml"), manifest).unwrap();
        fs::write(root.join("config/ks.lock"), &lock).unwrap();
        command(root)
            .args(["adopt", "-g", "--yes", "--agent", "codex", "demo@native"])
            .assert()
            .code(1)
            .stderr(contains(
                "warning: adoption of demo@native\n  help: There is nothing to retry on Codex.\n",
            ))
            .stderr(contains("to retry adoption of").not());
        let result = command(root)
            .env("COLUMNS", "160")
            .args([
                "adopt",
                "-g",
                "--yes",
                "--agent",
                "codex",
                "demo@native",
                "--json",
            ])
            .assert()
            .code(1)
            .stderr(contains("warning: demo@native"))
            .stderr(contains("There is nothing to retry on Codex."))
            .stderr(contains("note: 1 plugin copy not adopted (reasons above)"))
            .stderr(contains("codex plugin list --json").not());
        let message = String::from_utf8_lossy(&result.get_output().stderr);
        assert!(
            message
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .contains(&format!("cause: {expected}")),
            "{message}"
        );
        let value: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
        assert_eq!(
            value,
            serde_json::json!({
                "status":"problems","adopted":[],"removed":[],
                "skipped":[{"plugin":"demo@native","reason":expected}]
            })
        );
        assert_eq!(
            fs::read_to_string(root.join("config/ks.toml")).unwrap(),
            manifest
        );
        assert_eq!(
            fs::read_to_string(root.join("config/ks.lock")).unwrap(),
            lock
        );
        assert!(!root.join("state/adopt-journal.jsonl").exists());
        assert!(!root.join("home/codex-removed").exists());
    }

    #[test]
    fn changed_native_hook_requires_its_own_adoption_decision() {
        let matching_question = "? Adopt this package: demo, whose code matches what runs now?";
        for (command, question) in [
            ("echo native", "? Let demo run this code?"),
            ("echo selected", matching_question),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            let hook = |command: &str| {
                format!(
                    r#"{{"hooks":{{"SessionStart":[{{"hooks":[{{"type":"command","command":"{command}"}}]}}]}}}}"#
                )
            };
            let commit = fixture_with(
                &root,
                |repo| {
                    fs::create_dir(repo.join("demo/hooks")).unwrap();
                    fs::write(repo.join("demo/hooks/hooks.json"), hook("echo selected")).unwrap();
                },
                &[],
            );
            let native = root.join("home/market.git/demo");
            fs::write(native.join("hooks/hooks.json"), hook(command)).unwrap();
            claude_with(&root, &commit, true, "1.4.0", "local", Some(&native));
            let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../proof/pty-answer.py");
            let run = |answer| {
                Command::new("python3")
                    .env_clear()
                    .env("HOME", root.join("home"))
                    .env("KNACKSACK_CONFIG_DIR", root.join("config"))
                    .env("KNACKSACK_CACHE_DIR", root.join("cache"))
                    .env("KNACKSACK_STATE_DIR", root.join("state"))
                    .env(
                        "PATH",
                        std::env::join_paths([root.join("bin"), "/usr/bin".into(), "/bin".into()])
                            .unwrap(),
                    )
                    .current_dir(&root)
                    .arg(&script)
                    .args([
                        answer,
                        env!("CARGO_BIN_EXE_ks"),
                        "--color",
                        "never",
                        "adopt",
                    ])
                    .output()
                    .unwrap()
            };
            let output = run("n");
            let transcript = String::from_utf8_lossy(&output.stdout);
            assert!(output.status.success(), "{transcript}");
            assert!(transcript.contains(question), "{transcript}");
            assert_eq!(
                transcript.contains(matching_question),
                command == "echo selected",
                "{transcript}"
            );
            assert!(!root.join("ks.toml").exists());
            assert!(!root.join("home/removed").exists());

            let output = run("y");
            let transcript = String::from_utf8_lossy(&output.stdout);
            assert!(output.status.success(), "{transcript}");
            assert_eq!(transcript.matches(question).count(), 1, "{transcript}");
            assert_eq!(
                transcript.matches("What the code does").count(),
                usize::from(command == "echo native"),
                "{transcript}"
            );
            assert!(root.join("ks.lock").exists());
            assert!(root.join("home/removed").exists());
        }
    }

    #[test]
    fn agent_only_native_copy_stays_installed_when_the_other_copy_is_adopted() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let commit = fixture_with(&root, agent_only_plugin, &[]);
        claude_with(
            &root,
            &commit,
            true,
            "1.4.0",
            "user",
            Some(&root.join("home/market.git/demo")),
        );
        codex(&root, "https://example.test/team/market.git");

        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../proof/pty-answer.py");
        let declined = Command::new("python3")
            .env_clear()
            .env("HOME", root.join("home"))
            .env("KNACKSACK_CONFIG_DIR", root.join("config"))
            .env("KNACKSACK_CACHE_DIR", root.join("cache"))
            .env("KNACKSACK_STATE_DIR", root.join("state"))
            .env(
                "PATH",
                std::env::join_paths([root.join("bin"), "/usr/bin".into(), "/bin".into()]).unwrap(),
            )
            .current_dir(&root)
            .arg(script)
            .args([
                "n",
                env!("CARGO_BIN_EXE_ks"),
                "--color",
                "never",
                "adopt",
                "-g",
            ])
            .output()
            .unwrap();
        let preview = String::from_utf8_lossy(&declined.stdout);
        assert!(declined.status.success(), "{preview}");
        let preview = preview.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            preview.contains("leave 1 not adoptable, left as they are"),
            "{preview}"
        );
        assert!(
            preview.contains("? Adopt this package: demo, whose code matches what runs now?"),
            "{preview}"
        );
        assert!(
            preview.contains("note: 1 plugin copy not adopted (reasons above)"),
            "{preview}"
        );

        assert_cmd::Command::from_std({
            let mut command = Command::new("python3");
            command
                .env_clear()
                .env("HOME", root.join("home"))
                .env("KNACKSACK_CONFIG_DIR", root.join("config"))
                .env("KNACKSACK_CACHE_DIR", root.join("cache"))
                .env("KNACKSACK_STATE_DIR", root.join("state"))
                .env("KNACKSACK_TEST_PTY_ROWS", "24")
                .env("LANG", "C.UTF-8")
                .env(
                    "PATH",
                    std::env::join_paths([root.join("bin"), "/usr/bin".into(), "/bin".into()])
                        .unwrap(),
                )
                .current_dir(&root)
                .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../proof/pty-answer.py"))
                .args([
                    "n",
                    env!("CARGO_BIN_EXE_ks"),
                    "--color",
                    "never",
                    "adopt",
                    "-g",
                ]);
            command
        })
        .timeout(std::time::Duration::from_secs(15))
        .assert()
        .success()
        .stdout(contains("\x1b[?1049h").and(contains("\x1b[?1049l")))
        .stdout(contains("╭─ Adopt into ks ").count(1))
        .stdout(contains("Adopt into ks").count(1))
        .stdout(contains("leave  1  not adoptable, left as they are"))
        .stdout(contains("note: 1 plugin copy not adopted (reasons above)"));

        let result = command(&root)
            .args(["adopt", "-g", "--yes", "--json"])
            .assert()
            .success()
            .stderr(contains("note: demo@native"))
            .stderr(contains("note: 1 plugin copy not adopted (reasons above)"));
        let value: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
        assert_eq!(
            value,
            serde_json::json!({
                "status":"ok",
                "adopted":["demo"],
                "removed":[{"agent":"claude","plugin":"demo@native","scope":"user"}],
                "skipped":[{"plugin":"demo@native","reason":"Codex cannot load this plugin's agent definitions. The native copy was kept."}]
            })
        );
        let journal = fs::read_to_string(root.join("state/adopt-journal.jsonl")).unwrap();
        assert_eq!(journal.lines().count(), 1);
        assert!(!root.join("home/managed").exists());
        assert!(!root.join("home/codex-removed").exists());

        let manifest = fs::read_to_string(root.join("config/ks.toml")).unwrap();
        assert!(manifest.contains("agents = [\"claude\"]"), "{manifest}");
    }

    #[test]
    fn codex_gate_failure_keeps_both_copies_and_gives_a_finishing_command() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fixture(&root);
        codex(&root, "https://example.test/team/market");
        let script = root.join("bin/codex");
        knacksack::exec_support::write_executable(
            &script,
            fs::read_to_string(&script).unwrap().replace(
                r#""marketplaceName":"ks-global","version":"1.4.0""#,
                r#""marketplaceName":"ks-global","version":"9.0.0""#,
            ),
        );
        command(&root)
            .args(["adopt", "-g", "--yes"])
            .assert()
            .code(1)
            .stderr(contains("ks doctor -g --fix").not())
            .stderr(contains("codex plugin list --json --marketplace=ks-global"));
        assert!(root.join("home/managed").is_file());
        assert!(!root.join("home/codex-removed").exists());
        assert!(!root.join("state/adopt-journal.jsonl").exists());
    }

    #[test]
    fn codex_gate_preserves_native_copy_when_a_hook_cannot_run() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fixture_with(
            &root,
            |repo| {
                let hooks = repo.join("demo/hooks");
                fs::create_dir(&hooks).unwrap();
                fs::write(hooks.join("hooks.json"), r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"${CLAUDE_PLUGIN_DATA}/run"}]}]}}"#).unwrap();
            },
            &[],
        );
        codex(&root, "https://example.test/team/market");
        command(&root)
            .args(["adopt", "-g", "--yes", "--trust"])
            .assert()
            .code(1)
            .stderr(contains("ks did not approve 1 hook in demo for Codex"));
        assert!(root.join("home/managed").exists());
        assert!(!root.join("home/codex-removed").exists());
        assert!(!root.join("state/adopt-journal.jsonl").exists());
    }

    #[test]
    fn codex_gate_keeps_the_verification_commands_own_help() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fixture(&root);
        codex(&root, "https://example.test/team/market");
        let script = root.join("bin/codex");
        let contents = fs::read_to_string(&script).unwrap().replace(
            r#""app-server --stdio")"#,
            r#""app-server --stdio") exit 7 ;;"app-server unused")"#,
        );
        knacksack::exec_support::write_executable(&script, contents);
        command(&root)
            .args(["adopt", "-g", "--yes"])
            .assert()
            .code(1)
            .stderr(contains("run codex app-server --stdio to diagnose"))
            .stderr(contains("ks doctor -g --fix").not());
        assert!(!root.join("home/codex-removed").exists());
        assert!(!root.join("state/adopt-journal.jsonl").exists());
    }

    #[test]
    fn existing_scope_failure_is_reported_once_without_blame() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let commit = fixture(&root);
        claude(&root, &commit, true, "1.4.0");
        fs::write(
            root.join("ks.toml"),
            "[dependencies]\nmissing = { path = 'missing' }\n",
        )
        .unwrap();
        let result = command(&root)
            .args(["adopt", "--dry-run", "--json"])
            .assert()
            .code(1);
        let json: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
        assert_eq!(json["status"], "error");
        let error = String::from_utf8_lossy(&result.get_output().stderr);
        assert!(error.contains("missing"));
        assert!(!error.contains("cannot resolve with the other adoptions"));
    }

    #[test]
    fn absent_codex_is_quiet_and_home_refusal_gives_adopt_help() {
        let dir = tempfile::tempdir().unwrap();
        command(dir.path())
            .args(["adopt", "--dry-run"])
            .assert()
            .success()
            .stderr("");
        command(dir.path())
            .current_dir(dir.path().join("home"))
            .args(["adopt", "--dry-run"])
            .assert()
            .code(1)
            .stderr(contains("cannot create ks.toml in your home folder"))
            .stderr(contains("ks adopt -g"));
    }

    #[test]
    fn dry_run_shows_missing_edit_evidence_and_merges_equal_agent_rows() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let commit = fixture(&root);
        claude_with(&root, &commit, true, "1.4.0", "user", None);
        codex(&root, "https://example.test/team/market");
        let cache = root.join("home/.codex/plugins/cache/native/demo/1.4.0/.claude-plugin");
        fs::create_dir_all(&cache).unwrap();
        fs::copy(
            root.join("home/market.git/demo/.claude-plugin/plugin.json"),
            cache.join("plugin.json"),
        )
        .unwrap();
        let git = root.join("bin/git");
        fs::create_dir(root.join("bin/real")).unwrap();
        fs::rename(&git, root.join("bin/real/git")).unwrap();
        knacksack::exec_support::write_executable(
            &git,
            r#"#!/bin/sh
case " $* " in
  *" ls-remote "*) printf 'refs\n' ;;
  *" ls-tree "*":(top,literal).claude-plugin/marketplace.json "*) printf 'catalog\n' ;;
  *" ls-tree -r "*":demo "*) printf 'package-tree\n' ;;
  *" cat-file --batch "*) printf 'batch\n' ;;
  *" cat-file blob "*|*" cat-file -s "*) printf 'single-blob\n' ;;
esac >> "$HOME/git-trace"
exec "${0%/*}/real/git" "$@"
"#,
        );
        let output = command(&root)
            .args(["adopt", "-g", "--dry-run"])
            .assert()
            .success();
        let text = String::from_utf8_lossy(&output.get_output().stdout);
        assert!(text.contains("Claude Code and Codex"), "{text}");
        assert!(
            text.contains("Local edits could not be checked for 1 plugin copy"),
            "{text}"
        );
        assert!(
            text.lines().all(|line| line.chars().count() <= 100),
            "{text}"
        );
        assert!(!text.contains("the native install folder"), "{text}");
        let trace = fs::read_to_string(root.join("home/git-trace")).unwrap();
        assert_eq!(
            trace.lines().filter(|line| *line == "refs").count(),
            1,
            "{trace}"
        );
        assert_eq!(
            trace.lines().filter(|line| *line == "catalog").count(),
            1,
            "{trace}"
        );
        assert_eq!(trace.lines().filter(|line| *line == "batch").count(), 1);
        assert_eq!(
            trace.lines().filter(|line| *line == "package-tree").count(),
            1,
            "{trace}"
        );
        assert!(!trace.contains("single-blob"), "{trace}");
    }

    #[test]
    fn dry_run_overlaps_ref_advertisements_for_independent_marketplaces() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fixture(&root);
        fixture_git(
            &root,
            &[
                "config",
                "--global",
                "--add",
                "url.ssh://fixture/market.insteadOf",
                "https://example.test/team/second",
            ],
        );
        knacksack::exec_support::write_executable(
            &root.join("bin/claude"),
            r#"#!/bin/sh
case "$*" in
  "plugin list --json")
    printf '%s\n' '[{"id":"demo@native","scope":"user","version":"1.4.0","enabled":true},{"id":"alternate@second","scope":"user","version":"1.4.0","enabled":true}]' ;;
  "plugin marketplace list --json")
    printf 'list\n' >> "$HOME/marketplace-inventory"
    printf '%s\n' '[{"name":"native","source":"git","url":"https://example.test/team/market"},{"name":"second","source":"git","url":"https://example.test/team/second"}]' ;;
  *) exit 2 ;;
esac
"#,
        );
        let git = root.join("bin/git");
        fs::create_dir(root.join("bin/real")).unwrap();
        fs::rename(&git, root.join("bin/real/git")).unwrap();
        knacksack::exec_support::write_executable(
            &git,
            r#"#!/bin/sh
case " $* " in
  *" ls-remote "*" https://example.test/team/market "*) own=first; other=second ;;
  *" ls-remote "*" https://example.test/team/second "*) own=second; other=first ;;
esac
if [ -n "$own" ] && [ ! -f "$HOME/$own" ]; then
  : > "$HOME/$own"
  wait_count=0
  while [ ! -f "$HOME/$other" ] && [ "$wait_count" -lt 60 ]; do
    /bin/sleep 0.05
    wait_count=$((wait_count + 1))
  done
  if [ -f "$HOME/$other" ]; then printf '%s\n' "$own" >> "$HOME/overlap"; fi
fi
exec "${0%/*}/real/git" "$@"
"#,
        );
        command(&root)
            .args(["adopt", "-g", "--dry-run"])
            .assert()
            .success();
        let overlap = fs::read_to_string(root.join("home/overlap")).unwrap();
        assert_eq!(overlap.lines().count(), 2, "{overlap}");
        assert_eq!(
            fs::read_to_string(root.join("home/marketplace-inventory")).unwrap(),
            "list\n"
        );
    }

    #[test]
    fn dry_run_groups_identical_blockers_and_prints_the_detail_once() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        claude_with(&root, &"a".repeat(40), true, "1.4.0", "user", None);
        let agent = root.join("bin/claude");
        knacksack::exec_support::write_executable(
            &agent,
            fs::read_to_string(&agent).unwrap().replace(
                "https://example.test/team/market",
                "https://secret@example.test/team/market",
            ),
        );
        codex(&root, "https://secret@example.test/team/market");
        let result = command(&root)
            .args(["adopt", "-g", "--dry-run"])
            .assert()
            .success();
        let out = String::from_utf8_lossy(&result.get_output().stdout);
        let err = String::from_utf8_lossy(&result.get_output().stderr);
        assert_eq!(
            out.lines()
                .filter(|line| line.starts_with("demo@native"))
                .count(),
            1,
            "{out}"
        );
        assert!(out.contains("Claude Code and Codex"));
        assert_eq!(
            [out.as_ref(), err.as_ref()]
                .join("\n")
                .matches("the marketplace address contains credentials")
                .count(),
            1,
            "{err}"
        );
        assert!(!err.contains("--dry-run"));
        command(&root)
            .args(["adopt", "-g", "--dry-run", "demo"])
            .assert()
            .code(1);
    }

    #[test]
    fn local_marketplace_is_an_informational_skip_unless_requested() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        claude(&root, &"a".repeat(40), true, "1.4.0");
        let agent = root.join("bin/claude");
        let script = fs::read_to_string(&agent).unwrap().replace(
            r#""source":"git","url":"https://example.test/team/market""#,
            r#""source":"directory","path":"/example/local-marketplace""#,
        );
        knacksack::exec_support::write_executable(&agent, script);
        command(&root)
            .args(["adopt", "--dry-run"])
            .assert()
            .success()
            .stdout(contains(
                "not adopted: the marketplace is a local directory or file",
            ))
            .stderr("note: 1 plugin copy not adopted (reasons above)\n");
        command(&root)
            .args(["adopt", "--dry-run", "demo"])
            .assert()
            .code(1)
            .stdout(contains(
                "not adopted: the marketplace is a local directory or file",
            ))
            .stderr("note: 1 plugin copy not adopted (reasons above)\n");
        assert!(!root.join("ks.toml").exists());
    }

    #[test]
    fn claude_gate_checks_settings_and_generated_files_before_removal() {
        use knacksack::agents::{Agent, ScopeId, state::marketplace_dir};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let commit = fixture(&root);
        claude(&root, &commit, false, "1.4.0");
        command(&root).args(["adopt", "--yes"]).assert().code(1);
        claude(&root, &commit, true, "1.4.0");
        let scope = ScopeId::project(&root).unwrap();
        let market = marketplace_dir(&root.join("state"), Agent::Claude, &scope, 1);
        let settings = root.join(".claude/settings.local.json");
        let original = fs::read_to_string(&settings).unwrap();
        let gate = |reason| {
            command(&root)
                .args(["adopt", "--yes"])
                .assert()
                .code(1)
                .stderr(contains(reason));
            assert!(!root.join("home/removed").exists());
            assert!(!root.join("state/adopt-journal.jsonl").exists());
        };
        fs::write(&settings, "{}").unwrap();
        gate("Managed settings");
        fs::write(&settings, original.replace("true", "false")).unwrap();
        gate("the managed copy of demo is not enabled");
        fs::write(&settings, original).unwrap();
        let held = market.with_extension("held");
        fs::rename(&market, &held).unwrap();
        gate("has changed");
        fs::rename(&held, &market).unwrap();
        fs::write(market.join("plugins/demo/extra.txt"), "changed").unwrap();
        gate("has changed");
    }

    #[test]
    fn clean_native_files_allow_removal_without_an_edit_warning() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let commit = fixture(&root);
        let install = root.join("home/market.git/demo");
        claude_with(&root, &commit, true, "1.4.0", "local", Some(&install));
        let output = command(&root).args(["adopt", "--yes"]).assert().success();
        let warnings = String::from_utf8_lossy(&output.get_output().stderr);
        assert!(!warnings.contains("local edits"), "{warnings}");
        assert!(root.join("home/removed").exists());
    }

    #[test]
    fn executable_parts_require_separate_adoption_trust() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let commit = fixture_with(
            &root,
            |repo| {
                fs::create_dir(repo.join("demo/hooks")).unwrap();
                fs::write(repo.join("demo/hooks/hooks.json"), r#"{"modules":["../code/mod.js"],"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo fixture"}]}]}}"#).unwrap();
                fs::write(
                    repo.join("demo/.mcp.json"),
                    r#"{"mcpServers":{"fixture":{"command":"fixture"}}}"#,
                )
                .unwrap();
                for (path, content) in [
                    (".lsp.json", r#"{"py":{"command":"pyright"}}"#),
                    (
                        "monitors/monitors.json",
                        r#"[{"name":"watch","command":"watch"}]"#,
                    ),
                    (
                        "settings.json",
                        r#"{"statusLine":{"command":"show-status"}}"#,
                    ),
                    ("code/mod.js", "export {};"),
                    (
                        "skills/demo/SKILL.md",
                        "---\nname: demo\nhooks: {PreToolUse: [{hooks: [{command: skill-hook}]}]}\n---\n",
                    ),
                ] {
                    let path = repo.join("demo").join(path);
                    fs::create_dir_all(path.parent().unwrap()).unwrap();
                    fs::write(path, content).unwrap();
                }
            },
            &[],
        );
        claude(&root, &commit, true, "1.4.0");
        command(&root)
            .args(["adopt", "--yes"])
            .assert()
            .code(1)
            .stderr(contains("--trust"));
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../proof/pty-answer.py");
        let declined = Command::new("python3")
            .env_clear()
            .env("HOME", root.join("home"))
            .env("KNACKSACK_CONFIG_DIR", root.join("config"))
            .env("KNACKSACK_CACHE_DIR", root.join("cache"))
            .env("KNACKSACK_STATE_DIR", root.join("state"))
            .env(
                "PATH",
                std::env::join_paths([root.join("bin"), "/usr/bin".into(), "/bin".into()]).unwrap(),
            )
            .current_dir(&root)
            .arg(script)
            .args([
                "n",
                env!("CARGO_BIN_EXE_ks"),
                "--color",
                "never",
                "adopt",
                "--yes",
            ])
            .output()
            .unwrap();
        let output = String::from_utf8_lossy(&declined.stdout);
        assert!(!declined.status.success(), "{output}");
        assert!(
            output
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .contains("hooks, MCP servers and other parts that run code"),
            "{output}"
        );
        for label in [
            "py  1 language server",
            "watch  1 monitor",
            "code/mod.js  1 module",
            "statusLine  1 status line",
            "skill demo  1 hook",
        ] {
            assert!(output.contains(label), "{output}");
        }
        for path in [
            "ks.toml",
            "ks.lock",
            "state/adopt-journal.jsonl",
            "state/trust/local-approvals.json",
            ".claude/settings.local.json",
            "home/removed",
        ] {
            assert!(!root.join(path).exists(), "{path}");
        }
        command(&root)
            .args(["adopt", "--yes", "--trust"])
            .assert()
            .success();
        let lock = knacksack::lock::Lock::parse(&fs::read_to_string(root.join("ks.lock")).unwrap())
            .unwrap();
        let approvals: std::collections::BTreeSet<_> = lock.packages[0]
            .approvals
            .iter()
            .map(|approval| (approval.kind.as_str(), approval.id.as_str()))
            .collect();
        assert_eq!(
            approvals,
            [
                ("hook", "hooks/hooks.json:session_start:0:0"),
                ("hook", "skills/demo/SKILL.md:pre_tool_use:0:0"),
                ("mcp", "fixture"),
                ("lsp", "py"),
                ("monitor", "watch"),
                ("module", "code/mod.js"),
                ("setting", "statusLine"),
            ]
            .into()
        );
        assert!(root.join("home/removed").exists());
    }

    #[test]
    fn the_builtin_marketplace_uses_its_reserved_alias_without_a_shadow_entry() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let commit = fixture(&root);
        claude(&root, &commit, true, "1.4.0");
        let agent = root.join("bin/claude");
        let original = fs::read_to_string(&agent)
            .unwrap()
            .replace("demo@native", "demo@claude-plugins-official")
            .replace(r#""name":"native""#, r#""name":"claude-plugins-official""#);
        knacksack::exec_support::write_executable(&agent, &original);
        let records = root.join("home/.claude/plugins/installed_plugins.json");
        fs::write(
            &records,
            fs::read_to_string(&records)
                .unwrap()
                .replace("demo@native", "demo@claude-plugins-official"),
        )
        .unwrap();
        command(&root)
            .args(["adopt", "--dry-run"])
            .assert()
            .code(1)
            .stdout(contains(
                "not adopted: the marketplace alias points to different sources",
            ));
        let builtin = "https://github.com/anthropics/claude-plugins-official";
        knacksack::exec_support::write_executable(
            &agent,
            original.replace("https://example.test/team/market", builtin),
        );
        let config = root.join("home/.gitconfig");
        let settings = fs::read_to_string(&config)
            .unwrap()
            .replace("https://example.test/team/market", builtin);
        fs::write(config, settings).unwrap();
        command(&root).args(["adopt", "--yes"]).assert().success();
        let manifest = fs::read_to_string(root.join("ks.toml")).unwrap();
        assert!(manifest.contains("claude-plugins-official"));
        assert!(!manifest.contains("[marketplaces]"));
    }

    #[test]
    fn joint_solve_names_the_plugin_that_conflicts_with_an_accepted_candidate() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let commit = fixture_with(
            &root,
            |repo| {
                fs::write(repo.join(".claude-plugin/marketplace.json"), r#"{"name":"native","owner":{"name":"Fixture"},"plugins":[{"name":"demo","source":"./demo"},{"name":"second","source":"./second"}]}"#).unwrap();
                for (name, version) in [("demo", "1.0.0"), ("second", "2.0.0")] {
                    fs::create_dir_all(repo.join(name).join(".claude-plugin")).unwrap();
                    fs::write(
                        repo.join(name).join(".claude-plugin/plugin.json"),
                        format!(r#"{{"name":"{name}","version":"1.4.0"}}"#),
                    )
                    .unwrap();
                    fs::write(repo.join(name).join("ks.toml"), format!("[dependencies]\nshared = {{ git = 'https://example.test/team/market', subdir = 'shared', version = '={version}' }}\n")).unwrap();
                }
                fs::create_dir(repo.join("shared")).unwrap();
                fs::write(repo.join("shared/SKILL.md"), "Shared fixture").unwrap();
            },
            &["shared--v1.0.0", "shared--v2.0.0"],
        );
        claude(&root, &commit, true, "1.4.0");
        let agent = root.join("bin/claude");
        let script = fs::read_to_string(&agent).unwrap().lines().map(|line| {
            if line.trim_start().starts_with(r#"if [ -f "$HOME/removed" ]; then printf"#) {
                let inventory = serde_json::json!([
                    {"id":"demo@native","scope":"local","version":"1.4.0","enabled":true,"projectPath":root},
                    {"id":"second@native","scope":"local","version":"1.4.0","enabled":true,"projectPath":root}
                ]);
                format!(r#"    printf '%s\n' '{inventory}' ;;"#)
            } else { line.into() }
        }).collect::<Vec<_>>().join("\n");
        knacksack::exec_support::write_executable(&agent, script);
        let result = command(&root)
            .args(["adopt", "--dry-run", "--json"])
            .assert()
            .code(1);
        let json: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
        assert_eq!(json["skipped"].as_array().unwrap().len(), 1, "{json}");
        assert_eq!(json["skipped"][0]["plugin"], "second@native");
        assert!(
            json["skipped"][0]["reason"]
                .as_str()
                .unwrap()
                .contains("with the other adoptions"),
            "{json}"
        );
    }
}
