use std::{fs, sync::Arc};

use crate::agents::parts::hook_digest;
use crate::{
    agents::{
        DesiredPackage, PackageKind, Parts,
        env::{CommandOutput, FakeRunner},
        local_trust::LocalTrust,
        marker::Pending,
    },
    checksum::{Domain, checksum, entries_from_dir},
    lock::Approval,
    source::SourceId,
};

use super::*;

const NATIVE_LIST: &str = include_str!("fixtures/plugin-list.json");
const START_USER: &str =
    "{\n  \"env\": {\"FOREIGN\":true},\n  \"enabledPlugins\": {\"foreign@other\":true}\n}\n";
const START_PROJECT: &str = "{ \"env\": {\"PROJECT\":\"keep\"} }\n";

struct Fixture {
    scratch: tempfile::TempDir,
    env: AgentEnv,
    runner: Arc<FakeRunner>,
}

#[test]
fn adoption_gate_accepts_only_one_reserved_error_for_the_installed_name() {
    let f = Fixture::new();
    let scope = ScopeId::global();
    let desired = f.desired_named("claude-security", "1.0.0");
    f.sync(&scope, &desired).unwrap();
    let owner = ClaudeAdapter.owned(&f.env, &scope).unwrap().unwrap();
    let package = &owner.packages[0];
    let dir = f
        .marketplace(&scope, owner.generation)
        .join("plugins/claude-security");
    let error = serde_json::json!({
        "path": "name",
        "message": "Plugin name \"claude-security\" is reserved: choose another name"
    });
    let other = serde_json::json!({"path": "version", "message": "Invalid version"});
    let response = |manifest, contents| {
        serde_json::json!({
            "manifest": {"errors": manifest},
            "contents": contents
        })
        .to_string()
    };
    let run_gate = |status, stdout| {
        f.runner.push(
            "claude",
            &["plugin", "validate", dir.to_str().unwrap(), "--json"],
            Ok(CommandOutput {
                status,
                stdout,
                stderr: String::new(),
            }),
        );
        ClaudeAdapter::adoption_gate(&f.env, &scope, &owner, package)
    };
    let empty = serde_json::json!([]);
    let reserved = serde_json::json!([error]);
    let valid = response(reserved.clone(), empty.clone());
    assert_eq!(
        run_gate(1, valid.clone()).unwrap().as_deref(),
        Some(
            "Claude Code rejects the name claude-security for a plugin outside its own marketplace; ks checked the rest of the manifest and the plugin files"
        )
    );
    assert!(run_gate(2, valid).is_err());
    let warnings =
        r#"{"manifest":{"errors":[],"warnings":[{"message":"Advisory"}]},"contents":[]}"#;
    assert_eq!(run_gate(0, warnings.into()).unwrap(), None);
    assert!(run_gate(1, warnings.into()).is_err());
    for (stdout, message) in [
        (
            response(serde_json::json!([other]), empty.clone()),
            "Invalid version",
        ),
        (
            response(serde_json::json!([error, other]), empty.clone()),
            "Invalid version",
        ),
        (
            response(reserved.clone(), serde_json::json!([{"errors":[other]}])),
            "Invalid version",
        ),
        (
            response(
                empty.clone(),
                serde_json::json!([{"errors":[error]},{"errors":[other]}]),
            ),
            "Invalid version",
        ),
        (
            response(
                serde_json::json!([{"path":"name","message":"Plugin name \"other\" is reserved"}]),
                empty.clone(),
            ),
            "other",
        ),
        (
            response(
                serde_json::json!([{"path":"name","message":"Plugin name \"claude-securityx\" is reserved"}]),
                empty.clone(),
            ),
            "claude-securityx",
        ),
        (
            response(
                serde_json::json!([{"path":"name","message":" Plugin name \"claude-security\" is reserved"}]),
                empty.clone(),
            ),
            "reserved",
        ),
        (
            response(
                serde_json::json!([{"path":"version","message":error["message"]}]),
                empty.clone(),
            ),
            "reserved",
        ),
        (
            response(
                serde_json::json!([{"message":error["message"]}]),
                empty.clone(),
            ),
            "reserved",
        ),
        (
            response(serde_json::json!([{"path":"name"}]), empty),
            "path",
        ),
        (r#"{"manifest":{"errors":[]}}"#.into(), "manifest"),
        ("bad response".into(), "bad response"),
    ] {
        let failure = run_gate(1, stdout).unwrap_err().to_string();
        assert!(failure.contains(message), "{failure}");
    }
}

#[test]
fn command_failure_uses_bounded_redacted_stdout_when_stderr_is_empty() {
    let f = Fixture::new();
    let args = ["plugin", "list", "--json"];
    f.runner.push(
        "claude",
        &args,
        Ok(CommandOutput {
            status: 7,
            stdout: format!(
                "failed at https://user:secret@example.org/repo?key=hidden\x1b\n{}\nlast line",
                "a".repeat(500)
            ),
            stderr: " \n".into(),
        }),
    );
    let message = run(&f.env, &args, None, LIST_TIMEOUT)
        .unwrap_err()
        .to_string();
    assert!(
        message.contains("exited 7: failed at https://example.org/repo"),
        "{message}"
    );
    assert!(message.len() < 375, "{message}");
    for hidden in ["secret", "hidden", "\x1b", "\n", "last line"] {
        assert!(!message.contains(hidden), "{message}");
    }
}

#[test]
fn uninstall_removes_generations_and_only_settings_created_by_the_adapter() {
    for preexisting in [false, true] {
        let f = Fixture::new();
        let scope = ScopeId::global();
        let settings = files::user_settings(&f.env);
        if preexisting {
            fs::write(&settings, "{}\n").unwrap();
        } else {
            fs::remove_file(&settings).unwrap();
        }
        f.sync(&scope, &f.desired("1.0.0")).unwrap();
        assert!(settings.exists());
        f.sync(&scope, &f.desired("2.0.0")).unwrap();
        f.sync(&scope, &Desired::new(vec![]).unwrap()).unwrap();
        assert!(!state::scope_dir(&f.env.state_dir, Agent::Claude, &scope).exists());
        assert_eq!(settings.exists(), preexisting);
        if preexisting {
            assert_eq!(fs::read_to_string(settings).unwrap(), "{}\n");
        }
    }
}

#[test]
fn cleanup_resumes_if_an_uninstall_stopped_after_removing_the_marker() {
    let f = Fixture::new();
    let scope = ScopeId::global();
    let dir = state::scope_dir(&f.env.state_dir, Agent::Claude, &scope);
    drop(ScopeLock::acquire(&dir, LOCK_TIMEOUT).unwrap());
    let empty = Desired::new(vec![]).unwrap();
    assert!(matches!(
        ClaudeAdapter.current(&f.env, &scope, &empty),
        Ok(Current::No(_))
    ));
    f.sync(&scope, &empty).unwrap();
    assert!(!dir.exists());
}

#[test]
fn cleanup_removes_created_user_settings_after_the_last_project_scope() {
    let f = Fixture::new();
    let first = f.scope();
    let second_root = f.scratch.path().join("second-project");
    fs::create_dir(&second_root).unwrap();
    let second = ScopeId::project(&second_root).unwrap();
    let path = files::user_settings(&f.env);
    fs::remove_file(&path).unwrap();
    let desired = f.desired("1.0.0");
    let empty = Desired::new(vec![]).unwrap();
    f.sync(&first, &desired).unwrap();
    f.sync(&second, &desired).unwrap();
    f.sync(&first, &empty).unwrap();
    assert!(path.exists());
    f.sync(&second, &empty).unwrap();
    assert!(!path.exists());
}

#[test]
fn cleanup_preserves_a_file_created_by_someone_else_while_install_was_pending() {
    let f = Fixture::new();
    let scope = ScopeId::global();
    let desired = f.desired("1.0.0");
    let path = files::user_settings(&f.env);
    let package = crate::agents::marker::OwnedPackage::from_desired(
        &scope,
        &desired.packages[0],
        crate::agents::marker::KS_VERSION,
    )
    .unwrap();
    let mut external = files::target(&f.env, &scope, 1, &[package]).unwrap();
    external.push(ExternalEntry {
        file: path.clone(),
        kind: ExternalKind::JsonFile,
        path: vec!["$file".into()],
        value: "{}".into(),
    });
    let owner_path = state::owner_path(&f.env.state_dir, Agent::Claude, &scope);
    fs::create_dir_all(owner_path.parent().unwrap()).unwrap();
    let mut owner = Owner::new(Agent::Claude, &scope);
    owner.pending = Some(Pending {
        claude_settings: Vec::new(),
        generation: 1,
        external,
    });
    owner.write(&owner_path).unwrap();
    fs::write(&path, "{}\n").unwrap();
    f.sync(&scope, &Desired::new(vec![]).unwrap()).unwrap();
    assert_eq!(fs::read_to_string(path).unwrap(), "{}\n");
}

#[test]
fn a_user_disabled_plugin_stays_disabled_on_update_and_is_removed_on_uninstall() {
    let f = Fixture::new();
    let scope = f.scope();
    let path = scope.root().unwrap().join(".claude/settings.local.json");
    f.sync(&scope, &f.desired("1.0.0")).unwrap();
    let text = fs::read_to_string(&path)
        .unwrap()
        .replace(": true", ": false");
    fs::write(&path, &text).unwrap();
    let desired = f.desired("2.0.0");
    let applied = f.sync(&scope, &desired).unwrap();
    assert!(
        applied
            .warnings
            .iter()
            .any(|warning| warning.diagnostic().headline.contains("enablement"))
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
    assert_eq!(
        ClaudeAdapter.current(&f.env, &scope, &desired),
        Ok(Current::Yes)
    );
    f.sync(&scope, &Desired::new(vec![]).unwrap()).unwrap();
    assert_eq!(fs::read_to_string(path).unwrap(), START_PROJECT);
}

#[test]
fn a_tampered_hook_tree_with_the_same_ids_cannot_be_published() {
    let f = Fixture::new();
    let desired = f.hook_desired();
    f.confirm(&desired);
    let path = desired.packages[0].tree.join("hooks/hooks.json");
    let contents = fs::read_to_string(&path)
        .unwrap()
        .replace("printf observed", "printf modified");
    fs::write(&path, contents).unwrap();
    assert_eq!(
        crate::agents::parts::parse(&desired.packages[0].tree).unwrap(),
        desired.packages[0].parts
    );
    let scope = ScopeId::global();
    assert!(matches!(
        f.sync(&scope, &desired),
        Err(AdapterError::Conflict { .. })
    ));
    assert!(!f.marketplace(&scope, 1).exists());
}

#[test]
fn hook_installs_and_removals_warn_that_the_previous_version_can_run() {
    let f = Fixture::new();
    let scope = ScopeId::global();
    let desired = f.hook_desired();
    f.confirm(&desired);
    for (index, desired) in [desired, Desired::new(vec![]).unwrap()]
        .into_iter()
        .enumerate()
    {
        if index == 1 {
            fs::remove_dir_all(f.marketplace(&scope, 1)).unwrap();
        }
        let applied = f.sync(&scope, &desired).unwrap();
        let diagnostic = applied.warnings[0].diagnostic();
        assert!(
            diagnostic
                .causes
                .iter()
                .any(|cause| cause.contains("previous version"))
        );
        assert!(
            diagnostic
                .help
                .iter()
                .any(|help| help.contains("two restarts"))
        );
    }
}

#[test]
fn a_hook_without_lock_approval_is_rejected_before_install() {
    let f = Fixture::new();
    let mut desired = f.hook_desired();
    desired.packages[0].approvals.clear();
    assert!(matches!(
        f.sync(&ScopeId::global(), &desired),
        Err(AdapterError::Unapproved { .. })
    ));
    assert!(!f.env.state_dir.exists());
}

#[test]
fn project_enablement_without_a_marker_stays_foreign() {
    let f = Fixture::new();
    let scope = f.scope();
    let path = scope.root().unwrap().join(".claude/settings.local.json");
    let key = scope.plugin_key("demo").unwrap();
    let foreign = serde_json::json!({"enabledPlugins": {key: false}});
    fs::write(&path, foreign.to_string()).unwrap();
    assert!(
        matches!(f.sync(&scope, &f.desired("1.0.0")), Err(AdapterError::Foreign { file, .. }) if file == path)
    );
    assert_eq!(fs::read_to_string(path).unwrap(), foreign.to_string());
}

#[cfg(unix)]
#[test]
fn preserves_settings_mode_through_install_and_uninstall() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    let scope = ScopeId::global();
    let path = files::user_settings(&f.env);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    for desired in [f.desired("1.0.0"), Desired::new(vec![]).unwrap()] {
        f.sync(&scope, &desired).unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }
}

#[test]
fn explicitly_changed_config_directory_moves_owned_entries() {
    let mut f = Fixture::new();
    let scope = ScopeId::global();
    let old = files::user_settings(&f.env);
    let desired = f.desired("1.0.0");
    f.sync(&scope, &desired).unwrap();
    f.env.claude_config_dir = Some(
        f.scratch
            .path()
            .canonicalize()
            .unwrap()
            .join("other-config"),
    );
    assert!(matches!(
        ClaudeAdapter.current(&f.env, &scope, &desired),
        Ok(Current::No(_))
    ));
    f.sync(&scope, &desired).unwrap();
    assert_eq!(fs::read_to_string(old).unwrap(), START_USER);
    assert!(files::user_settings(&f.env).exists());
}

#[test]
fn inventory_reports_disabled_plugin_and_command_failure() {
    let f = Fixture::new();
    let scope = ScopeId::global();
    f.sync(&scope, &f.desired("1.0.0")).unwrap();
    let owner = ClaudeAdapter.owned(&f.env, &scope).unwrap();
    use crate::agents::VerifyKind;
    for (status, stdout, stderr, expected, kind) in [
        (
            0,
            r#"[{"id":"demo@ks-global","enabled":false}]"#,
            "",
            "demo@ks-global disabled",
            VerifyKind::Disabled,
        ),
        (
            1,
            "",
            "inventory unavailable",
            "inventory unavailable",
            VerifyKind::CouldNotCheck,
        ),
    ] {
        f.runner.push(
            "claude",
            &["plugin", "list", "--json"],
            Ok(CommandOutput {
                status,
                stdout: stdout.into(),
                stderr: stderr.into(),
            }),
        );
        let result = ClaudeAdapter.verify(&f.env, &scope, &owner).unwrap();
        assert_eq!(result.issues[0].kind, kind);
        assert!(
            result
                .findings
                .iter()
                .any(|finding| finding.contains(expected))
        );
    }
}

#[test]
fn native_listing_keeps_going_after_an_unreadable_marker() {
    let f = Fixture::new();
    let scope = ScopeId::global();
    f.sync(&scope, &f.desired("1.0.0")).unwrap();
    fs::write(
        state::owner_path(&f.env.state_dir, Agent::Claude, &scope),
        "bad marker",
    )
    .unwrap();
    f.runner.push(
        "claude",
        &["plugin", "list", "--json"],
        Ok(CommandOutput {
            status: 0,
            stdout: NATIVE_LIST.into(),
            stderr: String::new(),
        }),
    );
    let native = ClaudeAdapter.list_native(&f.env).unwrap();
    assert_eq!(native.plugins[0].key, "proofkit@ks-proof");
    assert_eq!(native.warnings.len(), 1);
    assert!(native.warnings[0].help.is_empty());
    assert!(native.warnings[0].causes[0].contains("owner.json"));
}

#[test]
fn an_unknown_scope_does_not_hide_supported_inventory_rows() {
    let f = Fixture::new();
    let scope = ScopeId::global();
    f.sync(&scope, &f.desired("1.0.0")).unwrap();
    let owner = ClaudeAdapter.owned(&f.env, &scope).unwrap();
    let list = r#"[
        {"id":"policy@native","scope":"managed","enabled":true},
        {"id":"demo@ks-global","scope":"user","enabled":false},
        {"id":"sample@native","scope":"user","enabled":true}
    ]"#;
    for _ in 0..2 {
        f.runner.push(
            "claude",
            LIST_ARGS,
            Ok(CommandOutput {
                status: 0,
                stdout: list.into(),
                stderr: String::new(),
            }),
        );
    }
    let verified = ClaudeAdapter.verify(&f.env, &scope, &owner).unwrap();
    assert_eq!(verified.issues.len(), 1);
    assert_eq!(verified.issues[0].kind, VerifyKind::Disabled);
    let native = ClaudeAdapter.list_native(&f.env).unwrap();
    assert_eq!(native.plugins.len(), 1);
    assert_eq!(native.plugins[0].key, "sample@native");
    assert!(native.warnings[0].headline.contains("managed"));
}

