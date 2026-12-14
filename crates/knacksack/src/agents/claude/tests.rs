use std::{fs, sync::Arc};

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
        let path = self.scratch.path().join("store");
        fs::create_dir_all(&path).unwrap();
        fs::write(
            path.join("SKILL.md"),
            "---\nname: demo\ndescription: A demo skill\n---\nSay hello.\n",
        )
        .unwrap();
        Desired::new(vec![DesiredPackage {
            name: "demo".into(),
            version: Some(version.parse().unwrap()),
            source: SourceId::path("fixture").unwrap(),
            checksum: checksum(Domain::Tree, &entries_from_dir(&path).unwrap()).unwrap(),
            tree: path,
            without: Vec::new(),
            kind: PackageKind::BareSkill,
            parts: Parts {
                skills: vec!["demo".into()],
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
            digest: knacksack_index::executable::executable_parts_digest(&entries).unwrap(),
            powers: checksum.clone(),
        };
        Desired::new(vec![DesiredPackage {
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
fn settings_only_global_apply_generates_golden_manifests_and_restores_settings() {
    let f = Fixture::new();
    let scope = ScopeId::global();
    let desired = f.desired("1.0.0");
    let applied = f.sync(&scope, &desired).unwrap();
    assert!(applied.needs_restart);
    assert_eq!(applied.warnings, [AdapterWarning::NeedsRestart]);
    assert_eq!(applied.outcomes[0].result, Ok(()));
    let market = f.marketplace(&scope, 1);
    assert_eq!(
        fs::read_to_string(market.join(".claude-plugin/marketplace.json")).unwrap(),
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
        fs::read_to_string(market.join("plugins/demo/.claude-plugin/plugin.json")).unwrap(),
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
    assert!(
        adapter
            .detect(&f.env)
            .unwrap()
            .version_warning(Agent::Claude)
            .is_some()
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
        native,
        [NativePlugin {
            key: "proofkit@ks-proof".into(),
            name: "proofkit".into(),
            marketplace: "ks-proof".into()
        }]
    );
    let calls = f.runner.calls();
    assert_eq!(calls.len(), 3);
    assert_eq!(calls[0].timeout, Duration::from_secs(5));
    assert_eq!(calls[1].cwd.as_deref(), scope.root());
    assert_eq!(calls[1].timeout, Duration::from_secs(30));
}

#[test]
fn a_failed_update_keeps_the_previous_plugin_and_applies_the_other_package() {
    let f = Fixture::new();
    let scope = ScopeId::global();
    let original = f.desired("1.0.0");
    f.sync(&scope, &original).unwrap();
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
                "(".into(),
                "-path".into(),
                self.real_home.join(".claude").display().to_string(),
                "-o".into(),
                "-path".into(),
                self.real_home.join(".codex").display().to_string(),
                "-o".into(),
                "-path".into(),
                self.real_home.join("Library/Caches").display().to_string(),
                ")".into(),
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
