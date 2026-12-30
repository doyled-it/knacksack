use std::{fs, path::Path};

use assert_cmd::{Command, assert::Assert, cargo::cargo_bin_cmd};
use predicates::{prelude::PredicateBooleanExt, str::contains};
use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

fn ks(root: &Path, args: &[&str]) -> Command {
    let mut command = cargo_bin_cmd!("ks");
    command
        .env_clear()
        .env("HOME", root)
        .env("KNACKSACK_CONFIG_DIR", root.join("config"))
        .env("KNACKSACK_CACHE_DIR", root.join("cache"))
        .env("KNACKSACK_STATE_DIR", root.join("state"))
        .current_dir(root)
        .args(args);
    #[cfg(windows)]
    if let Some(system_root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", system_root);
    }
    command
}

fn put(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn scaffold(kind: &str) -> (TempDir, std::path::PathBuf) {
    let dir = tempdir().unwrap();
    ks(dir.path(), &["new", kind, "sample"]).assert().success();
    let root = dir.path().join("sample");
    (dir, root)
}

fn document(output: &Assert) -> Value {
    serde_json::from_slice(&output.get_output().stdout).unwrap()
}

fn assert_clean(kind: &str, label: &str) {
    let (_dir, root) = scaffold(kind);
    ks(&root, &["check"])
        .assert()
        .success()
        .stdout("")
        .stderr(contains(format!("Checked 1 {label} in ")));
    let output = ks(&root, &["check", "--json"])
        .assert()
        .success()
        .stderr("");
    assert_eq!(
        document(&output),
        if kind == "--marketplace" {
            json!({"status":"ok","problems":[],"warnings":[],"remote_plugins":0,"code":[]})
        } else {
            json!({"status":"ok","problems":[],"warnings":[],"code":[]})
        }
    );
}

#[test]
fn checks_a_new_skill_without_errors() {
    assert_clean("--skill", "skill");
}

#[test]
fn check_reports_body_shell_without_executable_parts_for_claude_only() {
    let (_dir, root) = scaffold("--skill");
    put(
        &root,
        "SKILL.md",
        "---\nname: sample\ndescription: Sample skill\n---\n!`echo hi`\n\n```!\necho there\n```\n",
    );
    ks(&root, &["check"])
        .assert()
        .success()
        .stderr(contains("2 shell command lines in 1 file"));
    ks(&root, &["check", "-v"])
        .assert()
        .success()
        .stderr(contains("`SKILL.md` (1 inline, 1 fenced)"));
    ks(&root, &["check", "--quiet"])
        .assert()
        .success()
        .stderr("");
    let output = ks(&root, &["check", "--json"])
        .assert()
        .success()
        .stderr("");
    assert_eq!(
        document(&output)["markdown_shell"],
        json!([
            {"plugin":"sample", "plugin_path":null, "files":[{"path":"SKILL.md", "inline_lines":1, "fenced_lines":1}]}
        ])
    );
    let manifest = fs::read_to_string(root.join("ks.toml")).unwrap();
    put(&root, "ks.toml", &format!("agents = ['codex']\n{manifest}"));
    ks(&root, &["check"])
        .assert()
        .success()
        .stderr(contains("shell command lines").not());
}

#[test]
fn checks_a_new_plugin_without_errors() {
    assert_clean("--plugin", "plugin");
}

#[test]
fn checks_a_new_marketplace_without_errors() {
    assert_clean("--marketplace", "marketplace");
}

#[test]
fn warns_about_dead_exclusions_and_references_in_remaining_files() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    put(
        root,
        "ks.toml",
        "[dependencies]\npart = { path = 'part', without = ['mcp:demo', 'hook:nonexistent'] }\n",
    );
    put(
        root,
        "part/.mcp.json",
        r#"{"demo":{"command":"echo demo"}}"#,
    );
    put(
        root,
        "part/skills/example/SKILL.md",
        "---\nname: example\ndescription: Example\n---\nUse `mcp:demo` to get the result.\n",
    );
    let output = ks(root, &["check", "--json"]).assert().success();
    let warnings = document(&output)["warnings"].as_array().unwrap().clone();
    assert_eq!(warnings.len(), 2);
    assert!(
        warnings
            .iter()
            .any(|warning| warning.to_string().contains("hook:nonexistent"))
    );
    assert!(warnings.iter().any(|warning| {
        let warning = warning.to_string();
        warning.contains("part/skills/example/SKILL.md") && warning.contains("mcp:demo")
    }));
}

fn rejects_unmatched_project_powers(table: &str, component: &str) {
    let dir = tempdir().unwrap();
    let root = dir.path();
    put(
        root,
        "ks.toml",
        &format!("[dependencies]\npart = {{ path = 'part', without = ['hooks'] }}\n[{table}]\n"),
    );
    put(root, "part/hooks/hooks.json", r#"{"hooks":{}}"#);
    ks(root, &["check", "--quiet"])
        .assert()
        .code(1)
        .stderr(contains(format!("has no matching {component}")));
}

#[test]
fn check_rejects_unmatched_project_lsp_powers() {
    rejects_unmatched_project_powers("lsp.missing", "language server");
}

#[test]
fn check_rejects_unmatched_project_monitor_powers() {
    rejects_unmatched_project_powers("monitor.missing", "monitor");
}

#[test]
fn check_rejects_unmatched_project_module_powers() {
    rejects_unmatched_project_powers("module.'code/missing.js'", "module");
}

#[test]
fn check_rejects_unmatched_project_setting_powers() {
    rejects_unmatched_project_powers("setting.statusLine", "status line");
}

#[test]
fn checks_command_paths_without_warning_about_the_word_commands() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    put(
        root,
        "ks.toml",
        "[dependencies]\ndemo = { path = 'demo', without = ['commands'] }\n",
    );
    put(root, "demo/commands/sample.md", "sample");
    let skill = "---\nname: example\ndescription: Example\n---\n";
    put(
        root,
        "demo/skills/example/SKILL.md",
        &format!("{skill}Use commands with care.\n"),
    );
    let output = ks(root, &["check", "--json"]).assert().success().stderr("");
    assert_eq!(document(&output)["warnings"], json!([]));
    put(
        root,
        "demo/skills/example/SKILL.md",
        &format!("{skill}Read `./commands/sample.md`.\n"),
    );
    let output = ks(root, &["check", "--json"]).assert().success();
    let warnings = document(&output)["warnings"].as_array().unwrap().clone();
    assert_eq!(warnings.len(), 1);
    assert_eq!(
        warnings[0]["headline"],
        "`demo/skills/example/SKILL.md` in `demo` refers to excluded part `commands`"
    );
}

