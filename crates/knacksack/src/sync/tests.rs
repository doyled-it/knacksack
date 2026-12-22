use std::{collections::BTreeMap, fs, sync::Arc};

use crate::{
    agents::{
        Adapter, Agent, AgentEnv, Current, Detection, OwnerIdentity, ScopeId,
        claude::ClaudeAdapter, codex::CodexAdapter, env::FakeRunner,
    },
    checksum::{Domain, Entry, EntryKind, checksum},
    fetch::{FetchOptions, fetch_all},
    git::{FetchUrl, Git, GitEnv, testutil::Fixture},
    lock::{DepRef, Lock, LockedPackage},
    manifest,
    resolve::lockgen::{prune, store_path_package},
    scope::ScopePaths,
    source::SourceId,
    store::{Limits, NamePolicy, Store},
};

use super::{
    desired,
    engine::{Engine, Request},
    session::{Session, Stamp},
    transport,
};

fn package(name: &str, source: SourceId) -> LockedPackage {
    LockedPackage {
        name: name.into(),
        version: None,
        source,
        via: None,
        commit: None,
        checksum: checksum(Domain::Tree, &[]).unwrap(),
        dependencies: Vec::new(),
        agents: Vec::new(),
        without: Vec::new(),
        approvals: Vec::new(),
        agent_trust: BTreeMap::new(),
    }
}

fn bare_skill() -> Entry {
    Entry {
        path: "SKILL.md".into(),
        kind: EntryKind::File,
        bytes: b"Skill\n".to_vec(),
    }
}

#[test]
fn installation_reviews_follow_scoped_ownership_and_runnable_parts() {
    use super::trust::{Case, preview_new_targets};
    use crate::agents::{
        local_trust::LocalTrust,
        marker::{OwnedPackage, Owner},
        state::owner_path,
    };

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let store = Store::open(root.join("cache")).unwrap();
    let runner = Arc::new(FakeRunner::with_handler(|_| {
        panic!("preview started an agent")
    }));
    let env = AgentEnv::new(root.join("home"), root.join("state"), runner.clone());
    let mut locked = package("demo", SourceId::path("demo").unwrap());
    let entries = [
        (".mcp.json", r#"{"fixture":{"command":"fixture"}}"#),
        (
            "hooks/hooks.json",
            r#"{"hooks":{"SessionStart":[{"hooks":[{"command":"fixture"}]}],"session_end":[{"hooks":[{"command":"fixture"}]}]}}"#,
        ),
    ]
    .map(|(path, bytes)| Entry { path: path.into(), kind: EntryKind::File, bytes: bytes.as_bytes().to_vec() });
    locked.checksum = checksum(Domain::Tree, &entries).unwrap();
    store
        .add_tree(
            &entries,
            &locked.checksum,
            NamePolicy::Host,
            Limits::default(),
        )
        .unwrap();
    locked.without.push("hook:session_start".into());
    let desired = desired::package(&locked, &store, &desired::Mode::Preview).unwrap();
    let mut local = LocalTrust::open(&env.state_dir).unwrap();
    for (approval, _) in desired::computed_approvals(
        &locked.name,
        &locked.checksum,
        &desired.parts,
        &desired.tree,
    )
    .unwrap()
    {
        local
            .record(&locked.name, &locked.source, &approval)
            .unwrap();
        locked.approvals.push(approval);
    }
    let lock = Lock::new(vec![locked]);
    let preview = |scope, previous| {
        let session = Session::new(
            ScopePaths {
                manifest: root.join("ks.toml"),
                lock: root.join("ks.lock"),
            },
            scope,
            &env.state_dir,
        );
        preview_new_targets(
            &session,
            &env,
            &store,
            &[&CodexAdapter],
            previous,
            Some(&lock),
            false,
        )
        .unwrap()
    };
    let global = ScopeId::global();
    let project = ScopeId::project(root).unwrap();
    assert!(preview(global.clone(), Some(&lock)).is_empty());
    fs::create_dir_all(env.codex_dir()).unwrap();
    for previous in [None, Some(&lock)] {
        let review = preview(global.clone(), previous);
        assert_eq!(review.len(), 1, "{review:?}");
        assert_eq!(review[0].case, Case::NewTarget);
        assert!(review[0].description().starts_with("MCP server: fixture"));
    }
    let mut owner = Owner::new(Agent::Codex, &global);
    owner
        .packages
        .push(OwnedPackage::from_desired(&global, &desired, env!("CARGO_PKG_VERSION")).unwrap());
    let marker = owner_path(&env.state_dir, Agent::Codex, &global);
    fs::create_dir_all(marker.parent().unwrap()).unwrap();
    owner.write(&marker).unwrap();
    assert!(preview(global.clone(), Some(&lock)).is_empty());
    assert_eq!(preview(project, Some(&lock)).len(), 1);
    owner.packages.clear();
    owner.write(&marker).unwrap();
    assert_eq!(preview(global, Some(&lock)).len(), 1);
    assert!(runner.calls().is_empty());
}

#[test]
fn approval_review_includes_only_parts_that_the_agent_runs() {
    use super::trust::{self, Evidence};
    use crate::agents::{Desired, local_trust::LocalTrust};

    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let scope = ScopeId::global();
    let local = LocalTrust::open(directory.path()).unwrap();
    let evidence = Evidence::read(&directory.path().join("pending.json"), &scope).unwrap();
    let hook = (
        "hooks/hooks.json",
        r#"{"hooks":{"Stop":[{"hooks":[{"command":"fixture"}]}]},"modules":["../fixture.js"]}"#,
    );
    let mcp = (".mcp.json", r#"{"fixture":{"command":"fixture"}}"#);
    let lsp = (".lsp.json", r#"{"fixture":{"command":"fixture"}}"#);
    let monitor = (
        "monitors/monitors.json",
        r#"[{"name":"fixture","command":"fixture"}]"#,
    );
    let setting = ("settings.json", r#"{"statusLine":{"command":"fixture"}}"#);
    let agent_hook = (
        "agents/fixture.md",
        "---\nhooks: {Stop: [{hooks: [{command: fixture}]}]}\n---\n",
    );
    for (files, claude, codex) in [
        (
            vec![
                hook,
                mcp,
                lsp,
                monitor,
                setting,
                agent_hook,
                ("fixture.js", ""),
            ],
            vec!["hook", "lsp", "mcp", "module", "monitor", "setting"],
            vec!["hook", "mcp"],
        ),
        (vec![lsp], vec!["lsp"], vec![]),
        (vec![agent_hook], vec![], vec![]),
    ] {
        let entries: Vec<_> = files
            .into_iter()
            .map(|(path, contents)| Entry {
                path: path.into(),
                kind: EntryKind::File,
                bytes: contents.as_bytes().into(),
            })
            .collect();
        let mut locked = package("demo", SourceId::path("plugin").unwrap());
        locked.checksum = checksum(Domain::Tree, &entries).unwrap();
        store
            .add_tree(
                &entries,
                &locked.checksum,
                NamePolicy::Host,
                Limits::default(),
            )
            .unwrap();
        let lock = Lock::new(vec![locked]);
        let preview = desired::prepare(&lock, &store, desired::Mode::Preview).unwrap();
        for (agent, expected) in [(Agent::Claude, claude), (Agent::Codex, codex)] {
            let mut wanted = Desired::new(preview.clone()).unwrap();
            let mut needed = Vec::new();
            trust::prepare(
                &scope,
                &mut wanted,
                agent,
                trust::ReviewState {
                    lock: &lock,
                    owned: &None,
                    missing_grants: &Default::default(),
                },
                &local,
                &evidence,
                &mut needed,
            )
            .unwrap();
            let mut actual: Vec<_> = wanted.packages[0]
                .approvals
                .iter()
                .map(|approval| approval.kind.as_str())
                .collect();
            actual.sort_unstable();
            assert_eq!(actual, expected, "{}", agent.as_str());
            assert_eq!(needed.len(), expected.len());
        }
    }
}

#[test]
fn unsupported_hook_events_keep_the_original_approvals_for_claude_only() {
    use super::trust::{self, Evidence};
    use crate::agents::{Desired, local_trust::LocalTrust};

    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let scope = ScopeId::global();
    let local = LocalTrust::open(directory.path()).unwrap();
    let evidence = Evidence::read(&directory.path().join("pending.json"), &scope).unwrap();
    let entries = [Entry {
        path: "hooks/hooks.json".into(),
        kind: EntryKind::File,
        bytes: br#"{"hooks":{
            "PostToolUse":[{"hooks":[{"command":"true supported"}]}],
            "PostToolUseFailure":[{"hooks":[{"command":"true failure"}]}],
            "preToolUse":[{"hooks":[{"command":"true alias"}]}],
            "UserPromptExpansion":[{"hooks":[{"command":"true expansion"}]}]
        }}"#
        .to_vec(),
    }];
    let mut locked = package("demo", SourceId::path("plugin").unwrap());
    locked.checksum = checksum(Domain::Tree, &entries).unwrap();
    store
        .add_tree(
            &entries,
            &locked.checksum,
            NamePolicy::Host,
            Limits::default(),
        )
        .unwrap();
    let lock = Lock::new(vec![locked]);
    let preview = desired::prepare(&lock, &store, desired::Mode::Preview).unwrap();
    let executable = crate::executable::executable_parts(
        &entries,
        &crate::executable::EntryFiles::new(&entries),
    )
    .unwrap();
    let manifest = crate::lock::approval_manifest(&entries).unwrap();
    let original: Vec<_> = crate::executable::applicability::approval_parts(&executable)
        .map(|part| crate::lock::Approval::for_part(part, &manifest).0)
        .collect();
    assert_eq!(original.len(), 4);

    let mut needed = Vec::new();
    for agent in [Agent::Claude, Agent::Codex] {
        let mut wanted = Desired::new(preview.clone()).unwrap();
        trust::prepare(
            &scope,
            &mut wanted,
            agent,
            trust::ReviewState {
                lock: &lock,
                owned: &None,
                missing_grants: &Default::default(),
            },
            &local,
            &evidence,
            &mut needed,
        )
        .unwrap();
        let expected: Vec<_> = original
            .iter()
            .filter(|approval| {
                agent == Agent::Claude || approval.id == "hooks/hooks.json:post_tool_use:0:0"
            })
            .cloned()
            .collect();
        assert_eq!(wanted.packages[0].approvals, expected);
    }
    let review = serde_json::to_value(&needed).unwrap();
    for entry in review.as_array().unwrap() {
        let agents = if entry["id"] == "hooks/hooks.json:post_tool_use:0:0" {
            serde_json::json!(["claude", "codex"])
        } else {
            serde_json::json!(["claude"])
        };
        assert_eq!(entry["agents"], agents);
    }
    let mut accepted = lock.clone();
    trust::add_lock_approvals(&mut accepted, &needed);
    for approval in original {
        assert!(accepted.packages[0].approvals.contains(&approval));
    }
}

#[test]
fn interrupted_batch_publishes_only_the_manifest_and_sync_resumes_it() {
    use super::edit::{AddSpec, Operation};
    use crate::resolve::{lockgen::catalog_for, registry::NoRegistry};

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::create_dir(root.join("skill")).unwrap();
    fs::write(root.join("skill/SKILL.md"), b"Fixture").unwrap();
    let env = AgentEnv::new(
        root.join("home"),
        root.join("state"),
        Arc::new(FakeRunner::new()),
    );
    let session = Session::new(
        ScopePaths {
            manifest: root.join("ks.toml"),
            lock: root.join("ks.lock"),
        },
        ScopeId::global(),
        &env.state_dir,
    );
    let fetch = FetchOptions::default();
    let engine = Engine {
        session: &session,
        env: &env,
        cache_dir: &root.join("cache"),
        stamp: &session.stamp_path(),
        fetch: &fetch,
        adapters: &[],
    };
    let make_catalog =
        |manifest: &manifest::Manifest, cache: &std::path::Path, prior: Option<&Lock>| {
            catalog_for(
                manifest,
                cache,
                fetch.git.clone(),
                root,
                Box::new(NoRegistry),
                prior,
            )
        };
    super::engine::STOP_AFTER_MANIFEST.set(true);
    let interrupted = engine.sync(
        &Request {
            operation: Operation::AddMany(vec![AddSpec {
                name: "demo".into(),
                marketplace: None,
                dependency: manifest::DependencySpec {
                    path: Some("skill".into()),
                    ..Default::default()
                },
            }]),
            ..Request::default()
        },
        || Ok(("[dependencies]\n".into(), None)),
        make_catalog,
    );
    assert_eq!(
        interrupted.err().unwrap().headline,
        "stopped after publishing the manifest"
    );
    let saved = fs::read_to_string(&session.paths.manifest).unwrap();
    assert!(saved.contains("demo"));
    assert!(!session.paths.lock.exists());
    let report = engine
        .sync(
            &Request::default(),
            || Ok((saved.clone(), None)),
            make_catalog,
        )
        .unwrap();
    assert_eq!(report.lock.packages[0].name, "demo");
    assert_eq!(fs::read_to_string(&session.paths.manifest).unwrap(), saved);
    assert!(session.paths.lock.exists());
}

#[test]
fn a_stamp_rejects_byte_edits_scope_swaps_bad_formats_and_changed_paths() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let session = Session::new(
        ScopePaths {
            manifest: root.join("ks.toml"),
            lock: root.join("ks.lock"),
        },
        ScopeId::global(),
        root,
    );
    let _guard = session.acquire().unwrap();
    let store = Store::open(root.join("cache")).unwrap();
    let entry = bare_skill();
    fs::create_dir(root.join("skill")).unwrap();
    fs::write(root.join("skill/SKILL.md"), &entry.bytes).unwrap();
    let mut package = package("demo", SourceId::path("skill").unwrap());
    package.checksum = checksum(Domain::Tree, &[entry]).unwrap();
    store_path_package(&package, root, &store).unwrap();
    let lock = Lock::new(vec![package]);
    let bytes = lock.write().unwrap();
    let manifest = "[dependencies]\ndemo = { path = 'skill' }\n";
    let kinds = desired::kinds(&desired::prepare(&lock, &store, desired::Mode::Full).unwrap());
    let stamp = Stamp::new(&session.scope, manifest, &bytes, &lock, kinds.clone());
    let path = session.stamp_path();
    stamp.write(&path).unwrap();
    let matches = |bytes: &str| Stamp::matching(&path, &session, manifest, bytes, &lock).is_some();
    assert!(matches(&bytes));
    assert!(Stamp::matching(&path, &session, &format!("{manifest}\n"), &bytes, &lock).is_none());
    let edited = bytes.replacen("This file", "this file", 1);
    assert_ne!(edited, bytes);
    assert!(!matches(&edited));
    Stamp::new(
        &ScopeId::project(root).unwrap(),
        manifest,
        &bytes,
        &lock,
        kinds,
    )
    .write(&path)
    .unwrap();
    assert!(!matches(&bytes));

    stamp.write(&path).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    let mut unknown: serde_json::Value = serde_json::from_str(&text).unwrap();
    for earlier in [2, 3] {
        unknown["schema"] = earlier.into();
        fs::write(&path, serde_json::to_vec(&unknown).unwrap()).unwrap();
        assert!(!matches(&bytes));
    }

    unknown["schema"] = 999.into();
    fs::write(&path, unknown.to_string()).unwrap();
    assert!(!matches(&bytes));
    let mut json: serde_json::Value = serde_json::from_str(&text).unwrap();
    json["ks_version"] = "0.0.0".into();
    fs::write(&path, json.to_string()).unwrap();
    assert!(!matches(&bytes));
    json["ks_version"] = env!("CARGO_PKG_VERSION").into();
    json["kinds"] = serde_json::json!({});
    fs::write(&path, json.to_string()).unwrap();
    assert!(!matches(&bytes));
    fs::write(&path, "{").unwrap();
    assert!(!matches(&bytes));
    stamp.write(&path).unwrap();
    fs::write(root.join("skill/SKILL.md"), "Another skill").unwrap();
    assert!(!matches(&bytes));
}

#[test]
fn light_and_full_match_ownership_and_a_cleaned_cache_stays_offline() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cache = root.join("cache");
    let store = Store::open(&cache).unwrap();
    let source = SourceId::parse_git("https://example.test/team/demo", None).unwrap();
    let mut package = package("demo", source);
    package.commit = Some("a".repeat(40));
    let entry = bare_skill();
    package.checksum = checksum(Domain::Tree, std::slice::from_ref(&entry)).unwrap();
    store
        .add_tree(
            &[entry],
            &package.checksum,
            NamePolicy::Host,
            Limits::default(),
        )
        .unwrap();
    package.agents = vec![Agent::Claude];
    let lock = Lock::new(vec![package]);
    let scope = ScopeId::global();
    let full = desired::prepare(&lock, &store, desired::Mode::Full).unwrap();
    let kinds = desired::kinds(&full);
    let full_set = desired::for_agent(&lock, &full, Agent::Claude, &Default::default()).unwrap();
    let state = root.join("state");
    let runner = Arc::new(FakeRunner::with_handler(|_| {
        panic!("fast sync started a command")
    }));
    let env = AgentEnv::new(root.into(), state.clone(), runner.clone());
    fs::create_dir_all(env.claude_dir()).unwrap();
    fs::create_dir_all(env.codex_dir()).unwrap();
    let plan = ClaudeAdapter
        .plan(
            &scope,
            &full_set,
            &None,
            &Detection::classify(Agent::Claude, "2.1.347"),
        )
        .unwrap();
    ClaudeAdapter.apply(&env, &scope, &full_set, &plan).unwrap();
    let owner = ClaudeAdapter.owned(&env, &scope).unwrap().unwrap();
    fs::remove_dir_all(&cache).unwrap();
    let light = desired::prepare(&lock, &store, desired::Mode::Light(&kinds)).unwrap();
    let light_set = desired::for_agent(&lock, &light, Agent::Claude, &Default::default()).unwrap();
    let identity = OwnerIdentity::new(Agent::Claude, &scope);
    assert_eq!(owner.is_current(&full_set, &identity), Current::Yes);
    assert_eq!(owner.is_current(&light_set, &identity), Current::Yes);

    let session = Session::new(
        ScopePaths {
            manifest: root.join("ks.toml"),
            lock: root.join("ks.lock"),
        },
        scope,
        &state,
    );
    let manifest = "[marketplaces]\nweb = { url = 'https://example.test/market.json' }\n[dependencies]\ndemo = { marketplace = 'web' }\n";
    let bytes = lock.write().unwrap();
    let stamp = session.stamp_path();
    fs::create_dir_all(stamp.parent().unwrap()).unwrap();
    Stamp::new(&session.scope, manifest, &bytes, &lock, kinds)
        .write(&stamp)
        .unwrap();
    let engine = Engine {
        session: &session,
        env: &env,
        adapters: &[&ClaudeAdapter, &CodexAdapter],
        cache_dir: &cache,
        stamp: &stamp,
        fetch: &FetchOptions::default(),
    };
    let history = state.join("version-warnings/claude.json");
    fs::create_dir_all(history.parent().unwrap()).unwrap();
    let oversized = vec![b'x'; 32 * 1024];
    fs::write(&history, &oversized).unwrap();
    let report = engine
        .sync(
            &Request::default(),
            || Ok((manifest.into(), Some(bytes))),
            |_, _, _| {
                panic!("fast sync tried to create a registry or HTTP catalog");
            },
        )
        .unwrap();
    assert!(report.audited);
    assert_eq!(report.lock, lock);
    assert!(report.failed.is_empty());
    assert!(runner.calls().is_empty());
    assert!(report.warnings.is_empty());
    assert_eq!(fs::read(history).unwrap(), oversized);
    assert!(!cache.exists());
}