#[cfg(unix)]
#[test]
fn local_native_removal_matches_canonical_projects_and_holds_the_settings_lock() {
    let f = Fixture::new();
    let scope = f.scope();
    let project = scope.root().unwrap();
    let alias = f.scratch.path().join("alias");
    std::os::unix::fs::symlink(project, &alias).unwrap();
    let plugin = "demo@native";
    let list = serde_json::json!([{
        "id": plugin, "version": "1.0.0", "scope": "local", "enabled": true,
        "projectPath": project, "installPath": "/cache/local", "readFromFolder": "/market/plugins/demo"
    }]).to_string();
    let installed = f.env.claude_dir().join("plugins/installed_plugins.json");
    fs::create_dir_all(installed.parent().unwrap()).unwrap();
    fs::write(&installed, serde_json::json!({"version":2,"plugins":{(plugin):[
        {"scope":"managed"},
        {"scope":"local","projectPath":alias,"gitCommitSha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}
    ]}}).to_string()).unwrap();
    f.runner.push(
        "claude",
        LIST_ARGS,
        Ok(CommandOutput {
            status: 0,
            stdout: list.clone(),
            stderr: String::new(),
        }),
    );
    let mut row = ClaudeAdapter.list_native(&f.env).unwrap().plugins.remove(0);
    assert_eq!(row.scope, NativeScope::Local);
    assert_eq!(row.project.as_deref(), Some(project));
    assert!(row.enabled);
    assert_eq!(
        row.commit.as_deref(),
        Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
    );
    assert_eq!(row.read_from_folder, Some("/market/plugins/demo".into()));
    row.project = Some(alias);

    let lock = f.env.state_dir.join("agents/claude/.settings-lock");
    let canonical_root = project.to_owned();
    let runner = Arc::new(FakeRunner::with_handler(move |spec| {
        assert!(ScopeLock::wait(&lock, Duration::ZERO).unwrap().is_none());
        let stdout = if spec.args == LIST_ARGS {
            list.clone()
        } else {
            assert_eq!(
                spec.args,
                [
                    "plugin",
                    "uninstall",
                    plugin,
                    "--scope",
                    "local",
                    "--keep-data",
                    "--json"
                ]
            );
            assert_eq!(spec.cwd.as_deref(), Some(canonical_root.as_path()));
            r#"{"command":"uninstall","outcome":"ok","plugin":"demo@native","scope":"local","keptData":true}"#.into()
        };
        Ok(CommandOutput {
            status: 0,
            stdout,
            stderr: String::new(),
        })
    }));
    let env = AgentEnv::new(f.env.home.clone(), f.env.state_dir.clone(), runner.clone());
    ClaudeAdapter.remove_native(&env, &row).unwrap();
    assert_eq!(runner.calls().len(), 2);
}

#[test]
fn user_native_removal_runs_from_home_and_keeps_the_marketplace() {
    let f = Fixture::new();
    for _ in 0..2 {
        f.runner.push(
            "claude",
            LIST_ARGS,
            Ok(CommandOutput {
                status: 0,
                stdout: NATIVE_LIST.into(),
                stderr: String::new(),
            }),
        );
    }
    let row = ClaudeAdapter.list_native(&f.env).unwrap().plugins.remove(0);
    let uninstall = [
        "plugin",
        "uninstall",
        "proofkit@ks-proof",
        "--scope",
        "user",
        "--keep-data",
        "--json",
    ];
    f.runner.push(
        "claude",
        &uninstall,
        Ok(CommandOutput {
            status: 0,
            stdout: r#"{"command":"uninstall","outcome":"ok","scope":"user","keptData":true}"#
                .into(),
            stderr: String::new(),
        }),
    );
    ClaudeAdapter.remove_native(&f.env, &row).unwrap();
    let calls = f.runner.calls();
    assert_eq!(calls.len(), 3);
    assert_eq!(calls[2].args, uninstall);
    assert_eq!(calls[2].cwd.as_deref(), Some(f.env.home.as_path()));
    assert!(!calls.iter().any(|call| call.args.starts_with(&[
        "plugin".into(),
        "marketplace".into(),
        "remove".into()
    ])));
}

#[test]
fn native_removal_refuses_a_marketplace_changed_since_inventory() {
    let f = Fixture::new();
    let marketplace = ["plugin", "marketplace", "list", "--json"];
    for url in ["https://example.org/old", "https://example.org/new"] {
        f.runner.push(
            "claude",
            &marketplace,
            Ok(CommandOutput {
                status: 0,
                stdout: serde_json::json!([
                    {"name": "ks-proof", "source": "git", "url": url}
                ])
                .to_string(),
                stderr: String::new(),
            }),
        );
        f.runner.push(
            "claude",
            LIST_ARGS,
            Ok(CommandOutput {
                status: 0,
                stdout: NATIVE_LIST.into(),
                stderr: String::new(),
            }),
        );
    }
    let mut plugin = ClaudeAdapter.list_native(&f.env).unwrap().plugins.remove(0);
    plugin.marketplace_source = ClaudeAdapter
        .native_sources(&f.env, std::slice::from_ref(&plugin))
        .pop();
    assert!(matches!(
        ClaudeAdapter.remove_native(&f.env, &plugin),
        Err(AdapterError::Conflict { message }) if message.contains("native marketplace changed")
    ));
    let calls = f.runner.calls();
    assert_eq!(calls.len(), 4);
    assert_eq!(calls[2].args, LIST_ARGS);
    assert_eq!(calls[3].args, marketplace);
}

#[test]
fn resolves_claude_marketplace_sources_without_exposing_credentials() {
    use crate::agents::NativeSource;
    use serde_json::json;
    let f = Fixture::new();
    let push = |args: &[&str], stdout: String| {
        f.runner.push(
            "claude",
            args,
            Ok(CommandOutput {
                status: 0,
                stdout,
                stderr: String::new(),
            }),
        );
    };
    push(LIST_ARGS, NATIVE_LIST.into());
    let row = ClaudeAdapter.list_native(&f.env).unwrap().plugins.remove(0);
    let credentials = NativeSource::Unknown {
        why: "the marketplace address contains credentials".into(),
    };
    for (list, expected) in [
        (
            json!([{"name":"ks-proof","source":"git","url":"https://user:secret@example.org/repo"}]),
            credentials.clone(),
        ),
        (
            json!([{"name":"ks-proof","source":"git","url":"https://example.org/repo?token=secret"}]),
            credentials,
        ),
        (
            json!([{"name":"ks-proof","source":"url","url":"HTTPS://example.org:443/marketplace.json"}]),
            NativeSource::Https {
                url: "https://example.org/marketplace.json".into(),
            },
        ),
        (
            json!([{"name":"ks-proof","source":"directory","path":"/market"}]),
            NativeSource::Local {
                path: "/market".into(),
            },
        ),
        (
            json!([{"name":"ks-proof","source":"file","path":"/market.json"}]),
            NativeSource::Local {
                path: "/market.json".into(),
            },
        ),
        (
            json!([]),
            NativeSource::Unknown {
                why: "the marketplace is no longer registered".into(),
            },
        ),
    ] {
        push(
            &["plugin", "marketplace", "list", "--json"],
            list.to_string(),
        );
        assert_eq!(ClaudeAdapter.native_source(&f.env, &row).unwrap(), expected);
    }
}

#[test]
fn repair_rebuilds_a_missing_generated_plugin() {
    let f = Fixture::new();
    let scope = ScopeId::global();
    let mut desired = f.desired("1.0.0");
    f.sync(&scope, &desired).unwrap();
    fs::remove_dir_all(f.marketplace(&scope, 1).join("plugins/demo")).unwrap();
    assert!(
        !ClaudeAdapter
            .inspect(&f.env, &scope)
            .unwrap()
            .drift
            .is_empty()
    );
    desired.repair = true;
    for generation in [2, 3] {
        f.sync(&scope, &desired).unwrap();
        assert!(f.marketplace(&scope, 1).is_dir());
        assert!(
            f.marketplace(&scope, generation)
                .join("plugins/demo")
                .is_dir()
        );
        assert!(
            ClaudeAdapter
                .inspect(&f.env, &scope)
                .unwrap()
                .drift
                .is_empty()
        );
        f.runner.push(
            "claude",
            &["plugin", "list", "--json"],
            Ok(CommandOutput {
                status: 0,
                stdout: "[]".into(),
                stderr: String::new(),
            }),
        );
        let owned = ClaudeAdapter.owned(&f.env, &scope).unwrap();
        assert!(
            ClaudeAdapter
                .verify(&f.env, &scope, &owned)
                .unwrap()
                .issues
                .is_empty()
        );
    }
}

#[test]
fn native_inventory_keeps_both_scopes_and_removes_the_selected_project_row() {
    use crate::agents::{NativeScope, NativeSource};

    let f = Fixture::new();
    let scope = f.scope();
    let project = scope.root().unwrap();
    let plugin = "demo@native";
    let list = serde_json::json!([
        {"id":plugin,"version":"2.0.0","scope":"user","enabled":true,"installPath":"/cache/user"},
        {"id":plugin,"version":"1.0.0","scope":"project","enabled":false,"projectPath":project,"installPath":"/cache/project"}
    ]);
    let installed = f.env.claude_dir().join("plugins/installed_plugins.json");
    fs::create_dir_all(installed.parent().unwrap()).unwrap();
    fs::write(&installed, serde_json::json!({"version":2,"plugins":{(plugin):[
        {"scope":"user","gitCommitSha":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"},
        {"scope":"project","projectPath":project,"gitCommitSha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
         "entryDeclarations":{"relativeSource":"./plugins/demo"}}
    ]}}).to_string()).unwrap();
    let push = |args: &[&str], stdout: String| {
        f.runner.push(
            "claude",
            args,
            Ok(CommandOutput {
                status: 0,
                stdout,
                stderr: String::new(),
            }),
        );
    };
    push(&["plugin", "list", "--json"], list.to_string());
    let native = ClaudeAdapter.list_native(&f.env).unwrap();
    assert_eq!(native.plugins.len(), 2);
    let row = native
        .plugins
        .iter()
        .find(|row| row.scope == NativeScope::Project)
        .unwrap();
    assert_eq!(row.project.as_deref(), Some(project));
    assert_eq!(
        row.commit.as_deref(),
        Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
    );
    assert!(!row.enabled);
    for (repo, expected) in [
        (
            "owner/repo",
            NativeSource::Git {
                url: "https://github.com/owner/repo".into(),
                ref_: Some("main".into()),
                subdir: Some("plugins/demo".into()),
            },
        ),
        (
            "https://secret@example.org/repo",
            NativeSource::Unknown {
                why: "the marketplace address contains credentials".into(),
            },
        ),
    ] {
        push(&["plugin", "marketplace", "list", "--json"], serde_json::json!([
            {"name":"native","source":"github","repo":repo,"ref":"main","installLocation":"/cache/market"}
        ]).to_string());
        assert_eq!(ClaudeAdapter.native_source(&f.env, row).unwrap(), expected);
    }
    let args = [
        "plugin",
        "uninstall",
        plugin,
        "--scope",
        "project",
        "--keep-data",
        "--json",
    ];
    push(&["plugin", "list", "--json"], list.to_string());
    push(
        &args,
        r#"{"outcome":"uninstalled","scope":"project","keptData":true}"#.into(),
    );
    ClaudeAdapter.remove_native(&f.env, row).unwrap();
    assert_eq!(
        f.runner.calls().last().unwrap().cwd.as_deref(),
        Some(project)
    );
    push(
        &["plugin", "list", "--json"],
        serde_json::json!([list[0]]).to_string(),
    );
    assert!(
        ClaudeAdapter
            .remove_native(&f.env, row)
            .unwrap_err()
            .to_string()
            .contains("no longer")
    );
    assert_eq!(
        f.runner
            .calls()
            .iter()
            .filter(|call| call.args == args)
            .count(),
        1
    );
}

#[test]
fn a_concurrent_settings_write_is_preserved() {
    let f = Fixture::new();
    let scope = ScopeId::global();
    let desired = f.desired("1.0.0");
    let package = crate::agents::marker::OwnedPackage::from_desired(
        &scope,
        &desired.packages[0],
        crate::agents::marker::KS_VERSION,
    )
    .unwrap();
    let wanted = files::target(&f.env, &scope, 1, &[package]).unwrap();
    let edits = files::prepare(&f.env, &scope, None, &[], &wanted).unwrap();
    let path = files::user_settings(&f.env);
    let newer = r#"{"env":{"CONCURRENT":"yes"}}"#;
    fs::write(&path, newer).unwrap();
    assert!(matches!(
        edits[0].write(),
        Err(AdapterError::Conflict { .. })
    ));
    assert_eq!(fs::read_to_string(path).unwrap(), newer);
}

#[test]
fn interrupted_apply_followed_by_upgrade_skips_the_pending_generation() {
    let f = Fixture::new();
    let scope = f.scope();
    f.sync(&scope, &f.desired("1.0.0")).unwrap();
    let owner_path = state::owner_path(&f.env.state_dir, Agent::Claude, &scope);
    let mut owner = ClaudeAdapter.owned(&f.env, &scope).unwrap().unwrap();
    let target = files::target(&f.env, &scope, 2, &owner.packages).unwrap();
    let edits = files::prepare(&f.env, &scope, Some(&owner), &owner.external, &target).unwrap();
    owner.pending = Some(Pending {
        claude_settings: Vec::new(),
        generation: 2,
        external: edits.iter().flat_map(|edit| edit.entries.clone()).collect(),
    });
    owner.write(&owner_path).unwrap();
    let user = files::user_settings(&f.env);
    edits
        .iter()
        .find(|edit| edit.path == user)
        .unwrap()
        .write()
        .unwrap();
    f.sync(&scope, &f.desired("2.0.0")).unwrap();
    let owner = ClaudeAdapter.owned(&f.env, &scope).unwrap().unwrap();
    assert!(owner.pending.is_none());
    assert_eq!(owner.generation, 3);
    assert!(fs::read_to_string(user).unwrap().contains("marketplace-3"));
}

#[test]
fn hook_generation_preserves_the_hook_asset_and_has_a_stable_manifest() {
    let f = Fixture::new();
    let scope = ScopeId::global();
    let desired = f.hook_desired();
    f.confirm(&desired);
    f.sync(&scope, &desired).unwrap();
    let plugin = f.marketplace(&scope, 1).join("plugins/hook-demo");
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(plugin.join(".claude-plugin/plugin.json")).unwrap())
            .unwrap();
    assert!(
        manifest["version"]
            .as_str()
            .unwrap()
            .starts_with("1.0.0+ks.")
    );
    assert_eq!(manifest["name"], "hook-demo");
    assert_eq!(
        fs::read_to_string(plugin.join("hooks/hooks.json")).unwrap(),
        r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"printf observed > \"$HOME/ks-hook\""}]}]}}"#
    );
}