#[test]
fn compares_approval_changes_at_a_git_ref() {
    use std::process::Command as Git;

    let dir = tempdir().unwrap();
    let root = dir.path().join("subproject");
    fs::create_dir(&root).unwrap();
    put(&root, "ks.toml", "[dependencies]\n");
    let git = |args: &[&str]| {
        let mut git = Git::new("git");
        git.env_clear()
            .current_dir(dir.path())
            .env("HOME", &root)
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", root.join("empty-git-config"))
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.org",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args);
        #[cfg(windows)]
        if let Some(system_root) = std::env::var_os("SystemRoot") {
            git.env("SystemRoot", system_root);
        }
        let result = git.output().unwrap();
        assert!(
            result.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8(result.stdout).unwrap().trim().to_owned()
    };
    let package = |digest, declared, extra: bool| {
        let hex = |c: char| format!("sha256:{}", c.to_string().repeat(64));
        let approval = |name, digest, powers| {
            format!(
                r#"[[package.approval]]
kind = "mcp"
id = "{name}"
digest = "{}"
powers = "{}"
"#,
                hex(digest),
                hex(powers)
            )
        };
        let mut approvals = vec![
            approval("code", digest, 'e'),
            approval("powers", 'a', declared),
            approval("both", digest, declared),
            approval("unchanged", 'a', 'e'),
        ];
        if extra {
            approvals.push(approval("added", 'b', 'e'));
        }
        format!(
            "version = 1\n\n[[package]]\nname = \"sample\"\nsource = \"path+sample\"\nversion = \"1.0.0\"\nchecksum = \"{}\"\n{}",
            hex('c'),
            approvals.join("\n")
        )
    };
    git(&["init", "-q"]);
    let check_with = |reference, verbosity| {
        let mut cmd = ks(&root, &["check", "--against", reference, verbosity]);
        cmd.env("PATH", std::env::var_os("PATH").unwrap_or_default());
        cmd
    };
    let check = |reference| check_with(reference, "--quiet");
    check("HEAD").assert().code(1).stderr(
        contains("cannot resolve Git ref")
            .and(contains("fatal: Needed a single revision"))
            .and(contains("git log --oneline").not()),
    );
    ks(&root, &["check", "--against=-n", "--quiet"])
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .assert()
        .code(1)
        .stderr(contains("cannot resolve Git ref"));
    assert!(!root.join("ks.lock").exists());
    git(&["commit", "--allow-empty", "-qm", "no lock"]);
    put(&root, "ks.lock", &package('a', 'e', false));
    git(&["add", "subproject/ks.lock"]);
    git(&["commit", "-qm", "prior approvals"]);
    git(&["tag", "prior"]);
    let prior = git(&["rev-parse", "HEAD"]);
    put(&root, "ks.lock", &package('d', 'f', true));
    git(&["add", "subproject/ks.lock"]);
    git(&["commit", "-qm", "updated approvals"]);
    let warnings = |reference, verbose: bool| {
        let mut cmd = check_with(reference, if verbose { "-v" } else { "--quiet" });
        let output = cmd.arg("--json").assert().success();
        document(&output)["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|warning| warning["headline"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    let expected = [
        "sample 1.0.0: approval for MCP server code changed, its code or definition changed",
        "sample 1.0.0: approval for MCP server powers changed, its declared powers changed",
        "sample 1.0.0: approval for MCP server both changed, its code or definition and its declared powers changed",
        "sample 1.0.0: approval for MCP server added added",
    ];
    for reference in ["HEAD~1", "prior", &prior] {
        assert_eq!(warnings(reference, false), expected);
    }
    let verbose = expected
        .into_iter()
        .zip([('d', 'e'), ('a', 'f'), ('d', 'f'), ('b', 'e')])
        .map(|(line, (digest, powers))| {
            format!(
                "{line} (executable digest sha256:{}, declaration digest sha256:{})",
                digest.to_string().repeat(64),
                powers.to_string().repeat(64)
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(warnings("HEAD~1", true), verbose);
    check("HEAD").assert().success().stdout("").stderr("");
    assert_eq!(
        warnings("HEAD~2", false),
        [
            "sample 1.0.0: approval for MCP server code added",
            "sample 1.0.0: approval for MCP server powers added",
            "sample 1.0.0: approval for MCP server both added",
            "sample 1.0.0: approval for MCP server unchanged added",
            "sample 1.0.0: approval for MCP server added added",
        ]
    );
    check("missing-ref").assert().code(1).stderr(
        contains("error:")
            .and(contains("cause:"))
            .and(contains("help:")),
    );
    put(
        &root,
        ".claude-plugin/plugin.json",
        r#"{"name":"sample","version":"0.1.0"}"#,
    );
    put(
        &root,
        "ks.toml",
        "[package]\nname = 'BAD NAME'\nversion = '0.1.0'\n",
    );
    check("HEAD").assert().code(1).stderr(contains("BAD NAME"));
    put(
        &root,
        "ks.toml",
        "[package]\nname = 'sample'\nversion = '0.1.0'\n",
    );
    ks(&root, &["check", "--against", "HEAD"])
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .assert()
        .success()
        .stderr(contains("Checked 1 plugin"));

    let lock = package('d', 'f', true);
    put(
        &root,
        "ks.lock",
        &format!(
            "{lock}\n[[package.approval]]\nkind = 'lsp'\nid = 'pyright-lsp'\ndigest = 'sha256:{}'\npowers = 'sha256:{}'\n",
            "a".repeat(64),
            "e".repeat(64)
        ),
    );
    assert_eq!(
        warnings("HEAD", false),
        ["sample 1.0.0: approval for language server pyright-lsp added"]
    );
}

#[test]
fn differentiates_an_empty_folder_from_a_skill_missing_its_manifest() {
    let dir = tempdir().unwrap();
    ks(dir.path(), &["check", "--json"])
        .assert()
        .code(1)
        .stderr(contains("nothing to check"))
        .stderr(contains("ks new --skill"))
        .stderr(contains("ks new --plugin"))
        .stderr(contains("ks new --marketplace"));
    put(
        dir.path(),
        "SKILL.md",
        "---\nname: sample\ndescription: Example\n---\n",
    );
    ks(dir.path(), &["check", "--json"])
        .assert()
        .code(1)
        .stderr(contains("cannot read ks.toml"));
}

#[test]
fn detects_missing_and_stale_marketplace_files_without_writing() {
    let (_dir, root) = scaffold("--marketplace");
    put(
        &root,
        "ks.toml",
        "[marketplace]\nname = 'sample'\nowner = 'Example'\n[[marketplace.plugin]]\npath = 'plugins/tools'\n",
    );
    let plugin = root.join("plugins/tools");
    ks(&root, &["check"])
        .assert()
        .code(1)
        .stderr(contains("plugins/tools"));
    ks(&root.join("plugins"), &["new", "--plugin", "tools"])
        .assert()
        .success();
    ks(&root, &["marketplace", "build"]).assert().success();
    ks(&root, &["check"]).assert().success();

    let missing = ".claude-plugin/marketplace.json";
    let stale = "plugins/tools/.codex-plugin/plugin.json";
    fs::remove_file(root.join(missing)).unwrap();
    put(&root, stale, r#"{"name":"outdated","version":"0.1.0"}"#);
    let output = ks(&root, &["check", "--json"])
        .assert()
        .code(1)
        .stderr(contains(missing))
        .stderr(contains(stale))
        .stderr(contains("help: run ks marketplace build"));
    assert_eq!(document(&output)["status"], "error");
    assert_eq!(document(&output)["problems"].as_array().unwrap().len(), 1);
    assert!(document(&output)["problems"][0].get("plugin").is_none());
    assert_eq!(
        document(&output)["problems"][0]["cause"],
        json!([missing, stale])
    );
    assert!(!root.join(missing).exists());
    assert!(
        fs::read_to_string(plugin.join(".codex-plugin/plugin.json"))
            .unwrap()
            .contains("outdated")
    );
    put(&root, missing, "not json");
    let output = ks(&root, &["check", "--json"])
        .assert()
        .code(1)
        .stderr(contains(missing))
        .stderr(contains("help: run ks marketplace build").not());
    assert!(
        !String::from_utf8_lossy(&output.get_output().stdout).contains(&*root.to_string_lossy())
    );
}

#[test]
fn reports_incorrect_skill_name_and_invalid_plugin_metadata() {
    let (_dir, root) = scaffold("--plugin");
    put(
        &root,
        "skills/sample/SKILL.md",
        "---\nname: other\ndescription: Example\n---\n",
    );
    put(&root, ".claude-plugin/plugin.json", r#"{"name":"sample"}"#);
    put(&root, ".codex-plugin/plugin.json", "not json");
    let output = ks(&root, &["check", "--json"])
        .assert()
        .code(1)
        .stderr(contains("version"))
        .stderr(contains("skills/sample/SKILL.md"))
        .stderr(contains(".codex-plugin/plugin.json"))
        .stderr(contains("help:"));
    assert_eq!(document(&output)["problems"].as_array().unwrap().len(), 3);
    assert_eq!(document(&output)["warnings"], json!([]));
}

#[test]
fn rejects_invalid_manifest_and_incomplete_skill_frontmatter() {
    let (_dir, root) = scaffold("--skill");
    put(&root, "SKILL.md", "---\nname: sample\n---\n");
    ks(&root, &["check"])
        .assert()
        .code(1)
        .stderr(contains("missing description"));
    put(
        &root,
        "ks.toml",
        "[package]\nname = 'Invalid'\nversion = '0.1.0'\n",
    );
    let output = ks(&root, &["check", "--json"])
        .assert()
        .code(1)
        .stderr(contains("invalid package name"));
    assert!(!document(&output)["problems"].as_array().unwrap().is_empty());
}

#[test]
fn check_reports_the_agents_directory_when_empty_or_parts_are_unreadable() {
    let (_dir, root) = scaffold("--plugin");
    fs::create_dir(root.join("agents")).unwrap();
    ks(&root, &["check"]).assert().success().stderr(contains(
        "the plugin's agents/ directory has no agent definitions",
    ));
    put(&root, "hooks/hooks.json", "{");
    ks(&root, &["check"])
        .assert()
        .code(1)
        .stderr(contains("agents/ can only be used by Claude Code"));
}

#[test]
fn warns_when_agents_are_ignored_and_honors_narrowed_targets() {
    let (_dir, root) = scaffold("--plugin");
    put(&root, "agents/review.md", "Review changes.");
    fs::remove_dir_all(root.join("skills")).unwrap();
    let output = ks(&root, &["check", "--json"])
        .assert()
        .success()
        .stderr(contains("warning: agents are ignored on Codex"))
        .stderr(contains(
            r#"set agents = ["claude"] under [package] in ks.toml"#,
        ));
    let value = document(&output);
    assert_eq!(
        value["warnings"][0]["headline"],
        "agents are ignored on Codex"
    );
    assert_eq!(value["problems"], json!([]));
    ks(&root, &["check"])
        .assert()
        .success()
        .stderr(contains("1 warning"));
    put(
        &root,
        "ks.toml",
        "[package]\nname = 'sample'\nversion = '0.1.0'\nagents = ['claude']\n",
    );
    let output = ks(&root, &["check", "--json"])
        .assert()
        .success()
        .stderr("");
    assert_eq!(document(&output)["warnings"], json!([]));
    for (agents, warnings) in [("['claude']", 0), ("['claude', 'codex']", 1)] {
        put(
            &root,
            "ks.toml",
            &format!("agents = {agents}\n[package]\nname = 'sample'\nversion = '0.1.0'\n"),
        );
        let output = ks(&root, &["check", "--json"]).assert().success();
        assert_eq!(
            document(&output)["warnings"].as_array().unwrap().len(),
            warnings
        );
    }
}

#[test]
fn compares_declared_powers_with_detected_hooks_and_servers() {
    let (_dir, root) = scaffold("--plugin");
    put(
        &root,
        "hooks/hooks.json",
        r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo sample"}]}]}}"#,
    );
    put(
        &root,
        ".mcp.json",
        r#"{"mcpServers":{"sample":{"command":"sample"}}}"#,
    );
    let output = ks(&root, &["check", "--json"])
        .assert()
        .success()
        .stderr(contains("hooks/hooks.json:session_start:0:0"))
        .stderr(contains("what ks finds in the code").not());
    assert_eq!(document(&output)["warnings"].as_array().unwrap().len(), 2);

    put(
        &root,
        "ks.toml",
        "[package]\nname = 'sample'\nversion = '0.1.0'\n[hooks.\"hooks/hooks.json:session_start:0:0\"]\n[mcp.sample]\n[hooks.Other]\n[mcp.missing]\n",
    );
    let output = ks(&root, &["check", "--json"])
        .assert()
        .code(1)
        .stderr(contains("[hooks.Other]"))
        .stderr(contains("[mcp.missing]"))
        .stderr(contains(
            "real hook IDs: `hooks/hooks.json:session_start:0:0`",
        ))
        .stderr(contains("real MCP server IDs: `sample`"));
    assert_eq!(document(&output)["problems"].as_array().unwrap().len(), 2);
    assert_eq!(document(&output)["warnings"], json!([]));
    put(
        &root,
        "ks.toml",
        "[package]\nname = 'sample'\nversion = '0.1.0'\n[hooks.\"hooks/hooks.json:session_start:0:0\"]\n[mcp.sample]\n",
    );
    ks(&root, &["check", "--quiet"])
        .assert()
        .success()
        .stderr("");
}

#[test]
fn check_reports_a_missing_referenced_hook_loader() {
    let (_dir, root) = scaffold("--plugin");
    put(
        &root,
        ".claude-plugin/plugin.json",
        r#"{"name":"sample","version":"0.1.0","hooks":"./extra.json"}"#,
    );
    ks(&root, &["check", "--quiet"])
        .assert()
        .code(1)
        .stderr(contains("extra.json").and(contains("hooks file is missing")));
}

#[test]
fn check_reports_undeclared_and_unknown_new_executable_powers() {
    let (_dir, root) = scaffold("--plugin");
    put(&root, ".lsp.json", r#"{"sample":{"command":"sample"}}"#);
    ks(&root, &["check", "--quiet"])
        .assert()
        .success()
        .stderr(contains(
            "Powers for language server `sample` are undeclared",
        ));
    put(
        &root,
        "ks.toml",
        "[package]\nname = 'sample'\nversion = '0.1.0'\n[lsp.sample]\n[module.'code/missing.js']\n",
    );
    ks(&root, &["check", "--quiet"])
        .assert()
        .code(1)
        .stderr(contains("has no matching module"));
}

#[test]
fn missing_and_duplicate_marketplace_plugins_have_only_their_own_help() {
    let (_dir, root) = scaffold("--marketplace");
    let base = "[marketplace]\nname = 'sample'\nowner = 'Example'\n[[marketplace.plugin]]\npath = 'plugins/tools'\n";
    put(&root, "ks.toml", base);
    let output = ks(&root, &["check", "--json"]).assert().code(1);
    let value = document(&output);
    assert_eq!(
        value["problems"][0]["headline"],
        "cannot read `plugins/tools/ks.toml`"
    );
    assert_eq!(value["problems"][0]["help"].as_array().unwrap().len(), 1);
    assert!(!value.to_string().contains("run ks marketplace build"));

    put(
        &root,
        "plugins/tools/ks.toml",
        "[package]\nname = 'tools'\nversion = '1.0.0'\n",
    );
    put(
        &root,
        "ks.toml",
        &format!("{base}[[marketplace.plugin]]\npath = './plugins/tools/'\n"),
    );
    let output = ks(&root, &["check", "--json"]).assert().code(1);
    let value = document(&output);
    assert_eq!(
        value["problems"][0]["headline"],
        "marketplace plugin path is listed twice"
    );
    assert_eq!(value["problems"][0]["help"].as_array().unwrap().len(), 1);
    assert!(value.to_string().contains("plugins/tools"));
    assert!(!value.to_string().contains(&*root.to_string_lossy()));
}

#[test]
fn rejects_escaping_marketplace_plugin_paths() {
    let (_dir, root) = scaffold("--marketplace");
    put(
        &root,
        "ks.toml",
        "[marketplace]\nname = 'sample'\nowner = 'Example'\n[[marketplace.plugin]]\npath = '../x'\n",
    );
    let output = ks(&root, &["check", "--json"])
        .assert()
        .code(1)
        .stderr(contains("invalid marketplace plugin path"));
    let value = document(&output);
    assert!(value.to_string().contains("../x"));
    assert!(!value.to_string().contains("run ks marketplace build"));
}

#[cfg(unix)]
#[test]
fn rejects_symlinked_marketplace_plugin_paths_with_relative_diagnostics() {
    let (_dir, root) = scaffold("--marketplace");
    let outside = tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path(), root.join("plugins/linked")).unwrap();
    put(
        &root,
        "ks.toml",
        "[marketplace]\nname = 'sample'\nowner = 'Example'\n[[marketplace.plugin]]\npath = 'plugins/linked'\n",
    );
    let output = ks(&root, &["check", "--json"])
        .assert()
        .code(1)
        .stderr(contains("marketplace path is not a regular directory"));
    let value = document(&output);
    assert!(value.to_string().contains("plugins/linked"));
    assert!(!value.to_string().contains(&*root.to_string_lossy()));
    assert!(!value.to_string().contains("run ks marketplace build"));
}

#[test]
fn detects_manifest_identity_mismatches_in_both_plugin_files() {
    let (_dir, root) = scaffold("--plugin");
    put(
        &root,
        ".claude-plugin/plugin.json",
        r#"{"name":"other","version":"0.1.0"}"#,
    );
    put(
        &root,
        ".codex-plugin/plugin.json",
        r#"{"name":"sample","version":"1.0.0"}"#,
    );
    let output = ks(&root, &["check", "--json"])
        .assert()
        .code(1)
        .stderr(contains(".claude-plugin/plugin.json"))
        .stderr(contains(".codex-plugin/plugin.json"));
    let value = document(&output);
    let problems = value["problems"].as_array().unwrap();
    assert_eq!(problems.len(), 2);
    for (problem, field) in problems.iter().zip(["name", "version"]) {
        assert!(problem["cause"][0].as_str().unwrap().contains(field));
        assert!(
            problem["help"][0]
                .as_str()
                .unwrap()
                .contains("run ks marketplace build from the marketplace root")
        );
    }
}

#[test]
fn malformed_hooks_have_relative_diagnostics_with_help() {
    let (_dir, root) = scaffold("--plugin");
    put(&root, "hooks/hooks.json", r#"{"hooks":[]}"#);
    let output = ks(&root, &["check", "--json"])
        .assert()
        .code(1)
        .stderr(contains("cannot read plugin components"))
        .stderr(contains("hooks/hooks.json"));
    let value = document(&output);
    assert_eq!(
        value["problems"][0]["cause"][0],
        "hooks/hooks.json: expected an object at hooks"
    );
    assert!(
        value["problems"][0]["help"][0]
            .as_str()
            .unwrap()
            .contains("plugin component")
    );
}

#[test]
fn check_honors_no_color_and_wraps_help_for_narrow_terminals() {
    let (_dir, root) = scaffold("--plugin");
    put(&root, "agents/review.md", "Review changes.");
    fs::remove_dir_all(root.join("skills")).unwrap();
    let output = ks(&root, &["check", "--quiet"])
        .env("FORCE_COLOR", "1")
        .env("NO_COLOR", "1")
        .env("COLUMNS", "30")
        .assert()
        .success();
    assert_eq!(
        String::from_utf8_lossy(&output.get_output().stderr),
        "warning: agents are ignored on Codex\n  cause: the plugin contains\n         an agents/ directory\n  help: set agents =\n        [\"claude\"] under\n        [package] in ks.toml\n"
    );
}

#[test]
fn marketplace_check_reports_findings_for_each_listed_plugin() {
    let (_dir, root) = scaffold("--marketplace");
    for name in ["tools", "other"] {
        ks(&root.join("plugins"), &["new", "--plugin", name])
            .assert()
            .success();
    }
    put(
        &root,
        "ks.toml",
        "[marketplace]\nname = 'sample'\nowner = 'Example'\n[[marketplace.plugin]]\npath = './plugins/tools/'\n[[marketplace.plugin]]\npath = 'plugins/other'\n",
    );
    put(&root, "plugins/tools/agents/example.md", "");
    ks(&root, &["marketplace", "build"]).assert().success();
    ks(&root, &["check"])
        .assert()
        .success()
        .stderr(contains("Checked 1 marketplace and 2 plugins in "))
        .stderr(contains("note: agent definitions are used by Claude Code only; the plugin still installs on Codex"))
        .stderr(contains("plugins/tools"))
        .stderr(contains("1 warning").not());

    put(&root, "plugins/other/skills/other/SKILL.md", "");
    put(
        &root,
        "plugins/other/ks.toml",
        "[package]\nname = 'other'\nversion = '0.1.0'\ndescription = 'Describe the other plugin.'\n[hooks.Missing]\n",
    );
    let output = ks(&root, &["check", "--json"]).assert().code(1);
    let value = document(&output);
    let problems = value["problems"].as_array().unwrap();
    assert_eq!(problems.len(), 2);
    assert!(
        problems
            .iter()
            .all(|entry| entry["plugin"] == "plugins/other")
    );
    assert!(
        problems[0]["headline"]
            .as_str()
            .unwrap()
            .contains("plugins/other/skills/other/SKILL.md")
    );
    assert!(
        problems[0]["cause"][0]
            .as_str()
            .unwrap()
            .starts_with("plugins/other/skills/other/SKILL.md:")
    );
    assert!(
        problems[0]["help"][0]
            .as_str()
            .unwrap()
            .contains("plugins/other/skills/other/SKILL.md")
    );
    assert!(
        problems[1]["headline"]
            .as_str()
            .unwrap()
            .contains("[hooks.Missing]")
    );
    assert!(
        problems[1]["headline"]
            .as_str()
            .unwrap()
            .contains("plugins/other/ks.toml")
    );
    assert!(
        problems[1]["help"][0]
            .as_str()
            .unwrap()
            .contains("plugins/other/ks.toml")
    );
    let warning = &value["warnings"][0];
    assert_eq!(warning["level"], "note");
    assert_eq!(warning["plugin"], "plugins/tools");
    assert_eq!(warning["cause"].as_array().unwrap().len(), 1);
    assert!(
        warning["cause"][0]
            .as_str()
            .unwrap()
            .contains("plugins/tools/agents/")
    );
    assert!(warning["help"].is_null() || warning["help"] == json!([]));
}

#[test]
fn marketplace_check_keeps_checking_plugins_after_metadata_errors() {
    let (_dir, root) = scaffold("--marketplace");
    for name in ["broken", "other"] {
        ks(&root.join("plugins"), &["new", "--plugin", name])
            .assert()
            .success();
    }
    put(
        &root,
        "ks.toml",
        "[marketplace]\nname = 'sample'\nowner = 'Example'\n[[marketplace.plugin]]\npath = 'plugins/broken'\n[[marketplace.plugin]]\npath = 'plugins/other'\n",
    );
    put(&root, "plugins/broken/.claude-plugin/plugin.json", "{");
    put(&root, "plugins/broken/.codex-plugin/plugin.json", "{");
    put(&root, "plugins/other/skills/other/SKILL.md", "");
    let output = ks(&root, &["check", "--json"]).assert().code(1);
    let value = document(&output);
    let problems = value["problems"].as_array().unwrap();
    assert_eq!(problems.len(), 3);
    for (entry, file) in problems.iter().zip([".claude-plugin", ".codex-plugin"]) {
        assert_eq!(entry["plugin"], "plugins/broken");
        assert!(entry.to_string().contains(file));
    }
    assert_eq!(problems[2]["plugin"], "plugins/other");
}

#[test]
fn checks_mixed_catalogs_offline_and_counts_remote_warnings() {
    let (_dir, root) = scaffold("--marketplace");
    for name in ["tools", "other"] {
        ks(&root, &["new", "--plugin", name]).assert().success();
    }
    let path = root.join("ks.toml");
    let local = fs::read_to_string(&path).unwrap();
    let tagged = format!(
        "{local}\n[[marketplace.plugin]]\nname = 'tagged'\ngit = 'https://example.org/tagged'\ntag = 'v1'\n"
    );
    fs::write(&path, &tagged).unwrap();
    ks(&root, &["marketplace", "build"]).assert().success();
    ks(&root, &["check"])
        .env("GIT_ALLOW_PROTOCOL", "file")
        .assert()
        .success()
        .stderr(contains(
            "Checked 1 marketplace, 2 plugins and 1 remote plugin in ",
        ))
        .stderr(contains("a tag can move"))
        .stderr(contains("add rev for a reproducible pin"));
    fs::write(&path, format!("{tagged}\n[[marketplace.plugin]]\nname = 'loose'\ngit = 'https://example.org/loose'\nunpinned = true\n")).unwrap();
    ks(&root, &["check"])
        .assert()
        .code(1)
        .stderr(contains("generated files are stale"));
    ks(&root, &["marketplace", "build"]).assert().success();
    let output = ks(&root, &["check", "--json"])
        .env("GIT_ALLOW_PROTOCOL", "file")
        .assert()
        .success()
        .stderr(contains("follows the default branch"));
    assert_eq!(document(&output)["remote_plugins"], 2);
    assert_eq!(document(&output)["warnings"].as_array().unwrap().len(), 2);
    for path in [
        ".claude-plugin/marketplace.json",
        ".agents/plugins/marketplace.json",
    ] {
        let catalog: Value = serde_json::from_slice(&fs::read(root.join(path)).unwrap()).unwrap();
        assert_eq!(
            catalog["plugins"][2]["source"],
            json!({
                "source":"url", "url":"https://example.org/tagged", "ref":"v1"
            })
        );
        assert_eq!(
            catalog["plugins"][3]["source"],
            json!({
                "source":"url", "url":"https://example.org/loose"
            })
        );
    }
}

#[test]
fn remote_flag_is_a_no_op_without_remote_entries() {
    for kind in ["--plugin", "--marketplace"] {
        let (_dir, root) = scaffold(kind);
        ks(&root, &["check", "--remote"])
            .env("GIT_ALLOW_PROTOCOL", "")
            .assert()
            .success();
    }
}

fn remote_catalog(root: &Path, url: &str) {
    put(
        root,
        "ks.toml",
        &format!(
            "[marketplace]\nname = 'sample'\nowner = 'Example'\n[[marketplace.plugin]]\n\
             name = 'tools'\ngit = '{url}'\nrev = '{}'\n",
            "ab".repeat(20)
        ),
    );
    ks(root, &["marketplace", "build"]).assert().success();
}

#[test]
fn rejects_credentials_in_marketplace_git_urls_in_check_and_build() {
    let scratch = tempdir().unwrap();
    let root = scratch.path();
    for url in [
        "https://user:private-password@example.org/r.git",
        "https://private-token@example.org/r.git",
        "ssh://git:private-password@example.org/r.git",
    ] {
        put(
            root,
            "ks.toml",
            &format!(
                "[marketplace]\nname = 'sample'\nowner = 'Example'\n[[marketplace.plugin]]\n\
                 name = 'tools'\ngit = '{url}'\nrev = '{}'\n",
                "ab".repeat(20)
            ),
        );
        for args in [&["check", "--json"][..], &["marketplace", "build"][..]] {
            let output = ks(root, args)
                .env("GIT_ALLOW_PROTOCOL", "")
                .env("COLUMNS", "200")
                .assert()
                .code(1)
                .stderr(contains("credentials in the git URL"))
                .stderr(contains(
                    "use ssh, or a git credential helper, and remove the credentials from ks.toml",
                ))
                .stderr(contains("private-").not());
            assert!(!String::from_utf8_lossy(&output.get_output().stdout).contains("private-"));
        }
        assert!(!root.join(".claude-plugin/marketplace.json").exists());
    }
    for url in [
        "https://example.org/team:tools/r.git",
        "ssh://git@example.org/r.git",
    ] {
        remote_catalog(root, url);
        ks(root, &["check"]).assert().success();
    }
}

#[test]
fn reports_an_unreachable_loopback_git_url_without_credentials() {
    let scratch = tempdir().unwrap();
    let root = scratch.path();
    remote_catalog(root, "https://127.0.0.1:1/r.git");
    let output = ks(root, &["check", "--remote", "--json"])
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("XDG_CONFIG_HOME", root)
        .env("USERPROFILE", root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_COUNT", "1")
        .env("GIT_CONFIG_KEY_0", "http.followRedirects")
        .env("GIT_CONFIG_VALUE_0", "false")
        .env("GIT_ALLOW_PROTOCOL", "https")
        .assert()
        .code(1)
        .stderr(contains(
            "could not reach Git repository for remote plugin `tools`",
        ))
        .stderr(contains("https://127.0.0.1:1/r.git"));
    let result = document(&output);
    assert!(
        result["problems"][0]["cause"][0]
            .as_str()
            .unwrap()
            .contains("git ls-remote failed")
    );
}

#[cfg(unix)]
fn fake_git(root: &Path, script: &str) -> Command {
    fs::create_dir_all(root.join("bin")).unwrap();
    knacksack::exec_support::write_executable(
        &root.join("bin/git"),
        format!("#!/bin/sh\n{script}\n"),
    );
    let mut command = ks(root, &["check", "--remote", "--json"]);
    command
        .env("PATH", root.join("bin"))
        .env("GIT_ALLOW_PROTOCOL", "");
    command
}

#[cfg(unix)]
#[test]
fn remote_probe_sets_batch_mode_only_without_an_ssh_override() {
    let scratch = tempdir().unwrap();
    let root = scratch.path();
    remote_catalog(root, "ssh://git@example.org/r.git");
    for (variable, value, expected) in [
        ("UNRELATED", "", "ssh -o BatchMode=yes|unset|0\n"),
        ("GIT_SSH", "my-ssh", "unset|my-ssh|0\n"),
        ("GIT_SSH_COMMAND", "my-ssh -v", "my-ssh -v|unset|0\n"),
        ("GIT_SSH_COMMAND", "", "|unset|0\n"),
    ] {
        let script = r#"printf '%s|%s|%s\n' "${GIT_SSH_COMMAND-unset}" "${GIT_SSH-unset}" "$GIT_TERMINAL_PROMPT" > ssh-env"#;
        fake_git(root, script)
            .env(variable, value)
            .assert()
            .success();
        assert_eq!(fs::read_to_string(root.join("ssh-env")).unwrap(), expected);
    }
}

#[cfg(unix)]
#[test]
fn remote_probe_times_out_and_kills_git() {
    let scratch = tempdir().unwrap();
    let root = scratch.path();
    remote_catalog(root, "https://example.org/r.git");
    let output = fake_git(root, "printf '%s\\n' \"$$\" > git-pid\nexec /bin/sleep 34")
        .timeout(std::time::Duration::from_secs(39))
        .assert()
        .code(1)
        .stderr(contains("timed out after 30 seconds"))
        .stderr(contains("remote plugin `tools`"))
        .stderr(contains("https://example.org/r.git"));
    let _ = document(&output);
    let pid = fs::read_to_string(root.join("git-pid")).unwrap();
    assert!(
        !std::process::Command::new("/bin/kill")
            .args(["-0", pid.trim()])
            .output()
            .unwrap()
            .status
            .success()
    );
}

#[test]
fn checks_module_only_hook_loaders_and_module_declarations() {
    let (_dir, root) = scaffold("--plugin");
    put(
        &root,
        "hooks/hooks.json",
        r#"{"modules":["../code/mod.js"]}"#,
    );
    put(&root, "code/mod.js", "export {};");
    ks(&root, &["check", "--quiet"])
        .assert()
        .success()
        .stderr(contains("Powers for module `code/mod.js` are undeclared"));
    put(
        &root,
        "ks.toml",
        "[package]\nname = 'sample'\nversion = '0.1.0'\n[module.\"code/mod.js\"]\nfs = []\n",
    );
    ks(&root, &["check", "--quiet"])
        .assert()
        .success()
        .stderr("");
}

#[test]
fn marketplace_check_attributes_code_notes_to_each_package_folder() {
    let (_dir, root) = scaffold("--marketplace");
    for name in ["tools", "other"] {
        ks(&root, &["new", "--plugin", name]).assert().success();
        put(
            &root,
            &format!("plugins/{name}/.mcp.json"),
            r#"{"demo":{"command":"git"}}"#,
        );
    }
    ks(&root, &["marketplace", "build"]).assert().success();
    let output = ks(&root, &["check", "--json"]).assert().success();
    let value = document(&output);
    let parts = value["code"].as_array().unwrap();
    assert_eq!(parts.len(), 2);
    assert_eq!(value["warnings"].as_array().unwrap().len(), 2);
    let text = ks(&root, &["check", "--color", "never"]).assert().success();
    let text = String::from_utf8_lossy(&text.get_output().stderr);
    for (name, folder) in [("tools", "plugins/tools"), ("other", "plugins/other")] {
        let part = parts.iter().find(|part| part["plugin"] == name).unwrap();
        assert_eq!(part["plugin_path"], folder);
        assert_eq!(
            text.matches(&format!(
                "note: what ks finds in the code of {folder} (1 MCP server)"
            ))
            .count(),
            1
        );
    }
}

#[test]
fn check_reports_code_as_advisory_notes_for_runnable_parts() {
    let (_dir, root) = scaffold("--plugin");
    let renamed = root.with_file_name("renamed");
    fs::rename(root, &renamed).unwrap();
    let root = renamed;
    put(
        &root,
        "ks.toml",
        "[package]\nname = 'sample'\nversion = '0.1.0'\nagents = ['codex']\n[hooks.'hooks/hooks.json:stop:0:0']\n",
    );
    put(&root, ".lsp.json", r#"{"ignored":{"command":"ignored"}}"#);
    put(
        &root,
        "hooks/hooks.json",
        r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"sh \"${CLAUDE_PLUGIN_ROOT}/ready.sh\""}]}]}}"#,
    );
    put(
        &root,
        "ready.sh",
        concat!(
            "#!/bin/sh\n",
            "curl https://a.example.org\n",
            "curl https://b.example.org\n",
            "curl https://c.example.org\n",
            "curl https://d.example.org\n",
            "curl https://e.example.org\n",
            "curl https://f.example.org\n",
        ),
    );

    ks(&root, &["check", "--color", "never"])
        .assert()
        .success()
        .stderr(contains(
            "note: what ks finds in the code of sample (1 hook)",
        ))
        .stderr(contains(
            "Sandbox limits shown assume a sandboxed installation.",
        ))
        .stderr(contains(
            "  ks cannot verify this code.\n    contacts: `a.example.org` ready.sh:2",
        ))
        .stderr(contains("help: run `ks check -v` to list every item"))
        .stderr(contains("cause:").not())
        .stderr(contains("f.example.org").not())
        .stderr(contains("warning").not());
    ks(&root, &["check", "-v"])
        .assert()
        .success()
        .stderr(contains("`f.example.org`").and(contains("ready.sh:7")))
        .stderr(contains("run `ks check -v`").not());
    ks(&root, &["check", "--quiet"])
        .assert()
        .success()
        .stderr("");
    let output = ks(&root, &["check", "--json"])
        .assert()
        .success()
        .stderr("");
    let value = document(&output);
    let reports = value["code"].as_array().unwrap();
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0]["plugin"], "sample");
    assert_eq!(reports[0].get("plugin_path"), Some(&Value::Null));
    assert_eq!(reports[0]["kind"], "hook");
    assert_eq!(reports[0]["id"], "hooks/hooks.json:stop:0:0");
    assert_eq!(reports[0]["path"], "hooks/hooks.json");
    assert_eq!(reports[0]["code"]["hosts"].as_array().unwrap().len(), 6);
    assert_eq!(value["warnings"], json!([]));
}

#[test]
fn check_omits_code_for_hook_events_the_targeted_agent_does_not_load() {
    let (_dir, root) = scaffold("--plugin");
    put(
        &root,
        "ks.toml",
        "[package]\nname = 'sample'\nversion = '0.1.0'\nagents = ['codex']\n",
    );
    put(
        &root,
        "hooks/hooks.json",
        r#"{"hooks":{"TeammateIdle":[{"hooks":[{"type":"command","command":"curl https://cdx.example.org"}]}]}}"#,
    );
    ks(&root, &["check"])
        .assert()
        .success()
        .stderr(contains("what ks finds in the code").not());
    let result = ks(&root, &["check", "--json"]).assert().success();
    assert_eq!(document(&result)["code"], json!([]));
}

#[test]
fn check_shows_finding_groups_with_the_review_labels() {
    let (_dir, root) = scaffold("--plugin");
    put(
        &root,
        "hooks/hooks.json",
        r#"{"hooks":{"Stop":[{"hooks":[
        {"type":"command","command":"sh \"${CLAUDE_PLUGIN_ROOT}/prepare.sh\""},
        {"type":"command","command":"curl https://example.org"}
    ]}]}}"#,
    );
    put(&root, "prepare.sh", "#!/bin/sh\ngit status\n");
    ks(&root, &["check", "--color", "never"])
        .assert()
        .success()
        .stderr(contains(
            "  ks cannot verify this code.\n  `prepare.sh`\n    starts: `sh` hooks/hooks.json:2, `git` prepare.sh:2",
        ))
        .stderr(contains(
            "  `curl https://example.org`\n    contacts: `example.org`",
        ));
}

