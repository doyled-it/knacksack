use std::{fs, path::Path, sync::Arc};

use serde_json::json;

use crate::{
    agents::{
        Adapter, AdapterError, Agent, AgentEnv, ApprovedTrust, Desired, Detection, HookTrust,
        ScopeId,
        env::{FakeRunner, RealRunner},
        local_trust::LocalTrust,
        parts,
    },
    checksum::{Domain, checksum, entries_from_dir},
    lock::{Approval, powers_digest},
};

use super::{CodexAdapter, rpc, tests::package, trust};

#[test]
fn rpc_uses_stdin_and_ignores_notifications_until_the_matching_response() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let runner = Arc::new(FakeRunner::with_handler(|spec| {
        assert_eq!(spec.args, ["app-server", "--stdio"]);
        let input = String::from_utf8(spec.stdin.clone().unwrap()).unwrap();
        let requests: Vec<serde_json::Value> = input
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(requests[0]["method"], "initialize");
        assert_eq!(requests[1]["method"], "initialized");
        assert_eq!(requests[2]["method"], "hooks/list");
        let stdout = format!(
            "{}\n{}\n",
            json!({"id":1,"result":{}}),
            json!({"method":"remoteControl/status/changed","params":{}})
        );
        let response = json!({"id":2,"result":{"data":[]}});
        let done = spec.stop_when.as_ref().unwrap();
        assert!(!done(&stdout));
        assert!(done(&format!("{stdout}{response}\n")));
        Ok(crate::agents::env::CommandOutput {
            status: -1,
            stdout: format!("{stdout}{response}\n"),
            stderr: String::new(),
        })
    }));
    let env = AgentEnv::new(home.clone(), home.join("state"), runner);
    assert!(rpc::list(&env, &ScopeId::global()).unwrap().is_empty());
}

#[test]
fn hook_identity_requires_all_five_canonical_parts() {
    let key = "demo@ks-global:hooks/hooks.json:session_start:0:1";
    assert_eq!(
        trust::parse_key(key).unwrap().1.id,
        "hooks/hooks.json:session_start:0:1"
    );
    for invalid in [
        "demo@ks-global:hooks/hooks.json:sessionStart:0:1",
        "demo@ks-global:hooks/hooks.json:session_start:00:1",
        "demo@ks-global:hooks/hooks.json:session_start:0:+1",
        "demo@ks-global:hooks/hooks.json:session_start:0:1:extra",
        "demo@ks-global:../hooks.json:session_start:0:1",
        "demo@ks-global:./hooks/hooks.json:session_start:0:1",
    ] {
        assert!(trust::parse_key(invalid).is_none(), "{invalid}");
    }
}

#[test]
fn cache_only_ignores_matching_regular_migrated_command_skills() {
    use crate::checksum::{Entry, EntryKind};
    let entry = |path: &str, bytes: &[u8]| Entry {
        path: path.into(),
        kind: EntryKind::File,
        bytes: bytes.into(),
    };
    let built = vec![entry(
        "commands/proof-cmd.md",
        b"---\ndescription: Example\n---\ncommand",
    )];
    let generated = entry(
        ".codex-plugin/migrated-command-skills/source-command-proof-cmd/SKILL.md",
        b"migration",
    );
    let mut installed = built.clone();
    installed.push(generated.clone());
    assert!(trust::matches_cache(
        &built,
        &installed,
        &["commands".into()]
    ));
    for added in [
        Entry {
            kind: EntryKind::Symlink,
            ..generated.clone()
        },
        entry(
            ".codex-plugin/migrated-command-skills/source-command-other/SKILL.md",
            b"unexpected",
        ),
        entry(
            ".codex-plugin/migrated-command-skills/source-command-proof-cmd/extra.md",
            b"unexpected",
        ),
    ] {
        installed[1] = added;
        assert!(!trust::matches_cache(
            &built,
            &installed,
            &["commands".into()]
        ));
    }
    installed[1] = generated;
    installed[0].bytes.push(b'!');
    assert!(!trust::matches_cache(
        &built,
        &installed,
        &["commands".into()]
    ));
}

#[test]
fn hook_commands_allow_only_the_proven_plugin_root_substitution() {
    let root = Path::new("/scratch/cache/demo/1.0.0");
    assert_eq!(
        trust::expand_command("${PLUGIN_ROOT}/bin/run ${PLUGIN_ROOT}", root).unwrap(),
        "/scratch/cache/demo/1.0.0/bin/run /scratch/cache/demo/1.0.0"
    );
    assert!(trust::expand_command("${OTHER}/bin/run", root).is_err());
    assert!(trust::expand_command("${CLAUDE_PLUGIN_ROOT:-${PLUGIN_ROOT}}/bin/run", root).is_err());
}