#[cfg(unix)]
#[test]
fn symlinked_settings_name_the_path_and_offer_a_specific_fix() {
    let f = Fixture::new();
    let path = files::user_settings(&f.env);
    let target = path.with_file_name("target.json");
    fs::rename(&path, &target).unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    let error = f.sync(&ScopeId::global(), &f.desired("1.0.0")).unwrap_err();
    let diagnostic = crate::output::diagnostic::Diagnostic::from(error);
    assert!(
        diagnostic
            .help
            .iter()
            .any(|help| help.contains("symbolic link") && help.contains(path.to_str().unwrap()))
    );
    assert_eq!(fs::read_to_string(target).unwrap(), START_USER);
}

impl Fixture {
    fn new() -> Self {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().canonicalize().unwrap();
        let runner = Arc::new(FakeRunner::new());
        let env = AgentEnv::new(root.join("home"), root.join("state"), runner.clone());
        fs::create_dir_all(env.claude_dir()).unwrap();
        fs::write(env.claude_dir().join("settings.json"), START_USER).unwrap();
        Self {
            scratch,
            env,
            runner,
        }
    }

    fn scope(&self) -> ScopeId {
        let root = self.scratch.path().join("project");
        fs::create_dir_all(root.join(".claude")).unwrap();
        let scope = ScopeId::project(&root).unwrap();
        fs::write(
            scope.root().unwrap().join(".claude/settings.local.json"),
            START_PROJECT,
        )
        .unwrap();
        scope
    }

