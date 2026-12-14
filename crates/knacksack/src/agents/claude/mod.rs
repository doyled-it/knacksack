//! Settings and versioned local marketplaces for Claude Code.

mod files;
mod marketplace;
mod settings;

#[cfg(test)]
mod tests;

use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::Deserialize;

use super::{
    Adapter, AdapterError, AdapterWarning, Agent, AgentEnv, Applied, Current, Desired, Detection,
    Inspection, NativePlugin, Owned, OwnerIdentity, PackageOutcome, Plan, ScopeId, Step,
    Verification,
    env::CommandOutput,
    marker::{ExternalEntry, ExternalKind, FileStamp, Owner, Pending},
    state::{self, ScopeLock},
};

const AGENT: Agent = Agent::Claude;
const VERSION_ARGS: &[&str] = &["--version"];
const LIST_ARGS: &[&str] = &["plugin", "list", "--json"];
const VERSION_TIMEOUT: Duration = Duration::from_secs(5);
const LIST_TIMEOUT: Duration = Duration::from_secs(30);
const LOCK_TIMEOUT: Duration = Duration::from_secs(30);

/// Installs plugins through Claude Code's settings-defined directory marketplaces.
pub struct ClaudeAdapter;

impl Adapter for ClaudeAdapter {
    fn agent(&self) -> Agent {
        AGENT
    }

    fn detect(&self, env: &AgentEnv) -> Result<Detection, AdapterError> {
        let output = run(env, VERSION_ARGS, None, VERSION_TIMEOUT)?;
        Ok(Detection::classify(AGENT, output.stdout))
    }

    fn current(
        &self,
        env: &AgentEnv,
        scope: &ScopeId,
        desired: &Desired,
    ) -> Result<Current, AdapterError> {
        let owned = self.owned(env, scope)?;
        Ok(current(env, scope, desired, &owned))
    }

    fn plan(
        &self,
        scope: &ScopeId,
        desired: &Desired,
        owned: &Owned,
        detection: &Detection,
    ) -> Result<Plan, AdapterError> {
        let mut plan = Plan {
            steps: Vec::new(),
            warnings: detection.version_warning(AGENT).into_iter().collect(),
        };
        let identity = OwnerIdentity::new(AGENT, scope);
        if owned.as_ref().map_or(desired.packages.is_empty(), |owner| {
            !desired.packages.is_empty() && owner.is_current(desired, &identity) == Current::Yes
        }) {
            return Ok(plan);
        }
        let requested: BTreeSet<_> = desired
            .packages
            .iter()
            .map(|package| scope.plugin_key(&package.name))
            .collect::<Result<_, _>>()?;
        let former: BTreeSet<_> = recorded(owned.as_ref())
            .into_iter()
            .filter_map(|entry| match entry.path.as_slice() {
                [section, key] if section == settings::PLUGINS => Some(key.clone()),
                _ => None,
            })
            .collect();
        if let Some(owner) = owned
            .as_ref()
            .filter(|owner| !requested.is_empty() && owner.generation > 1)
        {
            plan.steps.push(Step::RemoveMarketplaceDir {
                generation: owner.generation - 1,
            });
        }
        for key in former.difference(&requested) {
            plan.steps.push(Step::DisablePlugin {
                plugin: key.clone(),
            });
        }
        if requested.is_empty() {
            let generation = latest(owned.as_ref());
            if generation != 0 {
                plan.steps.push(Step::UnregisterMarketplace { generation });
            }
            plan.steps.push(Step::RemoveAllMarketplaceDirs);
        } else {
            let generation = next_generation(owned.as_ref())?;
            plan.steps.push(Step::Materialise { generation });
            plan.steps.push(Step::RegisterMarketplace { generation });
            for key in requested.difference(&former) {
                plan.steps.push(Step::EnablePlugin {
                    plugin: key.clone(),
                });
            }
        }
        Ok(plan)
    }