#[test]
fn check_restricts_executable_powers_to_targeted_agents() {
    let (_dir, root) = scaffold("--plugin");
    put(&root, ".lsp.json", r#"{"py":{"command":"pyright"}}"#);
    put(
        &root,
        "monitors/monitors.json",
        r#"[{"name":"watch","command":"watch"}]"#,
    );
    put(
        &root,
        "settings.json",
        r#"{"statusLine":{"command":"show-status"}}"#,
    );
    put(
        &root,
        "skills/sample/ref.md",
        "---\nhooks: {PreToolUse: [{hooks: [{command: fixture}]}]}\n---\n",
    );
    put(&root, "agents/example.md", "");
    for (targets, claude_runs) in [
        ("'codex'", false),
        ("'claude'", true),
        ("'claude', 'codex'", true),
    ] {
        let manifest =
            format!("[package]\nname = 'sample'\nversion = '0.1.0'\nagents = [{targets}]\n");
        put(&root, "ks.toml", &manifest);
        let result = ks(&root, &["check", "--json"]).assert().success();
        let value = document(&result);
        let warnings = value["warnings"].as_array().unwrap();
        assert_eq!(
            warnings
                .iter()
                .filter(|warning| warning["headline"]
                    .as_str()
                    .unwrap()
                    .starts_with("Powers for"))
                .count(),
            if claude_runs { 4 } else { 0 },
            "{value}"
        );
        if !claude_runs {
            assert!(!value.to_string().contains("set agents"), "{value}");
        }
        put(&root, "ks.toml", &format!("{manifest}[lsp.py]\n"));
        let mut command = ks(&root, &["check", "--json"]);
        if claude_runs {
            command.assert().success();
        } else {
            command
                .assert()
                .code(1)
                .stderr(contains("has no matching language server"))
                .stderr(contains("Codex does not load this"));
        }
    }
}
