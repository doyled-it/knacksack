use std::{
    fs,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use crate::agents::{
    Adapter, AdapterError, AdapterWarning, Agent, AgentEnv, Current, Desired, DesiredPackage,
    Detection, PackageKind, ScopeId, Step,
    env::{CommandOutput, FakeRunner, RunError},
    parts,
};
use crate::checksum::{Domain, checksum, entries_from_dir};
use crate::source::SourceId;

use super::{CodexAdapter, cli};

fn reply(runner: &FakeRunner, args: &[&str], stdout: &str) {
    runner.push(
        "codex",
        args,
        Ok(CommandOutput {
            stdout: stdout.into(),
            ..success()
        }),
    );
}

fn marketplace_reply(runner: &FakeRunner, listing: &str) {
    reply(
        runner,
        &["plugin", "marketplace", "list", "--json"],
        listing,
    );
}

#[test]
fn inventory_passes_dash_leading_and_help_names_as_values() {
    let (_temp, env, runner, _) = fixture();
    marketplace_reply(
        &runner,
        r#"{"marketplaces":[{"name":"-local"},{"name":"--help"}]}"#,
    );
    for option in ["--marketplace=-local", "--marketplace=--help"] {
        reply(
            &runner,
            &["plugin", "list", "--json", option],
            r#"{"installed":[]}"#,
        );
    }
    assert!(cli::list(&env).is_ok());
    let calls = runner.calls();
    assert_eq!(calls.len(), 3);
    assert_eq!(
        calls[1].args,
        ["plugin", "list", "--json", "--marketplace=-local"]
    );
    assert_eq!(
        calls[2].args,
        ["plugin", "list", "--json", "--marketplace=--help"]
    );
}

#[test]
fn inventory_shares_its_budget_across_marketplace_calls() {
    use std::{
        cell::Cell,
        time::{Duration, Instant},
    };
    let temp = tempfile::tempdir().unwrap();
    let runner = Arc::new(FakeRunner::with_handler(|spec| {
        let args: Vec<_> = spec.args.iter().map(String::as_str).collect();
        let stdout = match args.as_slice() {
            ["plugin", "marketplace", "list", "--json"] => {
                r#"{"marketplaces":[{"name":"market-a"},{"name":"market-b"},{"name":"market-c"},{"name":"market-d"}]}"#
            }
            ["plugin", "list", "--json", ..] => {
                if args.last().unwrap().ends_with("market-c") {
                    assert_eq!(spec.timeout, Duration::from_secs(5));
                    return Err(RunError::TimedOut { secs: 5 });
                }
                r#"{"installed":[]}"#
            }
            _ => panic!("unexpected command {args:?}"),
        };
        Ok(CommandOutput {
            stdout: stdout.into(),
            ..success()
        })
    }));
    let env = AgentEnv::new(
        temp.path().into(),
        temp.path().join("state"),
        runner.clone(),
    );
    let start = Instant::now();
    let ticks = Cell::new(0);
    let Err(error) = cli::list_with_clock(&env, None, || {
        let tick = ticks.get();
        ticks.set(tick + 1);
        start + Duration::from_secs([0, 0, 15, 30, 55][tick])
    }) else {
        panic!("expected timeout");
    };
    assert!(
        error
            .to_string()
            .contains("market-c: command timed out after 5 seconds")
    );
    assert_eq!(runner.calls().len(), 4);
}

#[test]
fn inventory_lists_each_marketplace_with_one_argument() {
    let (_temp, env, runner, _) = fixture();
    marketplace_reply(
        &runner,
        r#"{"marketplaces":[{"name":"first"},{"name":"two words"},{"name":"first"},{"name":"last"}]}"#,
    );
    for name in ["first", "two words", "last"] {
        reply(
            &runner,
            &["plugin", "list", "--json", &format!("--marketplace={name}")],
            &serde_json::json!({"installed":[{
                "pluginId":format!("demo@{name}"),"name":"demo","marketplaceName":name,"enabled":true
            }]}).to_string(),
        );
    }
    let inventory = CodexAdapter.list_native(&env).unwrap();
    assert_eq!(
        inventory
            .plugins
            .iter()
            .map(|row| row.key.as_str())
            .collect::<Vec<_>>(),
        ["demo@first", "demo@two words", "demo@last"]
    );
    let calls = runner.calls();
    assert_eq!(calls[0].args, ["plugin", "marketplace", "list", "--json"]);
    assert_eq!(calls.len(), 4);
    for (call, name) in calls[1..].iter().zip(["first", "two words", "last"]) {
        assert_eq!(
            call.args,
            ["plugin", "list", "--json", &format!("--marketplace={name}")]
        );
        assert_eq!(call.timeout, std::time::Duration::from_secs(30));
    }
}

#[test]
fn inventory_fails_as_a_whole_on_marketplace_timeout_or_invalid_json() {
    for (response, reason) in [
        (
            Err(RunError::TimedOut { secs: 30 }),
            "command timed out after 30 seconds",
        ),
        (
            Ok(CommandOutput {
                stdout: "{".into(),
                ..success()
            }),
            "invalid plugin list JSON",
        ),
    ] {
        let (_temp, env, runner, _) = fixture();
        marketplace_reply(
            &runner,
            r#"{"marketplaces":[{"name":"first"},{"name":"broken"},{"name":"last"}]}"#,
        );
        reply(
            &runner,
            &["plugin", "list", "--json", "--marketplace=first"],
            r#"{"installed":[{"pluginId":"demo@first","name":"demo","marketplaceName":"first","enabled":true}]}"#,
        );
        runner.push(
            "codex",
            &["plugin", "list", "--json", "--marketplace=broken"],
            response,
        );
        let Err(error) = cli::list(&env) else {
            panic!("expected the entire inventory to fail");
        };
        let message = error.to_string();
        assert!(message.contains(reason), "{message}");
        assert_eq!(message.matches("broken").count(), 1, "{message}");
        assert_eq!(runner.calls().len(), 3);
    }
}

#[test]
fn inventory_stops_if_marketplaces_cannot_be_read() {
    let (_temp, env, runner, _) = fixture();
    runner.push(
        "codex",
        &["plugin", "marketplace", "list", "--json"],
        Err(RunError::TimedOut { secs: 30 }),
    );
    let Err(error) = cli::list(&env) else {
        panic!("expected the inventory to fail");
    };
    assert!(error.to_string().contains("plugin marketplace list"));
    assert_eq!(runner.calls().len(), 1);
}

#[test]
fn inventory_rejects_an_empty_marketplace_name() {
    let (_temp, env, runner, _) = fixture();
    marketplace_reply(&runner, r#"{"marketplaces":[{"name":""}]}"#);
    let Err(error) = cli::list(&env) else {
        panic!("expected the inventory to fail");
    };
    assert!(error.to_string().contains("empty marketplace name"));
    assert_eq!(runner.calls().len(), 1);
}

#[test]
#[should_panic(expected = "unscoped plugin list")]
fn fake_runner_rejects_an_unscoped_plugin_list() {
    use crate::agents::env::CommandRunner;

    let (_temp, env, runner, _) = fixture();
    reply(
        &runner,
        &["plugin", "list", "--json"],
        r#"{"installed":[]}"#,
    );
    let _ = runner.run(&cli::spec(&env, ["plugin", "list", "--json"]));
}

#[test]
fn native_inventory_lists_local_marketplace_with_remote_suffix() {
    let (_temp, env, runner, _) = fixture();
    marketplace_reply(
        &runner,
        r#"{"marketplaces":[{"name":"team-remote","marketplaceSource":{"sourceType":"LOCAL"}}]}"#,
    );
    reply(
        &runner,
        &["plugin", "list", "--json", "--marketplace=team-remote"],
        r#"{"installed":[{"pluginId":"demo@team-remote","name":"demo","marketplaceName":"team-remote","enabled":true}]}"#,
    );
    let native = CodexAdapter.list_native(&env).unwrap();
    assert_eq!(native.plugins.len(), 1);
    assert_eq!(native.plugins[0].key, "demo@team-remote");
    assert_eq!(native.remote_catalog_note(), None);
    assert_eq!(runner.calls().len(), 2);
}

#[test]
fn native_inventory_skips_remote_catalogs_without_warnings() {
    let (_temp, env, runner, _) = fixture();
    for (catalogs, expected) in [
        (
            r#"{"marketplaces":[{"name":"folder","marketplaceSource":{"sourceType":"LOCAL"}},{"name":"git","marketplaceSource":{"sourceType":"Git"}}]}"#,
            None,
        ),
        (
            r#"{"marketplaces":[{"name":"folder","marketplaceSource":{"sourceType":"local"}},{"name":"git","marketplaceSource":{"sourceType":"git"}},{"name":"hosted","marketplaceSource":{"sourceType":"api"}}]}"#,
            Some("Codex remote catalog plugins are not checked: hosted."),
        ),
    ] {
        marketplace_reply(&runner, catalogs);
        for option in ["--marketplace=folder", "--marketplace=git"] {
            reply(
                &runner,
                &["plugin", "list", "--json", option],
                r#"{"installed":[]}"#,
            );
        }
        let native = CodexAdapter.list_native(&env).unwrap();
        assert!(native.warnings.is_empty());
        assert_eq!(native.remote_catalog_note().as_deref(), expected);
        assert_eq!(runner.calls().len(), if expected.is_some() { 6 } else { 3 });
    }
}

#[test]
fn verification_skips_listing_without_a_recorded_registration() {
    let (_temp, env, runner, _) = fixture();
    let project = env.home.join("project");
    fs::create_dir(&project).unwrap();
    let scope = ScopeId::project(&project).unwrap();
    let owner = Some(crate::agents::marker::Owner::new(Agent::Codex, &scope));
    CodexAdapter.verify(&env, &scope, &owner).unwrap();
    assert!(runner.calls().is_empty());
}

#[test]
fn command_failure_uses_bounded_redacted_stdout_when_stderr_is_empty() {
    let (_temp, env, runner, _) = fixture();
    let spec = cli::spec(&env, ["plugin", "list", "--json", "--marketplace=native"]);
    runner.push(
        "codex",
        &["plugin", "list", "--json", "--marketplace=native"],
        Ok(CommandOutput {
            status: 7,
            stdout: format!(
                "failed at https://user:secret@example.test/repo?key=hidden\x1b\n{}\nlast line",
                "a".repeat(500)
            ),
            stderr: " \n".into(),
        }),
    );
    let message = cli::run(&env, &spec).unwrap_err().to_string();
    assert!(
        message.contains("failed at https://example.test/repo"),
        "{message}"
    );
    assert!(message.len() < 375, "{message}");
    for hidden in ["secret", "hidden", "\x1b", "\n", "last line"] {
        assert!(!message.contains(hidden), "{message}");
    }
}

pub(super) fn package(base: &Path, name: &str) -> DesiredPackage {
    let tree = base.join(name);
    fs::create_dir_all(tree.join("skills/skill")).unwrap();
    fs::write(
        tree.join("skills/skill/SKILL.md"),
        "---\nname: skill\ndescription: A sample skill.\n---\nSample.\n",
    )
    .unwrap();
    DesiredPackage {
        sandbox: Default::default(),
        name: name.into(),
        version: Some("1.0.0".parse().unwrap()),
        source: SourceId::path(name).unwrap(),
        checksum: checksum(Domain::Tree, &entries_from_dir(&tree).unwrap()).unwrap(),
        parts: parts::parse(&tree).unwrap(),
        tree,
        without: vec![],
        kind: PackageKind::Plugin,
        approvals: vec![],
    }
}

fn success() -> CommandOutput {
    CommandOutput {
        status: 0,
        stdout: String::new(),
        stderr: String::new(),
    }
}

pub(crate) fn fixture() -> (
    tempfile::TempDir,
    AgentEnv,
    Arc<FakeRunner>,
    Arc<AtomicBool>,
) {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let config_dir = home.join(".codex");
    fs::create_dir_all(&config_dir).unwrap();
    let config = config_dir.join("config.toml");
    let interrupt = Arc::new(AtomicBool::new(false));
    let fail = interrupt.clone();
    let runner = Arc::new(FakeRunner::with_handler(move |spec| {
        let mut doc = fs::read_to_string(&config)
            .unwrap_or_default()
            .parse::<toml_edit::DocumentMut>()
            .unwrap();
        let args: Vec<_> = spec.args.iter().map(String::as_str).collect();
        match args.as_slice() {
            ["--version"] => {
                return Ok(CommandOutput {
                    stdout: "0.170.0".into(),
                    ..success()
                });
            }
            ["plugin", "marketplace", "add", path] => {
                if fail.swap(false, Ordering::SeqCst) {
                    return Err(RunError::TimedOut { secs: 30 });
                }
                let manifest: serde_json::Value = serde_json::from_slice(
                    &fs::read(Path::new(path).join(super::MANIFEST)).unwrap(),
                )
                .unwrap();
                let name = manifest["name"].as_str().unwrap();
                doc["marketplaces"][name]["source"] = toml_edit::value(*path);
                doc["marketplaces"][name]["source_type"] = toml_edit::value("local");
            }
            ["plugin", "marketplace", "remove", name] => {
                doc["marketplaces"]
                    .as_table_like_mut()
                    .unwrap()
                    .remove(name);
                if doc["marketplaces"].as_table_like().unwrap().is_empty() {
                    doc.remove("marketplaces");
                }
            }
            ["plugin", "add", key, "--json"] => {
                if key.starts_with("unavailable@") {
                    return Err(RunError::TimedOut { secs: 30 });
                }
                doc["plugins"][key]["enabled"] = toml_edit::value(true);
            }
            ["plugin", "remove", key, "--json"] => {
                if let Some(table) = doc
                    .get_mut("plugins")
                    .and_then(toml_edit::Item::as_table_like_mut)
                {
                    table.remove(key);
                    if table.is_empty() {
                        doc.remove("plugins");
                    }
                }
            }
            unexpected => panic!("unexpected command: {unexpected:?}"),
        }
        fs::write(&config, doc.to_string()).unwrap();
        Ok(success())
    }));
    let env = AgentEnv::new(home.clone(), home.join("state"), runner.clone());
    (temp, env, runner, interrupt)
}

pub(super) fn plan(env: &AgentEnv, scope: &ScopeId, desired: &Desired) -> crate::agents::Plan {
    CodexAdapter
        .plan(
            scope,
            desired,
            &CodexAdapter.owned(env, scope).unwrap(),
            &Detection::classify(Agent::Codex, "codex-cli 0.170.0"),
        )
        .unwrap()
}

#[test]
fn applies_golden_marketplace_and_project_settings_then_skips_a_noop() {
    let (_temp, env, runner, _) = fixture();
    let project = env.home.join("project");
    fs::create_dir_all(project.join(".codex")).unwrap();
    let scope = ScopeId::project(&project).unwrap();
    let key = scope.plugin_key("sample").unwrap();
    let user = env.codex_dir().join("config.toml");
    let project_config = project.join(".codex/config.toml");
    let original = "# preserve this\nmodel = 'model'\n";
    fs::write(&user, original).unwrap();
    fs::write(&project_config, original).unwrap();
    let desired = Desired::new(vec![package(&env.home, "sample")]).unwrap();
    let initial = plan(&env, &scope, &desired);
    assert!(initial.steps.contains(&Step::InstallPlugin {
        plugin: key.clone()
    }));
    assert!(runner.calls().is_empty());
    let applied = CodexAdapter
        .apply(&env, &scope, &desired, &initial)
        .unwrap();
    assert!(applied.outcomes[0].result.is_ok());
    assert_eq!(
        CodexAdapter.inspect(&env, &scope).unwrap().warnings,
        vec![AdapterWarning::ProjectNotTrusted {
            project: scope.root().unwrap().into()
        }]
    );
    assert!(applied.warnings.contains(&AdapterWarning::NeedsRestart));
    assert!(
        applied
            .warnings
            .contains(&AdapterWarning::ProjectNotTrusted {
                project: scope.root().unwrap().to_owned()
            })
    );
    assert_eq!(
        fs::read_to_string(&project_config).unwrap(),
        format!("{original}\n[plugins.\"{key}\"]\nenabled = true\n")
    );
    let owner = CodexAdapter.owned(&env, &scope).unwrap().unwrap();
    let root = crate::agents::state::marketplace_dir(
        &env.state_dir,
        Agent::Codex,
        &scope,
        owner.generation,
    );
    assert_eq!(
        fs::read_to_string(root.join(super::MANIFEST)).unwrap(),
        concat!(
            "{\n  \"name\": \"MARKET\",\n  \"plugins\": [\n    {\n",
            "      \"name\": \"sample\",\n      \"source\": {\n",
            "        \"source\": \"local\",\n        \"path\": \"./plugins/sample\"\n      },\n",
            "      \"policy\": {\n        \"installation\": \"AVAILABLE\",\n",
            "        \"authentication\": \"ON_INSTALL\"\n      },\n",
            "      \"category\": \"Productivity\"\n    }\n  ]\n}\n",
        )
        .replace("MARKET", &scope.marketplace_name())
    );
    assert_eq!(
        fs::read_to_string(root.join("plugins/sample/.codex-plugin/plugin.json")).unwrap(),
        "{\n  \"name\": \"sample\",\n  \"version\": \"1.0.0\",\n  \"skills\": \"./skills/\"\n}\n"
    );
    let call_count = runner.calls().len();
    assert_eq!(
        CodexAdapter.current(&env, &scope, &desired).unwrap(),
        Current::Yes
    );
    let no_op = plan(&env, &scope, &desired);
    assert!(no_op.is_empty());
    assert!(
        !CodexAdapter
            .apply(&env, &scope, &desired, &no_op)
            .unwrap()
            .needs_restart
    );
    assert_eq!(runner.calls().len(), call_count);
    let empty = Desired::new(vec![]).unwrap();
    CodexAdapter
        .apply(&env, &scope, &empty, &plan(&env, &scope, &empty))
        .unwrap();
    assert_eq!(fs::read_to_string(project_config).unwrap(), original);
    assert_eq!(fs::read_to_string(user).unwrap(), original);
}

#[test]
fn resumes_after_marketplace_removal_before_registration() {
    let (_temp, env, runner, interrupt) = fixture();
    let scope = ScopeId::global();
    let desired = Desired::new(vec![package(&env.home, "sample")]).unwrap();
    CodexAdapter
        .apply(&env, &scope, &desired, &plan(&env, &scope, &desired))
        .unwrap();
    let mut updated = desired.clone();
    let tree = &updated.packages[0].tree;
    fs::write(tree.join("extra.md"), "changed").unwrap();
    updated.packages[0].checksum =
        checksum(Domain::Tree, &entries_from_dir(tree).unwrap()).unwrap();
    interrupt.store(true, Ordering::SeqCst);
    assert!(
        CodexAdapter
            .apply(&env, &scope, &updated, &plan(&env, &scope, &updated))
            .is_err()
    );
    assert!(
        CodexAdapter
            .owned(&env, &scope)
            .unwrap()
            .unwrap()
            .pending
            .is_some()
    );
    CodexAdapter
        .apply(&env, &scope, &updated, &plan(&env, &scope, &updated))
        .unwrap();
    assert_eq!(
        CodexAdapter.current(&env, &scope, &updated).unwrap(),
        Current::Yes
    );
    assert_eq!(
        runner
            .calls()
            .iter()
            .filter(|call| call.args == ["plugin", "marketplace", "remove", "ks-global"])
            .count(),
        1
    );
}

#[test]
fn refuses_foreign_plugin_entries_and_malformed_config_before_calling_cli() {
    let (_temp, env, runner, _) = fixture();
    let scope = ScopeId::global();
    let desired = Desired::new(vec![package(&env.home, "sample")]).unwrap();
    let plan = plan(&env, &scope, &desired);
    let file = env.codex_dir().join("config.toml");
    for (text, foreign) in [
        ("[plugins.\"sample@ks-global\"]\nenabled = true\n", true),
        ("broken = [", false),
    ] {
        fs::write(&file, text).unwrap();
        let result = CodexAdapter.apply(&env, &scope, &desired, &plan);
        assert!(if foreign {
            matches!(result, Err(AdapterError::Foreign { .. }))
        } else {
            matches!(result, Err(AdapterError::Unparsable { .. }))
        });
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
        assert!(runner.calls().is_empty());
    }
}

#[test]
fn a_failed_plugin_add_preserves_other_results_and_reuses_a_generation_with_bytecode() {
    let (_temp, mut env, runner, _) = fixture();
    let scope = ScopeId::global();
    let desired = Desired::new(vec![
        package(&env.home, "unavailable"),
        package(&env.home, "working"),
    ])
    .unwrap();
    let store = crate::store::Store::open(env.home.join("ks-cache")).unwrap();
    let package = &desired.packages[0];
    store
        .add_tree(
            &entries_from_dir(&package.tree).unwrap(),
            &package.checksum,
            crate::store::NamePolicy::Host,
            crate::store::Limits::default(),
        )
        .unwrap();
    env.store = Some(store);
    let applied = CodexAdapter
        .apply(&env, &scope, &desired, &plan(&env, &scope, &desired))
        .unwrap();
    assert_eq!(applied.outcomes.len(), 2);
    assert_eq!(applied.outcomes[0].package, "unavailable");
    assert!(applied.outcomes[0].result.is_err());
    assert_eq!(applied.outcomes[1].package, "working");
    assert!(applied.outcomes[1].result.is_ok());
    let owner = CodexAdapter.owned(&env, &scope).unwrap().unwrap();
    assert!(owner.pending.is_none());
    let cache =
        super::marketplace(&env, &scope, owner.generation).join("plugins/unavailable/__pycache__");
    fs::create_dir(&cache).unwrap();
    fs::write(cache.join("sample.pyc"), "runtime").unwrap();
    assert_eq!(
        owner
            .packages
            .iter()
            .map(|package| package.name.as_str())
            .collect::<Vec<_>>(),
        ["working"]
    );
    let calls = runner.calls().len();
    let repeat_plan = plan(&env, &scope, &desired);
    assert!(!repeat_plan.steps.iter().any(|step| matches!(
        step,
        Step::Materialise { .. } | Step::RegisterMarketplace { .. }
    )));
    let repeated = CodexAdapter
        .apply(&env, &scope, &desired, &repeat_plan)
        .unwrap();
    let after = CodexAdapter.owned(&env, &scope).unwrap().unwrap();
    assert_eq!(after.generation, owner.generation);
    assert!(!repeated.needs_restart);
    assert!(!repeated.warnings.contains(&AdapterWarning::NeedsRestart));
    assert!(
        repeated
            .outcomes
            .iter()
            .any(|outcome| outcome.package == "unavailable" && outcome.result.is_err())
    );
    assert!(
        runner.calls()[calls..]
            .iter()
            .all(|call| call.args == ["plugin", "add", "unavailable@ks-global", "--json"])
    );
    let repeated_owner = CodexAdapter.owned(&env, &scope).unwrap().unwrap();
    assert!(repeated_owner.pending.is_none());
    assert_eq!(repeated_owner.generation, owner.generation);
    let generations = fs::read_dir(crate::agents::state::scope_dir(
        &env.state_dir,
        Agent::Codex,
        &scope,
    ))
    .unwrap()
    .filter(|entry| {
        entry
            .as_ref()
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("marketplace-")
    })
    .count();
    assert_eq!(generations, 1);
    let installed = fs::read_to_string(env.codex_dir().join("config.toml")).unwrap();
    assert!(installed.contains("working@ks-global"));
    assert!(!installed.contains("unavailable@ks-global"));
}

#[test]
fn project_refresh_disables_the_user_entry_again_after_reinstall() {
    let (_temp, env, runner, _) = fixture();
    let project = env.home.join("project");
    fs::create_dir_all(&project).unwrap();
    let scope = ScopeId::project(&project).unwrap();
    let key = scope.plugin_key("sample").unwrap();
    let mut desired = Desired::new(vec![package(&env.home, "sample")]).unwrap();
    let user_file = env.codex_dir().join("config.toml");
    let mut user = toml_edit::DocumentMut::new();
    user["projects"][scope.root().unwrap().to_str().unwrap()]["trust_level"] =
        toml_edit::value("trusted");
    fs::write(&user_file, user.to_string()).unwrap();
    let installed = CodexAdapter
        .apply(&env, &scope, &desired, &plan(&env, &scope, &desired))
        .unwrap();
    assert!(
        !installed
            .warnings
            .iter()
            .any(|warning| matches!(warning, AdapterWarning::ProjectNotTrusted { .. }))
    );
    let package = &mut desired.packages[0];
    fs::write(package.tree.join("notes.md"), "updated").unwrap();
    package.checksum = checksum(Domain::Tree, &entries_from_dir(&package.tree).unwrap()).unwrap();
    CodexAdapter
        .apply(&env, &scope, &desired, &plan(&env, &scope, &desired))
        .unwrap();
    let user = fs::read_to_string(&user_file)
        .unwrap()
        .parse::<toml_edit::DocumentMut>()
        .unwrap();
    assert_eq!(user["plugins"][&key]["enabled"].as_bool(), Some(false));
    assert_eq!(
        runner
            .calls()
            .iter()
            .filter(|call| call.args == ["plugin", "add", &key, "--json"])
            .count(),
        2
    );
}

#[test]
fn generated_mcp_uses_plugin_cwd_and_translates_mcp_args() {
    let (_temp, env, _, _) = fixture();
    let mut pkg = package(&env.home, "sample");
    fs::write(pkg.tree.join(".mcp.json"), r#"{"mcpServers":{"demo":{"command":"python3","args":["${CLAUDE_PLUGIN_ROOT}/bin/demo.py"]}}}"#).unwrap();
    pkg.parts = parts::parse(&pkg.tree).unwrap();
    pkg.checksum = checksum(Domain::Tree, &entries_from_dir(&pkg.tree).unwrap()).unwrap();
    let dest = env.home.join("built");
    super::generated::build(&pkg, &dest, None).unwrap();
    assert_eq!(
        fs::read_to_string(dest.join(".codex-mcp.json")).unwrap(),
        "{\n  \"mcpServers\": {\n    \"demo\": {\n      \"command\": \"python3\",\n      \"args\": [\n        \"./bin/demo.py\"\n      ],\n      \"cwd\": \".\"\n    }\n  }\n}\n"
    );
}

#[test]
fn claude_inline_hooks_keep_the_approval_id_in_the_codex_copy() {
    let (_temp, env, _, _) = fixture();
    let mut package = package(&env.home, "sample");
    let manifest = package.tree.join(".claude-plugin/plugin.json");
    fs::create_dir_all(manifest.parent().unwrap()).unwrap();
    fs::write(&manifest, serde_json::json!({
        "name": "sample",
        "hooks": {"hooks": {"SessionStart": [{"hooks": [{"type":"command", "command":"printf hi"}]}]}}
    }).to_string()).unwrap();
    package.parts = parts::parse(&package.tree).unwrap();
    package.checksum = checksum(Domain::Tree, &entries_from_dir(&package.tree).unwrap()).unwrap();
    let dest = env.home.join("built");
    super::generated::build(&package, &dest, None).unwrap();
    let codex: serde_json::Value =
        serde_json::from_slice(&fs::read(dest.join(".codex-plugin/plugin.json")).unwrap()).unwrap();
    assert_eq!(codex["hooks"], "./.claude-plugin/plugin.json");
    let actual = parts::hook_commands(&dest).unwrap();
    assert_eq!(
        actual,
        [(package.parts.hooks[0].clone(), "printf hi".into())]
    );
    let hooks: serde_json::Value =
        serde_json::from_slice(&fs::read(dest.join(".claude-plugin/plugin.json")).unwrap())
            .unwrap();
    assert_eq!(hooks.as_object().unwrap().len(), 1);
    assert!(hooks["hooks"]["SessionStart"].is_array());
}

#[test]
fn hook_file_limit_counts_a_second_loader_with_only_unsupported_events() {
    let (_temp, env, _, _) = fixture();
    let pkg = package(&env.home, "sample");
    let manifest = pkg.tree.join(".claude-plugin/plugin.json");
    fs::create_dir_all(manifest.parent().unwrap()).unwrap();
    fs::write(&manifest, r#"{"name":"sample","hooks":"./other.json"}"#).unwrap();
    fs::create_dir_all(pkg.tree.join("hooks")).unwrap();
    fs::write(
        pkg.tree.join("hooks/hooks.json"),
        r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"true"}]}]}}"#,
    )
    .unwrap();
    fs::write(
        pkg.tree.join("other.json"),
        r#"{"hooks":{"postToolUse":[{"hooks":[{"type":"command","command":"true"}]}]}}"#,
    )
    .unwrap();
    let parts = parts::parse(&pkg.tree).unwrap();
    assert_eq!(parts.for_agent(Agent::Codex).count(), 1);
    assert!(super::has_multiple_hook_files(&parts));
}