#[test]
fn skipped_agent_definitions_agree_in_preview_and_light_audits() {
    use crate::agents::marker::Owner;

    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let mut locked = package(
        "hooky",
        SourceId::parse_git("https://example.org/team/hooky", None).unwrap(),
    );
    locked.commit = Some("a".repeat(40));
    let entries = [Entry {
        path: "agents/reviewer.md".into(),
        kind: EntryKind::File,
        bytes: b"Review changes.\n".to_vec(),
    }];
    locked.checksum = checksum(Domain::Tree, &entries).unwrap();
    store
        .add_tree(
            &entries,
            &locked.checksum,
            NamePolicy::Host,
            Limits::default(),
        )
        .unwrap();
    let lock = Lock::new(vec![locked]);
    let preview = desired::prepare(&lock, &store, desired::Mode::Preview).unwrap();
    let kinds = desired::kinds(&preview);
    let skips = desired::skips(&lock, &preview);
    let scope = ScopeId::global();
    let owner = Owner::new(Agent::Codex, &scope);
    let identity = OwnerIdentity::new(Agent::Codex, &scope);
    let planned = desired::for_agent(&lock, &preview, Agent::Codex, &skips).unwrap();
    assert_eq!(owner.is_current(&planned, &identity), Current::Yes);
    fs::remove_dir_all(&preview[0].tree).unwrap();
    let light = desired::prepare(&lock, &store, desired::Mode::Light(&kinds)).unwrap();
    let audited = desired::for_agent(&lock, &light, Agent::Codex, &skips).unwrap();
    assert_eq!(owner.is_current(&audited, &identity), Current::Yes);

    let root = dir.path();
    let runner = Arc::new(FakeRunner::with_handler(|_| {
        panic!("fast sync started a command for a skipped package")
    }));
    let env = AgentEnv::new(root.join("home"), root.join("state"), runner.clone());
    fs::create_dir_all(env.codex_dir()).unwrap();
    let session = Session::new(
        ScopePaths {
            manifest: root.join("ks.toml"),
            lock: root.join("ks.lock"),
        },
        scope,
        &env.state_dir,
    );
    let manifest = "[dependencies]\nhooky={git='https://example.org/team/hooky'}\n";
    let bytes = lock.write().unwrap();
    let stamp = session.stamp_path();
    fs::create_dir_all(stamp.parent().unwrap()).unwrap();
    Stamp::new(&session.scope, manifest, &bytes, &lock, kinds)
        .with_skips(skips)
        .write(&stamp)
        .unwrap();
    let engine = Engine {
        session: &session,
        env: &env,
        adapters: &[&CodexAdapter],
        cache_dir: root,
        stamp: &stamp,
        fetch: &FetchOptions::default(),
    };
    let report = engine
        .sync(
            &Request::default(),
            || Ok((manifest.into(), Some(bytes))),
            |_, _, _| panic!("fast sync created a catalog for a skipped package"),
        )
        .unwrap();
    assert!(report.audited);
    assert!(report.failed.is_empty());
    assert!(runner.calls().is_empty());
}

#[test]
fn repair_bypasses_a_matching_stamp() {
    use crate::agents::{env::CommandOutput, state::marketplace_dir};

    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    let source = root.join("plugin");
    fs::create_dir(&source).unwrap();
    fs::write(
        source.join("SKILL.md"),
        "---\nname: demo\ndescription: Demo\n---\nSkill\n",
    )
    .unwrap();
    let cache = root.join("cache");
    let mut locked = package("demo", SourceId::path("plugin").unwrap());
    locked.agents = vec![Agent::Claude];
    locked.checksum = checksum(
        Domain::Tree,
        &crate::checksum::entries_from_dir(&source).unwrap(),
    )
    .unwrap();
    store_path_package(&locked, &root, &Store::open(&cache).unwrap()).unwrap();
    let lock = Lock::new(vec![locked]).write().unwrap();
    let runner = Arc::new(FakeRunner::with_handler(|spec| {
        let stdout = match spec
            .args
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .as_slice()
        {
            ["--version"] => "2.1.347",
            ["plugin", "list", "--json"] => "[]",
            args => panic!("unexpected arguments {args:?}"),
        };
        Ok(CommandOutput {
            status: 0,
            stdout: stdout.into(),
            stderr: String::new(),
        })
    }));
    let env = AgentEnv::new(root.join("home"), root.join("state"), runner.clone());
    fs::create_dir_all(env.claude_dir()).unwrap();
    let session = Session::new(
        ScopePaths {
            manifest: root.join("ks.toml"),
            lock: root.join("ks.lock"),
        },
        ScopeId::project(&root).unwrap(),
        &env.state_dir,
    );
    let manifest = "[dependencies]\ndemo={path='plugin',agents=['claude']}\n";
    fs::write(&session.paths.manifest, manifest).unwrap();
    fs::write(&session.paths.lock, &lock).unwrap();
    let engine = Engine {
        session: &session,
        env: &env,
        adapters: &[&ClaudeAdapter],
        cache_dir: &cache,
        stamp: &session.stamp_path(),
        fetch: &FetchOptions::default(),
    };
    let run = |repair, no_sandbox| {
        engine
            .sync(
                &Request {
                    repair,
                    no_sandbox,
                    locked: true,
                    ..Request::default()
                },
                || Ok((manifest.into(), Some(lock.clone()))),
                |_, _, _| panic!("the existing lock satisfies the manifest"),
            )
            .unwrap()
    };
    assert!(run(false, false).failed.is_empty());
    let plugin_dir = |generation| {
        marketplace_dir(&env.state_dir, Agent::Claude, &session.scope, generation)
            .join("plugins/demo")
    };
    assert!(run(false, true).failed.is_empty());
    let owner = ClaudeAdapter.owned(&env, &session.scope).unwrap().unwrap();
    assert_eq!(
        owner.generation, 1,
        "a package without commands keeps its generation"
    );
    fs::remove_dir_all(plugin_dir(1)).unwrap();
    let calls = runner.calls().len();
    assert!(run(false, true).audited);
    assert_eq!(runner.calls().len(), calls);
    let report = run(true, false);
    assert!(!report.audited);
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    assert!(plugin_dir(2).is_dir());
    assert_eq!(fs::read_to_string(&session.paths.lock).unwrap(), lock);
}

