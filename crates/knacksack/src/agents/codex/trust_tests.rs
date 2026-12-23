use std::{fs, path::Path, sync::Arc};

use crate::agents::parts::hook_digest;
use serde_json::json;

use crate::{
    agents::{
        Adapter, AdapterError, Agent, AgentEnv, ApprovedTrust, Current, Desired, Detection,
        HookTrust, ScopeId,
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

const FORM_CACHE: &str = "/scratch/cache/demo/1.0.0";

const HOOK_FORMS: &[(&str, &str)] = &[
    (
        r#""${PLUGIN_ROOT}/bin/h.sh" plugin-root-only"#,
        r#""<cache>/bin/h.sh" plugin-root-only"#,
    ),
    (
        r#""${CLAUDE_PLUGIN_ROOT}/bin/h.sh" claude-root-only"#,
        r#""<cache>/bin/h.sh" claude-root-only"#,
    ),
    (
        r#""${CLAUDE_PLUGIN_ROOT:-${PLUGIN_ROOT}}/bin/h.sh" combined"#,
        r#""${CLAUDE_PLUGIN_ROOT:-<cache>}/bin/h.sh" combined"#,
    ),
    (
        r#""${PLUGIN_ROOT:-${CLAUDE_PLUGIN_ROOT}}/bin/h.sh" combined-reversed"#,
        r#""${PLUGIN_ROOT:-<cache>}/bin/h.sh" combined-reversed"#,
    ),
    (
        r#""${PLUGIN_ROOT}/bin/h.sh" twice "${PLUGIN_ROOT}""#,
        r#""<cache>/bin/h.sh" twice "<cache>""#,
    ),
    (
        r#""${CLAUDE_PLUGIN_ROOT}/bin/h.sh" mixed "${PLUGIN_ROOT}""#,
        r#""<cache>/bin/h.sh" mixed "<cache>""#,
    ),
    (
        "'${PLUGIN_ROOT}/bin/h.sh' single-quoted",
        "'<cache>/bin/h.sh' single-quoted",
    ),
    (
        r#""${PLUGIN_ROOT}"/bin/h.sh adjacent"#,
        r#""<cache>"/bin/h.sh adjacent"#,
    ),
    (
        r#""$PLUGIN_ROOT/bin/h.sh" dollar-plugin-root"#,
        r#""$PLUGIN_ROOT/bin/h.sh" dollar-plugin-root"#,
    ),
    (
        r#""$CLAUDE_PLUGIN_ROOT/bin/h.sh" dollar-claude-root"#,
        r#""$CLAUDE_PLUGIN_ROOT/bin/h.sh" dollar-claude-root"#,
    ),
];

#[test]
fn proven_hook_forms_are_supported_at_stage_and_verify() {
    for (source, reported) in HOOK_FORMS {
        assert!(trust::hook_command_supported(source), "{source}");
        assert_eq!(
            trust::expand_command(source, Path::new(FORM_CACHE)).unwrap(),
            reported.replace("<cache>", FORM_CACHE),
            "{source}"
        );
    }
}

#[test]
fn other_unbraced_names_are_left_unchanged() {
    let command = "$HOME/x $OTHER $PLUGIN_ROOT_SUFFIX $CODEX_PLUGIN_ROOT";
    assert!(trust::hook_command_supported(command));
    assert_eq!(
        trust::expand_command(command, Path::new(FORM_CACHE)).unwrap(),
        command
    );
}

#[test]
fn a_closing_brace_in_the_cache_path_cannot_close_a_default_early() {
    let source = "${CLAUDE_PLUGIN_ROOT:-${PLUGIN_ROOT}}/x";
    let cache = Path::new("/scratch/cache/demo}");
    assert!(trust::hook_command_supported(source));
    assert!(trust::expand_command(source, cache).is_err());
    assert_eq!(
        trust::expand_command("${PLUGIN_ROOT}/x", cache).unwrap(),
        "/scratch/cache/demo}/x"
    );
}

#[test]
fn a_dollar_and_open_brace_in_the_cache_path_are_refused() {
    let cache = Path::new("/scratch/cache/${unfinished");
    assert!(trust::expand_command("${PLUGIN_ROOT}/x", cache).is_err());
    assert!(trust::expand_command("${CLAUDE_PLUGIN_ROOT:-${PLUGIN_ROOT}}/x", cache).is_err());
}

#[test]
fn a_root_token_in_the_cache_path_is_not_expanded_again() {
    let cache = Path::new("/scratch/cache/${CLAUDE_PLUGIN_ROOT}");
    assert!(trust::expand_command("${PLUGIN_ROOT}/x", cache).is_err());
    assert!(trust::expand_command("${CLAUDE_PLUGIN_ROOT:-${PLUGIN_ROOT}}/x", cache).is_err());
}

macro_rules! refused_hook_form {
    ($name:ident, $source:literal) => {
        #[test]
        fn $name() {
            assert!(!trust::hook_command_supported($source));
            assert!(trust::expand_command($source, Path::new(FORM_CACHE)).is_err());
        }
    };
    ($name:ident, reported_cache = $reported_cache:expr) => {
        #[test]
        fn $name() {
            let source = "${CLAUDE_PLUGIN_ROOT:-${PLUGIN_ROOT}}/x";
            let case = TrustCase::new(source, false);
            assert!(trust::hook_command_supported(source));
            let expected = trust::expand_command(source, &case.cache).unwrap();
            let reported_cache = ($reported_cache)(case.cache.to_str().unwrap());
            let reported = format!("${{CLAUDE_PLUGIN_ROOT:-{reported_cache}}}/x");
            assert_ne!(expected, reported);
            let mut hook = case.hook.clone();
            hook["command"] = json!(reported);
            let verification = case.verify_with(hook);
            assert!(
                verification
                    .issues
                    .iter()
                    .any(|issue| issue.detail.contains("command differs")),
                "{verification:?}"
            );
        }
    };
}

refused_hook_form!(refuses_plugin_data, "${CLAUDE_PLUGIN_DATA}/x");
refused_hook_form!(
    refuses_plugin_root_other_default,
    "${PLUGIN_ROOT:-/other/path}/x"
);
refused_hook_form!(
    refuses_claude_plugin_root_other_default,
    "${CLAUDE_PLUGIN_ROOT:-/other/path}/x"
);
refused_hook_form!(
    refuses_nested_default,
    "${CLAUDE_PLUGIN_ROOT:-${PLUGIN_ROOT:-x}}/x"
);
refused_hook_form!(
    refuses_unterminated_default,
    "${CLAUDE_PLUGIN_ROOT:-${PLUGIN_ROOT}/x"
);
refused_hook_form!(refuses_home, "${HOME}/x");
refused_hook_form!(refuses_unterminated_token, "${PLUGIN_ROOT/x");
refused_hook_form!(refuses_plus_expansion, "${PLUGIN_ROOT:+x}");
refused_hook_form!(refuses_assign_default, "${PLUGIN_ROOT:=x}");
refused_hook_form!(refuses_unset_only_default, "${PLUGIN_ROOT-x}");
refused_hook_form!(
    refuses_root_followed_by_data,
    "${PLUGIN_ROOT}${CLAUDE_PLUGIN_DATA}"
);
refused_hook_form!(
    refuses_trailing_slash_default,
    reported_cache = |cache: &str| format!("{cache}/")
);
refused_hook_form!(
    refuses_different_case_default,
    reported_cache = str::to_ascii_uppercase
);
refused_hook_form!(
    refuses_hard_coded_cache_default,
    "${CLAUDE_PLUGIN_ROOT:-/scratch/cache/demo/1.0.0}/x"
);
refused_hook_form!(
    refuses_hard_coded_cache_default_with_extra_brace,
    "${CLAUDE_PLUGIN_ROOT:-/scratch/cache/demo/1.0.0}}/x"
);
refused_hook_form!(
    refuses_substituted_default_with_extra_brace,
    "${CLAUDE_PLUGIN_ROOT:-${PLUGIN_ROOT}}}/x"
);
refused_hook_form!(refuses_empty_default, "${CLAUDE_PLUGIN_ROOT:-}");

fn set_hook_forms(package: &mut crate::agents::DesiredPackage, commands: &[&str]) {
    use crate::{
        checksum::Checksum,
        executable::{EntryFiles, executable_parts},
    };

    fs::create_dir_all(package.tree.join("hooks")).unwrap();
    let hooks: Vec<_> = commands
        .iter()
        .map(|command| json!({"type": "command", "command": command}))
        .collect();
    fs::write(
        package.tree.join("hooks/hooks.json"),
        json!({"hooks":{"SessionStart":[{"hooks": hooks}]}}).to_string(),
    )
    .unwrap();
    let entries = entries_from_dir(&package.tree).unwrap();
    package.parts = parts::parse(&package.tree).unwrap();
    package.checksum = checksum(Domain::Tree, &entries).unwrap();
    package.approvals = executable_parts(&entries, &EntryFiles::new(&entries))
        .unwrap()
        .parts
        .into_iter()
        .map(|part| Approval {
            kind: crate::lock::ApprovalKind::Hook,
            id: part.id,
            digest: Checksum::from_digest(part.digest),
            powers: powers_digest(&Default::default()),
        })
        .collect();
}

#[test]
fn sync_restages_the_previous_marker_and_grants_twelve_hooks_without_rewriting_lock() {
    use crate::{
        agents::{env::CommandOutput, state},
        fetch::FetchOptions,
        lock::{Lock, LockedPackage},
        scope::ScopePaths,
        store::{Limits, NamePolicy, Store},
        sync::{
            engine::{Engine, Request},
            session::{Session, Stamp},
        },
    };

    let (_scratch, env, runner, _) = super::tests::fixture();
    let scope = ScopeId::global();
    let mut package = package(&env.home, "demo");
    fs::remove_dir_all(package.tree.join("skills")).unwrap();
    set_hook_forms(
        &mut package,
        &["${CLAUDE_PLUGIN_ROOT:-${PLUGIN_ROOT}}/bin/h.sh"; 12],
    );
    let mut local = LocalTrust::open(&env.state_dir).unwrap();
    for approval in &package.approvals {
        local
            .record(&package.name, &package.source, approval)
            .unwrap();
    }
    let cache_dir = env.home.join("cache");
    let entries = entries_from_dir(&package.tree).unwrap();
    Store::open(&cache_dir)
        .unwrap()
        .add_tree(
            &entries,
            &package.checksum,
            NamePolicy::Host,
            Limits::default(),
        )
        .unwrap();
    let wanted = Desired::new(vec![package.clone()]).unwrap();
    CodexAdapter
        .apply(
            &env,
            &scope,
            &wanted,
            &super::tests::plan(&env, &scope, &wanted),
        )
        .unwrap();
    let mut marker = CodexAdapter.owned(&env, &scope).unwrap().unwrap();
    marker.generator_version = 2;
    marker.packages[0].codex_hook_ids.clear();
    marker
        .write(&state::owner_path(&env.state_dir, Agent::Codex, &scope))
        .unwrap();

    let lock = Lock::new(vec![LockedPackage {
        name: package.name.clone(),
        source: package.source.clone(),
        checksum: package.checksum.clone(),
        version: package.version.clone(),
        via: None,
        commit: None,
        dependencies: Vec::new(),
        without: Vec::new(),
        agents: vec![Agent::Codex],
        approvals: package.approvals.clone(),
        agent_trust: Default::default(),
    }]);
    let manifest = "[dependencies]\ndemo = { path = 'demo', agents = ['codex'] }\n";
    let lock_bytes = lock.write().unwrap();
    let session = Session::new(
        ScopePaths {
            manifest: env.home.join("ks.toml"),
            lock: env.home.join("ks.lock"),
        },
        scope.clone(),
        &env.state_dir,
    );
    fs::write(&session.paths.manifest, manifest).unwrap();
    fs::write(&session.paths.lock, &lock_bytes).unwrap();
    let stamp = session.stamp_path();
    fs::create_dir_all(stamp.parent().unwrap()).unwrap();
    Stamp::new(
        &scope,
        manifest,
        &lock_bytes,
        &lock,
        [(
            package.source.to_string(),
            [(package.checksum.to_string(), package.kind)].into(),
        )]
        .into(),
    )
    .write(&stamp)
    .unwrap();
    assert!(Stamp::matching(&stamp, &session, manifest, &lock_bytes, &lock).is_some());

    let cache = env.codex_dir().join("plugins/cache/ks-global/demo/1.0.0");
    super::generated::build(&package, &cache, None).unwrap();
    let queue = |args: &[&str], status, stdout: String| {
        runner.push(
            "codex",
            args,
            Ok(CommandOutput {
                status,
                stdout,
                stderr: String::new(),
            }),
        );
    };
    queue(&["--version"], 0, "codex-cli 0.170.0".into());
    queue(&["plugin", "list", "--json", "--marketplace=ks-global"], 0,
        json!({"installed":[{"pluginId":"demo@ks-global","name":"demo","marketplaceName":"ks-global","enabled":true,"version":"1.0.0"}]}).to_string());
    let mut hooks: Vec<_> = package.parts.hooks.iter().map(|hook| json!({
        "key": format!("demo@ks-global:{}", hook.id),
        "pluginId": "demo@ks-global", "source": "plugin", "sourcePath": cache.join("hooks/hooks.json"),
        "handlerType": "command", "command": format!("${{CLAUDE_PLUGIN_ROOT:-{}}}/bin/h.sh", cache.display()),
        "trustStatus": "untrusted", "currentHash": format!("sha256:{}/sha256:{}", "1".repeat(64), "2".repeat(64)),
    })).collect();
    for _ in 0..=hooks.len() * 2 {
        queue(
            &["app-server", "--stdio"],
            -1,
            format!("{}\n", json!({"id":2,"result":{"data":[{"hooks":hooks}]}})),
        );
    }
    for hook in &mut hooks {
        hook["trustStatus"] = json!("trusted");
    }
    queue(
        &["app-server", "--stdio"],
        -1,
        format!("{}\n", json!({"id":2,"result":{"data":[{"hooks":hooks}]}})),
    );
    let engine = Engine {
        session: &session,
        env: &env,
        cache_dir: &cache_dir,
        stamp: &stamp,
        fetch: &FetchOptions::default(),
        adapters: &[&CodexAdapter],
    };
    let sync = || {
        engine
            .sync(
                &Request {
                    trust: true,
                    locked: true,
                    ..Default::default()
                },
                || Ok((manifest.into(), Some(lock_bytes.clone()))),
                |_, _, _| panic!("the existing lock covers this sync"),
            )
            .unwrap()
    };
    let report = sync();
    assert!(!report.audited);
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    assert_eq!(report.needed.len(), 12);
    assert!(report.hook_trust_updated);
    let owner = CodexAdapter.owned(&env, &scope).unwrap().unwrap();
    assert_eq!(owner.packages[0].codex_hook_ids.len(), 12);
    assert_eq!(
        owner
            .trusted
            .iter()
            .map(|record| record.keys.len())
            .sum::<usize>(),
        12
    );
    assert_eq!(fs::read_to_string(&session.paths.lock).unwrap(), lock_bytes);
    assert!(sync().audited);
}

#[test]
#[ignore = "requires Codex on KS_CODEX_TEST_PATH and runs it under a scratch home"]
fn codex_scratch_home_reports_proven_hook_forms() {
    let scratch = tempfile::tempdir().unwrap();
    let home = scratch.path().canonicalize().unwrap();
    println!("HOME={}", home.display());
    let mut env = AgentEnv::new(home.clone(), home.join("state"), Arc::new(RealRunner));
    env.codex_home = Some(home.join(".codex"));
    env.path = Some(std::env::var_os("KS_CODEX_TEST_PATH").expect("set KS_CODEX_TEST_PATH"));
    let forms = HOOK_FORMS
        .iter()
        .copied()
        .chain([
            (
                r#""${CLAUDE_PLUGIN_ROOT:-/nonexistent}/bin/h.sh" other-default"#,
                r#""${CLAUDE_PLUGIN_ROOT:-/nonexistent}/bin/h.sh" other-default"#,
            ),
            (
                r#""${CLAUDE_PLUGIN_DATA}/bin/h.sh" data-var"#,
                r#""<data>/bin/h.sh" data-var"#,
            ),
        ])
        .collect::<Vec<_>>();
    let mut package = package(&home, "forms");
    set_hook_forms(
        &mut package,
        &forms.iter().map(|(source, _)| *source).collect::<Vec<_>>(),
    );
    let mut local = LocalTrust::open(&env.state_dir).unwrap();
    for approval in &package.approvals {
        local
            .record(&package.name, &package.source, approval)
            .unwrap();
    }
    let scope = ScopeId::global();
    let detection = CodexAdapter.detect(&env).unwrap();
    let desired = Desired::new(vec![package]).unwrap();
    let plan = CodexAdapter
        .plan(&scope, &desired, &None, &detection)
        .unwrap();
    let applied = CodexAdapter.apply(&env, &scope, &desired, &plan).unwrap();
    assert!(
        applied
            .outcomes
            .iter()
            .all(|outcome| outcome.result.is_ok()),
        "{applied:?}"
    );
    let cache = env.codex_dir().join("plugins/cache/ks-global/forms/1.0.0");
    let data = env.codex_dir().join("plugins/data/forms-ks-global");
    let hooks = rpc::list(&env, &scope).unwrap();
    assert_eq!(hooks.len(), forms.len());
    for (index, (_, command)) in forms.iter().enumerate() {
        let key = format!("forms@ks-global:hooks/hooks.json:session_start:0:{index}");
        let reported = hooks.iter().find(|hook| hook.key == key).unwrap();
        assert_eq!(
            reported.command.as_deref().unwrap(),
            command
                .replace("<cache>", cache.to_str().unwrap())
                .replace("<data>", data.to_str().unwrap()),
            "{key}"
        );
    }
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
        Some(super::generated::build(&package, &root.join("plugins/demo"), None).unwrap());
    super::generated::build(&package, &cache, None).unwrap();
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
        digest: hook_digest(&entries_from_dir(&package.tree).unwrap()),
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
    assert!(
        CodexAdapter
            .owned(&env, &scope)
            .unwrap()
            .unwrap()
            .pending
            .is_none()
    );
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
        digest: hook_digest(&entries_from_dir(&hook.tree).unwrap()),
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
        digest: hook_digest(&entries),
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

struct TrustCase {
    _scratch: tempfile::TempDir,
    env: AgentEnv,
    runner: Arc<FakeRunner>,
    scope: ScopeId,
    package: crate::agents::DesiredPackage,
    cache: std::path::PathBuf,
    config: std::path::PathBuf,
    hook: serde_json::Value,
    initial: &'static str,
    warnings: Vec<crate::agents::AdapterWarning>,
}

impl TrustCase {
    fn new(command: &str, with_failure: bool) -> Self {
        Self::new_for_event("SessionStart", command, with_failure)
    }

    fn new_for_event(event: &str, command: &str, with_failure: bool) -> Self {
        let loader = json!({
            "hooks": {(event): [{"hooks": [{"type":"command","command":command}]}]}
        });
        Self::new_with_loader(command, with_failure, loader)
    }

    fn new_with_loader(command: &str, with_failure: bool, loader: serde_json::Value) -> Self {
        let (scratch, env, runner, _) = super::tests::fixture();
        let scope = ScopeId::global();
        let mut package = package(&env.home, "demo");
        let file = "hooks/hooks.json";
        fs::create_dir_all(package.tree.join("hooks")).unwrap();
        fs::write(package.tree.join(file), loader.to_string()).unwrap();
        package.parts = parts::parse(&package.tree).unwrap();
        let entries = entries_from_dir(&package.tree).unwrap();
        package.checksum = checksum(Domain::Tree, &entries).unwrap();
        let id = &package.parts.hooks[0];
        let executable = crate::executable::executable_parts(
            &entries,
            &crate::executable::EntryFiles::new(&entries),
        )
        .unwrap();
        let definition = executable
            .parts
            .iter()
            .find(|part| part.id == id.id)
            .unwrap();
        let approval = Approval::for_part(definition, &Default::default()).0;
        LocalTrust::open(&env.state_dir)
            .unwrap()
            .record(&package.name, &package.source, &approval)
            .unwrap();
        package.approvals.push(approval);
        let config = env.codex_dir().join("config.toml");
        let initial = "# keep this comment\nmodel = \"test\"\n";
        fs::write(&config, initial).unwrap();
        let mut requested = vec![package.clone()];
        if with_failure {
            requested.push(super::tests::package(&env.home, "unavailable"));
        }
        let desired = Desired::new(requested).unwrap();
        let applied = CodexAdapter
            .apply(
                &env,
                &scope,
                &desired,
                &super::tests::plan(&env, &scope, &desired),
            )
            .unwrap();
        assert_eq!(
            applied
                .outcomes
                .iter()
                .any(|outcome| outcome.result.is_err()),
            with_failure,
            "{applied:?}"
        );
        let cache = env.codex_dir().join("plugins/cache/ks-global/demo/1.0.0");
        super::generated::build(&package, &cache, None).unwrap();
        let hook = json!({
            "key":format!("demo@ks-global:{}", id.id),
            "pluginId":"demo@ks-global","source":"plugin","sourcePath":cache.join(file),
            "handlerType":"command","command":command,"trustStatus":"untrusted",
            "currentHash":format!("sha256:{}/sha256:{}", "1".repeat(64), "2".repeat(64))
        });
        Self {
            _scratch: scratch,
            env,
            runner,
            scope,
            package,
            cache,
            config,
            hook,
            initial,
            warnings: applied.warnings,
        }
    }

    fn queue(&self, hook: serde_json::Value) {
        let response = json!({"id":2,"result":{"data":[{"hooks":[hook]}]}});
        self.runner.push(
            "codex",
            &["app-server", "--stdio"],
            Ok(crate::agents::env::CommandOutput {
                status: -1,
                stdout: format!("{response}\n"),
                stderr: String::new(),
            }),
        );
    }

    fn verify_with(&self, hook: serde_json::Value) -> crate::agents::Verification {
        self.runner.push(
            "codex",
            &["plugin", "list", "--json", "--marketplace=ks-global"],
            Ok(crate::agents::env::CommandOutput {
                status: 0,
                stdout: json!({"installed":[{"pluginId":"demo@ks-global","name":"demo","marketplaceName":"ks-global","enabled":true,"version":"1.0.0"}]}).to_string(),
                stderr: String::new(),
            }),
        );
        self.queue(hook);
        self.runner.push(
            "codex",
            &["app-server", "--stdio"],
            Ok(crate::agents::env::CommandOutput {
                status: -1,
                stdout: format!(
                    "{}\n",
                    json!({"id":2,"result":{"data":[{"skills":[{
                        "pluginId":"demo@ks-global","path":self.cache.join("skills/skill/SKILL.md")
                    }]}]}})
                ),
                stderr: String::new(),
            }),
        );
        CodexAdapter
            .verify(
                &self.env,
                &self.scope,
                &CodexAdapter.owned(&self.env, &self.scope).unwrap(),
            )
            .unwrap()
    }

    fn approved(&self, confirm: bool) -> ApprovedTrust {
        let approval = ApprovedTrust::new(
            &self.scope,
            &self.package,
            crate::agents::TrustItem {
                plugin_key: "demo@ks-global".into(),
                hook: self.package.parts.hooks[0].clone(),
                command: "true".into(),
                store_checksum: self.package.checksum.clone(),
                needs_reprompt: false,
            },
        )
        .unwrap();
        if confirm {
            LocalTrust::open(&self.env.state_dir)
                .unwrap()
                .confirm_hook(&approval)
                .unwrap();
        }
        approval
    }

    fn grant(&self) {
        self.queue(self.hook.clone());
        self.queue(self.hook.clone());
        CodexAdapter
            .grant(&self.env, &self.scope, &[self.approved(true)])
            .unwrap();
    }

    fn refusal(&self, approval: ApprovedTrust, message: &str) {
        let start = fs::read(&self.config).unwrap();
        self.queue(self.hook.clone());
        let error = CodexAdapter
            .grant(&self.env, &self.scope, &[approval])
            .unwrap_err();
        assert!(error.to_string().contains(message), "{error}");
        assert_eq!(fs::read(&self.config).unwrap(), start);
        assert!(
            CodexAdapter
                .owned(&self.env, &self.scope)
                .unwrap()
                .unwrap()
                .pending
                .is_none()
        );
    }

    fn apply(&self, packages: Vec<crate::agents::DesiredPackage>) {
        let desired = Desired::new(packages).unwrap();
        CodexAdapter
            .apply(
                &self.env,
                &self.scope,
                &desired,
                &super::tests::plan(&self.env, &self.scope, &desired),
            )
            .unwrap();
    }
}

#[test]
fn skipping_a_hook_cannot_authorize_a_newly_eligible_agent() {
    use crate::{
        agents::{claude::ClaudeAdapter, env::CommandOutput},
        fetch::FetchOptions,
        lock::Lock,
        output::theme::Theme,
        resolve::{lockgen::catalog_for, registry::NoRegistry},
        scope::ScopePaths,
        sync::{
            engine::{Engine, Request},
            session::Session,
            trust::{Answer, Needed, PartKey, Prompter, write_prompt_lines},
        },
    };
    use std::cell::Cell;

    struct Prompt<'a> {
        header: &'a str,
        calls: Cell<usize>,
        skip: bool,
    }
    impl Prompter for Prompt<'_> {
        fn confirm(&self, needed: &[Needed], skippable: &[PartKey]) -> Answer {
            self.calls.set(self.calls.get() + 1);
            let mut prompt = Vec::new();
            write_prompt_lines(&mut prompt, &Theme::plain(80), needed, skippable, false).unwrap();
            assert_eq!(
                String::from_utf8(prompt)
                    .unwrap()
                    .lines()
                    .take(2)
                    .collect::<Vec<_>>(),
                ["Source", self.header]
            );
            if self.skip {
                assert_eq!(skippable.len(), 2);
                Answer::Skip(vec![skippable[1].clone()])
            } else {
                assert_eq!(skippable.len(), 1);
                Answer::Accepted
            }
        }
    }

    let (_scratch, env, runner, _) = super::tests::fixture();
    fs::create_dir_all(env.claude_dir()).unwrap();
    let mut plugin = package(&env.home, "demo");
    plugin.version = None;
    fs::remove_dir_all(plugin.tree.join("skills")).unwrap();
    let hook_file = "hooks/hooks.json";
    fs::create_dir_all(plugin.tree.join("hooks")).unwrap();
    fs::write(
        plugin.tree.join(hook_file),
        r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"true"}]}]}}"#,
    )
    .unwrap();
    fs::create_dir_all(plugin.tree.join(".claude-plugin")).unwrap();
    fs::write(
        plugin.tree.join(".claude-plugin/plugin.json"),
        r#"{"name":"demo","hooks":"./other.json"}"#,
    )
    .unwrap();
    fs::write(
        plugin.tree.join("other.json"),
        r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"true"}]}]}}"#,
    )
    .unwrap();
    fs::write(
        plugin.tree.join("ks.toml"),
        "[package]\nname='demo'\nversion='1.0.0'\n",
    )
    .unwrap();
    plugin.checksum = checksum(Domain::Tree, &entries_from_dir(&plugin.tree).unwrap()).unwrap();

    let session = Session::new(
        ScopePaths {
            manifest: env.home.join("ks.toml"),
            lock: env.home.join("ks.lock"),
        },
        ScopeId::global(),
        &env.state_dir,
    );
    let initial = "[dependencies]\ndemo={path='demo',agents=['claude','codex']}\n";
    let lock_before = Lock::new(Vec::new()).write().unwrap();
    fs::write(&session.paths.manifest, initial).unwrap();
    fs::write(&session.paths.lock, &lock_before).unwrap();
    let cache = env.home.join("cache");
    let fetch = FetchOptions::default();
    let engine = Engine {
        session: &session,
        env: &env,
        adapters: &[&ClaudeAdapter, &CodexAdapter],
        cache_dir: &cache,
        stamp: &session.stamp_path(),
        fetch: &fetch,
    };
    let reply = |program: &str, args: &[&str], stdout: &str| {
        runner.push(
            program,
            args,
            Ok(CommandOutput {
                status: 0,
                stdout: stdout.into(),
                stderr: String::new(),
            }),
        );
    };
    for _ in 0..3 {
        reply("claude", &["--version"], "2.1.347");
        reply("codex", &["--version"], "codex-cli 0.170.0");
    }
    reply("claude", &["plugin", "list", "--json"], "[]");
    let run = |prompt: &Prompt| {
        engine.sync(
            &Request {
                prompter: Some(prompt),
                ..Default::default()
            },
            || {
                Ok((
                    fs::read_to_string(&session.paths.manifest).unwrap(),
                    Some(fs::read_to_string(&session.paths.lock).unwrap()),
                ))
            },
            |manifest, cache, old| {
                catalog_for(
                    manifest,
                    cache,
                    fetch.git.clone(),
                    &env.home,
                    Box::new(NoRegistry),
                    old,
                )
            },
        )
    };
    let first = Prompt {
        header: "demo (untagged)   new source",
        calls: Cell::new(0),
        skip: true,
    };
    let Err(error) = run(&first) else {
        panic!("the newly eligible agent needs a review");
    };
    assert_eq!(first.calls.get(), 1);
    assert_eq!(
        error.headline,
        "the exclusions exposed an executable part that was not reviewed"
    );
    assert_eq!(
        error.causes,
        ["an executable part in \"demo\" was not reviewed for Codex"]
    );
    assert_eq!(
        error.help,
        [
            "edit `without` in ks.toml and rerun the command to review the remaining parts",
            "the skip changed which agents the package installs for. Run the command again to review those agents",
        ]
    );
    assert_eq!(
        fs::read_to_string(&session.paths.manifest).unwrap(),
        initial
    );
    assert_eq!(
        fs::read_to_string(&session.paths.lock).unwrap(),
        lock_before
    );
    assert!(!env.state_dir.join("trust").exists());
    assert!(
        !session
            .stamp_path()
            .with_file_name("pending-hook-grants.json")
            .exists()
    );
    assert!(!env.codex_dir().join("config.toml").exists());
    assert!(!env.claude_dir().join("settings.json").exists());
    assert!(!env.state_dir.join("agents").exists());
    assert!(runner.calls().iter().all(|call| call.args == ["--version"]));

    // Record the exclusion as the diagnostic instructs, then review both agents.
    fs::write(
        &session.paths.manifest,
        "[dependencies]\ndemo={path='demo',agents=['claude','codex'],without=['hook:stop']}\n",
    )
    .unwrap();
    plugin.without.push("hook:stop".into());
    plugin.parts =
        crate::agents::build::parts_after_without(&plugin.tree, &plugin.without).unwrap();
    let native_cache = env.codex_dir().join("plugins/cache/ks-global/demo/1.0.0");
    fs::create_dir_all(native_cache.parent().unwrap()).unwrap();
    super::generated::build(&plugin, &native_cache, None).unwrap();
    let hook = |status| {
        json!({
            "key":"demo@ks-global:hooks/hooks.json:session_start:0:0",
            "pluginId":"demo@ks-global","source":"plugin","sourcePath":native_cache.join(hook_file),
            "handlerType":"command","command":"true","trustStatus":status,
            "currentHash":format!("sha256:{}/sha256:{}", "1".repeat(64), "2".repeat(64))
        })
    };
    for status in ["untrusted", "untrusted", "untrusted", "trusted"] {
        let response = json!({"id":2,"result":{"data":[{"hooks":[hook(status)]}]}});
        reply(
            "codex",
            &["app-server", "--stdio"],
            &format!("{response}\n"),
        );
    }
    reply(
        "codex",
        &["plugin", "list", "--json", "--marketplace=ks-global"],
        r#"{"installed":[{"pluginId":"demo@ks-global","name":"demo","marketplaceName":"ks-global","enabled":true,"version":"1.0.0"}]}"#,
    );
    let retry = Prompt {
        header: "demo (untagged)   new source",
        calls: Cell::new(0),
        skip: false,
    };
    let report = run(&retry).unwrap();
    assert!(
        report.blocked.is_none() && report.failed.is_empty(),
        "{:?}",
        report.failed
    );
    assert_eq!(retry.calls.get(), 1);
    assert_eq!(report.lock.packages[0].approvals.len(), 1);
    assert!(report.hook_trust_updated);
    assert!(ClaudeAdapter.owned(&env, &session.scope).unwrap().is_some());
    assert!(CodexAdapter.owned(&env, &session.scope).unwrap().is_some());
}