#[test]
fn generated_manifest_keeps_a_loader_with_only_unsupported_events() {
    let (_temp, env, _, _) = fixture();
    let mut pkg = package(&env.home, "sample");
    let manifest = pkg.tree.join(".claude-plugin/plugin.json");
    fs::create_dir_all(manifest.parent().unwrap()).unwrap();
    fs::write(&manifest, r#"{"name":"sample","hooks":"./other.json"}"#).unwrap();
    fs::write(
        pkg.tree.join("other.json"),
        r#"{"hooks":{"postToolUse":[{"hooks":[{"type":"command","command":"true"}]}]}}"#,
    )
    .unwrap();
    pkg.parts = parts::parse(&pkg.tree).unwrap();
    assert_eq!(pkg.parts.for_agent(Agent::Codex).count(), 0);
    pkg.checksum = checksum(Domain::Tree, &entries_from_dir(&pkg.tree).unwrap()).unwrap();
    let dest = env.home.join("built");
    super::generated::build(&pkg, &dest, None).unwrap();
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(dest.join(".codex-plugin/plugin.json")).unwrap()).unwrap();
    assert_eq!(manifest["hooks"], "./other.json");
}

#[test]
fn inspection_reports_unrecorded_entries_without_starting_codex() {
    let (_temp, env, runner, _) = fixture();
    let scope = ScopeId::global();
    let desired = Desired::new(vec![package(&env.home, "sample")]).unwrap();
    CodexAdapter
        .apply(&env, &scope, &desired, &plan(&env, &scope, &desired))
        .unwrap();
    let calls = runner.calls().len();
    let path = env.codex_dir().join("config.toml");
    let mut config = fs::read_to_string(&path)
        .unwrap()
        .parse::<toml_edit::DocumentMut>()
        .unwrap();
    config["plugins"]["manually-added@ks-global"]["enabled"] = toml_edit::value(true);
    fs::write(path, config.to_string()).unwrap();
    let inspection = CodexAdapter.inspect(&env, &scope).unwrap();
    assert!(inspection.drift.is_empty());
    assert_eq!(inspection.orphans, ["manually-added@ks-global"]);
    assert_eq!(calls, runner.calls().len());
}