    fn desired(&self, version: &str) -> Desired {
        self.desired_named("demo", version)
    }

    fn desired_named(&self, name: &str, version: &str) -> Desired {
        let path = self.scratch.path().join("store");
        fs::create_dir_all(&path).unwrap();
        fs::write(
            path.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: A {name} skill\n---\nSay hello.\n"),
        )
        .unwrap();
        Desired::new(vec![DesiredPackage {
            sandbox: Default::default(),
            name: name.into(),
            version: Some(version.parse().unwrap()),
            source: SourceId::path("fixture").unwrap(),
            checksum: checksum(Domain::Tree, &entries_from_dir(&path).unwrap()).unwrap(),
            tree: path,
            without: Vec::new(),
            kind: PackageKind::BareSkill,
            parts: Parts {
                skills: vec![name.into()],
                ..Parts::default()
            },
            approvals: Vec::new(),
        }])
        .unwrap()
    }

    fn sync(&self, scope: &ScopeId, desired: &Desired) -> Result<Applied, AdapterError> {
        let adapter = ClaudeAdapter;
        let owned = adapter.owned(&self.env, scope)?;
        let detection = Detection::classify(Agent::Claude, "2.1.345 (Claude Code)");
        let plan = adapter.plan(scope, desired, &owned, &detection)?;
        adapter.apply(&self.env, scope, desired, &plan)
    }