#[test]
fn a_second_hook_hash_different_from_the_first_leaves_config_unwritten() {
    use crate::agents::{
        TrustItem,
        marker::{OwnedPackage, Owner},
        state,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    let scratch = tempfile::tempdir().unwrap();
    let home = scratch.path().canonicalize().unwrap();
    let mut package = package(&home, "demo");
    fs::create_dir_all(package.tree.join("hooks")).unwrap();
    let hook_file = "hooks/hooks.json";
    let id = "hooks/hooks.json:session_start:0:0";
    let command = "printf ready";
    fs::write(
        package.tree.join(hook_file),
        json!({
            "hooks":{"SessionStart":[{"hooks":[{"type":"command","command":command}]}]}
        })
        .to_string(),
    )
    .unwrap();
    package.parts = parts::parse(&package.tree).unwrap();
    package.checksum = checksum(Domain::Tree, &entries_from_dir(&package.tree).unwrap()).unwrap();
    let scope = ScopeId::global();
    let calls = AtomicUsize::new(0);
    let cache = home.join(".codex/plugins/cache/ks-global/demo/1.0.0");
    let source_path = cache.join(hook_file);
    let runner = Arc::new(FakeRunner::with_handler(move |_| {
        let read = calls.fetch_add(1, Ordering::SeqCst);
        let hash = if read == 0 { "1" } else { "2" };
        let response = json!({"id": 2,"result":{"data":[{"hooks":[{
            "key":format!("demo@ks-global:{id}"),
            "pluginId":"demo@ks-global","source":"plugin","sourcePath":source_path,
            "handlerType":"command","command":command,"trustStatus":"untrusted",
            "currentHash":format!("sha256:{}/sha256:{}", hash.repeat(64), "3".repeat(64))
        }]}]}});
        Ok(crate::agents::env::CommandOutput {
            status: -1,
            stdout: format!("{response}\n"),
            stderr: String::new(),
        })
    }));
    let env = AgentEnv::new(home.clone(), home.join("state"), runner.clone());
    let root = super::marketplace(&env, &scope, 1);
    let mut owner = Owner::new(Agent::Codex, &scope);
    owner.generation = 1;
    let mut owned =
        OwnedPackage::from_desired(&scope, &package, env!("CARGO_PKG_VERSION")).unwrap();
    owned.generated_checksum =
        Some(super::generated::build(&package, &root.join("plugins/demo")).unwrap());
    super::generated::build(&package, &cache).unwrap();
    let plugin_key = owned.plugin_key.clone();
    owner.packages = vec![owned];
    let config = env.codex_dir().join("config.toml");
    let mut doc = toml_edit::DocumentMut::new();
    doc["marketplaces"]["ks-global"]["source"] = toml_edit::value(root.to_str().unwrap());
    doc["marketplaces"]["ks-global"]["source_type"] = toml_edit::value("local");
    let initial = doc.to_string();
    fs::write(&config, &initial).unwrap();
    owner
        .write(&state::owner_path(&env.state_dir, Agent::Codex, &scope))
        .unwrap();
    let approval = Approval {
        kind: package.parts.hooks[0].kind,
        id: id.into(),
        digest: knacksack_index::executable::executable_parts_digest(
            &entries_from_dir(&package.tree).unwrap(),
        )
        .unwrap(),
        powers: powers_digest(&Default::default()),
    };
    LocalTrust::open(&env.state_dir)
        .unwrap()
        .record(&package.name, &package.source, &approval)
        .unwrap();
    let item = TrustItem {
        plugin_key,
        hook: package.parts.hooks[0].clone(),
        command: command.into(),
        store_checksum: package.checksum.clone(),
        needs_reprompt: false,
    };
    package.approvals = vec![approval];
    let approved = ApprovedTrust::new(&scope, &package, item).unwrap();
    LocalTrust::open(&env.state_dir)
        .unwrap()
        .confirm_hook(&approved)
        .unwrap();
    let error = CodexAdapter.grant(&env, &scope, &[approved]).unwrap_err();
    assert!(error.to_string().contains("hashes changed"));
    assert_eq!(runner.calls().len(), 2);
    assert_eq!(fs::read_to_string(config).unwrap(), initial);
}

#[test]
#[ignore = "requires Codex 0.170.0 on KS_CODEX_TEST_PATH and runs it under a scratch home"]
fn codex_scratch_home_install_grant_refresh_and_uninstall() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    println!("HOME={}", home.display());
    let mut env = AgentEnv::new(home.clone(), home.join("state"), Arc::new(RealRunner));
    env.codex_home = Some(home.join(".codex"));
    env.path = Some(
        std::env::var_os("KS_CODEX_TEST_PATH")
            .expect("set KS_CODEX_TEST_PATH to a scratch path containing codex"),
    );
    fs::create_dir_all(env.codex_dir()).unwrap();
    assert!(CodexAdapter.detect(&env).unwrap().version.unwrap() >= "0.170.0".parse().unwrap());
    let config = env.codex_dir().join("config.toml");
    let original = "# keep this comment\nmodel = \"test\"\n";
    fs::write(&config, original).unwrap();
    let scope = ScopeId::global();
    let detection = Detection::classify(Agent::Codex, "codex-cli 0.170.0");
    let skill = package(&home, "skill-only");
    let mut hook = package(&home, "with-hooks");
    fs::create_dir_all(hook.tree.join("hooks")).unwrap();
    fs::write(hook.tree.join("hooks/hooks.json"), json!({
        "hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"\"${PLUGIN_ROOT}/bin/proof-hook.sh\""}]}]}
    }).to_string()).unwrap();
    hook.checksum = checksum(Domain::Tree, &entries_from_dir(&hook.tree).unwrap()).unwrap();
    hook.parts = parts::parse(&hook.tree).unwrap();
    let approval = Approval {
        kind: hook.parts.hooks[0].kind,
        id: hook.parts.hooks[0].id.clone(),
        digest: knacksack_index::executable::executable_parts_digest(
            &entries_from_dir(&hook.tree).unwrap(),
        )
        .unwrap(),
        powers: powers_digest(&Default::default()),
    };
    hook.approvals = vec![approval.clone()];
    let apply = |packages: Vec<_>| {
        let desired = Desired::new(packages).unwrap();
        let owned = CodexAdapter.owned(&env, &scope).unwrap();
        let plan = CodexAdapter
            .plan(&scope, &desired, &owned, &detection)
            .unwrap();
        CodexAdapter.apply(&env, &scope, &desired, &plan)
    };
    assert!(matches!(
        apply(vec![skill.clone(), hook.clone()]),
        Err(AdapterError::LocalApprovalRequired { .. })
    ));
    LocalTrust::open(&env.state_dir)
        .unwrap()
        .record(&hook.name, &hook.source, &approval)
        .unwrap();
    let installed = apply(vec![skill.clone(), hook.clone()]).unwrap();
    assert!(
        installed
            .outcomes
            .iter()
            .all(|outcome| outcome.result.is_ok()),
        "{installed:?}"
    );
    let pending = CodexAdapter.pending(&env, &scope).unwrap();
    assert_eq!(pending.len(), 1);
    let approved = ApprovedTrust::new(&scope, &hook, pending[0].clone()).unwrap();
    LocalTrust::open(&env.state_dir)
        .unwrap()
        .confirm_hook(&approved)
        .unwrap();
    CodexAdapter
        .grant(&env, &scope, std::slice::from_ref(&approved))
        .unwrap();
    assert_eq!(rpc::list(&env, &scope).unwrap()[0].trust_status, "trusted");
    assert!(
        CodexAdapter
            .verify(&env, &scope, &CodexAdapter.owned(&env, &scope).unwrap())
            .unwrap()
            .findings
            .is_empty()
    );
    fs::write(
        hook.tree.join("readme.txt"),
        "non-executable content changed",
    )
    .unwrap();
    hook.checksum = checksum(Domain::Tree, &entries_from_dir(&hook.tree).unwrap()).unwrap();
    let refreshed = apply(vec![skill, hook.clone()]).unwrap();
    assert!(
        refreshed
            .outcomes
            .iter()
            .all(|outcome| outcome.result.is_ok()),
        "{refreshed:?}"
    );
    assert!(
        !fs::read_to_string(&config)
            .unwrap()
            .contains("trusted_hash")
    );
    assert!(CodexAdapter.grant(&env, &scope, &[approved]).is_err());
    let pending = CodexAdapter.pending(&env, &scope).unwrap();
    assert_eq!(pending.len(), 1);
    assert!(pending[0].needs_reprompt);
    assert_eq!(pending[0].store_checksum, hook.checksum);
    let approved = ApprovedTrust::new(&scope, &hook, pending[0].clone()).unwrap();
    assert!(matches!(
        CodexAdapter.grant(&env, &scope, std::slice::from_ref(&approved)),
        Err(AdapterError::LocalApprovalRequired { .. })
    ));
    LocalTrust::open(&env.state_dir)
        .unwrap()
        .confirm_hook(&approved)
        .unwrap();
    CodexAdapter.grant(&env, &scope, &[approved]).unwrap();
    assert_eq!(rpc::list(&env, &scope).unwrap()[0].trust_status, "trusted");
    let uninstalled = apply(Vec::new()).unwrap();
    assert!(
        uninstalled
            .outcomes
            .iter()
            .all(|outcome| outcome.result.is_ok()),
        "{uninstalled:?}"
    );
    assert_eq!(fs::read_to_string(config).unwrap(), original);
    assert!(CodexAdapter.owned(&env, &scope).unwrap().is_none());
}