#[test]
fn transport_preserves_direct_ssh_and_uses_https_for_transitive_packages() {
    let fixture = Fixture::new();
    let entry = bare_skill();
    let commit = fixture.commit_files(&[(&entry.path, &entry.bytes, false)]);
    fixture.publish();
    let manifest =
        manifest::parse("[dependencies]\nssh = { git = 'git@github.com:team/ssh' }").unwrap();
    let packages = [
        ("ssh", "git+https://github.com/team/ssh"),
        ("https", "git+https://github.com/team/https"),
    ]
    .map(|(name, source)| {
        let mut package = package(name, source.parse().unwrap());
        package.commit = Some(commit.to_string());
        package.checksum = checksum(Domain::Tree, std::slice::from_ref(&entry)).unwrap();
        package
    });
    let requests: Vec<_> = packages
        .iter()
        .map(|package| transport::request(package, &manifest, None).unwrap())
        .collect();
    assert!(!requests[0].fetch.is_https());
    assert!(requests[1].fetch.is_https());
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let local: Vec<_> = requests
        .into_iter()
        .map(|mut request| {
            request.fetch = FetchUrl::Local(fixture.remote().into());
            request
        })
        .collect();
    let config = dir.path().join("gitconfig");
    fs::write(&config, "").unwrap();
    let fetch = FetchOptions {
        git: Git::default().with_env(GitEnv::isolated(dir.path(), config)),
        ..FetchOptions::default()
    };
    let results = fetch_all(&store, dir.path(), local, &fetch, &|_| {});
    assert!(results.iter().all(Result::is_ok), "{results:?}");
}

#[test]
fn pruning_keeps_shared_transitive_dependencies() {
    let manifest = manifest::parse("[dependencies]\nkept = { path = 'kept' }").unwrap();
    let mut kept = package("kept", SourceId::path("kept").unwrap());
    let mut removed = package("removed", SourceId::path("removed").unwrap());
    let shared = package("shared", SourceId::path("shared").unwrap());
    let dep = DepRef {
        name: shared.name.clone(),
        source: shared.source.clone(),
    };
    kept.dependencies.push(dep.clone());
    removed.dependencies.push(dep);
    let lock = Lock::new(vec![kept.clone(), removed, shared.clone()]);
    assert_eq!(prune(&manifest, &lock).packages, [kept, shared]);
}

#[test]
fn cyclic_tree_serializes_repeat_and_why_resolves_ambiguity_and_missing_names() {
    use super::graph::{Graph, SelectionError};
    let manifest = manifest::parse("[dependencies]\nroot={path='root'}").unwrap();
    let mut root = package("root", SourceId::path("root").unwrap());
    let mut child = package("child", SourceId::path("child").unwrap());
    let also_child = package("child", SourceId::path("same-name").unwrap());
    let stray = package("stray", SourceId::path("stray").unwrap());
    root.dependencies.push(DepRef {
        name: child.name.clone(),
        source: child.source.clone(),
    });
    child.dependencies.push(DepRef {
        name: root.name.clone(),
        source: root.source.clone(),
    });
    let lock = Lock::new(vec![root, child, also_child, stray]);
    let graph = Graph::new(&manifest, &lock);
    let tree = serde_json::to_value(graph.tree()).unwrap();
    assert_eq!(
        tree[0]["children"][0]["children"][0],
        serde_json::json!({
            "name": "root", "source": "path+root", "version": null, "repeated": true, "children": [],
        })
    );
    assert!(
        matches!(graph.why("child"), Err(SelectionError::Ambiguous(sources)) if sources == ["path+child", "path+same-name"])
    );
    assert!(
        matches!(graph.why("chil"), Err(SelectionError::Missing(names)) if names[0] == "child")
    );
    assert!(matches!(
        graph.why("stray"),
        Err(SelectionError::Unreachable("stray"))
    ));
    let Ok(chains) = graph.why("path+child") else {
        panic!("expected a chain")
    };
    assert_eq!(
        chains[0]
            .iter()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>(),
        ["root", "child"]
    );
}

#[test]
fn fetch_diagnostics_only_add_transport_help_for_implicit_git() {
    use crate::{fetch::FetchError, git::GitError, output::diagnostic::Diagnostic};
    let manifest = manifest::parse(
        "[dependencies]\nssh={git='git@github.com:team/ssh'}\nmarket={marketplace='official'}",
    )
    .unwrap();
    let direct = package("ssh", "git+https://github.com/team/ssh".parse().unwrap());
    let transitive = package(
        "transitive",
        "git+https://github.com/team/transitive".parse().unwrap(),
    );
    let market = package(
        "market",
        "git+https://github.com/team/market".parse().unwrap(),
    );
    let failure = || FetchError::from(GitError::MissingGit);
    let original = Diagnostic::from(failure());
    assert_eq!(
        transport::fetch_diagnostic(&direct, &manifest, failure()),
        original
    );
    assert_eq!(
        transport::fetch_diagnostic(&market, &manifest, failure()),
        original
    );
    let diagnostic = transport::fetch_diagnostic(&transitive, &manifest, failure());
    assert_eq!(diagnostic.headline, original.headline);
    assert!(
        diagnostic
            .help
            .join(" ")
            .contains("declare `transitive` directly")
    );
    let mismatch = FetchError::ChecksumMismatch {
        name: transitive.name.clone(),
        source: transitive.source.clone(),
        commit: Box::new("a".repeat(40).parse().unwrap()),
        expected: transitive.checksum.clone(),
        actual: checksum(Domain::Tree, &[bare_skill()]).unwrap(),
    };
    let diagnostic = transport::fetch_diagnostic(&transitive, &manifest, mismatch);
    assert!(
        diagnostic
            .headline
            .contains("checksum mismatch for transitive")
    );
    assert!(diagnostic.help.join(" ").contains("run `ks lock`"));
    assert!(!diagnostic.help.join(" ").contains("declare"));
}

#[test]
fn command_lock_names_the_contended_scope_and_is_released_after_an_error() {
    use crate::{ExitCode, output::diagnostic::Diagnostic};
    use std::time::Duration;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let env = AgentEnv::new(
        root.into(),
        root.join("state"),
        Arc::new(FakeRunner::with_handler(|_| {
            panic!("command lock tests do not start an agent")
        })),
    );
    for scope in [ScopeId::global(), ScopeId::project(root).unwrap()] {
        let session = Session::new(
            ScopePaths {
                manifest: root.join("ks.toml"),
                lock: root.join("ks.lock"),
            },
            scope,
            &env.state_dir,
        );
        let lock = session.acquire().unwrap();
        let timeout = Duration::from_millis(20);
        let error = session.acquire_with_timeout(timeout).unwrap_err();
        assert_eq!(error.headline, "another ks command is using this scope");
        assert_eq!(
            error.causes,
            [session
                .scope
                .root()
                .map_or_else(|| "global".into(), |p| p.display().to_string())]
        );
        assert_eq!(
            error.help,
            ["wait for it to finish, or run `ks sync` again"]
        );
        drop(lock);
        let engine = Engine {
            session: &session,
            env: &env,
            adapters: &[],
            cache_dir: &root.join("cache"),
            stamp: &session.stamp_path(),
            fetch: &FetchOptions::default(),
        };
        let result = engine.sync(
            &Request::default(),
            || Err(Diagnostic::new("cannot read input", ExitCode::Failure)),
            |_, _, _| panic!("input error should stop the run"),
        );
        assert!(matches!(result, Err(error) if error.headline == "cannot read input"));
        assert!(session.acquire_with_timeout(Duration::ZERO).is_ok());
    }
}

#[test]
fn sync_reports_all_locked_fetch_failures_before_applying() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let state = root.join("state");
    let runner = Arc::new(FakeRunner::with_handler(|_| {
        panic!("fetch failures should prevent apply")
    }));
    let env = AgentEnv::new(root.into(), state.clone(), runner);
    fs::create_dir_all(env.claude_dir()).unwrap();
    let session = Session::new(
        ScopePaths {
            manifest: root.join("ks.toml"),
            lock: root.join("ks.lock"),
        },
        ScopeId::global(),
        &state,
    );
    let cache = root.join("cache");
    let config = root.join("gitconfig");
    fs::write(&config, "[ssh]\nvariant = simple\n[core]\nsshCommand = false\n[url \"ssh://blocked/\"]\ninsteadOf = https://\n").unwrap();
    let mut direct = package(
        "direct",
        "git+https://github.com/team/direct".parse().unwrap(),
    );
    let mut transitive = package(
        "transitive",
        "git+https://github.com/team/transitive".parse().unwrap(),
    );
    direct.commit = Some("a".repeat(40));
    transitive.commit = direct.commit.clone();
    direct.dependencies.push(DepRef {
        name: transitive.name.clone(),
        source: transitive.source.clone(),
    });
    let lock = Lock::new(vec![direct, transitive]).write().unwrap();
    fs::write(&session.paths.lock, &lock).unwrap();
    let fetch = FetchOptions {
        git: Git::default().with_env(GitEnv::isolated(root, config)),
        ..FetchOptions::default()
    };
    let engine = Engine {
        session: &session,
        env: &env,
        adapters: &[&ClaudeAdapter],
        cache_dir: &cache,
        stamp: &session.stamp_path(),
        fetch: &fetch,
    };
    let result = engine.sync(
        &Request::default(),
        || {
            Ok((
                "[dependencies]\ndirect={git='git@github.com:team/direct'}".into(),
                Some(lock.clone()),
            ))
        },
        |_, _, _| panic!("a satisfying lock should not require resolution"),
    );
    let Err(error) = result else {
        panic!("expected fetch failures")
    };
    assert_eq!(error.causes.len(), 2);
    assert!(error.causes[0].starts_with("direct: "));
    assert!(error.causes[1].starts_with("transitive: "));
    assert!(
        error
            .help
            .iter()
            .any(|help| help.contains("declare `transitive` directly"))
    );
    assert!(
        !error
            .help
            .iter()
            .any(|help| help.contains("declare `direct` directly"))
    );
    assert_eq!(fs::read_to_string(&session.paths.lock).unwrap(), lock);
    assert!(!session.stamp_path().exists());
}

#[test]
fn dry_run_discards_scratch_cache_when_resolution_fails() {
    use crate::resolve::{lockgen::catalog_for, registry::NoRegistry};
    use std::cell::RefCell;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let state = root.join("state");
    let env = AgentEnv::new(
        root.into(),
        state.clone(),
        Arc::new(FakeRunner::with_handler(|_| {
            panic!("failed resolution should prevent detecting an agent")
        })),
    );
    let session = Session::new(
        ScopePaths {
            manifest: root.join("ks.toml"),
            lock: root.join("ks.lock"),
        },
        ScopeId::global(),
        &state,
    );
    let cache = root.join("cache");
    let engine = Engine {
        session: &session,
        env: &env,
        adapters: &[],
        cache_dir: &cache,
        stamp: &session.stamp_path(),
        fetch: &FetchOptions::default(),
    };
    let scratch = RefCell::new(None);
    let result = engine.sync(
        &Request {
            dry_run: true,
            ..Request::default()
        },
        || Ok(("[dependencies]\nmissing={path='absent'}".into(), None)),
        |manifest, preview_cache, _| {
            assert_ne!(preview_cache, cache);
            fs::write(preview_cache.join("cache-probe"), "").unwrap();
            scratch.replace(Some(preview_cache.to_owned()));
            catalog_for(
                manifest,
                preview_cache,
                Git::default(),
                root,
                Box::new(NoRegistry),
                None,
            )
        },
    );
    assert!(result.is_err());
    assert!(!scratch.into_inner().unwrap().exists());
    assert!(!cache.exists());
    assert!(!state.exists());
}

#[test]
fn preview_reads_hook_parts_without_validating_lock_approvals() {
    use crate::lock::{Approval, ApprovalKind};
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let mut package = package("hooked", SourceId::path("hooked").unwrap());
    let hook = Entry {
        path: "hooks/hooks.json".into(), kind: EntryKind::File,
        bytes: br#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo fixture"}]}]}}"#.to_vec(),
    };
    package.checksum = checksum(Domain::Tree, std::slice::from_ref(&hook)).unwrap();
    package.approvals.push(Approval {
        kind: ApprovalKind::Hook,
        id: "hooks/hooks.json:session_start:0:0".into(),
        digest: package.checksum.clone(),
        powers: package.checksum.clone(),
    });
    let tree = store
        .add_tree(
            &[hook],
            &package.checksum,
            NamePolicy::Host,
            Limits::default(),
        )
        .unwrap();
    fs::write(tree.join("changed"), "cached tree changed").unwrap();
    assert!(desired::package(&package, &store, &desired::Mode::Full).is_err());
    let preview = desired::package(&package, &store, &desired::Mode::Preview).unwrap();
    assert_eq!(preview.parts.hooks.len(), 1);
    assert!(preview.approvals.is_empty());
}