#[test]
fn sync_resumes_failed_and_interrupted_grants_without_retrusting_a_revocation() {
    use crate::{
        agents::{
            Agent,
            env::{CommandOutput, RunError},
            marker::Pending,
            state::owner_path,
        },
        fetch::FetchOptions,
        lock::{Lock, LockedPackage},
        scope::ScopePaths,
        sync::{
            engine::{Engine, Request},
            session::Session,
            trust::{Answer, Case, Needed, Prompter},
        },
    };
    use std::{cell::Cell, collections::BTreeMap};

    struct CountPrompt(Cell<usize>);
    impl Prompter for CountPrompt {
        fn confirm(&self, needed: &[Needed], _: &[crate::sync::trust::PartKey]) -> Answer {
            assert_eq!(needed.len(), 1);
            assert!(needed[0].description().contains(Case::Codex.description()));
            self.0.set(self.0.get() + 1);
            Answer::Accepted
        }
    }
    struct Decline;
    impl Prompter for Decline {
        fn confirm(&self, _: &[Needed], _: &[crate::sync::trust::PartKey]) -> Answer {
            Answer::Declined
        }
    }
    let case = TrustCase::new("true", false);
    let session = Session::new(
        ScopePaths {
            manifest: case.env.home.join("ks.toml"),
            lock: case.env.home.join("ks.lock"),
        },
        case.scope.clone(),
        &case.env.state_dir,
    );
    let lock = Lock::new(vec![LockedPackage {
        name: case.package.name.clone(),
        source: case.package.source.clone(),
        version: case.package.version.clone(),
        via: None,
        commit: None,
        checksum: case.package.checksum.clone(),
        dependencies: Vec::new(),
        without: Vec::new(),
        agents: vec![Agent::Codex],
        approvals: case.package.approvals.clone(),
        agent_trust: BTreeMap::new(),
    }])
    .write()
    .unwrap();
    let prompt = CountPrompt(Cell::new(0));
    let cache = case.env.home.join("cache");
    let engine = Engine {
        session: &session,
        env: &case.env,
        adapters: &[&CodexAdapter],
        cache_dir: &cache,
        stamp: &session.stamp_path(),
        fetch: &FetchOptions::default(),
    };
    let excluded = Cell::new(false);
    let run_with = |dry_run, prompter: &dyn Prompter| {
        engine
            .sync(
                &Request {
                    locked: true,
                    dry_run,
                    prompter: Some(prompter),
                    ..Request::default()
                },
                || {
                    if excluded.get() {
                        let mut lock = Lock::parse(&lock).unwrap();
                        lock.packages[0].without.push("hooks".into());
                        return Ok(("[dependencies]\ndemo={path='demo',agents=['codex'],without=['hooks']}\n".into(), Some(lock.write().unwrap())));
                    }
                    Ok((
                        "[dependencies]\ndemo={path='demo',agents=['codex']}\n".into(),
                        Some(lock.clone()),
                    ))
                },
                |_, _, _| panic!("this matching lock needs no catalog"),
            )
            .unwrap()
    };
    let run = || run_with(false, &prompt);
    let queue_cli = || {
        case.runner.push(
            "codex",
            &["--version"],
            Ok(CommandOutput {
                status: 0,
                stdout: "0.170.0".into(),
                stderr: String::new(),
            }),
        );
        case.runner.push(
            "codex",
            &["plugin", "list", "--json", "--marketplace=ks-global"],
            Err(RunError::Io("fixture omits verification".into())),
        );
    };
    let pending = session
        .stamp_path()
        .with_file_name("pending-hook-grants.json");
    queue_cli();
    assert_eq!(run_with(true, &Decline).needed.len(), 1);
    assert!(!pending.exists());
    queue_cli();
    let declined = run_with(false, &Decline);
    assert!(declined.blocked.is_none() && declined.failed.is_empty());
    assert_eq!(declined.warnings.len(), 1);
    assert!(declined.warnings[0].headline.contains("demo"));
    assert!(!pending.exists());

    queue_cli();
    case.queue(case.hook.clone());
    let mut invalid = case.hook.clone();
    invalid["currentHash"] = "invalid".into();
    case.queue(invalid);
    let failed = run();
    assert!(!failed.audited);
    assert!(!failed.failed.is_empty());
    assert_eq!(prompt.0.get(), 1);
    let mut light_package = case.package.clone();
    light_package.parts = Default::default();
    light_package.approvals.clear();
    let light = Desired::new(vec![light_package]).unwrap();
    assert_ne!(
        CodexAdapter
            .current(&case.env, &case.scope, &light)
            .unwrap(),
        Current::Yes
    );
    let evidence = fs::read(&pending).unwrap();

    queue_cli();
    for _ in 0..3 {
        case.queue(case.hook.clone());
    }
    let retried = run();
    assert!(!retried.audited);
    assert!(retried.hook_trust_updated);
    assert!(retried.failed.is_empty(), "{:?}", retried.failed);
    assert_eq!(prompt.0.get(), 1);
    let marker = owner_path(&case.env.state_dir, Agent::Codex, &case.scope);
    let mut owner = CodexAdapter.owned(&case.env, &case.scope).unwrap().unwrap();
    assert_eq!(owner.trusted.len(), 1);
    let calls = case.runner.calls().len();
    assert!(run().audited);
    assert_eq!(case.runner.calls().len(), calls);

    // Simulate a crash after the settings write, before committing the trust marker.
    owner.pending = Some(Pending {
        claude_settings: Vec::new(),
        generation: owner.generation,
        external: owner.external.clone(),
    });
    owner
        .external
        .retain(|entry| entry.path.first().is_none_or(|key| key != "hooks"));
    owner.trusted.clear();
    owner.write(&marker).unwrap();
    fs::write(&pending, &evidence).unwrap();
    queue_cli();
    for _ in 0..3 {
        case.queue(case.hook.clone());
    }
    let recovered = run();
    assert!(recovered.failed.is_empty(), "{:?}", recovered.failed);
    assert_eq!(prompt.0.get(), 1);
    assert_eq!(
        fs::read_to_string(&case.config)
            .unwrap()
            .matches("trusted_content_hash")
            .count(),
        1
    );
    assert!(!pending.exists());

    // The user can finish trusting the hook in Codex rather than letting sync grant it.
    let managed = CodexAdapter.owned(&case.env, &case.scope).unwrap().unwrap();
    let mut unmanaged = managed.clone();
    unmanaged.trusted.clear();
    unmanaged
        .external
        .retain(|entry| entry.path.first().is_none_or(|key| key != "hooks"));
    unmanaged.write(&marker).unwrap();
    fs::write(&pending, &evidence).unwrap();
    queue_cli();
    let mut trusted = case.hook.clone();
    trusted["trustStatus"] = "trusted".into();
    case.queue(trusted);
    let manual = run();
    assert!(!manual.hook_trust_updated);
    assert!(manual.failed.is_empty(), "{:?}", manual.failed);
    assert!(!pending.exists());
    let calls = case.runner.calls().len();
    assert!(run().audited);
    assert_eq!(case.runner.calls().len(), calls);
    managed.write(&marker).unwrap();

    fs::remove_file(session.stamp_path()).unwrap();
    queue_cli();
    let original_settings = fs::read(&case.config).unwrap();
    let mut modified = case.hook.clone();
    modified["trustStatus"] = "modified".into();
    case.queue(modified);
    let refused = run();
    assert!(!refused.hook_trust_updated);
    assert_eq!(fs::read(&case.config).unwrap(), original_settings);
    assert!(
        refused
            .warnings
            .iter()
            .any(|warning| warning.headline.contains("no pending approval"))
    );

    let mut config: toml_edit::DocumentMut =
        fs::read_to_string(&case.config).unwrap().parse().unwrap();
    config.remove("hooks");
    fs::write(&case.config, config.to_string()).unwrap();
    // A crash after the marker commit could leave an evidence file behind.
    fs::write(&pending, &evidence).unwrap();
    queue_cli();
    case.queue(case.hook.clone());
    let refused = run_with(false, &Decline);
    assert!(!refused.audited);
    assert!(refused.blocked.is_none());
    assert!(refused.failed.is_empty(), "{:?}", refused.failed);
    assert!(!pending.exists());
    let calls = case.runner.calls().len();
    assert!(run_with(false, &Decline).audited);
    assert_eq!(case.runner.calls().len(), calls);
    assert!(
        !fs::read_to_string(&case.config)
            .unwrap()
            .contains("trusted_content_hash")
    );
    // A later exclusion invalidates old evidence even when the source checksum is unchanged.
    fs::write(&pending, &evidence).unwrap();
    excluded.set(true);
    queue_cli();
    let excluded_hook = run();
    assert!(
        excluded_hook.failed.is_empty(),
        "{:?}",
        excluded_hook.failed
    );
    assert!(!pending.exists());
    assert!(excluded_hook.needed.is_empty());
    let calls = case.runner.calls().len();
    assert!(run().audited);
    assert_eq!(case.runner.calls().len(), calls);
}