#[cfg(unix)]
#[test]
fn linked_settings_refusal_names_the_file_and_fix() {
    use std::os::unix::fs::symlink;
    let (_temp, env, _, _) = fixture();
    let target = env.home.join("dotfiles.toml");
    fs::write(&target, "# managed by dotfiles\n").unwrap();
    let config = env.codex_dir().join("config.toml");
    symlink(&target, &config).unwrap();
    let error = super::settings::Settings::read(config.clone())
        .err()
        .unwrap();
    let diagnostic = crate::output::diagnostic::Diagnostic::from(error);
    assert!(
        diagnostic
            .help
            .iter()
            .any(|line| line.contains(config.to_str().unwrap()) && line.contains("regular file"))
    );
    assert_eq!(
        fs::read_to_string(target).unwrap(),
        "# managed by dotfiles\n"
    );
    let linked_home = env.home.join("linked-codex");
    symlink(env.codex_dir(), &linked_home).unwrap();
    let error = super::settings::Settings::read(linked_home.join("config.toml"))
        .err()
        .unwrap();
    let diagnostic = crate::output::diagnostic::Diagnostic::from(error);
    assert!(diagnostic.help.iter().any(|line| line.contains(linked_home.to_str().unwrap()) && line.contains("CODEX_HOME")));
}

