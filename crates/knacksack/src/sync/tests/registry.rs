use super::*;
use std::{cell::Cell, path::PathBuf};

use crate::{
    ExitCode,
    agents::{AdapterError, Applied, Desired, Owned, Plan, Verification, env::CommandOutput},
    output::diagnostic::Diagnostic,
    registry::{PackageFile, PackageKey, YankKind},
    resolve::{
        recheck::RegistryCheck,
        registry::{RegistryProvider, RegistryProviderError},
    },
    sync::{
        edit::{Add, Operation},
        engine::Report,
    },
};

const MANIFEST: &str = "[dependencies]\nalpha = { registry = 'team/alpha' }\n";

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
    fn verify(&self, _: &AgentEnv, _: &ScopeId, _: &Owned) -> Result<Verification, AdapterError> {
        panic!("current agent must not verify")
    }
}

struct World {
    dir: tempfile::TempDir,
    alpha: LockedPackage,
    file: PackageFile,
    env: AgentEnv,
    session: Session,
    cache: PathBuf,
    stamp: PathBuf,
    store: Store,
    fetch: FetchOptions,
}

impl World {
    fn new() -> Self {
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
            include_str!("../../../tests/fixtures/registry/good.jsonl"),
        )
        .unwrap();
        let version = "1.0.0".parse().unwrap();
        let release = file.versions.get_mut(&version).unwrap();
        release.record.checksum = tree.clone();
        release.yank = Some(YankKind::Yank);
        let mut alpha = package("alpha", release.record.source.clone());
        alpha.version = Some(version);
        alpha.via = Some(format!("registry:{key}"));
        alpha.commit = Some(release.record.commit.clone());
        alpha.checksum = tree;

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
        let stamp = session.stamp_path();
        let world = Self {
            dir,
            alpha,
            file,
            env,
            session,
            cache,
            stamp,
            store,
            fetch: FetchOptions::default(),
        };
        world.inputs(MANIFEST, std::slice::from_ref(&world.alpha));
        world
    }

    fn inputs(&self, manifest: &str, packages: &[LockedPackage]) -> String {
        let lock = Lock::new(packages.to_vec()).write().unwrap();
        fs::write(&self.session.paths.manifest, manifest).unwrap();
        fs::write(&self.session.paths.lock, &lock).unwrap();
        lock
    }

    fn registry(&self, malware_at: usize, offline: bool) -> Registry {
        Registry {
            file: self.file.clone(),
            calls: Cell::new(0),
            offline,
            malware_at,
        }
    }

    fn engine<'a>(&'a self, adapters: &'a [&'a dyn Adapter]) -> Engine<'a> {
        Engine {
            session: &self.session,
            env: &self.env,
            adapters,
            cache_dir: &self.cache,
            stamp: &self.stamp,
            fetch: &self.fetch,
        }
    }

    fn sync(&self, registry: &dyn RegistryProvider) -> Report {
        self.run(
            &self.engine(&[&ClaudeAdapter]),
            registry,
            false,
            Operation::Sync,
        )
        .unwrap()
    }

    fn run(
        &self,
        engine: &Engine<'_>,
        registry: &dyn RegistryProvider,
        skip: bool,
        operation: Operation<'_>,
    ) -> Result<Report, Diagnostic> {
        let invocation = operation.invocation(true);
        let recheck = RegistryCheck {
            provider: registry,
            skip,
            command: &invocation,
        };
        engine.sync(
            &Request {
                recheck: Some(&recheck),
                operation,
                ..Request::default()
            },
            || {
                Ok((
                    fs::read_to_string(&self.session.paths.manifest).unwrap(),
                    Some(fs::read_to_string(&self.session.paths.lock).unwrap()),
                ))
            },
            |_, _, _| panic!("the existing lock satisfies the manifest"),
        )
    }

    fn assert_blocked(&self, registry: &Registry, operation: Operation<'_>, expected: &str) {
        let manifest = fs::read(&self.session.paths.manifest).unwrap();
        let lock = fs::read(&self.session.paths.lock).unwrap();
        let error = self
            .run(&self.engine(&[&ClaudeAdapter]), registry, false, operation)
            .err()
            .expect("expected failed recheck");
        assert_eq!(error.code, ExitCode::Failure);
        assert!(format!("{} {:?}", error.headline, error.causes).contains(expected));
        assert_eq!(fs::read(&self.session.paths.manifest).unwrap(), manifest);
        assert_eq!(fs::read(&self.session.paths.lock).unwrap(), lock);
        assert!(!self.stamp.exists());
        assert!(
            ClaudeAdapter
                .owned(&self.env, &self.session.scope)
                .unwrap()
                .is_none()
        );
    }

    fn current_codex(&self) -> CurrentCodex {
        fs::create_dir_all(self.env.codex_dir()).unwrap();
        CurrentCodex(ClaudeAdapter.owned(&self.env, &self.session.scope).unwrap())
    }
}

#[test]
fn unreachable_registry_blocks_a_new_install_before_writes() {
    let world = World::new();
    world.assert_blocked(
        &world.registry(usize::MAX, true),
        Operation::Sync,
        "could not check the registry for yanks",
    );
}

#[test]
fn malware_blocks_add_before_either_file_is_published() {
    for phase in [1, 2] {
        let world = World::new();
        let specs = [("alpha".to_owned(), None)];
        let overrides = manifest::DependencySpec::default();
        let registry = world.registry(phase, false);
        world.assert_blocked(
            &registry,
            Operation::Add(Add {
                specs: &specs,
                overrides: &overrides,
            }),
            "malware",
        );
        assert_eq!(registry.calls.get(), phase);
    }
}