#[test]
fn trust_can_be_granted_to_a_healthy_package_and_uninstalled_after_partial_failure() {
    let case = TrustCase::new("true", true);
    case.grant();
    let owner = CodexAdapter.owned(&case.env, &case.scope).unwrap().unwrap();
    assert_eq!(owner.trusted.len(), 1);
    assert_eq!(owner.trusted[0].store_checksum, case.package.checksum);
    assert!(
        fs::read_to_string(&case.config)
            .unwrap()
            .contains("trusted_content_hash")
    );
    case.apply(vec![]);
    assert_eq!(fs::read_to_string(&case.config).unwrap(), case.initial);
}

#[test]
fn changed_content_revokes_trust_and_refuses_grant_without_fresh_confirmation() {
    let mut case = TrustCase::new("true", false);
    case.grant();
    let stale = case.approved(true);
    fs::write(case.package.tree.join("extra.md"), "changed").unwrap();
    case.package.checksum =
        checksum(Domain::Tree, &entries_from_dir(&case.package.tree).unwrap()).unwrap();
    case.apply(vec![case.package.clone()]);
    assert!(
        !fs::read_to_string(&case.config)
            .unwrap()
            .contains("trusted_hash")
    );
    fs::remove_dir_all(&case.cache).unwrap();
    super::generated::build(&case.package, &case.cache, None).unwrap();
    case.refusal(stale, "needs approval");
    let confirmed = case.approved(true);
    // A checksum-bound record without the fresh, one-use confirmation is insufficient.
    drop(confirmed);
    case.refusal(case.approved(false), "needs local confirmation");
    case.grant();
}