    fn marketplace(&self, scope: &ScopeId, generation: u64) -> PathBuf {
        state::marketplace_dir(&self.env.state_dir, Agent::Claude, scope, generation)
    }

    fn hook_desired(&self) -> Desired {
        let tree = self.scratch.path().join("hook-source");
        fs::create_dir_all(tree.join("hooks")).unwrap();
        let hooks = serde_json::json!({"hooks":{"SessionStart":[{"hooks":[{
            "type":"command","command":"printf observed > \"$HOME/ks-hook\""
        }]}]}});
        fs::write(tree.join("hooks/hooks.json"), hooks.to_string()).unwrap();
        let parts = crate::agents::parts::parse(&tree).unwrap();
        let entries = entries_from_dir(&tree).unwrap();
        let checksum = checksum(Domain::Tree, &entries).unwrap();
        let approval = Approval {
            kind: parts.hooks[0].kind,
            id: parts.hooks[0].id.clone(),
            digest: hook_digest(&entries),
            powers: checksum.clone(),
        };
        Desired::new(vec![DesiredPackage {
            sandbox: Default::default(),
            name: "hook-demo".into(),
            version: Some("1.0.0".parse().unwrap()),
            source: SourceId::path("hook-demo").unwrap(),
            checksum,
            parts,
            tree,
            without: Vec::new(),
            kind: PackageKind::Plugin,
            approvals: vec![approval],
        }])
        .unwrap()
    }

    fn confirm(&self, desired: &Desired) {
        let mut trust = LocalTrust::open(&self.env.state_dir).unwrap();
        for package in &desired.packages {
            for approval in &package.approvals {
                trust
                    .record(&package.name, &package.source, approval)
                    .unwrap();
            }
        }
    }
}

#[test]
fn foreign_marketplace_registration_leaves_settings_and_generation_untouched() {
    let f = Fixture::new();
    let scope = ScopeId::global();
    let registry = f.env.claude_dir().join("plugins/known_marketplaces.json");
    fs::create_dir_all(registry.parent().unwrap()).unwrap();
    let data = r#"{"ks-global":{"source":{"source":"github","repo":"example/plugins"},"installLocation":"/foreign"}}"#;
    fs::write(&registry, data).unwrap();
    let error = f.sync(&scope, &f.desired("1.0.0")).unwrap_err();
    assert!(matches!(error, AdapterError::Foreign { file, entry }
            if file == registry && entry == "ks-global"));
    assert_eq!(
        fs::read_to_string(files::user_settings(&f.env)).unwrap(),
        START_USER
    );
    assert_eq!(fs::read_to_string(&registry).unwrap(), data);
    assert!(ClaudeAdapter.owned(&f.env, &scope).unwrap().is_none());
    assert!(!f.marketplace(&scope, 1).exists());
}

#[test]
fn sandbox_wrap_changes_version_the_generated_plugin() {
    use crate::sandbox::generation::{Generation, Launcher, SandboxMode};

    let f = Fixture::new();
    let scope = ScopeId::global();
    let mut desired = f.hook_desired();
    f.confirm(&desired);
    let launcher_path = f.scratch.path().join("ks");
    fs::write(&launcher_path, "").unwrap();
    let wrapped = Generation {
        mode: SandboxMode::Enforced,
        launcher: Some(Launcher::inspect(&f.env.state_dir, &launcher_path).unwrap()),
        tables: [(
            desired.packages[0].parts.hooks[0].clone(),
            Default::default(),
        )]
        .into(),
        ..Generation::default()
    };
    desired.packages[0].sandbox = wrapped.clone();
    f.sync(&scope, &desired).unwrap();
    let first = f.marketplace(&scope, 1).join("plugins/hook-demo");
    let registry = f.env.claude_dir().join("plugins/installed_plugins.json");
    fs::create_dir_all(registry.parent().unwrap()).unwrap();
    let records = serde_json::json!({"version": 2, "plugins": {
        "hook-demo@ks-global": [
            {"scope": "user", "installPath": first},
            {"scope": "project", "projectPath": "/another/project", "installPath": first}
        ],
        "other@native": [{"scope": "user", "installPath": "/another/plugin"}]
    }});
    fs::write(&registry, records.to_string()).unwrap();
    let version = |market: &Path| {
        let manifest: serde_json::Value = serde_json::from_slice(
            &fs::read(market.join("plugins/hook-demo/.claude-plugin/plugin.json")).unwrap(),
        )
        .unwrap();
        let catalog: serde_json::Value =
            serde_json::from_slice(&fs::read(market.join(marketplace::MANIFEST)).unwrap()).unwrap();
        assert_eq!(catalog["plugins"][0]["version"], manifest["version"]);
        manifest["version"].as_str().unwrap().to_owned()
    };
    let wrapped_version = version(&f.marketplace(&scope, 1));
    for (generation, sandbox, is_wrapped) in [
        (
            2,
            Generation {
                mode: SandboxMode::Off,
                ..Generation::default()
            },
            false,
        ),
        (3, wrapped, true),
    ] {
        desired.packages[0].sandbox = sandbox;
        f.sync(&scope, &desired).unwrap();
        let market = f.marketplace(&scope, generation);
        let plugin = market.join("plugins/hook-demo");
        let settings: serde_json::Value =
            serde_json::from_slice(&fs::read(files::user_settings(&f.env)).unwrap()).unwrap();
        assert_eq!(
            settings["extraKnownMarketplaces"]["ks-global"]["source"]["path"],
            serde_json::json!(market)
        );
        let actual: serde_json::Value =
            serde_json::from_slice(&fs::read(&registry).unwrap()).unwrap();
        assert_eq!(actual, records);
        let hooks = fs::read_to_string(plugin.join("hooks/hooks.json")).unwrap();
        assert_eq!(hooks.contains("exec --powers"), is_wrapped, "{hooks}");
        assert_eq!(version(&market) == wrapped_version, is_wrapped);
        assert!(!f.sync(&scope, &desired).unwrap().needs_restart);
        assert_eq!(version(&market) == wrapped_version, is_wrapped);
        assert!(f.marketplace(&scope, generation - 1).is_dir());
    }
}

#[test]
fn settings_only_global_apply_generates_golden_manifests_and_restores_settings() {
    let f = Fixture::new();
    let scope = ScopeId::global();
    let desired = f.desired("1.0.0");
    let applied = f.sync(&scope, &desired).unwrap();
    assert!(applied.needs_restart);
    assert_eq!(applied.warnings, [AdapterWarning::NeedsRestart]);
    assert_eq!(applied.outcomes[0].result, Ok(()));
    let market = f.marketplace(&scope, 1);
    let manifest =
        fs::read_to_string(market.join("plugins/demo/.claude-plugin/plugin.json")).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&manifest).unwrap();
    let version = parsed["version"].as_str().unwrap();
    assert!(version.starts_with("1.0.0+ks."));
    assert_eq!(
        fs::read_to_string(market.join(".claude-plugin/marketplace.json"))
            .unwrap()
            .replace(version, "1.0.0"),
        concat!(
            "{\n",
            "  \"name\": \"ks-global\",\n",
            "  \"owner\": {\n",
            "    \"name\": \"knacksack\"\n",
            "  },\n",
            "  \"plugins\": [\n",
            "    {\n",
            "      \"name\": \"demo\",\n",
            "      \"source\": \"./plugins/demo\",\n",
            "      \"description\": \"A demo skill\",\n",
            "      \"version\": \"1.0.0\"\n",
            "    }\n",
            "  ]\n",
            "}\n",
        )
    );
    assert_eq!(
        manifest.replace(version, "1.0.0"),
        "{\n  \"name\": \"demo\",\n  \"version\": \"1.0.0\",\n  \"description\": \"A demo skill\"\n}\n"
    );
    assert_eq!(
        ClaudeAdapter.current(&f.env, &scope, &desired),
        Ok(Current::Yes)
    );
    assert!(!f.sync(&scope, &desired).unwrap().needs_restart);
    f.sync(&scope, &Desired::new(vec![]).unwrap()).unwrap();
    assert_eq!(
        fs::read_to_string(f.env.claude_dir().join("settings.json")).unwrap(),
        START_USER
    );
    assert!(f.runner.calls().is_empty());
}