    fn apply(
        &self,
        env: &AgentEnv,
        scope: &ScopeId,
        desired: &Desired,
        plan: &Plan,
    ) -> Result<Applied, AdapterError> {
        if plan
            .steps
            .iter()
            .any(|step| matches!(step, Step::RemoveNative { .. }))
        {
            return Err(AdapterError::Unsupported {
                what: "removing native Claude Code plugins".into(),
            });
        }
        desired.check_local_approvals(&env.state_dir)?;
        if !desired.packages.is_empty() && scope.is_orphan() {
            return Err(AdapterError::Conflict {
                message: format!("the project for {} is missing", scope.marketplace_name()),
            });
        }

        // Project scopes all update the user settings file.
        let user_lock = env
            .state_dir
            .join("agents")
            .join(AGENT.as_str())
            .join(".settings-lock");
        let _user = ScopeLock::acquire(&user_lock, LOCK_TIMEOUT)?;
        let dir = state::scope_dir(&env.state_dir, AGENT, scope);
        let scope_lock = ScopeLock::acquire(&dir, LOCK_TIMEOUT)?;
        let owned = self.owned(env, scope)?;
        if owned.is_none() {
            marketplace::remove_stray_stages(&dir)?;
        }
        if desired.packages.is_empty() && owned.is_none() {
            drop(scope_lock);
            finish_scope_removal(&dir)?;
            return Ok(Applied::default());
        }
        if current(env, scope, desired, &owned) == Current::Yes {
            return Ok(Applied::default());
        }

        let mut old = recorded(owned.as_ref());
        let mut previous = owned.unwrap_or_else(|| Owner::new(AGENT, scope));
        let mut next = Owner::new(AGENT, scope);
        next.claude_settings = Some(files::user_settings(env));
        let stage;
        let mut outcomes;
        if desired.packages.is_empty() {
            next.generation = latest(Some(&previous));
            stage = None;
            outcomes = Vec::new();
        } else {
            next.generation = next_generation(Some(&previous))?;
            let marketplace = marketplace::Stage::new(&dir, next.generation)?;
            let built = marketplace.build(
                scope,
                desired,
                &previous.packages,
                &market(env, scope, previous.generation),
            )?;
            next.packages = built.packages;
            outcomes = built.outcomes;
            if next.packages == previous.packages
                && outcomes.iter().all(|outcome| outcome.result.is_err())
            {
                return Ok(Applied {
                    outcomes,
                    ..Applied::default()
                });
            }
            stage = (!next.packages.is_empty()).then_some(marketplace);
        }

        let target = files::target(env, scope, next.generation, &next.packages)?;
        if !target.is_empty() {
            add_shared_file_ownership(self, env, scope, &mut old)?;
        }
        let edits = files::prepare(env, scope, Some(&previous), &old, &target)?;
        next.external = edits
            .iter()
            .flat_map(|edit| edit.entries.iter().cloned())
            .collect();
        let owner_path = state::owner_path(&env.state_dir, AGENT, scope);
        let executable_change = previous
            .packages
            .iter()
            .chain(&next.packages)
            .any(|package| package.has_executable_parts)
            || [previous.generation, latest(Some(&previous))]
                .into_iter()
                .filter(|generation| *generation != 0)
                .any(|generation| marketplace::has_executables(&market(env, scope, generation)));
        if !desired.packages.is_empty() {
            marketplace::prune(&dir, previous.generation, latest(Some(&previous)))?;
        }
        for package in previous.packages.iter().filter(|package| {
            !desired
                .packages
                .iter()
                .any(|requested| requested.name == package.name)
        }) {
            outcomes.push(PackageOutcome {
                package: package.name.clone(),
                result: Ok(()),
            });
        }

        // Keep both earlier versions of each key until all the settings files
        // commit. An interrupted apply can leave either value in each file.
        previous.external = old
            .into_iter()
            .filter(|entry| !edits.iter().any(|edit| edit.unconfirmed.contains(entry)))
            .collect();
        let mut claude_settings = previous
            .pending
            .take()
            .map_or_else(Vec::new, |pending| pending.claude_settings);
        if let Some(path) = &next.claude_settings
            && !claude_settings.contains(path)
        {
            claude_settings.push(path.clone());
        }
        previous.pending = Some(Pending {
            claude_settings,
            generation: next.generation,
            external: next.external.clone(),
        });
        previous.write(&owner_path)?;
        if let Some(stage) = stage {
            let dest = market(env, scope, next.generation);
            stage.publish(&dest)?;
            next.last_files
                .push(read_stamp(&dest.join(marketplace::MANIFEST))?);
        }
        let mut warnings = vec![if executable_change {
            AdapterWarning::NeedsRestartAfterExecutableChange
        } else {
            AdapterWarning::NeedsRestart
        }];
        for edit in edits {
            edit.write()?;
            warnings.extend(edit.overrides.into_iter().map(|plugin| {
                AdapterWarning::PluginEnablementChanged {
                    file: edit.path.clone(),
                    plugin,
                }
            }));
        }
        if desired.packages.is_empty() {
            marketplace::remove_all(&dir)?;
            files::sync_dir(&dir)?;
            files::remove_file(&owner_path)?;
            files::sync_dir(&dir)?;
            drop(scope_lock);
            finish_scope_removal(&dir)?;
        } else {
            next.write(&owner_path)?;
        }

        Ok(Applied {
            outcomes,
            warnings,
            needs_restart: true,
        })
    }