#[test]
fn grant_refuses_a_foreign_marketplace_source() {
    let case = TrustCase::new("true", false);
    let mut doc = fs::read_to_string(&case.config)
        .unwrap()
        .parse::<toml_edit::DocumentMut>()
        .unwrap();
    doc["marketplaces"]["ks-global"]["source"] = toml_edit::value("somewhere-else");
    fs::write(&case.config, doc.to_string()).unwrap();
    case.refusal(case.approved(true), "marketplaces.ks-global");
}

fn add_runtime_bytecode(case: &mut TrustCase) {
    let store = crate::store::Store::open(case.env.home.join("ks-cache")).unwrap();
    store
        .add_tree(
            &entries_from_dir(&case.package.tree).unwrap(),
            &case.package.checksum,
            crate::store::NamePolicy::Host,
            crate::store::Limits::default(),
        )
        .unwrap();
    case.env.store = Some(store);
    let cache = case.cache.join("scripts/__pycache__");
    fs::create_dir_all(&cache).unwrap();
    fs::write(cache.join("sample.pyc"), "runtime").unwrap();
}

#[test]
fn grant_refuses_unshipped_bytecode_in_the_cache() {
    let mut case = TrustCase::new("true", false);
    add_runtime_bytecode(&mut case);
    // A grant that accepts the cache can complete its second observation.
    case.queue(case.hook.clone());
    case.refusal(case.approved(true), "cache differs");
}