#[test]
fn a_yanked_package_warns_once_and_still_installs() {
    let world = World::new();
    let registry = world.registry(usize::MAX, false);
    let report = world.sync(&registry);
    assert!(report.installed.contains("alpha"));
    assert_eq!(
        report
            .warnings
            .iter()
            .filter(|warning| warning.headline.contains("is yanked"))
            .count(),
        1
    );
    assert_eq!(registry.calls.get(), 2);
}

#[test]
fn current_packages_on_both_agents_need_no_registry_check() {
    let world = World::new();
    world.sync(&world.registry(usize::MAX, false));
    let codex = world.current_codex();
    let adapters: [&dyn Adapter; 2] = [&ClaudeAdapter, &codex];
    let engine = world.engine(&adapters);
    assert!(
        world
            .run(&engine, &NoNetwork, false, Operation::Sync)
            .unwrap()
            .audited
    );
    fs::remove_file(&world.stamp).unwrap();
    assert!(
        !world
            .run(&engine, &NoNetwork, false, Operation::Sync)
            .unwrap()
            .audited
    );
}

#[test]
fn a_changing_scope_fetches_an_uncached_current_package_without_rechecking_it() {
    let mut world = World::new();
    let repo = Fixture::new();
    let skill = bare_skill();
    let commit = repo.commit_files(&[("plugin/SKILL.md", &skill.bytes, false)]);
    repo.publish();
    world.alpha.commit = Some(commit.to_string());
    let version = world.alpha.version.as_ref().unwrap();
    world.file.versions.get_mut(version).unwrap().record.commit = commit.to_string();
    world.inputs(MANIFEST, std::slice::from_ref(&world.alpha));
    world.sync(&world.registry(usize::MAX, false));

    let path = repo
        .remote()
        .to_string_lossy()
        .replace('\\', "/")
        .replace('\'', "'\\''");
    let shell = format!(
        "serve() {{ case \"$1\" in fixture) exec git upload-pack '{path}' ;; *) exit 1 ;; esac; }}; serve"
    );
    let shell = shell.replace('\\', "\\\\").replace('"', r#"\""#);
    let config = world.dir.path().join("gitconfig");
    fs::write(&config, format!("[ssh]\nvariant = simple\n[url \"ssh://blocked/\"]\ninsteadOf = https://\n[url \"ssh://fixture/repo\"]\ninsteadOf = https://github.com/team/repo\n[core]\nsshCommand = \"{shell}\"\n")).unwrap();
    world.fetch.git = Git::default().with_env(GitEnv::isolated(world.dir.path(), config));

    let obsolete = package("obsolete", SourceId::path("obsolete").unwrap());
    world.inputs(
        &format!("{MANIFEST}obsolete = {{ path = 'obsolete' }}\n"),
        &[world.alpha.clone(), obsolete],
    );
    fs::remove_dir_all(world.store.tree_path(&world.alpha.checksum)).unwrap();
    let codex = world.current_codex();
    let adapters: [&dyn Adapter; 2] = [&ClaudeAdapter, &codex];
    let engine = world.engine(&adapters);
    let report = world
        .run(
            &engine,
            &NoNetwork,
            false,
            Operation::Remove(&["obsolete".into()]),
        )
        .unwrap();
    assert!(report.failed.is_empty());
    assert_eq!(report.lock.packages, [world.alpha.clone()]);
    world.store.verify(&world.alpha.checksum).unwrap();
}

#[test]
fn skipping_registry_checks_still_checks_cached_trees() {
    let world = World::new();
    world.sync(&world.registry(usize::MAX, false));
    let added_skill = Entry {
        bytes: b"another skill".to_vec(),
        ..bare_skill()
    };
    let added_checksum = checksum(Domain::Tree, std::slice::from_ref(&added_skill)).unwrap();
    world
        .store
        .add_tree(
            &[added_skill],
            &added_checksum,
            NamePolicy::Host,
            Limits::default(),
        )
        .unwrap();
    let extra = |name: &str| {
        let mut package = world.alpha.clone();
        package.checksum = added_checksum.clone();
        package.name = name.into();
        package.source = format!("git+https://github.com/team/{name}")
            .parse()
            .unwrap();
        package.via = Some(format!("registry:team/{name}"));
        package
    };
    let packages = [world.alpha.clone(), extra("beta"), extra("gamma")];
    let manifest = format!(
        "{MANIFEST}beta = {{ registry = 'team/beta' }}\ngamma = {{ registry = 'team/gamma' }}\n"
    );
    world.inputs(&manifest, &packages);
    let skill_path = world
        .store
        .tree_path(&world.alpha.checksum)
        .join("SKILL.md");
    fs::write(&skill_path, "tampered").unwrap();
    let engine = world.engine(&[&ClaudeAdapter]);
    let error = world
        .run(&engine, &NoNetwork, true, Operation::Sync)
        .err()
        .expect("expected a checksum failure");
    assert!(
        error.headline.contains("store") || error.headline.contains("checksum"),
        "{error:?}"
    );
    fs::write(skill_path, bare_skill().bytes).unwrap();
    let report = world
        .run(&engine, &NoNetwork, true, Operation::Sync)
        .unwrap();
    let skipped: Vec<_> = report
        .warnings
        .iter()
        .filter(|warning| warning.headline.contains("recheck skipped"))
        .collect();
    assert_eq!(skipped.len(), 1);
    assert_eq!(skipped[0].causes, ["not checked for yanks: beta, gamma"]);
    assert_eq!(
        report.installed.iter().cloned().collect::<Vec<_>>(),
        ["beta", "gamma"]
    );
}