    /// Settings-loaded plugins can be absent from the inventory, as the adapter
    /// probe shows. Only report an inventory mismatch for a row the CLI returns.
    fn verify(
        &self,
        env: &AgentEnv,
        scope: &ScopeId,
        owned: &Owned,
    ) -> Result<Verification, AdapterError> {
        let mut findings = owned
            .as_ref()
            .map_or_else(Vec::new, |owner| file_findings(env, scope, owner));
        let cwd = scope
            .root()
            .filter(|root| root.is_dir())
            .or_else(|| env.home.is_dir().then_some(env.home.as_path()));
        match inventory(env, cwd) {
            Ok(plugins) => {
                for package in owned.iter().flat_map(|owner| &owner.packages) {
                    if plugins
                        .iter()
                        .any(|plugin| plugin.id == package.plugin_key && !plugin.enabled)
                    {
                        findings.push(format!(
                            "Claude Code inventory reports {} disabled. Restart the session and run claude plugin list --json.",
                            package.plugin_key
                        ));
                    }
                }
            }
            Err(error) => findings.push(format!(
                "Could not read the Claude Code inventory ({error}). Run claude plugin list --json."
            )),
        }
        Ok(Verification { findings })
    }

    fn inspect(&self, env: &AgentEnv, scope: &ScopeId) -> Result<Inspection, AdapterError> {
        let mut inspection = Inspection::default();
        if scope.is_orphan() {
            inspection.orphaned_scopes.push(scope.key().into());
        }
        let owned = match self.owned(env, scope) {
            Ok(owned) => owned,
            Err(error) if scope.is_orphan() => {
                inspection.drift.push(error.to_string());
                return Ok(inspection);
            }
            Err(error) => return Err(error),
        };
        if let Some(owner) = &owned {
            inspection.drift.extend(file_findings(env, scope, owner));
            let root = market(env, scope, owner.generation).join("plugins");
            for package in &owner.packages {
                let dir = root.join(&package.name);
                match marketplace::tree_checksum(&dir) {
                    Ok(checksum) if package.generated_checksum.as_ref() == Some(&checksum) => (),
                    Ok(_) => inspection
                        .drift
                        .push(format!("generated plugin {} has changed", dir.display())),
                    Err(error) => inspection.drift.push(error.to_string()),
                }
            }
        } else {
            inspection.drift.extend(
                marketplace::stray_stages(&state::scope_dir(&env.state_dir, AGENT, scope))?
                    .iter()
                    .map(|path| {
                        format!(
                            "Abandoned marketplace staging directory {}. Run ks sync.",
                            path.display()
                        )
                    }),
            );
        }
        match files::orphans(env, scope, &recorded(owned.as_ref())) {
            Ok(orphans) => inspection.orphans = orphans,
            Err(error) => inspection.drift.push(error.to_string()),
        }
        Ok(inspection)
    }