#[test]
fn plan_warns_once_about_ignored_agents_without_calling_codex() {
    let (_temp, env, runner, _) = fixture();
    let mut package = package(&env.home, "sample");
    fs::create_dir_all(package.tree.join("agents")).unwrap();
    fs::write(package.tree.join("agents/persona.md"), "Agent").unwrap();
    package.parts = parts::parse(&package.tree).unwrap();
    let desired = Desired::new(vec![package]).unwrap();
    let warnings = plan(&env, &ScopeId::global(), &desired).warnings;
    assert_eq!(
        warnings,
        [AdapterWarning::AgentsIgnored {
            package: "sample".into(),
            names: vec!["persona".into()]
        }]
    );
    assert!(runner.calls().is_empty());
}

#[test]
fn interruption_table_recovers_install_before_edit_and_uninstall_after_plugin_removal() {
    for uninstall in [false, true] {
        let (_temp, env, runner, _) = fixture();
        let scope = ScopeId::global();
        let package = package(&env.home, "sample");
        let wanted = Desired::new(vec![package]).unwrap();
        let empty = Desired::new(vec![]).unwrap();
        let desired = if uninstall {
            CodexAdapter
                .apply(&env, &scope, &wanted, &plan(&env, &scope, &wanted))
                .unwrap();
            runner.push(
                "codex",
                &["plugin", "marketplace", "remove", "ks-global"],
                Err(RunError::TimedOut { secs: 30 }),
            );
            &empty
        } else {
            let root =
                crate::agents::state::marketplace_dir(&env.state_dir, Agent::Codex, &scope, 1);
            runner.push(
                "codex",
                &["plugin", "marketplace", "add", root.to_str().unwrap()],
                Err(RunError::TimedOut { secs: 30 }),
            );
            &wanted
        };
        assert!(
            CodexAdapter
                .apply(&env, &scope, desired, &plan(&env, &scope, desired))
                .is_err()
        );
        assert!(
            CodexAdapter
                .owned(&env, &scope)
                .unwrap()
                .unwrap()
                .pending
                .is_some()
        );
        let text = fs::read_to_string(env.codex_dir().join("config.toml")).unwrap_or_default();
        assert!(!text.contains("sample@ks-global"));
        assert_eq!(text.contains("marketplaces"), uninstall);
        CodexAdapter
            .apply(&env, &scope, desired, &plan(&env, &scope, desired))
            .unwrap();
        let owner = CodexAdapter.owned(&env, &scope).unwrap();
        if uninstall {
            assert!(owner.is_none());
        } else {
            assert!(owner.unwrap().pending.is_none());
        }
        assert_eq!(
            CodexAdapter.current(&env, &scope, desired).unwrap(),
            Current::Yes
        );
    }
}