#[test]
fn project_enablement_is_local_and_previous_generation_survives_one_apply() {
    let f = Fixture::new();
    let scope = f.scope();
    let settings = scope.root().unwrap().join(".claude/settings.local.json");
    f.sync(&scope, &f.desired("1.0.0")).unwrap();
    let project: serde_json::Value = serde_json::from_slice(&fs::read(&settings).unwrap()).unwrap();
    let user: serde_json::Value =
        serde_json::from_slice(&fs::read(f.env.claude_dir().join("settings.json")).unwrap())
            .unwrap();
    let key = scope.plugin_key("demo").unwrap();
    assert_eq!(project["enabledPlugins"][&key], true);
    assert!(user["enabledPlugins"].get(&key).is_none());
    assert_eq!(
        user["extraKnownMarketplaces"][scope.marketplace_name()]["source"]["path"],
        f.marketplace(&scope, 1).to_str().unwrap()
    );
    f.sync(&scope, &f.desired("1.1.0")).unwrap();
    assert!(f.marketplace(&scope, 1).exists());
    f.sync(&scope, &f.desired("1.2.0")).unwrap();
    assert!(!f.marketplace(&scope, 1).exists());
    assert!(f.marketplace(&scope, 2).exists());
    f.sync(&scope, &Desired::new(vec![]).unwrap()).unwrap();
    assert_eq!(fs::read_to_string(settings).unwrap(), START_PROJECT);
    assert_eq!(
        fs::read_to_string(f.env.claude_dir().join("settings.json")).unwrap(),
        START_USER
    );
}

#[test]
fn partial_settings_swap_is_recovered_on_uninstall_using_only_the_marker() {
    let f = Fixture::new();
    let scope = f.scope();
    let desired = f.desired("1.0.0");
    f.sync(&scope, &desired).unwrap();
    let mut owner = ClaudeAdapter.owned(&f.env, &scope).unwrap().unwrap();
    let mut pending_entries = owner.external.clone();
    for entry in &mut pending_entries {
        if entry.path.len() == 2 && entry.path[0] == "extraKnownMarketplaces" {
            entry.value = entry.value.replace("marketplace-1", "marketplace-2");
        }
    }
    owner.pending = Some(Pending {
        claude_settings: Vec::new(),
        generation: 2,
        external: pending_entries,
    });
    owner
        .write(&state::owner_path(&f.env.state_dir, Agent::Claude, &scope))
        .unwrap();
    let path = f.env.claude_dir().join("settings.json");
    let bytes = fs::read_to_string(&path)
        .unwrap()
        .replace("marketplace-1", "marketplace-2");
    fs::write(&path, bytes).unwrap();
    let abandoned_stage =
        state::scope_dir(&f.env.state_dir, Agent::Claude, &scope).join(".marketplace-2.stage");
    fs::create_dir(&abandoned_stage).unwrap();
    fs::remove_dir_all(&desired.packages[0].tree).unwrap();
    let empty = Desired::new(vec![]).unwrap();
    f.sync(&scope, &empty).unwrap();
    assert_eq!(fs::read_to_string(path).unwrap(), START_USER);
    let project_file = scope.root().unwrap().join(".claude/settings.local.json");
    assert_eq!(fs::read_to_string(project_file).unwrap(), START_PROJECT);
    assert_eq!(
        ClaudeAdapter.current(&f.env, &scope, &empty),
        Ok(Current::Yes)
    );
    assert!(!abandoned_stage.exists());
}