#[test]
fn rpc_reads_skill_paths_and_mcp_status_with_plugin_identity() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let runner = Arc::new(FakeRunner::with_handler(|spec| {
        let input = String::from_utf8(spec.stdin.clone().unwrap()).unwrap();
        let request: serde_json::Value =
            serde_json::from_str(input.lines().nth(2).unwrap()).unwrap();
        let result = match request["method"].as_str().unwrap() {
            "skills/list" => {
                json!({"data":[{"skills":[{"pluginId":"demo@ks-global","path":"/tmp/cache/demo/1.0.0/skills/example/SKILL.md"}]}]})
            }
            "mcpServerStatus/list" => {
                assert_eq!(request["params"]["serverName"], "example");
                json!({"data":[{"pluginId":"demo@ks-global","name":"example","toolsError":"offline"}]})
            }
            unexpected => panic!("unexpected request {unexpected}"),
        };
        let response = json!({"id":2,"result":result});
        Ok(crate::agents::env::CommandOutput {
            status: -1,
            stdout: format!("{response}\n"),
            stderr: String::new(),
        })
    }));
    let env = AgentEnv::new(home.clone(), home.join("state"), runner);
    let scope = ScopeId::global();
    let skills = rpc::skills(&env, &scope).unwrap();
    assert_eq!(skills[0].plugin_id.as_deref(), Some("demo@ks-global"));
    assert!(skills[0].path.ends_with("skills/example/SKILL.md"));
    let servers = rpc::mcp(&env, &scope, "example").unwrap();
    assert_eq!(servers[0].plugin_id.as_deref(), Some("demo@ks-global"));
    assert_eq!(servers[0].name, "example");
    assert!(servers[0].tools_error.is_some());
}