#[test]
fn build_failures_never_remove_uninstalled_plugins_or_report_success() {
    let (_temp, env, runner, _) = fixture();
    let scope = ScopeId::global();
    let broken = package(&env.home, "broken");
    fs::write(
        broken.tree.join("changed.txt"),
        "invalidates the store checksum",
    )
    .unwrap();
    let desired = Desired::new(vec![broken, package(&env.home, "working")]).unwrap();
    for retry in [false, true] {
        let before = runner.calls().len();
        let applied = CodexAdapter
            .apply(&env, &scope, &desired, &plan(&env, &scope, &desired))
            .unwrap();
        assert_eq!(applied.outcomes.len(), 2, "{applied:?}");
        assert_eq!(applied.outcomes[0].package, "broken");
        assert!(applied.outcomes[0].result.is_err());
        assert_eq!(applied.outcomes[1].package, "working");
        assert!(applied.outcomes[1].result.is_ok());
        assert!(
            runner.calls()[before..]
                .iter()
                .all(|spec| !spec.args.iter().any(|arg| arg == "broken@ks-global"))
        );
        if retry {
            assert!(!applied.needs_restart);
            assert!(!applied.warnings.contains(&AdapterWarning::NeedsRestart));
            assert_eq!(runner.calls().len(), before);
        }
    }
}