    /// The adapter trait cannot return inventory warnings yet (#16).
    fn list_native(&self, env: &AgentEnv) -> Result<Vec<NativePlugin>, AdapterError> {
        let mut managed = BTreeSet::new();
        for scope in self.scopes(env)? {
            match self.owned(env, &scope) {
                Ok(Some(owned)) => {
                    managed.extend(owned.packages.into_iter().map(|package| package.plugin_key))
                }
                Ok(None) => (),
                Err(error) => {
                    let _ = crate::output::diagnostic::Diagnostic::warning(
                        "could not read a Claude Code ownership marker",
                    )
                    .cause(error.to_string())
                    .render(
                        &mut io::stderr().lock(),
                        &crate::output::theme::Theme::plain(80),
                    );
                }
            }
        }
        let mut found = BTreeSet::new();
        let mut native = Vec::new();
        for plugin in inventory(env, None)? {
            let Some((name, marketplace)) = plugin.id.split_once('@') else {
                continue;
            };
            if marketplace != "builtin"
                && !name.is_empty()
                && !marketplace.is_empty()
                && !managed.contains(&plugin.id)
                && found.insert(plugin.id.clone())
            {
                native.push(NativePlugin {
                    name: name.into(),
                    marketplace: marketplace.into(),
                    key: plugin.id,
                });
            }
        }
        Ok(native)
    }
}

// The agent-wide settings lock serializes cleanup with other Claude applies.
fn finish_scope_removal(dir: &Path) -> Result<(), AdapterError> {
    files::remove_file(&dir.join("scope.lock"))?;
    match fs::remove_dir(dir) {
        Ok(()) => files::sync_dir(dir.parent().expect("scope has an agent directory")),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::DirectoryNotEmpty
            ) =>
        {
            Ok(())
        }
        Err(error) => Err(AdapterError::io(dir, error)),
    }
}

fn add_shared_file_ownership(
    adapter: &ClaudeAdapter,
    env: &AgentEnv,
    scope: &ScopeId,
    old: &mut Vec<ExternalEntry>,
) -> Result<(), AdapterError> {
    let path = files::user_settings(env);
    for other in adapter
        .scopes(env)?
        .into_iter()
        .filter(|other| other.key() != scope.key())
    {
        if let Ok(Some(owner)) = adapter.owned(env, &other) {
            for entry in owner.external {
                let shared_container =
                    entry.kind == ExternalKind::JsonKey && entry.path == [settings::MARKETPLACES];
                if entry.file == path
                    && (entry.kind == ExternalKind::JsonFile || shared_container)
                    && !old.contains(&entry)
                {
                    old.push(entry);
                }
            }
        }
    }
    Ok(())
}

fn market(env: &AgentEnv, scope: &ScopeId, generation: u64) -> PathBuf {
    state::marketplace_dir(&env.state_dir, AGENT, scope, generation)
}

fn latest(owner: Option<&Owner>) -> u64 {
    owner.map_or(0, |owner| {
        owner.pending.as_ref().map_or(owner.generation, |pending| {
            pending.generation.max(owner.generation)
        })
    })
}

fn next_generation(owner: Option<&Owner>) -> Result<u64, AdapterError> {
    latest(owner)
        .checked_add(1)
        .ok_or_else(|| AdapterError::Conflict {
            message: "marketplace generation counter overflowed".into(),
        })
}

fn recorded(owner: Option<&Owner>) -> Vec<ExternalEntry> {
    let Some(owner) = owner else {
        return Vec::new();
    };
    let mut entries = owner.external.clone();
    if let Some(pending) = &owner.pending {
        for entry in &pending.external {
            if !entries.contains(entry) {
                entries.push(entry.clone());
            }
        }
    }
    entries
}