#[test]
fn approval_constructor_checks_lock_digests_and_store_checksum() {
    let scratch = tempfile::tempdir().unwrap();
    let scope = ScopeId::global();
    let mut package = package(scratch.path(), "demo");
    fs::create_dir_all(package.tree.join("hooks")).unwrap();
    fs::write(
        package.tree.join("hooks/hooks.json"),
        r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"true"}]}]}}"#,
    )
    .unwrap();
    package.parts = parts::parse(&package.tree).unwrap();
    let entries = entries_from_dir(&package.tree).unwrap();
    package.checksum = checksum(Domain::Tree, &entries).unwrap();
    let part = package.parts.hooks[0].clone();
    let approval = Approval {
        kind: part.kind,
        id: part.id.clone(),
        digest: knacksack_index::executable::executable_parts_digest(&entries).unwrap(),
        powers: powers_digest(&Default::default()),
    };
    let item = crate::agents::TrustItem {
        plugin_key: scope.plugin_key(&package.name).unwrap(),
        hook: part,
        command: "true".into(),
        store_checksum: package.checksum.clone(),
        needs_reprompt: false,
    };
    package.approvals.push(approval.clone());
    assert!(ApprovedTrust::new(&scope, &package, item.clone()).is_ok());
    for wrong in [
        Approval {
            digest: package.checksum.clone(),
            ..approval.clone()
        },
        Approval {
            powers: package.checksum.clone(),
            ..approval.clone()
        },
        Approval {
            kind: crate::lock::ApprovalKind::Mcp,
            ..approval.clone()
        },
        Approval {
            id: "other".into(),
            ..approval.clone()
        },
    ] {
        package.approvals = vec![wrong];
        assert!(matches!(
            ApprovedTrust::new(&scope, &package, item.clone()),
            Err(AdapterError::Unapproved { .. })
        ));
    }
    package.approvals = vec![approval];
    let mut wrong = item;
    wrong.store_checksum = package.approvals[0].digest.clone();
    assert!(ApprovedTrust::new(&scope, &package, wrong).is_err());
}