#[test]
fn records_a_failed_managed_install_in_the_marker() {
    let (_temp, env, _, _) = fixture();
    let scope = ScopeId::global();
    let desired = Desired::new(vec![package(&env.home, "unavailable")]).unwrap();
    let plan = plan(&env, &scope, &desired);
    let applied = CodexAdapter.apply(&env, &scope, &desired, &plan).unwrap();
    assert_eq!(applied.outcomes.len(), 1);
    assert!(applied.outcomes[0].result.is_err());
    let owner = CodexAdapter.owned(&env, &scope).unwrap().unwrap();
    assert!(owner.packages.is_empty());
    assert_eq!(owner.failures[0].package.name, "unavailable");
}

#[test]
fn native_git_source_is_canonical_and_retains_the_install_directory() {
    let (_temp, env, runner, _) = fixture();
    let inventory = CommandOutput {
        stdout: r#"{"installed":[{"pluginId":"unavailable@native","name":"unavailable","marketplaceName":"native","enabled":true,"version":"1.0.0","source":{"source":"local","path":"/cache/plugin"},"marketplaceSource":{"sourceType":"git","source":"git@github.com:owner/native.git"}}]}"#.into(),
        ..success()
    };
    marketplace_reply(&runner, r#"{"marketplaces":[{"name":"native"}]}"#);
    runner.push(
        "codex",
        &["plugin", "list", "--json", "--marketplace=native"],
        Ok(inventory),
    );
    let native = CodexAdapter.list_native(&env).unwrap().plugins.remove(0);
    assert_eq!(native.scope, crate::agents::NativeScope::User);
    assert_eq!(
        CodexAdapter.native_source(&env, &native).unwrap(),
        crate::agents::NativeSource::Git {
            url: "https://github.com/owner/native".into(),
            ref_: None,
            subdir: None,
        }
    );
    assert_eq!(
        native.install_path.as_deref(),
        Some(std::path::Path::new("/cache/plugin"))
    );
}

#[test]
fn malformed_codex_source_metadata_keeps_inventory_usable() {
    use crate::agents::NativeSource;
    let (_temp, env, runner, _) = fixture();
    for marketplace_source in [
        serde_json::json!({"sourceType":"git","source":null}),
        serde_json::json!({"sourceType":"git","source":{"url":"https://example.org/repo"}}),
        serde_json::json!({"sourceType":false,"source":"https://example.org/repo"}),
    ] {
        marketplace_reply(&runner, r#"{"marketplaces":[{"name":"native"}]}"#);
        runner.push(
            "codex",
            &["plugin", "list", "--json", "--marketplace=native"],
            Ok(CommandOutput {
                stdout: serde_json::json!({"installed":[{
                    "pluginId":"sample@native","name":"sample","marketplaceName":"native",
                    "enabled":true,"marketplaceSource":marketplace_source
                }]})
                .to_string(),
                ..success()
            }),
        );
        let listing = CodexAdapter.list_native(&env).unwrap();
        assert_eq!(listing.plugins.len(), 1);
        assert!(matches!(
            CodexAdapter
                .native_source(&env, &listing.plugins[0])
                .unwrap(),
            NativeSource::Unknown { .. }
        ));
    }
}

#[test]
fn codex_native_sources_include_local_marketplaces_and_hide_git_credentials() {
    use crate::agents::NativeSource;
    use serde_json::json;
    let (_temp, env, runner, _) = fixture();
    marketplace_reply(
        &runner,
        r#"{"marketplaces":[{"name":"builtin"},{"name":"private"}]}"#,
    );
    for (name, kind, source) in [
        ("builtin", "local", "/market"),
        ("private", "git", "https://user:secret@example.org/repo"),
    ] {
        reply(&runner, &["plugin", "list", "--json", &format!("--marketplace={name}")], &json!({"installed":[
            {"pluginId":format!("sample@{name}"),"name":"sample","marketplaceName":name,"enabled":true,
             "marketplaceSource":{"sourceType":kind,"source":source}}
        ]}).to_string());
    }
    let native = CodexAdapter.list_native(&env).unwrap();
    assert_eq!(native.plugins.len(), 2);
    assert_eq!(
        CodexAdapter
            .native_source(&env, &native.plugins[0])
            .unwrap(),
        NativeSource::Local {
            path: "/market".into()
        }
    );
    assert_eq!(
        CodexAdapter
            .native_source(&env, &native.plugins[1])
            .unwrap(),
        NativeSource::Unknown {
            why: "the marketplace address contains credentials".into()
        }
    );
}

#[test]
fn inspection_warns_only_for_an_untrusted_project_with_owned_packages() {
    let (_temp, env, runner, _) = fixture();
    let project = env.home.join("project");
    fs::create_dir(&project).unwrap();
    let project = ScopeId::project(&project).unwrap();
    let global = ScopeId::global();
    let desired = Desired::new(vec![package(&env.home, "sample")]).unwrap();
    let marker = crate::agents::state::owner_path(&env.state_dir, Agent::Codex, &project);
    fs::create_dir_all(marker.parent().unwrap()).unwrap();
    let empty = super::super::marker::Owner::new(Agent::Codex, &project);
    empty.write(&marker).unwrap();
    assert!(
        CodexAdapter
            .inspect(&env, &project)
            .unwrap()
            .warnings
            .is_empty()
    );
    for scope in [&global, &project] {
        CodexAdapter
            .apply(&env, scope, &desired, &plan(&env, scope, &desired))
            .unwrap();
    }
    let before = runner.calls().len();
    assert!(
        CodexAdapter
            .inspect(&env, &global)
            .unwrap()
            .warnings
            .is_empty()
    );
    let user = env.codex_dir().join("config.toml");
    let mut config = fs::read_to_string(&user)
        .unwrap()
        .parse::<toml_edit::DocumentMut>()
        .unwrap();
    config["projects"][project.root().unwrap().to_str().unwrap()]["trust_level"] =
        toml_edit::value("trusted");
    fs::write(&user, config.to_string()).unwrap();
    assert!(
        CodexAdapter
            .inspect(&env, &project)
            .unwrap()
            .warnings
            .is_empty()
    );
    assert_eq!(runner.calls().len(), before);
}

#[test]
fn repair_reinstalls_once_and_restores_the_generated_plugin() {
    let (_temp, env, runner, _) = fixture();
    let scope = ScopeId::global();
    let mut desired = Desired::new(vec![package(&env.home, "sample")]).unwrap();
    let repair = |desired: &Desired| {
        let plan = plan(&env, &scope, desired);
        assert!(
            plan.steps
                .iter()
                .any(|step| matches!(step, Step::Materialise { .. }))
        );
        assert!(
            plan.steps
                .iter()
                .any(|step| matches!(step, Step::RegisterMarketplace { .. }))
        );
        assert!(
            plan.steps
                .iter()
                .any(|step| matches!(step, Step::InstallPlugin { .. }))
        );
        CodexAdapter.apply(&env, &scope, desired, &plan).unwrap()
    };
    repair(&desired);
    let active = |generation| super::marketplace(&env, &scope, generation).join("plugins/sample");
    let original = fs::read(active(1).join("skills/skill/SKILL.md")).unwrap();
    fs::remove_dir_all(active(1)).unwrap();
    assert!(!CodexAdapter.inspect(&env, &scope).unwrap().drift.is_empty());
    desired.repair = true;
    for generation in [2, 3] {
        let before = runner.calls().len();
        let applied = repair(&desired);
        assert!(super::marketplace(&env, &scope, 1).is_dir());
        assert!(applied.outcomes[0].result.is_ok());
        let calls = runner.calls();
        assert_eq!(
            calls[before..]
                .iter()
                .filter(|call| call.args == ["plugin", "add", "sample@ks-global", "--json"])
                .count(),
            1
        );
        assert_eq!(
            fs::read(active(generation).join("skills/skill/SKILL.md")).unwrap(),
            original
        );
        assert!(CodexAdapter.inspect(&env, &scope).unwrap().drift.is_empty());

        runner.push("codex", &["plugin", "list", "--json", "--marketplace=ks-global"], Ok(CommandOutput {
            stdout: r#"{"installed":[{"pluginId":"sample@ks-global","name":"sample","marketplaceName":"ks-global","version":"1.0.0","enabled":true}]}"#.into(),
            ..success()
        }));
        for response in [
            serde_json::json!({"id":2,"result":{"data":[]}}),
            serde_json::json!({"id":2,"result":{"data":[{"skills":[{"pluginId":"sample@ks-global","path":active(generation).join("skills/skill/SKILL.md")}]}]}}),
        ] {
            runner.push(
                "codex",
                &["app-server", "--stdio"],
                Ok(CommandOutput {
                    status: -1,
                    stdout: format!("{response}\n"),
                    stderr: String::new(),
                }),
            );
        }
        let owner = CodexAdapter.owned(&env, &scope).unwrap();
        let before_verify = runner.calls().len();
        assert!(
            CodexAdapter
                .verify(&env, &scope, &owner)
                .unwrap()
                .issues
                .is_empty()
        );
        let calls = runner.calls();
        assert_eq!(
            calls[before_verify].args,
            ["plugin", "list", "--json", "--marketplace=ks-global"]
        );
        assert!(
            calls[before_verify + 1..]
                .iter()
                .all(|call| call.args == ["app-server", "--stdio"])
        );
    }
}

#[test]
fn repair_preserves_owned_disabled_plugins() {
    let (_temp, env, runner, _) = fixture();
    let scope = ScopeId::global();
    let mut desired = Desired::new(vec![package(&env.home, "sample")]).unwrap();
    CodexAdapter
        .apply(&env, &scope, &desired, &plan(&env, &scope, &desired))
        .unwrap();
    let file = env.codex_dir().join("config.toml");
    let mut settings: toml_edit::DocumentMut = fs::read_to_string(&file).unwrap().parse().unwrap();
    settings["plugins"]["sample@ks-global"]["enabled"] = toml_edit::value(false);
    fs::write(&file, settings.to_string()).unwrap();
    desired.repair = true;
    let before = runner.calls().len();
    CodexAdapter
        .apply(&env, &scope, &desired, &plan(&env, &scope, &desired))
        .unwrap();
    let settings: toml_edit::DocumentMut = fs::read_to_string(file).unwrap().parse().unwrap();
    assert_eq!(
        settings["plugins"]["sample@ks-global"]["enabled"].as_bool(),
        Some(false)
    );
    assert!(
        !runner.calls()[before..]
            .iter()
            .any(|call| call.args.starts_with(&["plugin".into(), "add".into()]))
    );
}

#[test]
fn native_removal_holds_the_settings_lock_and_rejects_a_stale_scope() {
    use crate::agents::{NativeScope, state::ScopeLock};
    use std::time::Duration;

    let home = tempfile::tempdir().unwrap();
    let state = home.path().join("state");
    let lock = state.join("codex-settings");
    let runner = Arc::new(FakeRunner::with_handler(move |spec| {
        assert!(ScopeLock::wait(&lock, Duration::ZERO).unwrap().is_none());
        match spec.args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
            ["plugin", "marketplace", "list", "--json"] => Ok(CommandOutput {
                stdout: r#"{"marketplaces":[{"name":"native"},{"name":"unrelated"}]}"#.into(),
                ..success()
            }),
            ["plugin", "list", "--json", "--marketplace=native"] => Ok(CommandOutput {
                stdout: r#"{"installed":[{"pluginId":"sample@native","name":"sample","marketplaceName":"native","version":"1.0.0","enabled":true}]}"#.into(),
                ..success()
            }),
            ["plugin", "remove", "sample@native", "--json"] => Ok(success()),
            args => panic!("unexpected command {args:?}"),
        }
    }));
    let env = AgentEnv::new(home.path().into(), state, runner.clone());
    let initial = FakeRunner::new();
    marketplace_reply(&initial, r#"{"marketplaces":[{"name":"native"}]}"#);
    initial.push("codex", &["plugin", "list", "--json", "--marketplace=native"], Ok(CommandOutput {
        stdout: r#"{"installed":[{"pluginId":"sample@native","name":"sample","marketplaceName":"native","version":"1.0.0","enabled":true}]}"#.into(),
        ..success()
    }));
    let listing_env = AgentEnv::new(env.home.clone(), env.state_dir.clone(), Arc::new(initial));
    let mut native = CodexAdapter
        .list_native(&listing_env)
        .unwrap()
        .plugins
        .remove(0);
    native.scope = NativeScope::Project;
    assert!(
        CodexAdapter
            .remove_native(&env, &native)
            .unwrap_err()
            .to_string()
            .contains("no longer")
    );
    native.scope = NativeScope::User;
    CodexAdapter.remove_native(&env, &native).unwrap();
    assert_eq!(runner.calls().len(), 5);
}

#[cfg(unix)]
#[test]
fn linked_project_directory_help_names_project_path_without_user_override() {
    let (_temp, env, runner, _) = fixture();
    let root = env.home.join("project");
    fs::create_dir_all(&root).unwrap();
    let project_codex = root.join(".codex");
    std::os::unix::fs::symlink(env.codex_dir(), &project_codex).unwrap();
    let scope = ScopeId::project(&root).unwrap();
    let desired = Desired::new(vec![package(&env.home, "sample")]).unwrap();
    let error = CodexAdapter
        .apply(&env, &scope, &desired, &plan(&env, &scope, &desired))
        .unwrap_err();
    let help = crate::output::diagnostic::Diagnostic::from(error)
        .help
        .join(" ");
    assert!(
        help.contains(project_codex.to_str().unwrap()) && help.contains("real directory"),
        "{help}"
    );
    assert!(!help.contains("CODEX_HOME"), "{help}");
    assert!(runner.calls().is_empty());
}
