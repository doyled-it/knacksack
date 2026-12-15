use std::{collections::BTreeMap, fs, sync::Arc};

use crate::{
    agents::{
        Adapter, AdapterError, Agent, AgentEnv, Applied, Current, Desired, Detection, Owned,
        OwnerIdentity, Plan, ScopeId, Verification,
        env::FakeRunner,
        marker::{OwnedPackage, Owner},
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
    fs::write(&path, "{").unwrap();
    assert!(!matches(&bytes));
    stamp.write(&path).unwrap();
    fs::write(root.join("skill/SKILL.md"), "Another skill").unwrap();
    assert!(!matches(&bytes));
}

struct Installed(Owner);

impl Adapter for Installed {
    fn agent(&self) -> Agent {
        Agent::Claude
    }

    fn owned(&self, _: &AgentEnv, _: &ScopeId) -> Result<Owned, AdapterError> {
        Ok(Some(self.0.clone()))
    }

    fn detect(&self, env: &AgentEnv) -> Result<Detection, AdapterError> {
        let _ = env
            .runner
            .run(&env.spec("claude", vec!["--version".into()]));
        panic!("no detection on the fast path");
    }

    fn plan(
        &self,
        _: &ScopeId,
        _: &Desired,
        _: &Owned,
        _: &Detection,
    ) -> Result<Plan, AdapterError> {
        panic!("no plan on the fast path");
    }

    fn apply(
        &self,
        _: &AgentEnv,
        _: &ScopeId,
        _: &Desired,
        _: &Plan,
    ) -> Result<Applied, AdapterError> {
        panic!("no apply on the fast path");
    }

    fn verify(&self, _: &AgentEnv, _: &ScopeId, _: &Owned) -> Result<Verification, AdapterError> {
        panic!("no verification on the fast path");
    }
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
    let lock = Lock::new(vec![package]);
    let scope = ScopeId::global();
    let full = desired::prepare(&lock, &store, desired::Mode::Full).unwrap();
    let kinds = desired::kinds(&full);
    let full_set = desired::for_agent(&lock, &full, Agent::Claude).unwrap();
    let mut owner = Owner::new(Agent::Claude, &scope);
    owner.packages.push(
        OwnedPackage::from_desired(&scope, &full_set.packages[0], env!("CARGO_PKG_VERSION"))
            .unwrap(),
    );
    fs::remove_dir_all(&cache).unwrap();
    let light = desired::prepare(&lock, &store, desired::Mode::Light(&kinds)).unwrap();
    let light_set = desired::for_agent(&lock, &light, Agent::Claude).unwrap();
    let id = OwnerIdentity::new(Agent::Claude, &scope);
    assert_eq!(owner.is_current(&full_set, &id), Current::Yes);
    assert_eq!(owner.is_current(&light_set, &id), Current::Yes);

    let state = root.join("state");
    let runner = Arc::new(FakeRunner::with_handler(|_| {
        panic!("fast sync started a command")
    }));
    let env = AgentEnv::new(root.into(), state.clone(), runner.clone());
    fs::create_dir_all(env.claude_dir()).unwrap();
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
        adapters: &[&Installed(owner)],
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