#[test]
fn foreign_and_invalid_settings_leave_scope_unpublished() {
    let f = Fixture::new();
    let scope = ScopeId::global();
    let path = f.env.claude_dir().join("settings.json");
    let original = r#"{"enabledPlugins":{"demo@ks-global":true}}"#;
    fs::write(&path, original).unwrap();
    assert!(
        matches!(f.sync(&scope, &f.desired("1.0.0")), Err(AdapterError::Foreign { file, .. }) if file == path)
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    let original = "{\n // comment\n}";
    fs::write(&path, original).unwrap();
    assert!(
        matches!(f.sync(&scope, &f.desired("1.0.0")), Err(AdapterError::Unparsable { file, .. }) if file == path)
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    assert!(ClaudeAdapter.owned(&f.env, &scope).unwrap().is_none());
    assert!(!f.marketplace(&scope, 1).exists());
}

#[test]
fn missing_manifest_is_rebuilt_and_inspect_finds_edited_plugin() {
    let f = Fixture::new();
    let scope = ScopeId::global();
    let desired = f.desired("1.0.0");
    f.sync(&scope, &desired).unwrap();
    fs::remove_file(
        f.marketplace(&scope, 1)
            .join(".claude-plugin/marketplace.json"),
    )
    .unwrap();
    assert!(matches!(
        ClaudeAdapter.current(&f.env, &scope, &desired),
        Ok(Current::No(_))
    ));
    f.sync(&scope, &desired).unwrap();
    let plugin = f
        .marketplace(&scope, 2)
        .join("plugins/demo/skills/demo/SKILL.md");
    fs::write(plugin, "edited").unwrap();
    let inspection = ClaudeAdapter.inspect(&f.env, &scope).unwrap();
    assert!(
        inspection
            .drift
            .iter()
            .any(|finding| finding.contains("demo"))
    );
    assert!(f.runner.calls().is_empty());
}

#[test]
fn detection_and_inventory_use_bounded_commands_and_file_state_is_authoritative() {
    let f = Fixture::new();
    let adapter = ClaudeAdapter;
    let scope = f.scope();
    f.sync(&scope, &f.desired("1.0.0")).unwrap();
    let owned = adapter.owned(&f.env, &scope).unwrap();
    let reply = |stdout: &str| {
        Ok(CommandOutput {
            status: 0,
            stdout: stdout.into(),
            stderr: String::new(),
        })
    };
    f.runner
        .push("claude", &["--version"], reply("2.1.347 (Claude Code)\n"));
    assert_eq!(
        adapter.detect(&f.env).unwrap().support,
        crate::agents::VersionSupport::Tested
    );
    f.runner
        .push("claude", &["plugin", "list", "--json"], reply(NATIVE_LIST));
    assert!(
        adapter
            .verify(&f.env, &scope, &owned)
            .unwrap()
            .findings
            .is_empty()
    );
    f.runner
        .push("claude", &["plugin", "list", "--json"], reply(NATIVE_LIST));
    let native = adapter.list_native(&f.env).unwrap();
    assert_eq!(
        native.plugins,
        [NativePlugin {
            key: "proofkit@ks-proof".into(),
            name: "proofkit".into(),
            marketplace: "ks-proof".into(),
            scope: crate::agents::NativeScope::User,
            project: None,
            version: Some("1.0.0".into()),
            enabled: true,
            install_path: Some("<scratch>/.claude/plugins/cache/ks-proof/proofkit/1.0.0".into()),
            read_from_folder: Some("<marketplace-1>/plugins/proofkit".into()),
            commit: None,
            subdir: None,
            marketplace_source: None,
        }]
    );
    let calls = f.runner.calls();
    assert_eq!(calls.len(), 3);
    assert_eq!(calls[0].timeout, Duration::from_secs(5));
    assert_eq!(calls[1].cwd.as_deref(), scope.root());
    assert_eq!(calls[1].timeout, Duration::from_secs(30));
}

#[test]
fn verify_leaves_generated_tree_inspection_to_doctor() {
    let f = Fixture::new();
    let scope = ScopeId::global();
    f.sync(&scope, &f.desired("1.0.0")).unwrap();
    let owned = ClaudeAdapter.owned(&f.env, &scope).unwrap();
    fs::write(
        f.marketplace(&scope, 1).join("plugins/demo/extra.txt"),
        "changed",
    )
    .unwrap();
    f.runner.push(
        "claude",
        &["plugin", "list", "--json"],
        Ok(CommandOutput {
            status: 0,
            stdout: "[]".into(),
            stderr: String::new(),
        }),
    );
    assert!(
        ClaudeAdapter
            .verify(&f.env, &scope, &owned)
            .unwrap()
            .issues
            .is_empty()
    );
    assert!(
        !ClaudeAdapter
            .inspect(&f.env, &scope)
            .unwrap()
            .drift
            .is_empty()
    );
}

#[test]
fn a_failed_update_retains_the_previous_plugin_without_runtime_bytecode() {
    let mut f = Fixture::new();
    let scope = ScopeId::global();
    let original = f.desired("1.0.0");
    let store = crate::store::Store::open(f.env.home.join("cache")).unwrap();
    let package = &original.packages[0];
    store
        .add_tree(
            &entries_from_dir(&package.tree).unwrap(),
            &package.checksum,
            crate::store::NamePolicy::Host,
            crate::store::Limits::default(),
        )
        .unwrap();
    f.env.store = Some(store);
    f.sync(&scope, &original).unwrap();
    let before = ClaudeAdapter.owned(&f.env, &scope).unwrap().unwrap();
    let runtime = "skills/demo/__pycache__";
    let cache = f.marketplace(&scope, 1).join("plugins/demo").join(runtime);
    fs::create_dir_all(&cache).unwrap();
    fs::write(cache.join("sample.pyc"), "runtime").unwrap();
    let mut failed = f.desired("1.1.0").packages.remove(0);
    failed.tree = f.scratch.path().join("missing-tree");
    let mut other = original.packages[0].clone();
    other.name = "other".into();
    other.parts.skills = vec!["other".into()];
    let desired = Desired::new(vec![failed, other]).unwrap();
    let applied = f.sync(&scope, &desired).unwrap();
    assert!(applied.outcomes[0].result.is_err());
    assert!(applied.outcomes[1].result.is_ok());
    let owner = ClaudeAdapter.owned(&f.env, &scope).unwrap().unwrap();
    assert_eq!(owner.packages[0].version, original.packages[0].version);
    let retained = f.marketplace(&scope, 2).join("plugins/demo");
    assert!(!retained.join(runtime).exists());
    assert_eq!(
        owner.packages[0].generated_checksum,
        before.packages[0].generated_checksum
    );
    assert_eq!(
        Some(checksum(Domain::Tree, &entries_from_dir(&retained).unwrap()).unwrap()),
        owner.packages[0].generated_checksum
    );
    assert!(
        f.marketplace(&scope, 2)
            .join("plugins/demo/skills/demo/SKILL.md")
            .is_file()
    );
    assert!(
        f.marketplace(&scope, 2)
            .join("plugins/other/skills/other/SKILL.md")
            .is_file()
    );
}

#[test]
fn a_verified_hook_approval_still_needs_local_confirmation() {
    let f = Fixture::new();
    let scope = ScopeId::global();
    let desired = f.hook_desired();
    let part = desired.packages[0].parts.hooks[0].clone();
    let error = f.sync(&scope, &desired).unwrap_err();
    assert_eq!(
        error,
        AdapterError::LocalApprovalRequired {
            package: "hook-demo".into(),
            part
        }
    );
    let diagnostic = crate::output::diagnostic::Diagnostic::from(error);
    assert!(
        diagnostic
            .help
            .iter()
            .any(|help| help.contains("ks sync --trust"))
    );
    assert!(!f.env.state_dir.exists());
    assert_eq!(
        fs::read_to_string(f.env.claude_dir().join("settings.json")).unwrap(),
        START_USER,
    );
    f.confirm(&desired);
    assert!(f.sync(&scope, &desired).unwrap().outcomes[0].result.is_ok());
}

#[cfg(unix)]
mod real {
    use std::ffi::OsStr;

    use serde_json::Value;

    use crate::agents::env::{CommandRunner, CommandSpec, RealRunner, RunError};

    use super::*;

    struct AuditedRunner {
        scratch: PathBuf,
        real_home: PathBuf,
    }

    impl CommandRunner for AuditedRunner {
        fn run(&self, spec: &CommandSpec) -> Result<CommandOutput, RunError> {
            assert_ne!(self.scratch, self.real_home);
            assert_eq!(spec.env.len(), 2);
            assert!(
                spec.env
                    .iter()
                    .any(|(name, value)| { name == "HOME" && Path::new(value) == self.scratch })
            );
            assert!(spec.env.iter().any(|(name, _)| name == "PATH"));
            eprintln!(
                "HOME={} claude {}",
                self.scratch.display(),
                spec.args.join(" ")
            );
            let stamp = tempfile::NamedTempFile::new_in(&self.scratch)?;
            let output = RealRunner.run(spec);
            let mut scan = spec.clone();
            scan.program = "/usr/bin/find".into();
            scan.args = vec![
                self.real_home.display().to_string(),
                "-maxdepth".into(),
                "2".into(),
                "-path".into(),
                self.scratch.parent().unwrap().display().to_string(),
                "-prune".into(),
                "-o".into(),
                "-newer".into(),
                stamp.path().display().to_string(),
                "-print".into(),
            ];
            scan.timeout = Duration::from_secs(3);
            scan.stop_when = Some(Arc::new(|output| output.lines().count() >= 10));
            match RealRunner.run(&scan) {
                Ok(listing) => {
                    if listing.stdout.is_empty() {
                        eprintln!("No real home changes reported within two directory levels");
                    }
                    for path in listing.stdout.lines().take(10) {
                        eprintln!("Real home change during scratch test: {path}");
                    }
                }
                Err(error) => eprintln!("Real home audit incomplete: {error}"),
            }
            output
        }
    }

    fn init_event(env: &AgentEnv, cwd: &Path) -> Value {
        let mut spec = env.spec(
            "claude",
            [
                "-p",
                "hello",
                "--output-format",
                "stream-json",
                "--verbose",
                "--include-hook-events",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        );
        spec.cwd = Some(cwd.into());
        spec.stop_when = Some(Arc::new(|output| find_init(output).is_some()));
        let output = env.runner.run(&spec).unwrap();
        find_init(&output.stdout).expect("Claude Code session reports its init event")
    }

    fn find_init(output: &str) -> Option<Value> {
        output
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .find(|event| event["subtype"] == "init")
    }

    #[test]
    #[ignore = "runs the real Claude Code CLI under a scratch home"]
    fn installs_skill_and_hook_in_a_real_scratch_home() {
        let mut fixture = Fixture::new();
        let real_home = PathBuf::from(std::env::var_os("HOME").expect("real home for auditing"));
        let executable = PathBuf::from(
            std::env::var_os("KS_TEST_CLAUDE")
                .expect("set KS_TEST_CLAUDE to the absolute CLI path"),
        );
        assert!(executable.is_absolute());
        assert_eq!(executable.file_name(), Some(OsStr::new("claude")));
        fixture.env.path = Some(
            std::env::join_paths([
                executable.parent().unwrap(),
                Path::new("/usr/bin"),
                Path::new("/bin"),
            ])
            .unwrap(),
        );
        fixture.env.runner = Arc::new(AuditedRunner {
            scratch: fixture.env.home.clone(),
            real_home,
        });
        let env = &fixture.env;
        let global = ScopeId::global();
        let project = fixture.scope();
        let version = ClaudeAdapter.detect(env).unwrap();
        eprintln!("version: {}", version.raw_version.trim());
        let skill = fixture.desired("1.0.0");
        let hook = fixture.hook_desired();
        fixture.confirm(&hook);

        assert!(
            fixture.sync(&global, &skill).unwrap().outcomes[0]
                .result
                .is_ok()
        );
        assert!(
            fixture.sync(&project, &hook).unwrap().outcomes[0]
                .result
                .is_ok()
        );
        let init = init_event(env, project.root().unwrap());
        let plugins = init["plugins"].as_array().unwrap();
        assert!(
            plugins
                .iter()
                .any(|plugin| plugin["source"] == "demo@ks-global")
        );
        let project_key = project.plugin_key("hook-demo").unwrap();
        assert!(plugins.iter().any(|plugin| plugin["source"] == project_key));
        assert!(
            init["skills"]
                .as_array()
                .unwrap()
                .iter()
                .any(|skill| skill == "demo:demo")
        );
        assert_eq!(
            fs::read_to_string(env.home.join("ks-hook")).unwrap(),
            "observed"
        );
        let owned = ClaudeAdapter.owned(env, &project).unwrap();
        let verified = ClaudeAdapter.verify(env, &project, &owned).unwrap();
        assert!(verified.findings.is_empty(), "{:?}", verified.findings);

        let empty = Desired::new(vec![]).unwrap();
        fixture.sync(&project, &empty).unwrap();
        fixture.sync(&global, &empty).unwrap();
        assert_eq!(
            fs::read(env.claude_dir().join("settings.json")).unwrap(),
            START_USER.as_bytes()
        );
        let project_settings = project.root().unwrap().join(".claude/settings.local.json");
        assert_eq!(
            fs::read(project_settings).unwrap(),
            START_PROJECT.as_bytes()
        );
    }
}

#[cfg(unix)]
#[test]
fn approved_hooks_survive_excluding_a_skill_with_an_executable() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    let scope = ScopeId::global();
    let mut desired = f.hook_desired();
    let package = &mut desired.packages[0];
    let skill = package.tree.join("skills/extra");
    fs::create_dir_all(&skill).unwrap();
    fs::write(
        skill.join("SKILL.md"),
        "---\nname: extra\ndescription: Extra skill\n---\n",
    )
    .unwrap();
    let executable = skill.join("run.sh");
    fs::write(&executable, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();
    let entries = entries_from_dir(&package.tree).unwrap();
    package.checksum = checksum(Domain::Tree, &entries).unwrap();
    package.approvals[0].digest = hook_digest(&entries);
    package.without = vec!["skills/extra".into()];
    desired.packages.extend(f.desired("1.0.0").packages);
    let desired = Desired::new(desired.packages).unwrap();
    f.confirm(&desired);
    let applied = f.sync(&scope, &desired).unwrap();
    assert_eq!(applied.outcomes.len(), 2);
    assert!(
        applied
            .outcomes
            .iter()
            .all(|outcome| outcome.result.is_ok())
    );
    let plugin = f.marketplace(&scope, 1).join("plugins/hook-demo");
    assert!(plugin.join("hooks/hooks.json").is_file());
    assert!(!plugin.join("skills/extra").exists());
}

#[test]
fn pending_enablement_does_not_claim_a_conflicting_user_key() {
    let f = Fixture::new();
    let scope = f.scope();
    let desired = f.desired("1.0.0");
    let package = crate::agents::marker::OwnedPackage::from_desired(
        &scope,
        &desired.packages[0],
        crate::agents::marker::KS_VERSION,
    )
    .unwrap();
    let mut owner = Owner::new(Agent::Claude, &scope);
    owner.pending = Some(Pending {
        claude_settings: Vec::new(),
        generation: 1,
        external: files::target(&f.env, &scope, 1, &[package]).unwrap(),
    });
    let marker = state::owner_path(&f.env.state_dir, Agent::Claude, &scope);
    fs::create_dir_all(marker.parent().unwrap()).unwrap();
    owner.write(&marker).unwrap();
    let file = scope.root().unwrap().join(".claude/settings.local.json");
    let text = format!(
        r#"{{"enabledPlugins":{{"{}":false}}}}"#,
        scope.plugin_key("demo").unwrap()
    );
    fs::write(&file, &text).unwrap();
    assert!(matches!(
        f.sync(&scope, &desired),
        Err(AdapterError::Foreign { .. })
    ));
    let result = f.sync(&scope, &Desired::new(vec![]).unwrap());
    assert!(result.is_ok() || matches!(result, Err(AdapterError::Foreign { .. })));
    assert_eq!(fs::read_to_string(file).unwrap(), text);
}

#[test]
fn absent_project_settings_and_created_directory_are_removed_on_uninstall() {
    for (existing_dir, unrelated_file) in [(false, false), (true, false), (false, true)] {
        let f = Fixture::new();
        let root = f.scratch.path().join("new-project");
        fs::create_dir(&root).unwrap();
        let scope = ScopeId::project(&root).unwrap();
        let dir = scope.root().unwrap().join(".claude");
        if existing_dir {
            fs::create_dir(&dir).unwrap();
        }
        f.sync(&scope, &f.desired("1.0.0")).unwrap();
        assert!(dir.join("settings.local.json").is_file());
        if unrelated_file {
            fs::write(dir.join("user.txt"), "preserve").unwrap();
        }
        f.sync(&scope, &Desired::new(vec![]).unwrap()).unwrap();
        assert!(!dir.join("settings.local.json").exists());
        assert_eq!(dir.exists(), existing_dir || unrelated_file);
    }
}

#[test]
fn changed_owned_marketplace_and_non_boolean_enablement_are_refused() {
    for (section, value) in [
        (
            "extraKnownMarketplaces",
            serde_json::json!({"source": "changed"}),
        ),
        ("enabledPlugins", serde_json::json!("changed")),
    ] {
        let f = Fixture::new();
        let scope = ScopeId::global();
        f.sync(&scope, &f.desired("1.0.0")).unwrap();
        let path = files::user_settings(&f.env);
        let mut settings: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let key = if section == "enabledPlugins" {
            scope.plugin_key("demo").unwrap()
        } else {
            scope.marketplace_name()
        };
        settings[section][key] = value;
        let text = settings.to_string();
        fs::write(&path, &text).unwrap();
        assert!(matches!(
            f.sync(&scope, &Desired::new(vec![]).unwrap()),
            Err(AdapterError::OwnedValueChanged { .. })
        ));
        assert_eq!(fs::read_to_string(path).unwrap(), text);
    }
}

#[test]
fn uninstall_plan_describes_all_generation_cleanup() {
    let f = Fixture::new();
    let scope = ScopeId::global();
    f.sync(&scope, &f.desired("1.0.0")).unwrap();
    f.sync(&scope, &f.desired("2.0.0")).unwrap();
    let owned = ClaudeAdapter.owned(&f.env, &scope).unwrap();
    let empty = Desired::new(vec![]).unwrap();
    let plan = ClaudeAdapter
        .plan(
            &scope,
            &empty,
            &owned,
            &Detection::classify(Agent::Claude, "2.1.347"),
        )
        .unwrap();
    assert!(
        plan.steps
            .iter()
            .any(|step| step.describe().contains("all marketplace generations"))
    );
}

#[test]
fn inspect_and_apply_find_stray_staging_without_a_marker() {
    let f = Fixture::new();
    let scope = ScopeId::global();
    let dir = state::scope_dir(&f.env.state_dir, Agent::Claude, &scope);
    let stage = dir.join(".marketplace-19.stage");
    fs::create_dir_all(&stage).unwrap();
    let unrelated = dir.join(".marketplace-unowned.stage");
    fs::create_dir(&unrelated).unwrap();
    let empty = Desired::new(vec![]).unwrap();
    assert!(matches!(
        ClaudeAdapter.current(&f.env, &scope, &empty),
        Ok(Current::No(_))
    ));
    assert!(
        ClaudeAdapter
            .inspect(&f.env, &scope)
            .unwrap()
            .drift
            .iter()
            .any(|finding| finding.contains(".marketplace-19.stage"))
    );
    f.sync(&scope, &empty).unwrap();
    assert!(!stage.exists());
    assert!(unrelated.is_dir());
}

#[test]
fn a_first_pending_apply_can_recover_after_the_config_directory_changes() {
    let mut f = Fixture::new();
    let scope = ScopeId::global();
    let desired = f.desired("1.0.0");
    let package = crate::agents::marker::OwnedPackage::from_desired(
        &scope,
        &desired.packages[0],
        crate::agents::marker::KS_VERSION,
    )
    .unwrap();
    let root = f.scratch.path().canonicalize().unwrap();
    f.env.claude_config_dir = Some(root.join("first-config"));
    let path = files::user_settings(&f.env);
    fs::create_dir(path.parent().unwrap()).unwrap();
    fs::write(&path, START_USER).unwrap();
    let target = files::target(&f.env, &scope, 1, &[package]).unwrap();
    let edits = files::prepare(&f.env, &scope, None, &[], &target).unwrap();
    // Block only the rename, after the write-ahead marker has reached disk.
    fs::create_dir_all(f.marketplace(&scope, 1)).unwrap();
    assert!(matches!(
        f.sync(&scope, &desired),
        Err(AdapterError::Conflict { .. })
    ));
    let owner = ClaudeAdapter.owned(&f.env, &scope).unwrap().unwrap();
    assert!(owner.claude_settings.is_none());
    assert_eq!(
        owner.pending.unwrap().claude_settings.as_slice(),
        std::slice::from_ref(&path)
    );
    edits[0].write().unwrap();
    f.env.claude_config_dir = Some(root.join("second-config"));
    f.sync(&scope, &desired).unwrap();
    assert_eq!(fs::read_to_string(path).unwrap(), START_USER);
    assert!(files::user_settings(&f.env).is_file());
}