#[test]
fn verify_and_inspect_ignore_unshipped_bytecode() {
    let mut case = TrustCase::new("true", false);
    case.grant();
    add_runtime_bytecode(&mut case);
    let mut hook = case.hook.clone();
    hook["trustStatus"] = json!("trusted");
    let verification = case.verify_with(hook.clone());
    assert!(verification.issues.is_empty(), "{:?}", verification.issues);
    assert!(
        verification
            .skipped_bytecode
            .contains(&("demo".into(), "scripts/__pycache__".into()))
    );

    let owner = CodexAdapter.owned(&case.env, &case.scope).unwrap().unwrap();
    let built = super::marketplace(&case.env, &case.scope, owner.generation).join("plugins/demo");
    let built_cache = built.join("scripts/__pycache__");
    fs::create_dir_all(&built_cache).unwrap();
    fs::write(built_cache.join("sample.pyc"), "runtime").unwrap();
    let inspection = CodexAdapter.inspect(&case.env, &case.scope).unwrap();
    assert!(inspection.drift.is_empty(), "{:?}", inspection.drift);
    assert_eq!(inspection.skipped_bytecode, verification.skipped_bytecode);

    fs::write(case.cache.join("scripts/sample.pyc"), "unexpected").unwrap();
    let verification = case.verify_with(hook);
    assert!(
        verification
            .findings
            .iter()
            .any(|detail| detail.contains("cache differs"))
    );
}

