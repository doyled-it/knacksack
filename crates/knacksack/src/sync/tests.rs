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
    let full_set = desired::for_agent(&lock, &full, Agent::Claude).unwrap();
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
    let light_set = desired::for_agent(&lock, &light, Agent::Claude).unwrap();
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
    assert!(!cache.exists());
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
fn committed_lock_prompts_once_before_writes_and_acceptance_preserves_lock_bytes() {
    use super::trust::{Answer, Case, Needed, Prompter};
    use crate::agents::env::CommandOutput;
    use std::cell::Cell;

    struct FakePrompt {
        calls: Cell<usize>,
        accept: bool,
    }
    impl Prompter for FakePrompt {
        fn confirm(&self, needed: &[Needed]) -> Answer {
            self.calls.set(self.calls.get() + 1);
            assert_eq!(needed.len(), 2);
            assert!(needed.iter().all(|part| part.case == Case::Local));
            assert!(
                needed
                    .iter()
                    .any(|part| part.description().contains("SessionStart")
                        && part.description().contains("echo fixture"))
            );
            assert!(needed.iter().any(
                |part| part.description().contains("https://example.test/mcp")
                    && part.description().contains("powers not declared")
            ));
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
    fs::create_dir_all(plugin.join("hooks")).unwrap();
    fs::write(
        plugin.join("hooks/hooks.json"),
        br#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo fixture"}]}]}}"#,
    )
    .unwrap();
    fs::write(
        plugin.join(".mcp.json"),
        br#"{"remote":{"url":"https://example.test/mcp"}}"#,
    )
    .unwrap();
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
    let run = |prompter: &FakePrompt, trust: bool| {
        engine
            .sync(
                &Request {
                    locked: true,
                    trust,
                    prompter: Some(prompter),
                    ..Request::default()
                },
                || Ok((manifest.into(), Some(lock.clone()))),
                |_, _, _| panic!("committed path lock should not require resolution"),
            )
            .unwrap()
    };
    let no = FakePrompt {
        calls: Cell::new(0),
        accept: false,
    };
    let declined = run(&no, false);
    assert_eq!(no.calls.get(), 1);
    assert!(declined.blocked.is_some());
    assert_eq!(before, snapshot());
    assert!(!env.state_dir.join("trust").exists());
    assert!(!env.state_dir.join("agents").exists());
    assert!(!session.stamp_path().exists());
    let yes = FakePrompt {
        calls: Cell::new(0),
        accept: true,
    };
    let installed = run(&yes, false);
    assert_eq!(yes.calls.get(), 1);
    assert!(installed.blocked.is_none() && installed.failed.is_empty());
    assert_eq!(fs::read_to_string(&session.paths.lock).unwrap(), lock);
    assert!(env.state_dir.join("trust/local-approvals.json").exists());
    let calls = runner.calls().len();
    assert!(run(&yes, false).audited);
    assert_eq!(yes.calls.get(), 1);
    assert_eq!(runner.calls().len(), calls);
    let trust = env.state_dir.join("trust/local-approvals.json");
    fs::remove_file(trust).unwrap();
    fs::remove_file(session.stamp_path()).unwrap();
    let unattended = run(&no, true);
    assert!(unattended.blocked.is_none() && unattended.failed.is_empty());
    assert_eq!(no.calls.get(), 1);
    assert_eq!(fs::read_to_string(&session.paths.lock).unwrap(), lock);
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
        let mut wanted = desired::for_agent(&lock, &prepared, agent).unwrap();
        let mut needed = Vec::new();
        trust::prepare(
            &scope,
            &mut wanted,
            agent,
            &lock,
            local,
            evidence,
            &mut needed,
        )
        .unwrap();
        (wanted, needed)
    };
    assert!(
        check(Agent::Claude, &original, &local, &evidence)
            .1
            .is_empty()
    );
    let (want, first_codex) = check(Agent::Codex, &original, &local, &evidence);
    assert_eq!(first_codex[0].case, Case::Codex);
    assert!(
        first_codex[0]
            .description()
            .contains("this hook has not been confirmed for Codex on this machine")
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
fn add_prompts_once_and_decline_preserves_the_manifest_and_lock() {
    use super::{
        edit::{Add, Operation},
        trust::{Answer, Case, Needed, Prompter},
    };
    use crate::{
        agents::env::CommandOutput,
        resolve::{lockgen::catalog_for, registry::NoRegistry},
    };
    use std::cell::Cell;

    struct Prompt(Cell<usize>, Answer);
    impl Prompter for Prompt {
        fn confirm(&self, parts: &[Needed]) -> Answer {
            self.0.set(self.0.get() + 1);
            assert!(matches!(parts, [part] if part.case == Case::New));
            match self.1 {
                Answer::Accepted => Answer::Accepted,
                _ => Answer::Declined,
            }
        }
    }

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let scope = root.join("scope");
    fs::create_dir_all(scope.join("plugin/hooks")).unwrap();
    fs::write(
        scope.join("plugin/hooks/hooks.json"),
        br#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo fixture"}]}]}}"#,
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
    let text = "# preserve this comment\n[dependencies]\n";
    let old_lock = Lock::new(Vec::new()).write().unwrap();
    fs::write(&session.paths.manifest, text).unwrap();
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
    let run = |prompt: &Prompt| {
        engine
            .sync(
                &Request {
                    operation: Operation::Add(Add {
                        specs: &[("demo".into(), None)],
                        overrides: &manifest::DependencySpec {
                            path: Some("plugin".into()),
                            ..Default::default()
                        },
                    }),
                    prompter: Some(prompt),
                    ..Default::default()
                },
                || Ok((text.into(), Some(old_lock.clone()))),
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
            .unwrap()
    };
    let decline = Prompt(Cell::new(0), Answer::Declined);
    let report = run(&decline);
    assert!(report.blocked.is_some());
    assert_eq!(decline.0.get(), 1);
    assert_eq!(crate::checksum::entries_from_dir(&scope).unwrap(), before);
    assert!(!session.stamp_path().exists());
    let accept = Prompt(Cell::new(0), Answer::Accepted);
    let report = run(&accept);
    assert!(report.blocked.is_none() && report.failed.is_empty());
    assert_eq!(accept.0.get(), 1);
    assert!(
        fs::read_to_string(&session.paths.manifest)
            .unwrap()
            .contains("demo")
    );
    assert_eq!(report.lock.packages[0].approvals.len(), 1);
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

#[test]
fn registry_policy_controls_install_and_the_opt_out_still_checks_cached_checksums() {
    use crate::{
        ExitCode,
        agents::{AdapterError, Applied, Desired, Owned, Plan, Verification, env::CommandOutput},
        registry::{PackageFile, PackageKey, YankKind},
        resolve::{
            recheck::RegistryCheck,
            registry::{RegistryProvider, RegistryProviderError},
        },
    };
    use std::cell::Cell;

    struct Registry {
        file: PackageFile,
        calls: Cell<usize>,
        offline: bool,
        malware_at: usize,
    }
    impl RegistryProvider for Registry {
        fn refresh(&self) -> Result<(), RegistryProviderError> {
            self.calls.set(self.calls.get() + 1);
            if self.offline {
                return Err(RegistryProviderError::Unreachable(
                    "connection refused".into(),
                ));
            }
            Ok(())
        }
        fn package(&self, key: &PackageKey) -> Result<Option<PackageFile>, RegistryProviderError> {
            assert_eq!(key, &self.file.key);
            let mut file = self.file.clone();
            if self.calls.get() >= self.malware_at {
                file.versions
                    .get_mut(&"1.0.0".parse().unwrap())
                    .unwrap()
                    .yank = Some(YankKind::Malware);
            }
            Ok(Some(file))
        }
    }

    struct NoNetwork;
    impl RegistryProvider for NoNetwork {
        fn refresh(&self) -> Result<(), RegistryProviderError> {
            panic!("unexpected registry refresh")
        }
        fn package(&self, _: &PackageKey) -> Result<Option<PackageFile>, RegistryProviderError> {
            panic!("unexpected registry package read")
        }
    }

    struct CurrentCodex(Owned);
    impl Adapter for CurrentCodex {
        fn agent(&self) -> Agent {
            Agent::Codex
        }
        fn detect(&self, _: &AgentEnv) -> Result<Detection, AdapterError> {
            Ok(Detection::unavailable(Agent::Codex))
        }
        fn owned(&self, _: &AgentEnv, _: &ScopeId) -> Result<Owned, AdapterError> {
            Ok(self.0.clone())
        }
        fn current(&self, _: &AgentEnv, _: &ScopeId, _: &Desired) -> Result<Current, AdapterError> {
            Ok(Current::Yes)
        }
        fn plan(
            &self,
            _: &ScopeId,
            _: &Desired,
            _: &Owned,
            _: &Detection,
        ) -> Result<Plan, AdapterError> {
            Ok(Plan::default())
        }
        fn apply(
            &self,
            _: &AgentEnv,
            _: &ScopeId,
            _: &Desired,
            _: &Plan,
        ) -> Result<Applied, AdapterError> {
            panic!("current agent must not apply")
        }
        fn verify(
            &self,
            _: &AgentEnv,
            _: &ScopeId,
            _: &Owned,
        ) -> Result<Verification, AdapterError> {
            panic!("current agent must not verify")
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cache = root.join("cache");
    let store = Store::open(&cache).unwrap();
    let entry = bare_skill();
    let tree = checksum(Domain::Tree, std::slice::from_ref(&entry)).unwrap();
    store
        .add_tree(&[entry], &tree, NamePolicy::Host, Limits::default())
        .unwrap();
    let key = "team/alpha".parse().unwrap();
    let mut file = PackageFile::parse(
        &key,
        include_str!("../../tests/fixtures/registry/good.jsonl"),
    )
    .unwrap();
    let version = "1.0.0".parse().unwrap();
    let release = file.versions.get_mut(&version).unwrap();
    release.record.checksum = tree.clone();
    release.yank = Some(YankKind::Yank);
    let mut alpha = package("alpha", release.record.source.clone());
    alpha.version = Some(version.clone());
    alpha.via = Some(format!("registry:{key}"));
    alpha.commit = Some(release.record.commit.clone());
    alpha.checksum = tree.clone();
    let lock = Lock::new(vec![alpha.clone()]);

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
    let env = AgentEnv::new(root.join("home"), root.join("state"), runner);
    fs::create_dir_all(env.claude_dir()).unwrap();
    let session = Session::new(
        ScopePaths {
            manifest: root.join("ks.toml"),
            lock: root.join("ks.lock"),
        },
        ScopeId::global(),
        &env.state_dir,
    );
    let manifest = "[dependencies]\nalpha = { registry = 'team/alpha' }\n";
    let bytes = lock.write().unwrap();
    fs::write(&session.paths.manifest, manifest).unwrap();
    fs::write(&session.paths.lock, &bytes).unwrap();

    let fetch = FetchOptions::default();
    let stamp = session.stamp_path();
    let engine = Engine {
        session: &session,
        env: &env,
        adapters: &[&ClaudeAdapter],
        cache_dir: &cache,
        stamp: &stamp,
        fetch: &fetch,
    };
    let run = |engine: &Engine<'_>,
               registry: &dyn RegistryProvider,
               skip,
               lock: &str,
               text: &str,
               add| {
        let recheck = RegistryCheck {
            provider: registry,
            skip,
        };
        let specs = [("alpha".to_owned(), None)];
        let overrides = manifest::DependencySpec::default();
        let operation = if add {
            super::edit::Operation::Add(super::edit::Add {
                specs: &specs,
                overrides: &overrides,
            })
        } else {
            super::edit::Operation::Sync
        };
        engine.sync(
            &Request {
                recheck: Some(&recheck),
                operation,
                ..Request::default()
            },
            || Ok((text.to_owned(), Some(lock.to_owned()))),
            |_, _, _| panic!("the existing lock satisfies the manifest"),
        )
    };
    for (offline, malware_at, expected) in [
        (true, usize::MAX, "could not check the registry for yanks"),
        (false, 1, "malware"),
        (false, 2, "malware"),
    ] {
        let registry = Registry {
            file: file.clone(),
            calls: Cell::new(0),
            offline,
            malware_at,
        };
        let Err(error) = run(&engine, &registry, false, &bytes, manifest, !offline) else {
            panic!("expected failed recheck");
        };
        assert_eq!(error.code, ExitCode::Failure);
        assert!(format!("{} {:?}", error.headline, error.causes).contains(expected));
        assert_eq!(
            fs::read_to_string(&session.paths.manifest).unwrap(),
            manifest
        );
        assert_eq!(fs::read_to_string(&session.paths.lock).unwrap(), bytes);
        assert!(!stamp.exists());
        assert!(ClaudeAdapter.owned(&env, &session.scope).unwrap().is_none());
    }

    let provider = Registry {
        file: file.clone(),
        calls: Cell::new(0),
        offline: false,
        malware_at: usize::MAX,
    };
    let report = run(&engine, &provider, false, &bytes, manifest, false).unwrap();
    assert!(report.installed.contains("alpha"));
    assert_eq!(
        report
            .warnings
            .iter()
            .filter(|warning| warning.headline.contains("is yanked"))
            .count(),
        1
    );
    assert_eq!(provider.calls.get(), 2);
    let codex = CurrentCodex(ClaudeAdapter.owned(&env, &session.scope).unwrap());
    fs::create_dir_all(env.codex_dir()).unwrap();
    let both_adapters: [&dyn Adapter; 2] = [&ClaudeAdapter, &codex];
    let two = Engine {
        adapters: &both_adapters,
        ..engine
    };
    assert!(
        run(&two, &NoNetwork, false, &bytes, manifest, false)
            .unwrap()
            .audited
    );
    fs::remove_file(&stamp).unwrap();
    assert!(
        !run(&two, &NoNetwork, false, &bytes, manifest, false)
            .unwrap()
            .audited
    );

    let added_skill = Entry {
        bytes: b"another skill".to_vec(),
        ..bare_skill()
    };
    let added_checksum = checksum(Domain::Tree, std::slice::from_ref(&added_skill)).unwrap();
    store
        .add_tree(
            &[added_skill],
            &added_checksum,
            NamePolicy::Host,
            Limits::default(),
        )
        .unwrap();
    let mut beta = alpha.clone();
    beta.checksum = added_checksum;
    beta.name = "beta".into();
    beta.source = "git+https://github.com/team/beta".parse().unwrap();
    beta.via = Some("registry:team/beta".into());
    let mut gamma = beta.clone();
    gamma.name = "gamma".into();
    gamma.source = "git+https://github.com/team/gamma".parse().unwrap();
    gamma.via = Some("registry:team/gamma".into());
    let expanded = Lock::new(vec![alpha, beta, gamma]).write().unwrap();
    let expanded_manifest = format!(
        "{manifest}beta = {{ registry = 'team/beta' }}\ngamma = {{ registry = 'team/gamma' }}\n"
    );
    fs::write(&session.paths.manifest, &expanded_manifest).unwrap();
    fs::write(&session.paths.lock, &expanded).unwrap();
    // Rebuilding the marketplace also reads the current package from cache.
    fs::write(store.tree_path(&tree).join("SKILL.md"), "tampered").unwrap();
    let Err(error) = run(
        &engine,
        &NoNetwork,
        true,
        &expanded,
        &expanded_manifest,
        false,
    ) else {
        panic!("expected a checksum failure");
    };
    assert!(
        error.headline.contains("store") || error.headline.contains("checksum"),
        "{error:?}"
    );
    fs::write(store.tree_path(&tree).join("SKILL.md"), bare_skill().bytes).unwrap();
    let report = run(
        &engine,
        &NoNetwork,
        true,
        &expanded,
        &expanded_manifest,
        false,
    )
    .unwrap();
    let skipped: Vec<_> = report
        .warnings
        .iter()
        .filter(|warning| warning.headline.contains("recheck skipped"))
        .collect();
    assert_eq!(skipped.len(), 1);
    assert_eq!(skipped[0].causes, ["beta", "gamma"]);
    assert_eq!(
        report.installed.iter().cloned().collect::<Vec<_>>(),
        ["beta", "gamma"]
    );
}
