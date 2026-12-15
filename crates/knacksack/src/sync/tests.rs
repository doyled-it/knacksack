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
    fs::write(&path, text.replace("\"schema\":1", "\"schema\":999")).unwrap();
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