#[test]
fn verification_reuses_package_cache_evidence() {
    let mut case = TrustCase::new("true", false);
    let store = crate::store::Store::open(case.env.home.join("ks-cache")).unwrap();
    store
        .add_tree(
            &entries_from_dir(&case.package.tree).unwrap(),
            &case.package.checksum,
            crate::store::NamePolicy::Host,
            crate::store::Limits::default(),
        )
        .unwrap();
    case.env.store = Some(store.clone());
    let owner = CodexAdapter.owned(&case.env, &case.scope).unwrap().unwrap();
    let built = super::marketplace(&case.env, &case.scope, owner.generation).join("plugins/demo");
    let another_cache = case.cache.with_file_name("2.0.0");
    super::generated::build(&case.package, &another_cache, None).unwrap();
    for cache in [&case.cache, &another_cache] {
        fs::create_dir(cache.join("__pycache__")).unwrap();
        fs::write(cache.join("__pycache__/runtime.pyc"), "runtime").unwrap();
    }
    let mut checks = trust::CacheChecks::new(&case.env, &built, &owner.packages[0]);
    assert!(checks.check(&case.cache).unwrap().contains("__pycache__"));
    fs::remove_dir_all(store.tree_path(&case.package.checksum)).unwrap();
    fs::write(case.cache.join("real.txt"), "changed").unwrap();
    assert!(checks.check(&case.cache).unwrap().contains("__pycache__"));
    assert!(
        checks
            .check(&another_cache)
            .unwrap()
            .contains("__pycache__")
    );
    let mut fresh = trust::CacheChecks::new(&case.env, &built, &owner.packages[0]);
    assert!(fresh.check(&case.cache).is_err());
    assert!(fresh.check(&another_cache).is_err());
}

#[test]
fn grant_refuses_a_modified_cache_file() {
    let case = TrustCase::new("true", false);
    fs::write(case.cache.join("skills/skill/SKILL.md"), "changed").unwrap();
    case.refusal(case.approved(true), "cache differs");
}

#[cfg(unix)]
#[test]
fn grant_refuses_a_cache_symlink() {
    let case = TrustCase::new("true", false);
    std::os::unix::fs::symlink(
        case.cache.join("hooks/hooks.json"),
        case.cache.join("linked"),
    )
    .unwrap();
    case.refusal(case.approved(true), "contains a link");
}

#[test]
fn grant_refuses_a_different_command() {
    let mut case = TrustCase::new("true", false);
    case.hook["command"] = json!("false");
    case.refusal(case.approved(true), "command differs");
}

#[test]
fn grant_refuses_malformed_hash_pairs() {
    for hash in [
        "invalid".into(),
        format!("sha256:{}/sha256:{}", "A".repeat(64), "0".repeat(64)),
        format!("sha256:{0}/sha256:{0}/sha256:{0}", "0".repeat(64)),
    ] {
        let mut case = TrustCase::new("true", false);
        case.hook["currentHash"] = json!(hash);
        case.refusal(case.approved(true), "invalid hook hash pair");
    }
}

#[test]
fn grant_refuses_a_foreign_hooks_table() {
    let case = TrustCase::new("true", false);
    let mut doc = fs::read_to_string(&case.config)
        .unwrap()
        .parse::<toml_edit::DocumentMut>()
        .unwrap();
    doc["hooks"]["state"][case.hook["key"].as_str().unwrap()]["trusted_hash"] =
        toml_edit::value("foreign");
    fs::write(&case.config, doc.to_string()).unwrap();
    case.refusal(case.approved(true), "not owned");
}

#[test]
fn grant_refuses_missing_local_confirmation() {
    let case = TrustCase::new("true", false);
    case.refusal(case.approved(false), "needs local confirmation");
}

#[test]
fn grant_refuses_duplicate_items() {
    let case = TrustCase::new("true", false);
    case.queue(case.hook.clone());
    let items = [case.approved(true), case.approved(true)];
    let error = CodexAdapter
        .grant(&case.env, &case.scope, &items)
        .unwrap_err();
    assert!(error.to_string().contains("duplicate identity"));
}

#[test]
fn non_command_hooks_are_skipped_for_pending_and_reported_by_verify() {
    let mut case = TrustCase::new("true", false);
    case.hook["handlerType"] = json!("prompt");
    case.queue(case.hook.clone());
    assert!(
        CodexAdapter
            .pending(&case.env, &case.scope)
            .unwrap()
            .is_empty()
    );
    case.refusal(case.approved(true), "handler");
    case.runner.push("codex",&["plugin","list","--json","--marketplace=ks-global"],Ok(crate::agents::env::CommandOutput {status:0,stdout:json!({"installed":[{"pluginId":"demo@ks-global","name":"demo","marketplaceName":"ks-global","enabled":true,"version":"1.0.0"}]}).to_string(),stderr:String::new()}));
    case.queue(case.hook.clone());
    case.runner.push(
        "codex",
        &["app-server", "--stdio"],
        Ok(crate::agents::env::CommandOutput {
            status: -1,
            stdout: "{\"id\":2,\"result\":{\"data\":[]}}\n".into(),
            stderr: String::new(),
        }),
    );
    let verification = CodexAdapter
        .verify(
            &case.env,
            &case.scope,
            &CodexAdapter.owned(&case.env, &case.scope).unwrap(),
        )
        .unwrap();
    assert!(
        verification
            .findings
            .iter()
            .any(|finding| finding.contains("unsupported handler"))
    );
}

#[test]
fn complex_hook_expansions_are_warned_and_excluded_from_pending() {
    let case = TrustCase::new("${CLAUDE_PLUGIN_DATA}/bin/x", false);
    case.queue(case.hook.clone());
    assert!(
        CodexAdapter
            .pending(&case.env, &case.scope)
            .unwrap()
            .is_empty()
    );
    assert!(case.warnings.iter().any(|warning| {
        matches!(
            warning,
            crate::agents::AdapterWarning::HookCommandUnsupported { .. }
        ) && warning
            .diagnostic()
            .help
            .iter()
            .any(|line| line.contains("${PLUGIN_ROOT}"))
    }));
}

#[test]
fn approval_constructor_uses_manifest_powers_and_rejects_a_changed_store_tree() {
    let mut case = TrustCase::new("true", false);
    let id = case.package.parts.hooks[0].id.clone();
    fs::write(
        case.package.tree.join("ks.toml"),
        format!("[hooks.\"{id}\"]\nenv = [\"TOKEN\"]\n"),
    )
    .unwrap();
    let entries = entries_from_dir(&case.package.tree).unwrap();
    case.package.checksum = checksum(Domain::Tree, &entries).unwrap();
    case.package.approvals[0].digest = hook_digest(&entries);
    let item = crate::agents::TrustItem {
        plugin_key: "demo@ks-global".into(),
        hook: case.package.parts.hooks[0].clone(),
        command: "true".into(),
        store_checksum: case.package.checksum.clone(),
        needs_reprompt: false,
    };
    assert!(ApprovedTrust::new(&case.scope, &case.package, item.clone()).is_err());
    let powers = crate::manifest::Powers {
        env: vec!["TOKEN".into()],
        ..Default::default()
    };
    case.package.approvals[0].powers = powers_digest(&powers);
    assert!(ApprovedTrust::new(&case.scope, &case.package, item.clone()).is_ok());
    fs::write(
        case.package.tree.join("unapproved.txt"),
        "store content changed",
    )
    .unwrap();
    assert!(ApprovedTrust::new(&case.scope, &case.package, item).is_err());
}