#[test]
fn sync_status_excludes_waiting_for_confirmation() {
    use std::time::{Duration, Instant};

    use super::trust::{Answer, Needed, PartKey, Prompter};
    use crate::{
        agents::env::CommandOutput,
        output::{status::Status, theme::Theme},
        progress::Stopwatch,
        resolve::{lockgen::catalog_for, registry::NoRegistry},
    };

    const WAIT: Duration = Duration::from_millis(300);
    struct SlowAnswer;
    impl Prompter for SlowAnswer {
        fn confirm(&self, needed: &[Needed], _: &[PartKey]) -> Answer {
            assert_eq!(needed.len(), 1);
            std::thread::sleep(WAIT);
            Answer::Accepted
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let project = root.join("project");
    fs::create_dir_all(project.join("plugin")).unwrap();
    fs::write(
        project.join("plugin/.mcp.json"),
        br#"{"fixture":{"command":"fixture"}}"#,
    )
    .unwrap();
    let env = AgentEnv::new(
        root.join("home"),
        root.join("state"),
        Arc::new(FakeRunner::with_handler(|spec| {
            let stdout = match spec.args.as_slice() {
                [arg] if arg == "--version" => "2.1.347",
                [plugin, list, json]
                    if plugin == "plugin" && list == "list" && json == "--json" =>
                {
                    "[]"
                }
                args => panic!("unexpected arguments {args:?}"),
            };
            Ok(CommandOutput {
                status: 0,
                stdout: stdout.into(),
                stderr: String::new(),
            })
        })),
    );
    fs::create_dir_all(env.claude_dir()).unwrap();
    let session = Session::new(
        ScopePaths {
            manifest: project.join("ks.toml"),
            lock: project.join("ks.lock"),
        },
        ScopeId::project(&project).unwrap(),
        &env.state_dir,
    );
    let manifest = "[dependencies]\ndemo = { path = 'plugin' }\n";
    fs::write(&session.paths.manifest, manifest).unwrap();
    let fetch = FetchOptions::default();
    let wall_clock = Instant::now();
    let timer = Stopwatch::start();
    let report = Engine {
        session: &session,
        env: &env,
        adapters: &[&ClaudeAdapter],
        cache_dir: &root.join("cache"),
        stamp: &session.stamp_path(),
        fetch: &fetch,
    }
    .sync(
        &Request {
            prompter: Some(&SlowAnswer),
            ..Request::default()
        },
        || Ok((manifest.into(), None)),
        |manifest, cache, lock| {
            catalog_for(
                manifest,
                cache,
                fetch.git.clone(),
                &project,
                Box::new(NoRegistry),
                lock,
            )
        },
    )
    .unwrap();
    let elapsed = timer.elapsed();
    let wall_time = wall_clock.elapsed();
    let mut output = Vec::new();
    assert!(report.blocked.is_none() && report.failed.is_empty());
    assert_eq!(report.installed.len(), 1);
    Status::new("Installed")
        .count(report.installed.len(), "package")
        .elapsed(elapsed)
        .render(&mut output, &Theme::plain(80))
        .unwrap();
    assert!(
        wall_time.saturating_sub(elapsed) >= WAIT,
        "{} for {wall_time:?} of wall time",
        String::from_utf8_lossy(&output),
    );
}

#[test]
fn committed_lock_prompts_once_before_writes_and_acceptance_preserves_lock_bytes() {
    committed_lock_prompts_once(false, false, false, false);
}

#[test]
fn approval_added_since_the_last_sync_gets_the_full_review() {
    committed_lock_prompts_once(false, false, true, true);
}

#[test]
fn stamped_approval_for_an_unowned_agent_gets_the_full_review() {
    committed_lock_prompts_once(false, false, true, false);
}

#[test]
fn committed_old_format_approval_asks_once_and_rewrites_the_digest() {
    committed_lock_prompts_once(true, false, false, false);
}

#[test]
fn locked_lsp_only_install_declines_before_writes_then_audits_offline() {
    committed_lock_prompts_once(false, true, false, false);
}

fn committed_lock_prompts_once(old_format: bool, lsp_only: bool, stamped: bool, pulled: bool) {
    use super::trust::{Answer, Case, Needed, Prompter, write_prompt_lines};
    use crate::{agents::env::CommandOutput, output::theme::Theme};
    use std::cell::Cell;

    struct FakePrompt {
        calls: Cell<usize>,
        accept: bool,
        old_format: bool,
        lsp_only: bool,
        pulled: bool,
        compact: bool,
    }
    impl Prompter for FakePrompt {
        fn confirm(&self, needed: &[Needed], _: &[crate::sync::trust::PartKey]) -> Answer {
            self.calls.set(self.calls.get() + 1);
            assert_eq!(needed.len(), if self.lsp_only { 1 } else { 2 });
            assert!(needed.iter().all(|part| part.case
                == if self.old_format {
                    Case::New
                } else {
                    Case::Local
                }));
            if self.lsp_only {
                assert_eq!(needed[0].key().selector, "lsp:fixture");
            } else {
                assert!(
                    needed
                        .iter()
                        .any(|part| part.description().contains("session_start")
                            && part.description().contains("echo fixture"))
                );
                assert!(needed.iter().any(|part| {
                    part.description()
                        .contains("connects to `https://example.test/mcp`")
                }));
            }
            let mut output = Vec::new();
            write_prompt_lines(&mut output, &Theme::plain(80), needed, &[], false).unwrap();
            let output = String::from_utf8(output).unwrap();
            assert_eq!(output.contains("matches ks.lock"), self.compact, "{output}");
            if self.compact && !self.lsp_only {
                assert!(
                    output.contains("talks to a server it does not control"),
                    "{output}"
                );
                assert!(
                    output.contains("connects to `https://example.test/mcp`"),
                    "{output}"
                );
            }
            if self.pulled {
                assert!(
                    output.contains("This approval was not recorded at the last sync."),
                    "{output}"
                );
            }
            if self.accept {
                Answer::Accepted
            } else {
                Answer::Declined
            }
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let scope_dir = root.join("scope");
    let plugin = scope_dir.join("plugin");
    fs::create_dir_all(&plugin).unwrap();
    if lsp_only {
        fs::write(
            plugin.join(".lsp.json"),
            br#"{"fixture":{"command":"fixture"}}"#,
        )
        .unwrap();
    } else {
        fs::create_dir(plugin.join("hooks")).unwrap();
        fs::write(
        plugin.join("hooks/hooks.json"),
        br#"{"hooks":{"SessionStart":[{"hooks":[{"command":"echo fixture","type":"command"}]}]}}"#,
    )
    .unwrap();
        fs::write(
            plugin.join(".mcp.json"),
            br#"{"remote":{"url":"https://example.test/mcp"}}"#,
        )
        .unwrap();
    }
    let cache = root.join("cache");
    let store = Store::open(&cache).unwrap();
    let entries = crate::checksum::entries_from_dir(&plugin).unwrap();
    let mut package = package("demo", SourceId::path("plugin").unwrap());
    package.checksum = checksum(Domain::Tree, &entries).unwrap();
    store_path_package(&package, &scope_dir, &store).unwrap();
    let tree = store.tree_path(&package.checksum);
    package.approvals = desired::computed_approvals(
        &package.name,
        &package.checksum,
        &crate::agents::parts::parse(&tree).unwrap(),
        &tree,
    )
    .unwrap()
    .into_iter()
    .map(|(approval, _)| approval)
    .collect();
    if old_format {
        let digest = checksum(Domain::Exec, &entries).unwrap();
        for approval in &mut package.approvals {
            approval.digest = digest.clone();
        }
    }
    let lock = Lock::new(vec![package]).write().unwrap();
    let manifest = "[dependencies]\ndemo={path='plugin'}\n";
    let runner = Arc::new(FakeRunner::with_handler(|spec| {
        let stdout = match spec
            .args
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .as_slice()
        {
            ["--version"] => "2.1.347",
            ["plugin", "list", "--json"] => "[]",
            args => panic!("unexpected arguments {args:?}"),
        };
        Ok(CommandOutput {
            status: 0,
            stdout: stdout.into(),
            stderr: String::new(),
        })
    }));
    let env = AgentEnv::new(root.join("home"), root.join("state"), runner.clone());
    fs::create_dir_all(env.claude_dir()).unwrap();
    let session = Session::new(
        ScopePaths {
            manifest: scope_dir.join("ks.toml"),
            lock: scope_dir.join("ks.lock"),
        },
        ScopeId::project(&scope_dir).unwrap(),
        &env.state_dir,
    );
    fs::write(&session.paths.manifest, manifest).unwrap();
    fs::write(&session.paths.lock, &lock).unwrap();
    if stamped {
        let mut previous = Lock::parse(&lock).unwrap();
        if pulled {
            previous.packages[0].approvals.pop();
        }
        let bytes = previous.write().unwrap();
        fs::create_dir_all(session.stamp_path().parent().unwrap()).unwrap();
        Stamp::new(
            &session.scope,
            manifest,
            &bytes,
            &previous,
            Default::default(),
        )
        .write(&session.stamp_path())
        .unwrap();
    }
    let snapshot = || crate::checksum::entries_from_dir(&scope_dir).unwrap();
    let before = snapshot();
    let engine = Engine {
        session: &session,
        env: &env,
        adapters: &[&ClaudeAdapter],
        cache_dir: &cache,
        stamp: &session.stamp_path(),
        fetch: &FetchOptions::default(),
    };
    let run = |prompter: &FakePrompt, trust: bool, repair: bool| {
        engine
            .sync(
                &Request {
                    locked: !old_format,
                    trust,
                    repair,
                    prompter: Some(prompter),
                    ..Request::default()
                },
                || {
                    Ok((
                        manifest.into(),
                        Some(fs::read_to_string(&session.paths.lock).unwrap()),
                    ))
                },
                |_, _, _| panic!("committed path lock should not require resolution"),
            )
            .unwrap()
    };
    let no = FakePrompt {
        calls: Cell::new(0),
        accept: false,
        old_format,
        lsp_only,
        pulled,
        compact: false,
    };
    let declined = run(&no, false, false);
    assert_eq!(no.calls.get(), 1);
    assert!(declined.blocked.is_some());
    assert_eq!(before, snapshot());
    assert!(!env.state_dir.join("trust").exists());
    assert!(!env.state_dir.join("agents").exists());
    assert_eq!(session.stamp_path().exists(), stamped);
    let yes = FakePrompt {
        calls: Cell::new(0),
        accept: true,
        old_format,
        lsp_only,
        pulled,
        compact: false,
    };
    let installed = run(&yes, false, false);
    assert_eq!(yes.calls.get(), 1);
    assert!(installed.blocked.is_none() && installed.failed.is_empty());
    let installed_lock = fs::read_to_string(&session.paths.lock).unwrap();
    assert_eq!(installed_lock == lock, !old_format);
    assert!(env.state_dir.join("trust/local-approvals.json").exists());
    let calls = runner.calls().len();
    let audited = run(&yes, false, false);
    assert!(audited.audited);
    assert!(audited.notes.is_empty() && audited.warnings.is_empty());
    assert_eq!(yes.calls.get(), 1);
    assert_eq!(runner.calls().len(), calls);
    if old_format {
        return;
    }
    let trust = env.state_dir.join("trust/local-approvals.json");
    fs::remove_file(trust).unwrap();
    let compact = FakePrompt {
        calls: Cell::new(0),
        accept: false,
        old_format,
        lsp_only,
        pulled: false,
        compact: true,
    };
    let declined = run(&compact, false, true);
    assert_eq!(compact.calls.get(), 1);
    assert!(declined.blocked.is_some());
    fs::remove_file(session.stamp_path()).unwrap();
    let unattended = run(&no, true, false);
    assert!(unattended.blocked.is_none() && unattended.failed.is_empty());
    assert_eq!(no.calls.get(), 1);
    assert_eq!(fs::read_to_string(&session.paths.lock).unwrap(), lock);
}

#[test]
fn approval_prompt_for_a_hook_definition_edit_leaves_mcp_unchanged() {
    use super::trust::{self, Evidence};
    use crate::agents::{
        local_trust::LocalTrust,
        marker::{OwnedPackage, Owner},
    };

    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("cache")).unwrap();
    let make = |command: &str, helper: &[u8], powers: &str| {
        let entries = [
            Entry {
                path: "hooks/hooks.json".into(), kind: EntryKind::File,
                bytes: serde_json::to_vec(&serde_json::json!({"hooks":{"SessionStart":[{"hooks":[{"command": command}]}]}})).unwrap(),
            },
            Entry { path: ".mcp.json".into(), kind: EntryKind::File, bytes: br#"{"server":{"command":"serve"}}"#.to_vec() },
            Entry {
                path: "helper.py".into(),
                kind: EntryKind::File,
                bytes: helper.into(),
            },
            Entry {
                path: "ks.toml".into(),
                kind: EntryKind::File,
                bytes: powers.as_bytes().into(),
            },
        ];
        let mut package = package("demo", SourceId::path("demo").unwrap());
        package.version = Some("1.0.0".parse().unwrap());
        package.checksum = checksum(Domain::Tree, &entries).unwrap();
        let tree = store
            .add_tree(
                &entries,
                &package.checksum,
                NamePolicy::Host,
                Limits::default(),
            )
            .unwrap();
        let parts = crate::agents::parts::parse(&tree).unwrap();
        package.approvals =
            desired::computed_approvals(&package.name, &package.checksum, &parts, &tree)
                .unwrap()
                .into_iter()
                .map(|(approval, _)| approval)
                .collect();
        package
    };
    let original = make("original", b"original", "");
    let mut local = LocalTrust::open(dir.path()).unwrap();
    for approval in &original.approvals {
        local
            .record(&original.name, &original.source, approval)
            .unwrap();
    }
    let previous = Lock::new(vec![original.clone()]);
    let scope = ScopeId::global();
    let installed = desired::package(&original, &store, &desired::Mode::Preview).unwrap();
    let mut owner = Owner::new(Agent::Claude, &scope);
    owner
        .packages
        .push(OwnedPackage::from_desired(&scope, &installed, env!("CARGO_PKG_VERSION")).unwrap());
    let owned = Some(owner);
    let review = |mut changed: LockedPackage| {
        changed
            .approvals
            .retain(|candidate| original.approvals.contains(candidate));
        let lock = Lock::new(vec![changed]);
        let prepared = desired::prepare(&lock, &store, desired::Mode::Preview).unwrap();
        let mut wanted =
            desired::for_agent(&lock, &prepared, Agent::Claude, &Default::default()).unwrap();
        let evidence = Evidence::read(&dir.path().join("pending"), &scope).unwrap();
        let mut needed = Vec::new();
        trust::prepare(
            &scope,
            &mut wanted,
            Agent::Claude,
            trust::ReviewState {
                lock: &lock,
                owned: &owned,
                missing_grants: &Default::default(),
            },
            &local,
            &evidence,
            &mut needed,
        )
        .unwrap();
        let mut trees = super::diff::Trees::new(&store, &store);
        trust::describe_history(&mut needed, &previous, &lock, &mut trees);
        needed
    };
    let changed = make("changed", b"original", "");
    let needed = review(changed.clone());
    assert_eq!(needed.len(), 1);
    assert!(needed[0].description().contains("hook: session_start"));
    assert!(needed[0].description().contains("the definition changed"));

    let shared_edit = make("original", b"changed", "");
    let mut trees = super::diff::Trees::new(&store, &store);
    assert_eq!(
        super::diff::approvals(
            &previous,
            &Lock::new(vec![shared_edit.clone()]),
            false,
            Some(&mut trees),
            &[],
        ),
        [
            "demo's hook: session_start (hooks/hooks.json) (code shipped with this package changed since you approved 1.0.0)",
            "demo's MCP server: server (code shipped with this package changed since you approved 1.0.0)",
        ]
    );
    let needed = review(shared_edit);
    assert_eq!(needed.len(), 2);
    assert!(needed.iter().all(|part| {
        part.description()
            .ends_with("code shipped with this package changed since you approved 1.0.0")
    }));

    let powers = "[hooks.\"hooks/hooks.json:session_start:0:0\"]\nenv = ['HOME']\n";
    let needed = review(make("changed", b"changed", powers));
    let hook = needed
        .iter()
        .find(|part| part.description().contains("hook: session_start"))
        .unwrap();
    assert!(
        hook.description()
            .contains("code shipped with this package and the part's definition changed")
    );
    assert!(hook.description().contains("the declared powers changed"));
    let json = serde_json::to_value(hook).unwrap();
    assert_eq!(
        json["history"]["changed"]["reason"],
        "code_and_definition_changed"
    );
    assert_eq!(json["history"]["changed"]["powers_changed"], true);

    let needed = review(make("original", b"changed", powers));
    let hook = needed
        .iter()
        .find(|part| part.description().contains("hook: session_start"))
        .unwrap();
    assert!(
        hook.description()
            .contains("code shipped with this package changed")
    );
    assert!(hook.description().contains("the declared powers changed"));

    fs::remove_dir_all(store.tree_path(&original.checksum)).unwrap();
    let needed = review(changed);
    assert_eq!(needed.len(), 1);
    assert!(
        needed[0]
            .description()
            .contains("changed since you approved")
    );
    assert!(!needed[0].description().contains("the definition changed"));
}

#[test]
fn existing_claude_approval_does_not_confirm_codex_or_a_changed_store_tree() {
    use super::trust::{self, Case, Evidence};
    use crate::agents::{ApprovedTrust, TrustItem, local_trust::LocalTrust};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let store = Store::open(root.join("cache")).unwrap();
    let scope = ScopeId::global();
    let mut local = LocalTrust::open(root).unwrap();
    let hook = Entry {
        path: "hooks/hooks.json".into(),
        kind: EntryKind::File,
        bytes: br#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo fixture"}]}]}}"#.to_vec(),
    };
    let make = |entries: &[Entry]| {
        let mut package = package("demo", SourceId::path("demo").unwrap());
        package.checksum = checksum(Domain::Tree, entries).unwrap();
        let tree = store
            .add_tree(
                entries,
                &package.checksum,
                NamePolicy::Host,
                Limits::default(),
            )
            .unwrap();
        let parts = crate::agents::parts::parse(&tree).unwrap();
        package.approvals =
            desired::computed_approvals(&package.name, &package.checksum, &parts, &tree)
                .unwrap()
                .into_iter()
                .map(|(approval, _)| approval)
                .collect();
        package
    };
    let original = make(std::slice::from_ref(&hook));
    local
        .record(&original.name, &original.source, &original.approvals[0])
        .unwrap();
    let path = root.join("pending-grants.json");
    let mut evidence = Evidence::read(&path, &scope).unwrap();
    let check = |agent, package: &LockedPackage, local: &LocalTrust, evidence: &Evidence| {
        let lock = Lock::new(vec![package.clone()]);
        let prepared = desired::prepare(&lock, &store, desired::Mode::Preview).unwrap();
        let mut wanted = desired::for_agent(&lock, &prepared, agent, &Default::default()).unwrap();
        let mut needed = Vec::new();
        trust::prepare(
            &scope,
            &mut wanted,
            agent,
            trust::ReviewState {
                lock: &lock,
                owned: &None,
                missing_grants: &Default::default(),
            },
            local,
            evidence,
            &mut needed,
        )
        .unwrap();
        (wanted, needed)
    };
    assert_eq!(
        check(Agent::Claude, &original, &local, &evidence).1[0].case,
        Case::NewTarget
    );
    let (want, first_codex) = check(Agent::Codex, &original, &local, &evidence);
    assert_eq!(first_codex[0].case, Case::Codex);
    assert!(
        first_codex[0]
            .description()
            .contains("this hook needs a Codex trust grant")
    );
    evidence.accept(&first_codex).unwrap();
    let approved = ApprovedTrust::new(
        &scope,
        &want.packages[0],
        TrustItem {
            plugin_key: "demo@ks-global".into(),
            hook: want.packages[0].parts.hooks[0].clone(),
            command: "echo fixture".into(),
            store_checksum: original.checksum.clone(),
            needs_reprompt: false,
        },
    )
    .unwrap();
    local.confirm_hook(&approved).unwrap();
    assert!(
        check(Agent::Codex, &original, &local, &evidence)
            .1
            .is_empty()
    );
    let changed = make(&[
        hook,
        Entry {
            path: "README.md".into(),
            kind: EntryKind::File,
            bytes: b"Changed documentation".to_vec(),
        },
    ]);
    assert_eq!(original.approvals, changed.approvals);
    evidence
        .prune(&scope, &Lock::new(vec![changed.clone()]))
        .unwrap();
    assert!(!path.exists());
    let (_, needed) = check(Agent::Codex, &changed, &local, &evidence);
    assert_eq!(needed[0].case, Case::Codex);
    assert!(
        needed[0]
            .description()
            .contains("content changed since you confirmed it")
    );
}

#[test]
fn add_prompts_once_and_publishes_selected_exclusions_before_applying() {
    add_with_skip(
        "hook:session_start",
        "hooks/hooks.json",
        r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo fixture"}]}]}}"#,
    );
}

#[test]
fn skipping_an_lsp_records_the_selector_and_removes_the_server_from_the_install() {
    add_with_skip(
        "lsp:omitted",
        ".lsp.json",
        r#"{"omitted":{"command":"fixture"}}"#,
    );
}

fn add_with_skip(selector: &'static str, file: &str, contents: &str) {
    use super::{
        edit::{Add, Operation},
        trust::{Answer, Case, Needed, PartKey, Prompter},
    };
    use crate::{
        agents::env::CommandOutput,
        resolve::{lockgen::catalog_for, registry::NoRegistry},
    };
    use std::cell::Cell;

    struct Prompt(Cell<usize>, Answer, &'static str);
    impl Prompter for Prompt {
        fn confirm(&self, parts: &[Needed], skippable: &[PartKey]) -> Answer {
            self.0.set(self.0.get() + 1);
            assert_eq!(parts.len(), 2);
            assert!(parts.iter().all(|part| part.case == Case::New));
            if self.2 == "hook:session_start" {
                let mut review = Vec::new();
                super::trust::write_review_lines(
                    &mut review,
                    &crate::output::theme::Theme::plain(100),
                    parts,
                    false,
                )
                .unwrap();
                let review = String::from_utf8(review).unwrap();
                assert!(
                    review.contains("ks found none of these in the code it read."),
                    "{review}"
                );
            }
            assert_eq!(
                skippable
                    .iter()
                    .map(|key| key.selector.as_str())
                    .collect::<Vec<_>>(),
                [self.2, "mcp:kept"]
            );
            self.1.clone()
        }
    }
    struct Retry(Cell<usize>);
    impl Prompter for Retry {
        fn confirm(&self, parts: &[Needed], skippable: &[PartKey]) -> Answer {
            self.0.set(self.0.get() + 1);
            assert!(matches!(parts, [part] if part.key().selector == "mcp:kept"));
            assert!(matches!(skippable, [part] if part.selector == "mcp:kept"));
            Answer::Accepted
        }
    }

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let scope = root.join("scope");
    fs::create_dir_all(scope.join("plugin/hooks")).unwrap();
    fs::write(scope.join("plugin").join(file), contents).unwrap();
    fs::write(
        scope.join("plugin/.mcp.json"),
        br#"{"kept":{"command":"echo fixture"},"last":{},"first":{}}"#,
    )
    .unwrap();
    let runner = Arc::new(FakeRunner::with_handler(|spec| {
        let output = match spec.args.as_slice() {
            [arg] if arg == "--version" => "2.1.347",
            [plugin, list, json] if plugin == "plugin" && list == "list" && json == "--json" => {
                "[]"
            }
            args => panic!("unexpected arguments {args:?}"),
        };
        Ok(CommandOutput {
            status: 0,
            stdout: output.into(),
            stderr: String::new(),
        })
    }));
    let env = AgentEnv::new(root.join("home"), root.join("state"), runner);
    fs::create_dir_all(env.claude_dir()).unwrap();
    let session = Session::new(
        ScopePaths {
            manifest: scope.join("ks.toml"),
            lock: scope.join("ks.lock"),
        },
        ScopeId::project(&scope).unwrap(),
        &env.state_dir,
    );
    let text = "# preserve this comment\r\n[dependencies]\r\n";
    let old_lock = Lock::new(Vec::new()).write().unwrap();
    let initial =
        format!("{text}demo = {{ path = 'plugin', without = ['mcp:last', 'mcp:first'] }}\r\n");
    fs::write(&session.paths.manifest, &initial).unwrap();
    fs::write(&session.paths.lock, &old_lock).unwrap();
    let before = crate::checksum::entries_from_dir(&scope).unwrap();
    let fetch = FetchOptions::default();
    let engine = Engine {
        session: &session,
        env: &env,
        adapters: &[&ClaudeAdapter],
        cache_dir: &root.join("cache"),
        stamp: &session.stamp_path(),
        fetch: &fetch,
    };
    let run = |prompt: &dyn Prompter, trust| {
        engine.sync(
            &Request {
                operation: Operation::Add(Add {
                    specs: &[("demo".into(), None)],
                    overrides: &manifest::DependencySpec {
                        path: Some("plugin".into()),
                        ..Default::default()
                    },
                }),
                prompter: Some(prompt),
                trust,
                ..Default::default()
            },
            || {
                let manifest = fs::read_to_string(&session.paths.manifest).unwrap();
                let lock = if session.paths.lock.is_dir() {
                    old_lock.clone()
                } else {
                    fs::read_to_string(&session.paths.lock).unwrap()
                };
                Ok((manifest, Some(lock)))
            },
            |manifest, cache, old| {
                catalog_for(
                    manifest,
                    cache,
                    fetch.git.clone(),
                    &scope,
                    Box::new(NoRegistry),
                    old,
                )
            },
        )
    };
    let decline = Prompt(Cell::new(0), Answer::Declined, selector);
    let report = run(&decline, false).unwrap();
    assert_eq!(
        report.blocked.unwrap().help,
        ["choose parts to leave out at the prompt, or pass `--without <part>`"]
    );
    assert_eq!(decline.0.get(), 1);
    assert_eq!(crate::checksum::entries_from_dir(&scope).unwrap(), before);
    assert!(!session.stamp_path().exists());
    let skip = || {
        Prompt(
            Cell::new(0),
            Answer::Skip(vec![PartKey {
                package: "demo".into(),
                selector: selector.into(),
            }]),
            selector,
        )
    };
    fs::remove_file(&session.paths.lock).unwrap();
    fs::create_dir(&session.paths.lock).unwrap();
    let rejected = skip();
    assert!(run(&rejected, false).is_err());
    assert_eq!(rejected.0.get(), 1);
    let partial = fs::read_to_string(&session.paths.manifest).unwrap();
    assert!(partial.contains(selector));
    assert!(ClaudeAdapter.owned(&env, &session.scope).unwrap().is_none());
    fs::remove_dir(&session.paths.lock).unwrap();
    fs::write(&session.paths.lock, &old_lock).unwrap();

    let select = Retry(Cell::new(0));
    let report = run(&select, false).unwrap();
    assert!(report.blocked.is_none() && report.failed.is_empty());
    assert_eq!(select.0.get(), 1);
    assert_eq!(
        fs::read_to_string(&session.paths.manifest).unwrap(),
        partial
    );
    assert!(partial.starts_with(text));
    assert!(!partial.replace("\r\n", "").contains(['\r', '\n']));
    let lock = Lock::parse(&fs::read_to_string(&session.paths.lock).unwrap()).unwrap();
    let package = &lock.packages[0];
    assert_eq!(package.without, [selector, "mcp:first", "mcp:last"]);
    let manifest::Dependency::Table(spec) =
        &manifest::parse(&partial).unwrap().dependencies["demo"]
    else {
        panic!("expected a dependency table");
    };
    assert_eq!(spec.without, package.without);
    assert_eq!(report.lock.packages[0].without, package.without);
    assert!(matches!(package.approvals.as_slice(), [approval] if approval.id == "kept"));
    let installed = ClaudeAdapter.owned(&env, &session.scope).unwrap().unwrap();
    assert_eq!(installed.packages[0].without, package.without);
    let plugin = crate::agents::state::marketplace_dir(
        &env.state_dir,
        Agent::Claude,
        &session.scope,
        installed.generation,
    )
    .join("plugins/demo");
    let parts = crate::agents::parts::parse(&plugin).unwrap();
    assert!(parts.hooks.is_empty() && parts.lsp.is_empty());
    assert!(matches!(parts.mcp.as_slice(), [part] if part.id == "kept"));

    fs::remove_file(session.stamp_path()).unwrap();
    let locked = engine
        .sync(
            &Request {
                locked: true,
                ..Default::default()
            },
            || {
                Ok((
                    fs::read_to_string(&session.paths.manifest).unwrap(),
                    Some(fs::read_to_string(&session.paths.lock).unwrap()),
                ))
            },
            |_, _, _| panic!("a stable skip should not need resolution"),
        )
        .unwrap();
    assert!(locked.blocked.is_none() && locked.lock == lock);

    fs::write(&session.paths.manifest, &initial).unwrap();
    fs::write(&session.paths.lock, &old_lock).unwrap();
    fs::remove_file(session.stamp_path()).unwrap();
    let unattended = skip();
    let report = run(&unattended, true).unwrap();
    assert!(report.blocked.is_none() && report.failed.is_empty());
    assert_eq!(unattended.0.get(), 0);
    assert_eq!(report.lock.packages[0].without, ["mcp:first", "mcp:last"]);
    assert_eq!(report.lock.packages[0].approvals.len(), 2);

    fs::write(&session.paths.manifest, &initial).unwrap();
    fs::write(&session.paths.lock, &old_lock).unwrap();
    fs::remove_file(session.stamp_path()).unwrap();
    let select = skip();
    let report = run(&select, false).unwrap();
    assert!(report.blocked.is_none() && report.failed.is_empty());
    assert_eq!(select.0.get(), 1);
    assert_eq!(report.lock.packages[0].without, package.without);
    assert_eq!(report.lock.packages[0].approvals, package.approvals);
}

#[test]
fn adoption_batch_decline_preserves_scope_and_trust() {
    check_dependency_edit_trust(super::trust::Answer::Declined, false);
}

#[test]
fn adoption_batch_refuses_skipping_a_hook_or_mcp() {
    use super::trust::{Answer, PartKey};

    for selector in ["hook:session_start", "mcp:fixture"] {
        check_dependency_edit_trust(
            Answer::Skip(vec![PartKey {
                package: "demo".into(),
                selector: selector.into(),
            }]),
            false,
        );
    }
}

#[test]
fn adoption_decline_points_to_sync_for_an_unrelated_dependency() {
    check_dependency_edit_trust(super::trust::Answer::Declined, true);
}

fn check_dependency_edit_trust(answer: super::trust::Answer, unrelated: bool) {
    use super::{
        edit::{AddSpec, Operation},
        trust::{Answer, Needed, PartKey, Prompter},
    };
    use crate::{
        agents::{env::CommandOutput, marker::Owner, state::owner_path},
        resolve::{lockgen::catalog_for, registry::NoRegistry},
    };

    struct Prompt(Answer, std::cell::Cell<usize>);

    impl Prompter for Prompt {
        fn confirm(&self, parts: &[Needed], skippable: &[PartKey]) -> Answer {
            self.1.set(self.1.get() + 1);
            assert_eq!(
                parts
                    .iter()
                    .map(|part| part.key().selector)
                    .collect::<std::collections::BTreeSet<_>>(),
                ["hook:session_start".to_owned(), "mcp:fixture".to_owned()].into(),
            );
            assert!(
                skippable.is_empty(),
                "adoption offered exclusions: {skippable:?}"
            );
            self.0.clone()
        }
    }

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let scope = root.join("project");
    fs::create_dir_all(scope.join("plugin/hooks")).unwrap();
    fs::write(
        scope.join("plugin/hooks/hooks.json"),
        br#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo fixture"}]}]}}"#,
    )
    .unwrap();
    fs::write(
        scope.join("plugin/.mcp.json"),
        br#"{"mcpServers":{"fixture":{"command":"echo","args":["mcp"]}}}"#,
    )
    .unwrap();
    let runner = Arc::new(FakeRunner::with_handler(|spec| {
        assert_eq!(spec.args, ["--version"]);
        Ok(CommandOutput {
            status: 0,
            stdout: "2.1.347".into(),
            stderr: String::new(),
        })
    }));
    let env = AgentEnv::new(root.join("home"), root.join("state"), runner.clone());
    fs::create_dir_all(env.claude_dir()).unwrap();
    let session = Session::new(
        ScopePaths {
            manifest: scope.join("ks.toml"),
            lock: scope.join("ks.lock"),
        },
        ScopeId::project(&scope).unwrap(),
        &env.state_dir,
    );
    let text = "# keep this comment\n[dependencies]\n";
    let text = if unrelated {
        fs::create_dir(scope.join("plain")).unwrap();
        fs::write(scope.join("plain/SKILL.md"), "---\nname: demo\n---\n").unwrap();
        "[dependencies]\nother = { path = 'plugin' }\n"
    } else {
        text
    };
    let lock = Lock::new(Vec::new());
    let bytes = lock.write().unwrap();
    fs::write(&session.paths.manifest, text).unwrap();
    fs::write(&session.paths.lock, &bytes).unwrap();
    let stamp = session.stamp_path();
    fs::create_dir_all(stamp.parent().unwrap()).unwrap();
    Stamp::new(&session.scope, text, &bytes, &lock, BTreeMap::new())
        .write(&stamp)
        .unwrap();
    let marker = owner_path(&env.state_dir, Agent::Claude, &session.scope);
    fs::create_dir_all(marker.parent().unwrap()).unwrap();
    Owner::new(Agent::Claude, &session.scope)
        .write(&marker)
        .unwrap();
    let approvals = env.state_dir.join("trust/local-approvals.json");
    fs::create_dir_all(approvals.parent().unwrap()).unwrap();
    fs::write(&approvals, b"{ \"approvals\": [] }\n").unwrap();
    let tracked = [
        &session.paths.manifest,
        &session.paths.lock,
        &stamp,
        &approvals,
        &marker,
    ];
    let before = tracked.map(|path| fs::read(path).unwrap());

    let prompt = Prompt(answer, std::cell::Cell::new(0));
    let fetch = FetchOptions::default();
    let report = Engine {
        session: &session,
        env: &env,
        adapters: &[&ClaudeAdapter],
        cache_dir: &root.join("cache"),
        stamp: &stamp,
        fetch: &fetch,
    }
    .sync(
        &Request {
            operation: Operation::AddMany(vec![AddSpec {
                name: "demo".into(),
                marketplace: None,
                dependency: manifest::DependencySpec {
                    path: Some(if unrelated { "plain" } else { "plugin" }.into()),
                    ..Default::default()
                },
            }]),
            prompter: Some(&prompt),
            ..Default::default()
        },
        || Ok((text.into(), Some(bytes))),
        |manifest, cache, old| {
            catalog_for(
                manifest,
                cache,
                fetch.git.clone(),
                &scope,
                Box::new(NoRegistry),
                old,
            )
        },
    )
    .unwrap();

    let error = report.blocked.unwrap();
    assert_eq!(
        error.headline,
        "adoption requires approval for all executable parts"
    );
    assert_eq!(
        error
            .help
            .iter()
            .any(|line| line == "run `ks sync` first to review or skip the unrelated parts"),
        unrelated
    );
    assert_eq!(prompt.1.get(), 1);
    assert_eq!(tracked.map(|path| fs::read(path).unwrap()), before);
    assert_eq!(runner.calls().len(), 1);
}

#[test]
fn a_transitive_part_cannot_be_skipped_at_the_prompt() {
    use super::trust::{Answer, Needed, PartKey, Prompter};
    use crate::resolve::{lockgen::catalog_for, registry::NoRegistry};

    struct Decline;
    impl Prompter for Decline {
        fn confirm(&self, parts: &[Needed], skippable: &[PartKey]) -> Answer {
            assert!(matches!(parts, [part] if part.package == "helper"));
            assert!(skippable.is_empty());
            Answer::Declined
        }
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let project = root.join("project");
    fs::create_dir_all(project.join("plugin/helper")).unwrap();
    fs::write(
        project.join("plugin/ks.toml"),
        "[dependencies]\nhelper = { path = 'helper' }\n",
    )
    .unwrap();
    fs::write(
        project.join("plugin/helper/.mcp.json"),
        r#"{"server":{"command":"echo fixture"}}"#,
    )
    .unwrap();
    let runner = FakeRunner::new();
    runner.push(
        "claude",
        &["--version"],
        Ok(crate::agents::env::CommandOutput {
            status: 0,
            stdout: "2.1.347".into(),
            stderr: String::new(),
        }),
    );
    let env = AgentEnv::new(root.join("home"), root.join("state"), Arc::new(runner));
    fs::create_dir_all(env.claude_dir()).unwrap();
    let session = Session::new(
        ScopePaths {
            manifest: project.join("ks.toml"),
            lock: project.join("ks.lock"),
        },
        ScopeId::project(&project).unwrap(),
        &env.state_dir,
    );
    let text = "[dependencies]\ndemo = { path = 'plugin' }\n";
    fs::write(&session.paths.manifest, text).unwrap();
    let fetch = FetchOptions::default();
    let report = Engine {
        session: &session,
        env: &env,
        adapters: &[&ClaudeAdapter],
        cache_dir: &root.join("cache"),
        stamp: &session.stamp_path(),
        fetch: &fetch,
    }
    .sync(
        &Request {
            prompter: Some(&Decline),
            ..Default::default()
        },
        || Ok((text.into(), None)),
        |manifest, cache, old| {
            catalog_for(
                manifest,
                cache,
                fetch.git.clone(),
                &project,
                Box::new(NoRegistry),
                old,
            )
        },
    )
    .unwrap();
    let diagnostic = report.blocked.expect("declining prevents apply");
    assert!(
        diagnostic
            .help
            .iter()
            .any(|help| help.contains("ks add helper --without mcp:server"))
    );
    assert_eq!(fs::read_to_string(&session.paths.manifest).unwrap(), text);
    assert!(!session.paths.lock.exists());
}

#[test]
fn prune_keeps_the_shared_diamond_and_reachable_cycles_only() {
    let named = |name: &str, children: &[&str]| {
        let mut entry = package(name, SourceId::path(name).unwrap());
        entry.dependencies = children
            .iter()
            .map(|child| DepRef {
                name: (*child).to_owned(),
                source: SourceId::path(child).unwrap(),
            })
            .collect();
        entry
    };
    let lock = Lock::new(vec![
        named("root", &["left", "right"]),
        named("left", &["shared"]),
        named("right", &["shared"]),
        named("shared", &["left"]),
        named("orphan-a", &["orphan-b"]),
        named("orphan-b", &["orphan-a"]),
    ]);
    let manifest = manifest::parse("[dependencies]\nroot = { path = 'root' }").unwrap();
    let kept = prune(&manifest, &lock);
    assert_eq!(
        kept.packages
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<std::collections::BTreeSet<_>>(),
        ["root", "left", "right", "shared"].into_iter().collect()
    );
    let manifest = manifest::parse("[dependencies]\nright = { path = 'right' }").unwrap();
    let kept = prune(&manifest, &lock);
    assert_eq!(
        kept.packages
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<std::collections::BTreeSet<_>>(),
        ["left", "right", "shared"].into_iter().collect()
    );
}

mod registry;

struct HookRecoveryFixture {
    _home: tempfile::TempDir,
    env: AgentEnv,
    runner: Arc<FakeRunner>,
    session: Session,
}

impl HookRecoveryFixture {
    fn new(project: bool, commands: &[&str]) -> Self {
        use crate::agents::{Desired, local_trust::LocalTrust};
        use serde_json::json;

        let (home, mut env, runner, _) = crate::agents::codex::tests::fixture();
        let root = env.home.join("scope");
        let path = root.join("demo");
        fs::create_dir_all(path.join("hooks")).unwrap();
        let manifest_file = env.codex_dir().join("config.toml");
        let scope = if project {
            let scope = ScopeId::project(&root).unwrap();
            fs::write(
                &manifest_file,
                format!(
                    "[projects.{:?}]\ntrust_level = 'trusted'\n",
                    root.to_str().unwrap()
                ),
            )
            .unwrap();
            scope
        } else {
            ScopeId::global()
        };
        let loader = json!({"hooks": {"SessionStart": [{"hooks": commands.iter().map(|command| json!({"type":"command","command":command})).collect::<Vec<_>>()}]}});
        fs::write(path.join("hooks/hooks.json"), loader.to_string()).unwrap();
        let store = Store::open(env.home.join("cache")).unwrap();
        env.store = Some(store.clone());
        let mut locked = package("demo", SourceId::path("demo").unwrap());
        locked.agents = vec![Agent::Codex];
        let entries = crate::checksum::entries_from_dir(&path).unwrap();
        locked.checksum = checksum(Domain::Tree, &entries).unwrap();
        store_path_package(&locked, &root, &store).unwrap();
        let mut desired = desired::package(&locked, &store, &desired::Mode::Preview).unwrap();
        locked.approvals = desired::computed_approvals(
            &desired.name,
            &desired.checksum,
            &desired.parts,
            &desired.tree,
        )
        .unwrap()
        .into_iter()
        .map(|(approval, _)| approval)
        .collect();
        desired.approvals.clone_from(&locked.approvals);
        let mut local = LocalTrust::open(&env.state_dir).unwrap();
        for (index, (approval, hook)) in locked
            .approvals
            .iter()
            .zip(&desired.parts.hooks)
            .enumerate()
        {
            local
                .record(&locked.name, &locked.source, approval)
                .unwrap();
            let item = crate::agents::TrustItem {
                plugin_key: scope.plugin_key(&locked.name).unwrap(),
                hook: hook.clone(),
                command: commands[index].into(),
                store_checksum: locked.checksum.clone(),
                needs_reprompt: false,
            };
            local
                .confirm_hook(&crate::agents::ApprovedTrust::new(&scope, &desired, item).unwrap())
                .unwrap();
        }
        let wanted = Desired::new(vec![desired]).unwrap();
        let plan = CodexAdapter
            .plan(
                &scope,
                &wanted,
                &None,
                &Detection::classify(Agent::Codex, "0.170.0"),
            )
            .unwrap();
        let installed = CodexAdapter.apply(&env, &scope, &wanted, &plan).unwrap();
        assert!(
            installed
                .outcomes
                .iter()
                .all(|outcome| outcome.result.is_ok())
        );
        let session = Session::new(
            ScopePaths {
                manifest: root.join("ks.toml"),
                lock: root.join("ks.lock"),
            },
            scope,
            &env.state_dir,
        );
        let manifest = "[dependencies]\ndemo = { path = 'demo', agents = ['codex'] }\n";
        let lock = Lock::new(vec![locked]);
        let bytes = lock.write().unwrap();
        fs::write(&session.paths.manifest, manifest).unwrap();
        fs::write(&session.paths.lock, &bytes).unwrap();
        fs::create_dir_all(session.stamp_path().parent().unwrap()).unwrap();
        Stamp::new(
            &session.scope,
            manifest,
            &bytes,
            &lock,
            desired::kinds(&wanted.packages),
        )
        .write(&session.stamp_path())
        .unwrap();
        Self {
            _home: home,
            env,
            runner,
            session,
        }
    }

    fn sync(&self, prompt: &dyn super::trust::Prompter) -> super::engine::Report {
        use crate::{
            agents::env::RunError,
            resolve::{lockgen::catalog_for, registry::NoRegistry},
        };
        self.runner.push(
            "codex",
            &[
                "plugin",
                "list",
                "--json",
                &format!("--marketplace={}", self.session.scope.marketplace_name()),
            ],
            Err(RunError::Io("fixture omits post-apply verification".into())),
        );
        let cache = self.env.home.join("cache");
        let fetch = FetchOptions::default();
        Engine {
            session: &self.session,
            env: &self.env,
            adapters: &[&CodexAdapter],
            cache_dir: &cache,
            stamp: &self.session.stamp_path(),
            fetch: &fetch,
        }
        .sync(
            &Request {
                prompter: Some(prompt),
                ..Request::default()
            },
            || {
                Ok((
                    fs::read_to_string(&self.session.paths.manifest).unwrap(),
                    Some(fs::read_to_string(&self.session.paths.lock).unwrap()),
                ))
            },
            |manifest, cache, prior| {
                catalog_for(
                    manifest,
                    cache,
                    fetch.git.clone(),
                    self.session.manifest_dir(),
                    Box::new(NoRegistry),
                    prior,
                )
            },
        )
        .unwrap()
    }
}

struct RecoveryPrompt<F>(F);

impl<F> super::trust::Prompter for RecoveryPrompt<F>
where
    F: Fn(&[super::trust::Needed], &[super::trust::PartKey]) -> super::trust::Answer,
{
    fn confirm(
        &self,
        parts: &[super::trust::Needed],
        skippable: &[super::trust::PartKey],
    ) -> super::trust::Answer {
        (self.0)(parts, skippable)
    }
}

#[test]
fn recovering_hook_shares_one_prompt_with_a_new_package() {
    use super::trust::{Answer, Case, Needed, PartKey};
    let fixture = HookRecoveryFixture::new(false, &["echo first"]);
    let root = fixture.session.manifest_dir();
    fs::create_dir_all(root.join("new/hooks")).unwrap();
    fs::write(
        root.join("new/hooks/hooks.json"),
        r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo new"}]}]}}"#,
    )
    .unwrap();
    let manifest = &fixture.session.paths.manifest;
    let text =
        fs::read_to_string(manifest).unwrap() + "new = { path = 'new', agents = ['codex'] }\n";
    fs::write(manifest, &text).unwrap();
    let lock = &fixture.session.paths.lock;
    let lock_before = fs::read(lock).unwrap();
    let prompts = std::cell::Cell::new(0);
    let result = fixture.sync(&RecoveryPrompt(|parts: &[Needed], _: &[PartKey]| {
        prompts.set(prompts.get() + 1);
        assert!(
            parts
                .iter()
                .any(|p| p.package == "demo" && p.case == Case::Codex && p.recovering_grant)
        );
        assert!(
            parts
                .iter()
                .any(|p| p.package == "new" && p.case == Case::New)
        );
        assert_eq!(parts.len(), 2);
        Answer::Declined
    }));
    assert_eq!(prompts.get(), 1);
    let blocked = result.blocked.unwrap();
    assert_eq!(blocked.headline, "installation declined");
    assert_eq!(blocked.code, crate::ExitCode::Failure);
    assert_eq!(
        blocked.help,
        ["leave a part out with `without = [...]` in ks.toml"]
    );
    let result = fixture.sync(&RecoveryPrompt(|_: &[Needed], _: &[PartKey]| {
        Answer::Unavailable
    }));
    assert_eq!(result.blocked.unwrap().code, crate::ExitCode::Failure);
    assert_eq!(fs::read_to_string(manifest).unwrap(), text);
    assert_eq!(fs::read(lock).unwrap(), lock_before);
    assert!(!fixture.session.grant_evidence_path().exists());
}

#[test]
fn two_recovering_hooks_share_one_prompt() {
    use super::trust::{Answer, Needed, PartKey};
    let fixture = HookRecoveryFixture::new(false, &["echo first", "echo second"]);
    let prompts = std::cell::Cell::new(0);
    let result = fixture.sync(&RecoveryPrompt(|parts: &[Needed], _: &[PartKey]| {
        prompts.set(prompts.get() + 1);
        assert_eq!(parts.len(), 2);
        assert!(parts.iter().all(|part| part.recovering_grant));
        Answer::Declined
    }));
    assert_eq!(prompts.get(), 1);
    assert!(result.blocked.is_none());
    assert_eq!(result.warnings.len(), 1);
    assert_eq!(
        result.warnings[0].causes,
        ["hook: session_start (hooks/hooks.json) (2 hooks)"]
    );
}

#[test]
fn skipping_a_recovering_hook_reconciles_without_granting_it() {
    use super::trust::{Answer, Needed, PartKey};
    let fixture = HookRecoveryFixture::new(false, &["echo fixture"]);
    let prompts = std::cell::Cell::new(0);
    let result = fixture.sync(&RecoveryPrompt(|parts: &[Needed], keys: &[PartKey]| {
        prompts.set(prompts.get() + 1);
        assert_eq!(parts.len(), 1);
        assert!(parts[0].recovering_grant);
        assert!(matches!(keys, [key] if key.selector == "hook:session_start"));
        Answer::Skip(keys.to_vec())
    }));
    assert_eq!(prompts.get(), 1);
    assert!(
        result.failed.is_empty() && result.blocked.is_none(),
        "{:?}",
        result.failed
    );
    assert_eq!(result.lock.packages[0].without, ["hook:session_start"]);
    assert!(result.lock.packages[0].approvals.is_empty());
    assert!(!fixture.session.grant_evidence_path().exists());
    let owner = CodexAdapter
        .owned(&fixture.env, &fixture.session.scope)
        .unwrap()
        .unwrap();
    assert!(owner.packages[0].codex_hook_ids.is_empty());
}

#[test]
fn project_scope_reviews_a_recovering_hook() {
    use super::trust::{Answer, Needed, PartKey};
    let fixture = HookRecoveryFixture::new(true, &["echo fixture"]);
    let result = fixture.sync(&RecoveryPrompt(|parts: &[Needed], _: &[PartKey]| {
        assert!(matches!(parts, [part] if part.recovering_grant));
        Answer::Declined
    }));
    assert!(result.blocked.is_none());
    assert!(
        result.warnings[0]
            .help
            .iter()
            .any(|help| help.contains("`ks sync`"))
    );
}

#[test]
fn interrupted_recovering_hook_resumes_exact_evidence_without_a_second_prompt() {
    use super::trust::{Answer, Needed, PartKey};
    use crate::agents::env::{CommandOutput, RunError};
    use serde_json::{Value, json};

    let fixture = HookRecoveryFixture::new(false, &["echo fixture"]);
    let owner = CodexAdapter
        .owned(&fixture.env, &fixture.session.scope)
        .unwrap()
        .unwrap();
    let package = &owner.packages[0];
    let config: toml_edit::DocumentMut =
        fs::read_to_string(fixture.env.codex_dir().join("config.toml"))
            .unwrap()
            .parse()
            .unwrap();
    let source = config["marketplaces"]["ks-global"]["source"]
        .as_str()
        .unwrap();
    let generated = std::path::Path::new(source).join("plugins/demo");
    let cache = fixture
        .env
        .codex_dir()
        .join("plugins/cache/ks-global/demo/test");
    for entry in crate::checksum::entries_from_dir(&generated).unwrap() {
        let file = cache.join(entry.path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, entry.bytes).unwrap();
    }
    fixture.runner.push(
        "codex",
        &["app-server", "--stdio"],
        Err(RunError::Io("interrupted before the grant".into())),
    );
    let accepted = fixture.sync(&RecoveryPrompt(|parts: &[Needed], _: &[PartKey]| {
        assert!(matches!(parts, [part] if part.recovering_grant));
        Answer::Accepted
    }));
    assert!(!accepted.failed.is_empty());
    assert!(!accepted.hook_trust_updated);
    let pending = fixture.session.grant_evidence_path();
    let entries: Value = serde_json::from_slice(&fs::read(&pending).unwrap()).unwrap();
    let hook_id = &package.codex_hook_ids[0];
    assert_eq!(
        entries,
        json!([{
            "scope": "global",
            "plugin": package.plugin_key,
            "hook": hook_id,
            "checksum": package.store_checksum,
            "fingerprint": package.fingerprint
        }])
    );
    let hook = json!({"key":format!("{}:{hook_id}", package.plugin_key),"pluginId":package.plugin_key,"source":"plugin","sourcePath":cache.join("hooks/hooks.json"),"handlerType":"command","command":"echo fixture","trustStatus":"untrusted","currentHash":format!("sha256:{}/sha256:{}", "1".repeat(64), "2".repeat(64))});
    let reply = json!({"id":2,"result":{"data":[{"hooks":[hook]}]}});
    for _ in 0..3 {
        fixture.runner.push(
            "codex",
            &["app-server", "--stdio"],
            Ok(CommandOutput {
                stdout: format!("{reply}\n"),
                status: -1,
                stderr: String::new(),
            }),
        );
    }
    let resumed = fixture.sync(&RecoveryPrompt(|_: &[Needed], _: &[PartKey]| {
        panic!("asked again")
    }));
    assert!(
        resumed.hook_trust_updated && resumed.failed.is_empty(),
        "{:?}",
        resumed.failed
    );
    assert!(!pending.exists());
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn sandbox_generation_tracks_launcher_and_off_mode_without_changing_the_lock() {
    use crate::sandbox::generation::{NotProbed, SandboxMode};
    if SandboxMode::select(false, &NotProbed) == SandboxMode::None {
        assert_ne!(std::env::var("KS_REQUIRE_SANDBOX").as_deref(), Ok("1"));
        return;
    }
    use crate::{
        agents::{env::CommandOutput, state::marketplace_dir},
        checksum::entries_from_dir,
        exec_support::write_executable,
    };
    use serde_json::{Value, json};

    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    let source = root.join("plugin");
    fs::create_dir_all(source.join("hooks")).unwrap();
    fs::write(
        source.join("hooks/hooks.json"),
        json!({"hooks":{"PreToolUse":[{"hooks":[
            {"command":"\"${CLAUDE_PLUGIN_ROOT}/guard\" 'a b'"},
            {"command":"/bin/echo plain"},
            {"command":"/bin/cat '${user_config.key}' | /bin/cat"}
        ]}]}})
        .to_string(),
    )
    .unwrap();
    fs::write(
        source.join(".mcp.json"),
        br#"{"stdio":{"command":"node","args":["server.js"]},"plain":{"command":"node"},"remote":{"type":"http","url":"https://example.org","headersHelper":"/bin/cat '${user_config.header}'"}}"#,
    )
    .unwrap();
    fs::write(
        source.join("ks.toml"),
        "[hooks.'hooks/hooks.json:pre_tool_use:0:0']\n[hooks.'hooks/hooks.json:pre_tool_use:0:2']\n[mcp.stdio]\nenv = ['KEEP']\n[mcp.remote]\n",
    )
    .unwrap();
    let cache = root.join("cache");
    let store = Store::open(&cache).unwrap();
    let mut locked = package("demo", SourceId::path("plugin").unwrap());
    locked.agents = vec![Agent::Claude];
    let original = entries_from_dir(&source).unwrap();
    locked.checksum = checksum(Domain::Tree, &original).unwrap();
    store_path_package(&locked, &root, &store).unwrap();
    let tree = store.tree_path(&locked.checksum);
    locked.approvals = desired::computed_approvals(
        "demo",
        &locked.checksum,
        &crate::agents::parts::parse(&tree).unwrap(),
        &tree,
    )
    .unwrap()
    .into_iter()
    .map(|(approval, _)| approval)
    .collect();
    let lock = Lock::new(vec![locked]).write().unwrap();
    let runner = Arc::new(FakeRunner::with_handler(|spec| {
        let arguments = spec.args.iter().map(String::as_str).collect::<Vec<_>>();
        let stdout = match arguments.as_slice() {
            ["--version"] => "2.1.347",
            ["plugin", "list", "--json"] => "[]",
            args => panic!("unexpected arguments {args:?}"),
        };
        Ok(CommandOutput {
            status: 0,
            stdout: stdout.into(),
            stderr: String::new(),
        })
    }));
    let env = AgentEnv::new(root.join("home"), root.join("state"), runner.clone());
    fs::create_dir_all(env.claude_dir()).unwrap();
    let scope = ScopeId::project(&root).unwrap();
    let session = Session::new(
        ScopePaths {
            manifest: root.join("ks.toml"),
            lock: root.join("ks.lock"),
        },
        scope,
        &env.state_dir,
    );
    let manifest = "[dependencies]\ndemo={path='plugin',agents=['claude']}\n";
    fs::write(&session.paths.manifest, manifest).unwrap();
    fs::write(&session.paths.lock, &lock).unwrap();
    let check_lock_command = || {
        let test = std::env::current_exe().unwrap();
        let binary = test.parent().unwrap().parent().unwrap().join("ks");
        if binary.is_file() {
            let output = std::process::Command::new(binary)
                .args(["lock", "--locked", "--quiet"])
                .env_clear()
                .env("HOME", &env.home)
                .env("PATH", "/usr/bin:/bin")
                .env("KNACKSACK_CONFIG_DIR", root.join("config"))
                .env("KNACKSACK_STATE_DIR", &env.state_dir)
                .env("KNACKSACK_CACHE_DIR", &cache)
                .current_dir(&root)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(output.stdout.is_empty());
        }
        assert_eq!(fs::read_to_string(&session.paths.lock).unwrap(), lock);
    };
    check_lock_command();
    let engine = Engine {
        session: &session,
        env: &env,
        adapters: &[&ClaudeAdapter],
        cache_dir: &cache,
        stamp: &session.stamp_path(),
        fetch: &FetchOptions::default(),
    };
    let launcher = root.join("launcher");
    write_executable(&launcher, "#!/bin/sh\nexit 0\n");
    use std::cell::Cell;
    struct Probe<'a>(&'a Cell<usize>, &'a Cell<bool>);
    impl crate::sync::engine::SandboxProbe for Probe<'_> {
        fn usable(&self) -> bool {
            self.0.set(self.0.get() + 1);
            self.1.get()
        }
    }
    let calls = Cell::new(0);
    let usable = Cell::new(true);
    let probe = Probe(&calls, &usable);
    use crate::sandbox::capability::{Capability, Os};
    let abi = Cell::new(8);
    let run = |off| {
        let result = engine
            .sync(
                &Request {
                    locked: true,
                    trust: true,
                    no_sandbox: off,
                    sandbox_probe: Some(&probe),
                    sandbox_capability: Some(Capability {
                        os: Os::Linux,
                        landlock_abi: Some(abi.get()),
                        sandbox_exec: false,
                    }),
                    raw_hook_ids: true,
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
        assert_eq!(entries_from_dir(&tree).unwrap(), original);
        let owner = ClaudeAdapter.owned(&env, &session.scope).unwrap().unwrap();
        let generated = marketplace_dir(
            &env.state_dir,
            Agent::Claude,
            &session.scope,
            owner.generation,
        )
        .join("plugins/demo");
        (result, owner, generated)
    };
    let (report, first, generated) = run(false);
    assert_eq!(calls.get(), 1);
    let warnings: Vec<_> = report
        .warnings
        .iter()
        .filter(|warning| warning.headline.contains("without the sandbox"))
        .collect();
    assert_eq!(warnings.len(), 1, "{:?}", report.warnings);
    assert!(warnings[0].headline.contains("demo"));
    for id in ["hooks/hooks.json:pre_tool_use:0:2", "remote"] {
        assert!(
            warnings[0].causes.iter().any(|cause| cause.contains(id)),
            "{warnings:?}"
        );
    }
    assert!(
        warnings[0]
            .help
            .iter()
            .any(|help| help.contains("exec form"))
    );
    let hook: Value =
        serde_json::from_slice(&fs::read(generated.join("hooks/hooks.json")).unwrap()).unwrap();
    let mcp: Value =
        serde_json::from_slice(&fs::read(generated.join(".mcp.json")).unwrap()).unwrap();
    let command = hook["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap();
    println!("Claude hook: {command}");
    println!("Claude MCP: {}", mcp["stdio"]);
    let link = env.state_dir.join("bin/ks");
    assert!(command.starts_with(&format!("'{}' exec --powers ", link.display())));
    assert!(command.contains(" --blocking -- "));
    assert_eq!(mcp["stdio"]["command"], link.to_str().unwrap());
    assert_eq!(mcp["plain"], json!({"command":"node"}));
    assert_eq!(
        hook["hooks"]["PreToolUse"][0]["hooks"][1]["command"],
        "/bin/echo plain"
    );
    assert_eq!(fs::read_link(&link).unwrap(), launcher);
    let count = runner.calls().len();
    assert!(run(false).0.audited);
    assert_eq!(runner.calls().len(), count);
    assert_eq!(calls.get(), 1);
    abi.set(3);
    let audited = run(false).0;
    assert!(audited.audited);
    let mcp = audited
        .sandbox
        .iter()
        .find(|row| row["id"] == "stdio")
        .unwrap();
    assert_eq!(mcp["sandbox"]["reason"], "linux_tcp_unavailable");
    let stamp_path = session.stamp_path();
    let mut old: Value = serde_json::from_slice(&fs::read(&stamp_path).unwrap()).unwrap();
    old.as_object_mut().unwrap().remove("sandbox_inputs");
    old.as_object_mut().unwrap().remove("sandbox_agents");
    old["sandbox_status"] = json!([{"sandbox": {"mode":"enforced"}}]);
    fs::write(&stamp_path, serde_json::to_vec(&old).unwrap()).unwrap();
    assert_eq!(run(false).0.sandbox, audited.sandbox);
    old.as_object_mut().unwrap().remove("sandbox_status");
    fs::write(&stamp_path, serde_json::to_vec(&old).unwrap()).unwrap();
    let migrated = run(false).0;
    assert!(migrated.audited);
    assert_eq!(migrated.sandbox, audited.sandbox);
    assert_eq!(runner.calls().len(), count);
    assert_eq!(calls.get(), 1);
    let replaced = root.join("replacement");
    write_executable(&replaced, "#!/bin/sh\nexit 1\n");
    fs::rename(&replaced, &launcher).unwrap();
    let (_, second, _) = run(false);
    assert!(second.generation > first.generation);
    assert_eq!(calls.get(), 2);
    let replaced = root.join("replacement");
    write_executable(&replaced, "#!/bin/sh\nexit 71\n");
    fs::rename(&replaced, &launcher).unwrap();
    usable.set(false);
    let (failed_probe, retained, _) = run(false);
    assert_eq!(retained.generation, second.generation);
    assert!(
        failed_probe
            .warnings
            .iter()
            .any(|warning| warning.headline.contains("sandboxing is off"))
    );
    assert_eq!(calls.get(), 3);
    let (_, off, generated) = run(true);
    assert_eq!(calls.get(), 3);
    assert!(off.generation > second.generation);
    assert_eq!(
        serde_json::to_value(&off).unwrap()["packages"][0]["sandbox"],
        "off"
    );
    assert_eq!(
        fs::read(generated.join("hooks/hooks.json")).unwrap(),
        fs::read(tree.join("hooks/hooks.json")).unwrap()
    );
    let (failed_probe, unwrapped, _) = run(false);
    assert_eq!(calls.get(), 4);
    assert_eq!(failed_probe.warnings.len(), 1);
    assert!(
        failed_probe.warnings[0]
            .headline
            .contains("sandboxing is off")
    );
    assert_eq!(unwrapped.packages[0].sandbox, SandboxMode::Off);
    usable.set(true);
    assert!(run(false).1.generation > off.generation);
    assert_eq!(calls.get(), 5);
    check_lock_command();

    fs::remove_file(&link).unwrap();
    fs::write(&link, b"existing file").unwrap();
    let error = engine
        .sync(
            &Request {
                launcher_exe: Some(&launcher),
                ..Request::default()
            },
            || Ok((manifest.into(), Some(lock.clone()))),
            |_, _, _| panic!("existing lock must satisfy manifest"),
        )
        .err()
        .expect("sync refuses an occupied launcher path");
    assert!(
        error
            .causes
            .iter()
            .any(|cause| cause.contains("non-symlink"))
    );
    assert_eq!(fs::read(&link).unwrap(), b"existing file");
}