fn current(env: &AgentEnv, scope: &ScopeId, desired: &Desired, owned: &Owned) -> Current {
    let Some(owner) = owned else {
        return if desired.packages.is_empty() {
            let dir = state::scope_dir(&env.state_dir, AGENT, scope);
            if marketplace::stray_stages(&dir).is_ok_and(|stages| !stages.is_empty())
                || fs::read_dir(dir).is_ok_and(|mut entries| {
                    entries.all(|entry| entry.is_ok_and(|entry| entry.file_name() == "scope.lock"))
                })
            {
                Current::No("scope folder still needs cleanup".into())
            } else {
                Current::Yes
            }
        } else {
            Current::No("ownership marker is absent".into())
        };
    };
    if desired.packages.is_empty() {
        return Current::No("scope still has an ownership marker".into());
    }
    let result = owner.is_current(desired, &OwnerIdentity::new(AGENT, scope));
    if result != Current::Yes {
        return result;
    }
    let drift = file_findings(env, scope, owner);
    if drift.is_empty() {
        Current::Yes
    } else {
        Current::No(drift.join(", "))
    }
}

fn file_findings(env: &AgentEnv, scope: &ScopeId, owner: &Owner) -> Vec<String> {
    let mut findings = Vec::new();
    if owner.pending.is_some() {
        findings.push("A marketplace update is pending. Run ks sync.".into());
    }
    if !owner.packages.is_empty() {
        let manifest = market(env, scope, owner.generation).join(marketplace::MANIFEST);
        match read_stamp(&manifest) {
            Ok(stamp) if owner.last_files.contains(&stamp) => (),
            Ok(_) => findings.push(format!("{} has changed. Run ks sync.", manifest.display())),
            Err(error) => findings.push(format!("{error}. Run ks sync.")),
        }
    }
    match files::target(env, scope, owner.generation, &owner.packages)
        .and_then(|target| files::prepare(env, scope, Some(owner), &owner.external, &target))
    {
        Ok(edits) => {
            for edit in edits.iter().filter(|edit| edit.changed()) {
                findings.push(format!(
                    "Managed settings in {} have changed. Run ks sync.",
                    edit.path.display()
                ));
            }
        }
        Err(error) => findings.push(error.to_string()),
    }
    findings
}

fn read_stamp(path: &Path) -> Result<FileStamp, AdapterError> {
    FileStamp::read(path).map_err(|error| AdapterError::io(path, error))
}

#[derive(Deserialize)]
struct InventoryPlugin {
    id: String,
    enabled: bool,
}

fn inventory(env: &AgentEnv, cwd: Option<&Path>) -> Result<Vec<InventoryPlugin>, AdapterError> {
    let output = run(env, LIST_ARGS, cwd, LIST_TIMEOUT)?;
    serde_json::from_str(&output.stdout).map_err(|error| AdapterError::Command {
        command: command(LIST_ARGS),
        message: format!("invalid plugin list JSON: {error}"),
    })
}

fn command(args: &[&str]) -> String {
    format!("claude {}", args.join(" "))
}

fn run(
    env: &AgentEnv,
    args: &[&str],
    cwd: Option<&Path>,
    timeout: Duration,
) -> Result<CommandOutput, AdapterError> {
    let mut spec = env.spec("claude", args.iter().map(|arg| (*arg).into()).collect());
    spec.timeout = timeout;
    spec.cwd = cwd.map(Path::to_owned);
    let output = env
        .runner
        .run(&spec)
        .map_err(|error| AdapterError::Command {
            command: command(args),
            message: error.to_string(),
        })?;
    if output.status != 0 {
        return Err(AdapterError::Command {
            command: command(args),
            message: format!("exited {}: {}", output.status, output.stderr.trim()),
        });
    }
    Ok(output)
}