#[test]
fn apply_revokes_entries_from_an_interrupted_grant() {
    use crate::agents::env::CommandRunner;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let mut case = TrustCase::new("true", false);
    let approve = case.approved(true);
    let config = case.config.clone();
    let hook = case.hook.clone();
    let reads = AtomicUsize::new(0);
    let runner = case.runner.clone();
    case.env.runner = Arc::new(FakeRunner::with_handler(move |spec| {
        if spec.args == ["app-server", "--stdio"] {
            if reads.fetch_add(1, Ordering::SeqCst) == 1 {
                let original = fs::read_to_string(&config).unwrap();
                fs::write(&config, format!("# concurrent edit\n{original}")).unwrap();
            }
            let response = json!({"id":2,"result":{"data":[{"hooks":[hook]}]}});
            Ok(crate::agents::env::CommandOutput {
                status: -1,
                stdout: format!("{response}\n"),
                stderr: String::new(),
            })
        } else {
            runner.run(spec)
        }
    }));
    let error = CodexAdapter
        .grant(&case.env, &case.scope, &[approve])
        .unwrap_err();
    assert!(error.to_string().contains("changed since it was read"));
    let owned = CodexAdapter.owned(&case.env, &case.scope).unwrap().unwrap();
    let pending = owned.pending.unwrap();
    // Recreate the disk state when interruption happens after the replacement.
    let mut settings = super::settings::Settings::read(case.config.clone()).unwrap();
    for entry in pending
        .external
        .iter()
        .filter(|entry| entry.path[0] == "hooks")
    {
        settings.set(entry).unwrap();
    }
    settings.write().unwrap();
    assert!(
        fs::read_to_string(&case.config)
            .unwrap()
            .contains("trusted_hash")
    );
    case.apply(vec![case.package.clone()]);
    assert_eq!(
        fs::read_to_string(&case.config).unwrap().lines().next(),
        Some("# concurrent edit")
    );
    assert!(
        !fs::read_to_string(&case.config)
            .unwrap()
            .contains("trusted_hash")
    );
    assert!(
        CodexAdapter
            .owned(&case.env, &case.scope)
            .unwrap()
            .unwrap()
            .pending
            .is_none()
    );
}

#[test]
fn verification_treats_unsupported_hook_substitution_as_a_note() {
    let case = TrustCase::new("${CLAUDE_PLUGIN_DATA}/bin/x", false);
    let verification = case.verify_with(case.hook.clone());
    assert!(verification.issues.is_empty(), "{verification:?}");
    assert_eq!(verification.warnings.len(), 1);
    assert_eq!(verification.warnings[0], case.warnings[0]);
}

#[test]
fn observe_ignores_an_unsupported_event_in_a_stale_marker() {
    let case = TrustCase::new_for_event("postToolUse", "true", false);
    let mut owner = CodexAdapter.owned(&case.env, &case.scope).unwrap().unwrap();
    owner.packages[0].codex_hook_ids = vec!["hooks/hooks.json:post_tool_use:0:0".into()];
    let marker = crate::agents::state::scope_dir(&case.env.state_dir, Agent::Codex, &case.scope)
        .join("owner.json");
    owner.write(&marker).unwrap();
    for status in ["untrusted", "trusted"] {
        let mut hook = case.hook.clone();
        hook["trustStatus"] = json!(status);
        case.queue(hook);
        let observed = CodexAdapter.observe(&case.env, &case.scope).unwrap();
        assert!(observed.pending.is_empty());
        assert!(observed.trusted.is_empty());
    }
}

#[test]
fn verification_names_the_update_when_a_newer_agent_reports_an_unsupported_event() {
    let case = TrustCase::new_for_event("postToolUse", "true", false);
    let verification = case.verify_with(case.hook.clone());
    let details: Vec<_> = verification
        .issues
        .into_iter()
        .map(crate::agents::VerifyIssue::into_detail)
        .collect();
    assert_eq!(
        details,
        [(
            "Codex reported a hook event outside the list supported by this build of ks".into(),
            vec!["update ks to use a hook event list tested with your Codex version".into()],
        )]
    );
}

#[test]
fn unsupported_events_do_not_add_a_variable_substitution_note() {
    let case = TrustCase::new_for_event("postToolUse", "${CLAUDE_PLUGIN_DATA}/bin/x", false);
    assert!(
        !case.warnings.iter().any(|warning| matches!(
            warning,
            crate::agents::AdapterWarning::HookCommandUnsupported { .. }
        )),
        "{:?}",
        case.warnings
    );
}

#[test]
fn verification_checks_supported_hook_trust_in_a_mixed_loader() {
    let case = TrustCase::new_with_loader(
        "true",
        false,
        json!({"hooks": {
            "SessionStart": [{"hooks": [{"type":"command","command":"true"}]}],
            "UserPromptExpansion": [{"hooks": [{"type":"command","command":"true"}]}]
        }}),
    );
    let mut hook = case.hook.clone();
    let verification = case.verify_with(hook.clone());
    assert_eq!(verification.issues.len(), 1);
    assert_eq!(
        verification.issues[0].kind,
        crate::agents::VerifyKind::HookUntrusted
    );
    hook["trustStatus"] = json!("trusted");
    let verification = case.verify_with(hook);
    assert!(verification.issues.is_empty(), "{verification:?}");
    assert!(matches!(
        verification.warnings.as_slice(),
        [crate::agents::AdapterWarning::HookEventUnsupported { .. }]
    ));
}

#[test]
fn verification_reports_a_different_command_even_when_trusted() {
    let case = TrustCase::new("true", false);
    let mut hook = case.hook.clone();
    hook["command"] = json!("false");
    hook["trustStatus"] = json!("trusted");
    let verification = case.verify_with(hook);
    assert!(
        verification
            .issues
            .iter()
            .any(|issue| issue.detail.contains("command differs")),
        "{verification:?}"
    );
}

#[test]
fn verify_does_not_expect_a_project_plugin_to_start_an_mcp_server() {
    use crate::agents::{PackageKind, PartId, Parts, marker::OwnedPackage};
    use crate::lock::ApprovalKind;
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let project = home.join("project");
    fs::create_dir(&project).unwrap();
    let requests = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let seen = Arc::clone(&requests);
    let runner = Arc::new(FakeRunner::with_handler(move |spec| {
        let input = String::from_utf8(spec.stdin.clone().unwrap()).unwrap();
        let request: serde_json::Value =
            serde_json::from_str(input.lines().nth(2).unwrap()).unwrap();
        seen.lock()
            .unwrap()
            .push(request["method"].as_str().unwrap().to_owned());
        Ok(crate::agents::env::CommandOutput {
            status: -1,
            stdout: format!("{}\n", json!({"id":2,"result":{"data":[]}})),
            stderr: String::new(),
        })
    }));
    let env = AgentEnv::new(home.clone(), home.join("state"), runner);
    let expected = Parts {
        mcp: vec![PartId {
            kind: ApprovalKind::Mcp,
            source: crate::executable::PartSource::Mcp,
            id: "demo-mcp".into(),
        }],
        ..Parts::default()
    };
    let mut desired = package(&home, "demo");
    desired.kind = PackageKind::Plugin;
    desired.parts = expected.clone();
    let check = |scope: &ScopeId| {
        let owned = OwnedPackage::from_desired(scope, &desired, "0.1.0").unwrap();
        let mut findings = Vec::new();
        super::verify_components(
            &env,
            scope,
            &owned,
            &expected,
            &Default::default(),
            &mut None,
            &mut findings,
        )
        .unwrap();
        findings
    };
    assert!(check(&ScopeId::project(&project).unwrap()).is_empty());
    assert!(requests.lock().unwrap().is_empty());
    let global = check(&ScopeId::global());
    assert_eq!(global.len(), 1, "{global:?}");
    assert_eq!(global[0].kind, super::VerifyKind::PartMissing);
    assert!(global[0].detail.contains("demo-mcp"));
    assert_eq!(*requests.lock().unwrap(), ["mcpServerStatus/list"]);
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn sync_wraps_codex_commands_and_verifies_the_cached_wrapper() {
    use crate::sandbox::generation::{NotProbed, SandboxMode};
    if SandboxMode::select(false, &NotProbed) == SandboxMode::None {
        assert_ne!(std::env::var("KS_REQUIRE_SANDBOX").as_deref(), Ok("1"));
        return;
    }
    use crate::{
        agents::{
            env::{CommandOutput, CommandRunner},
            state::marketplace_dir,
        },
        exec_support::write_executable,
        fetch::FetchOptions,
        lock::{Lock, LockedPackage, approval_manifest},
        scope::ScopePaths,
        store::{Limits, NamePolicy, Store},
        sync::{
            engine::{Engine, Request},
            session::Session,
        },
    };

    let (_scratch, mut env, manager, _) = super::tests::fixture();
    let mut package = package(&env.home, "demo");
    let scope = ScopeId::global();
    let hook_id = "hooks/hooks.json:pre_tool_use:0:0";
    let plain_id = "hooks/hooks.json:pre_tool_use:0:1";
    let hook_source = r#""${PLUGIN_ROOT}/guard" && /bin/echo safe"#;
    fs::create_dir_all(package.tree.join("hooks")).unwrap();
    fs::write(
        package.tree.join("hooks/hooks.json"),
        json!({"hooks":{"PreToolUse":[{"hooks":[
            {"type":"command","command":hook_source},{"type":"command","command":"/bin/echo plain"}
        ]}]}})
        .to_string(),
    )
    .unwrap();
    fs::write(package.tree.join(".mcp.json"), br#"{"mcpServers":{"stdio":{"command":"node","args":["${PLUGIN_ROOT}/serve.js"],"env":{"KEEP":"text"}},"plain":{"command":"node"}}}"#).unwrap();
    fs::write(
        package.tree.join("ks.toml"),
        format!("[hooks.'{hook_id}']\n[mcp.stdio]\nenv=['KEEP']\n"),
    )
    .unwrap();
    let entries = entries_from_dir(&package.tree).unwrap();
    package.checksum = checksum(Domain::Tree, &entries).unwrap();
    let author = approval_manifest(&entries).unwrap();
    let executable = crate::executable::executable_parts(
        &entries,
        &crate::executable::EntryFiles::new(&entries),
    )
    .unwrap();
    let approvals = crate::executable::approval_parts(&executable)
        .map(|part| Approval::for_part(part, &author).0)
        .collect();
    let cache_dir = env.home.join("store");
    let store = Store::open(&cache_dir).unwrap();
    store
        .add_tree(
            &entries,
            &package.checksum,
            NamePolicy::Host,
            Limits::default(),
        )
        .unwrap();

    let state = env.state_dir.clone();
    let cache = env.codex_dir().join("plugins/cache/ks-global/demo/1.0.0");
    let config = env.codex_dir().join("config.toml");
    let agent_cache = cache.clone();
    let hook_file = cache.join("hooks/hooks.json");
    let runner = Arc::new(FakeRunner::with_handler(move |spec| {
        let command = spec.args.iter().map(String::as_str).collect::<Vec<_>>();
        let read_config = || {
            fs::read_to_string(&config)
                .unwrap_or_default()
                .parse::<toml_edit::DocumentMut>()
                .unwrap()
        };
        let installed = json!({"pluginId":"demo@ks-global","name":"demo","marketplaceName":"ks-global","enabled":true,"version":"1.0.0"});
        let mut output = CommandOutput {
            status: 0,
            stdout: String::new(),
            stderr: String::new(),
        };
        match command.as_slice() {
            ["plugin", "list", "--json", "--marketplace=ks-global"] => {
                output.stdout = json!({"installed":[installed]}).to_string();
            }
            ["app-server", "--stdio"] => {
                let input = std::str::from_utf8(spec.stdin.as_deref().unwrap()).unwrap();
                let request: serde_json::Value =
                    serde_json::from_str(input.lines().nth(2).unwrap()).unwrap();
                let result = match request["method"].as_str().unwrap() {
                    "hooks/list" => {
                        let config = read_config();
                        let source: serde_json::Value =
                            serde_json::from_slice(&fs::read(&hook_file).unwrap()).unwrap();
                        let hooks = [hook_id, plain_id].iter().enumerate().map(|(i, id)| {
                            let key = format!("demo@ks-global:{id}");
                            let handler = source["hooks"]["PreToolUse"][0]["hooks"][i]["command"].as_str().unwrap();
                            let command = trust::expand_command(handler, &agent_cache).unwrap();
                            let trusted = config.get("hooks").and_then(|item| item.get("state"))
                                .and_then(|item| item.get(&key)).and_then(|item| item.get("trusted_hash"))
                                .is_some();
                            json!({"key":key,"pluginId":"demo@ks-global","source":"plugin","sourcePath":hook_file,
                                "handlerType":"command","command":command,"trustStatus":if trusted {"trusted"} else {"untrusted"},
                                "currentHash":format!("sha256:{}/sha256:{}", "1".repeat(64), "2".repeat(64))})
                        }).collect::<Vec<_>>();
                        json!({"data":[{"hooks":hooks}]})
                    }
                    "skills/list" => {
                        json!({"data":[{"skills":[{"pluginId":"demo@ks-global","path":agent_cache.join("skills/skill/SKILL.md")}]}]})
                    }
                    "mcpServerStatus/list" => {
                        json!({"data":[{"pluginId":"demo@ks-global","name":request["params"]["serverName"],"tools":{}}]})
                    }
                    method => panic!("unexpected RPC method {method}"),
                };
                output.stdout = format!("{}\n", json!({"id":2,"result":result}));
                output.status = -1;
            }
            ["plugin", "add", "demo@ks-global", "--json"] => {
                output = manager.run(spec)?;
                let config = read_config();
                let root = std::path::Path::new(
                    config["marketplaces"]["ks-global"]["source"]
                        .as_str()
                        .unwrap(),
                );
                if agent_cache.is_dir() {
                    fs::remove_dir_all(&agent_cache).unwrap();
                }
                for entry in entries_from_dir(&root.join("plugins/demo")).unwrap() {
                    let path = agent_cache.join(entry.path);
                    fs::create_dir_all(path.parent().unwrap()).unwrap();
                    fs::write(path, entry.bytes).unwrap();
                }
            }
            _ => return manager.run(spec),
        }
        Ok(output)
    }));
    env.runner = runner.clone();
    let session = Session::new(
        ScopePaths {
            manifest: env.home.join("ks.toml"),
            lock: env.home.join("ks.lock"),
        },
        scope,
        &env.state_dir,
    );
    let manifest = "[dependencies]\ndemo = { path = 'demo', agents = ['codex'] }\n";
    let lock = Lock::new(vec![LockedPackage {
        name: package.name.clone(),
        source: package.source.clone(),
        checksum: package.checksum.clone(),
        version: package.version.clone(),
        via: None,
        commit: None,
        dependencies: Vec::new(),
        without: Vec::new(),
        agents: vec![Agent::Codex],
        approvals,
        agent_trust: Default::default(),
    }])
    .write()
    .unwrap();
    fs::write(&session.paths.manifest, manifest).unwrap();
    fs::write(&session.paths.lock, &lock).unwrap();
    let launcher = env.home.join("launcher");
    write_executable(&launcher, "#!/bin/sh\nexit 0\n");
    let engine = Engine {
        session: &session,
        env: &env,
        adapters: &[&CodexAdapter],
        cache_dir: &cache_dir,
        stamp: &session.stamp_path(),
        fetch: &FetchOptions::default(),
    };
    let run = |off| {
        let result = engine
            .sync(
                &Request {
                    trust: true,
                    locked: true,
                    no_sandbox: off,
                    sandbox_probe: Some(&NotProbed),
                    launcher_exe: Some(&launcher),
                    ..Request::default()
                },
                || Ok((manifest.into(), Some(lock.clone()))),
                |_, _, _| panic!("existing lock must satisfy manifest"),
            )
            .unwrap();
        assert!(
            result.blocked.is_none() && result.failed.is_empty(),
            "{:?}",
            result.failed
        );
        assert_eq!(fs::read_to_string(&session.paths.lock).unwrap(), lock);
        assert_eq!(
            entries_from_dir(&store.tree_path(&package.checksum)).unwrap(),
            entries
        );
        let owner = CodexAdapter.owned(&env, &session.scope).unwrap().unwrap();
        let generated = marketplace_dir(&state, Agent::Codex, &session.scope, owner.generation)
            .join("plugins/demo");
        (result, owner, generated)
    };
    let (_, first, generated) = run(false);
    let hook: serde_json::Value =
        serde_json::from_slice(&fs::read(generated.join("hooks/hooks.json")).unwrap()).unwrap();
    let mcp: serde_json::Value =
        serde_json::from_slice(&fs::read(generated.join(".codex-mcp.json")).unwrap()).unwrap();
    let command = hook["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap();
    println!("Codex hook: {command}");
    println!("Codex MCP: {}", mcp["mcpServers"]["stdio"]);
    let link = env.state_dir.join("bin/ks");
    assert!(command.starts_with(&format!("'{}' exec --powers ", link.display())));
    assert!(command.contains(" --blocking --plugin-dir "));
    assert_eq!(
        mcp["mcpServers"]["stdio"]["command"],
        link.to_str().unwrap()
    );
    assert_eq!(mcp["mcpServers"]["plain"]["command"], "node");
    assert_eq!(
        hook["hooks"]["PreToolUse"][0]["hooks"][1]["command"],
        "/bin/echo plain"
    );
    let verification = CodexAdapter
        .verify(&env, &session.scope, &Some(first.clone()))
        .unwrap();
    assert!(
        verification.findings.is_empty(),
        "{:?}",
        verification.findings
    );
    let count = runner.calls().len();
    assert!(run(false).0.audited);
    assert_eq!(runner.calls().len(), count);
    let changed = env.home.join("changed");
    write_executable(&changed, "#!/bin/sh\nexit 1\n");
    fs::rename(&changed, &launcher).unwrap();
    let (_, second, _) = run(false);
    assert!(second.generation > first.generation);
    let (_, off, generated) = run(true);
    assert!(off.generation > second.generation);
    assert_eq!(
        off.trusted.len(),
        first.trusted.len(),
        "explicit trust should cover the new wrapper"
    );
    assert_eq!(
        serde_json::to_value(&off).unwrap()["packages"][0]["sandbox"],
        "off"
    );
    assert_eq!(
        fs::read(generated.join("hooks/hooks.json")).unwrap(),
        fs::read(package.tree.join("hooks/hooks.json")).unwrap()
    );
    assert!(run(false).1.generation > off.generation);
}
