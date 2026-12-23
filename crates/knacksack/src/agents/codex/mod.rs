//! Install generated plugins through the Codex CLI.

mod apply;
mod cli;
mod generated;
mod rpc;
mod settings;
#[cfg(test)]
pub(crate) mod tests;
mod trust;
pub(in crate::agents) use trust::{expand_command, hook_command_supported};

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    time::Duration,
};

use super::{
    Adapter, AdapterError, AdapterWarning, Agent, AgentEnv, Applied, Current, Desired, Detection,
    HookTrust, Inspection, Native, NativePlugin, NativeScope, NativeSource, Owned, OwnerIdentity,
    Plan, ScopeId, Step, Verification, VerifyIssue, VerifyKind,
    marker::{FileStamp, OwnedPackage},
    state, tree_compare,
};
use crate::author::codex::MARKETPLACE_FILE as MANIFEST;
use crate::executable::PartSource;

const TIMEOUT: Duration = Duration::from_secs(30);

pub(crate) fn build_expected(
    env: &AgentEnv,
    package: &super::DesiredPackage,
    owned: &OwnedPackage,
    dest: &Path,
) -> Result<(), AdapterError> {
    let cache = if package.sandbox.launcher.is_some() {
        Some(trust::cache_base(env, owned).join(generated::cache_version(package)?))
    } else {
        None
    };
    generated::build(package, dest, cache.as_deref()).map(|_| ())
}

/// Installs locked packages into Codex.
#[derive(Clone, Copy, Debug, Default)]
pub struct CodexAdapter;

pub(crate) fn has_multiple_hook_files(parts: &super::Parts) -> bool {
    let mut hooks = parts
        .hooks
        .iter()
        .filter(|part| part.source == PartSource::PluginHook);
    let Some(first) = hooks.next().and_then(|part| part.id.split_once(':')) else {
        return false;
    };
    hooks.any(|part| {
        !part
            .id
            .split_once(':')
            .is_some_and(|(file, _)| file == first.0)
    })
}

fn unsupported_event_warning(package: &str, parts: &super::Parts) -> Option<AdapterWarning> {
    let hooks = &parts.unsupported_codex_hook_events;
    (!hooks.is_empty()).then(|| AdapterWarning::HookEventUnsupported {
        package: package.into(),
        hooks: hooks.clone(),
    })
}

pub(crate) fn supports_hook_command(source: &super::parts::ExecutableCommand) -> bool {
    source.part.kind == knacksack_index::ApprovalKind::Hook
        && source.part.runs_on(Agent::Codex)
        && source
            .event
            .as_deref()
            .is_some_and(super::types::codex_hook_event_supported)
        && source
            .handler
            .as_deref()
            .is_none_or(|handler| handler == "command")
        && !source.command.is_empty()
        && trust::hook_command_supported(&source.command)
}

impl CodexAdapter {
    pub(crate) fn native_cache(env: &AgentEnv, plugin: &NativePlugin) -> Option<PathBuf> {
        use crate::names::validate_package_name;

        let version = plugin.version.as_deref()?;
        if !validate_package_name(&plugin.marketplace)
            || !validate_package_name(&plugin.name)
            || version.contains(['/', '\\', ':'])
            || Path::new(version).file_name() != Some(std::ffi::OsStr::new(version))
        {
            return None;
        }
        Some(
            env.codex_dir()
                .join("plugins/cache")
                .join(&plugin.marketplace)
                .join(&plugin.name)
                .join(version),
        )
    }
    fn installation_current(
        &self,
        env: &AgentEnv,
        scope: &ScopeId,
        desired: &Desired,
        owned: &Owned,
        check_hook_grants: bool,
    ) -> Result<Current, AdapterError> {
        let Some(owner) = owned else {
            return Ok(if desired.packages.is_empty() {
                Current::Yes
            } else {
                Current::No("ownership marker is absent".into())
            });
        };
        if !owner.failures.is_empty() {
            return Ok(Current::No("Codex package failures remain".into()));
        }
        let current = owner.is_current(desired, &OwnerIdentity::new(Agent::Codex, scope));
        if current != Current::Yes {
            return Ok(current);
        }
        let user = settings::Settings::read(settings::user_path(env))?;
        let project = settings::project_path(scope)
            .map(settings::Settings::read_project)
            .transpose()?;
        let drift = apply::drift_with_settings(env, scope, owner, false, &user, project.as_ref())?;
        Ok(if !drift.is_empty() {
            Current::No(drift.join(", "))
        } else if check_hook_grants
            && trust::owned_hooks_without_grants(owner, &user, project.as_ref(), false)
                .next()
                .is_some()
        {
            Current::No("installed hooks need Codex trust".into())
        } else {
            Current::Yes
        })
    }
}

impl Adapter for CodexAdapter {
    fn agent(&self) -> Agent {
        Agent::Codex
    }

    fn detect(&self, env: &AgentEnv) -> Result<Detection, AdapterError> {
        let mut spec = cli::spec(env, ["--version"]);
        spec.timeout = Duration::from_secs(5);
        let output = cli::run(env, &spec)?;
        Ok(Detection::classify(Agent::Codex, output.stdout))
    }

    fn current(
        &self,
        env: &AgentEnv,
        scope: &ScopeId,
        desired: &Desired,
    ) -> Result<Current, AdapterError> {
        self.installation_current(env, scope, desired, &self.owned(env, scope)?, true)
    }

    fn current_installation(
        &self,
        env: &AgentEnv,
        scope: &ScopeId,
        desired: &Desired,
    ) -> Result<Current, AdapterError> {
        self.installation_current(env, scope, desired, &self.owned(env, scope)?, false)
    }

    /// Predict installation from recorded input fingerprints. Apply checks generated
    /// checksums and tracked plugin tables, so it may skip or repair installations.
    /// Doctor reports untrusted projects on the no-op path.
    fn plan(
        &self,
        scope: &ScopeId,
        desired: &Desired,
        owned: &Owned,
        detection: &Detection,
    ) -> Result<Plan, AdapterError> {
        let mut plan = Plan::default();
        plan.warnings
            .extend(detection.version_warning(Agent::Codex));
        for package in &desired.packages {
            scope.plugin_key(&package.name)?;
            plan.warnings
                .extend(unsupported_event_warning(&package.name, &package.parts));
            if !package.parts.agents.is_empty() {
                plan.warnings.push(AdapterWarning::AgentsIgnored {
                    package: package.name.clone(),
                    names: package.parts.agents.clone(),
                });
            }
        }
        if !desired.repair
            && owned.as_ref().is_some_and(|owner| {
                owner.failures.is_empty()
                    && owner.is_current(desired, &OwnerIdentity::new(Agent::Codex, scope))
                        == Current::Yes
            })
        {
            return Ok(plan);
        }
        if let Some(owner) = owned {
            for package in &owner.packages {
                if !desired
                    .packages
                    .iter()
                    .any(|wanted| wanted.name == package.name)
                {
                    plan.steps.push(Step::RemovePlugin {
                        plugin: package.plugin_key.clone(),
                    });
                }
            }
        }
        if desired.packages.is_empty() {
            if let Some(owner) = owned {
                plan.steps.push(Step::UnregisterMarketplace {
                    generation: owner.generation,
                });
                plan.steps.push(Step::RemoveMarketplaceDir {
                    generation: owner.generation,
                });
            }
            return Ok(plan);
        }
        let reuse = owned
            .as_ref()
            .map(|owner| apply::reusable_layout(scope, desired, owner))
            .transpose()?
            .unwrap_or(false);
        if !reuse {
            let generation = apply::next_generation(owned.as_ref())?;
            plan.steps.push(Step::Materialise { generation });
            plan.steps.push(Step::RegisterMarketplace { generation });
        }
        for package in &desired.packages {
            let wanted = OwnedPackage::from_desired(scope, package, super::marker::KS_VERSION)?;
            let may_change = owned.as_ref().is_none_or(|owner| {
                owner.pending.is_some()
                    || owner
                        .failures
                        .iter()
                        .any(|failure| failure.package.name == package.name)
                    || owner
                        .packages
                        .iter()
                        .all(|previous| previous.fingerprint != wanted.fingerprint)
            });
            if desired.repair || may_change {
                plan.steps.push(Step::InstallPlugin {
                    plugin: wanted.plugin_key.clone(),
                });
            }
            if scope.root().is_some() {
                plan.steps.push(Step::ScopeEnable {
                    plugin: wanted.plugin_key,
                    enabled: true,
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
        apply::apply(env, scope, desired, plan)
    }

    fn verify(
        &self,
        env: &AgentEnv,
        scope: &ScopeId,
        owned: &Owned,
    ) -> Result<Verification, AdapterError> {
        let Some(owner) = owned else {
            return Ok(Verification::default());
        };
        let user_path = settings::user_path(env);
        let installed = if owner.external.iter().any(|entry| {
            entry.file == user_path && entry.path == ["marketplaces", &owner.marketplace, "source"]
        }) {
            cli::list_marketplace(env, &owner.marketplace)?
        } else {
            Vec::new()
        };
        let mut issues: Vec<_> = apply::drift(env, scope, owner, true)?
            .into_iter()
            .map(|detail| VerifyIssue::new(VerifyKind::Drift, None, detail))
            .collect();
        let user = settings::Settings::read(user_path)?;
        let project = settings::project_path(scope)
            .map(settings::Settings::read_project)
            .transpose()?;
        let active = if let Some(root) = scope.root() {
            user.get(&["projects", apply::path_str(root)?, "trust_level"])
                .and_then(toml_edit::Item::as_str)
                == Some("trusted")
        } else {
            true
        };
        let hooks = if active {
            rpc::list(env, scope)?
        } else {
            Vec::new()
        };
        let mut skills = None;
        let mut warnings = Vec::new();
        let mut skipped_bytecode = BTreeSet::new();
        for package in &owner.packages {
            let mut report = |kind, detail| {
                issues.push(VerifyIssue::new(kind, Some(&package.plugin_key), detail))
            };
            if project
                .as_ref()
                .unwrap_or(&user)
                .plugin_disabled(&package.plugin_key)
            {
                report(
                    VerifyKind::Disabled,
                    format!("{} is disabled in Codex", package.plugin_key),
                );
                continue;
            }
            let installed = installed
                .iter()
                .find(|row| row.plugin_id == package.plugin_key);
            match installed {
                None => report(
                    VerifyKind::Missing,
                    format!("{} is missing from Codex", package.plugin_key),
                ),
                Some(row) => {
                    if row.enabled != scope.root().is_none() {
                        let kind = if row.enabled {
                            VerifyKind::EnabledUnexpectedly
                        } else {
                            VerifyKind::Disabled
                        };
                        report(
                            kind,
                            format!("unexpected user enablement for {}", package.plugin_key),
                        );
                        if kind == VerifyKind::Disabled {
                            continue;
                        }
                    }
                    if let Some(expected) = &package.version
                        && row.version.as_deref() != Some(&expected.to_string())
                    {
                        report(
                            VerifyKind::VersionMismatch,
                            format!("{} does not report version {expected}", package.plugin_key),
                        );
                    }
                }
            }
            let built = marketplace(env, scope, owner.generation)
                .join("plugins")
                .join(&package.name);
            let unsupported = if active {
                match trust::unsupported_hooks(&built) {
                    Ok(hooks) => hooks,
                    Err(error) => {
                        report(VerifyKind::CouldNotCheck, error.to_string());
                        continue;
                    }
                }
            } else {
                Vec::new()
            };
            let ignored = |part: &super::PartId| unsupported.iter().any(|(id, _)| id == &part.id);
            let mut cache_checks = trust::CacheChecks::new(env, &built, package);
            let mut observed = BTreeSet::new();
            for hook in trust::owned_hooks(&hooks, package) {
                if hook.handler_type != "command" {
                    report(
                        VerifyKind::Other,
                        format!(
                            "{} has unsupported handler {:?}",
                            hook.key, hook.handler_type
                        ),
                    );
                    if let Ok(id) = trust::checked_id(hook, package) {
                        observed.insert(id);
                    }
                    continue;
                }
                let part = trust::checked_id(hook, package)?;
                if ignored(&part) {
                    continue;
                }
                observed.insert(part);
                match cache_checks.validate_hook(hook, None) {
                    Ok(skipped) => {
                        skipped_bytecode
                            .extend(skipped.into_iter().map(|path| (package.name.clone(), path)));
                        if hook.trust_status != "trusted" {
                            report(
                                VerifyKind::HookUntrusted,
                                format!("{} is {}", hook.key, hook.trust_status),
                            );
                        }
                    }
                    Err(error) => {
                        let kind = if matches!(error, AdapterError::UntestedHookEvent) {
                            VerifyKind::UntestedHookEvent
                        } else {
                            VerifyKind::Other
                        };
                        report(kind, error.to_string());
                    }
                }
            }
            if active {
                match super::parts::parse(&built) {
                    Ok(mut expected) => {
                        warnings.extend(unsupported_event_warning(&package.name, &expected));
                        expected.hooks.retain(|part| !ignored(part));
                        if !expected.mcp.is_empty() {
                            match cache_checks
                                .verify_mcp_cache(installed.and_then(|row| row.version.as_deref()))
                            {
                                Ok(skipped) => skipped_bytecode.extend(
                                    skipped.into_iter().map(|path| (package.name.clone(), path)),
                                ),
                                Err(error) => {
                                    report(
                                        VerifyKind::CouldNotCheck,
                                        format!("{}: {error}", package.plugin_key),
                                    );
                                    expected.mcp.clear();
                                }
                            }
                        }
                        verify_components(
                            env,
                            scope,
                            package,
                            &expected,
                            &observed,
                            &mut skills,
                            &mut issues,
                        )?;
                    }
                    Err(error) => report(VerifyKind::CouldNotCheck, error.to_string()),
                }
            }
            warnings.extend(trust::command_warning(&package.name, unsupported));
        }
        let mut verification = Verification::from_issues(issues);
        verification.warnings = warnings;
        verification.skipped_bytecode = skipped_bytecode;
        Ok(verification)
    }

    fn hook_trust(&self) -> Option<&dyn HookTrust> {
        Some(self)
    }

    fn inspect(&self, env: &AgentEnv, scope: &ScopeId) -> Result<Inspection, AdapterError> {
        let mut inspection = Inspection::default();
        if scope.is_orphan() {
            inspection.orphaned_scopes.push(scope.key().into());
        }
        let owned = self.owned(env, scope)?;
        let user = settings::Settings::read(settings::user_path(env))?;
        let market = scope.marketplace_name();
        if let Some(plugins) = user
            .get(&["plugins"])
            .and_then(toml_edit::Item::as_table_like)
        {
            let project = settings::project_path(scope);
            let keys: BTreeSet<_> = owned
                .iter()
                .flat_map(|owner| {
                    apply::owned_settings(owner, &user.file, project.as_deref())
                        .into_iter()
                        .filter_map(|entry| match entry.path.as_slice() {
                            [group, key, _] if group == "plugins" => Some(key.clone()),
                            _ => None,
                        })
                })
                .collect();
            inspection
                .orphans
                .extend(plugins.iter().filter_map(|(key, _)| {
                    key.split_once('@')
                        .filter(|(_, suffix)| *suffix == market && !keys.contains(key))
                        .map(|_| key.to_owned())
                }));
        }
        let Some(owner) = owned else {
            if user.get(&["marketplaces", &market]).is_some() {
                inspection.orphans.push(market);
            }
            return Ok(inspection);
        };
        if let Some(root) = scope.root().filter(|_| !owner.packages.is_empty())
            && user
                .get(&["projects", apply::path_str(root)?, "trust_level"])
                .and_then(toml_edit::Item::as_str)
                != Some("trusted")
        {
            inspection.warnings.push(AdapterWarning::ProjectNotTrusted {
                project: root.into(),
            });
        }
        inspection.drift = apply::drift(env, scope, &owner, true)?;
        let root = marketplace(env, scope, owner.generation);
        for package in owner.packages {
            let path = root.join("plugins").join(&package.name);
            let actual = tree_compare::generated_checksum(env, &path, &package)
                .ok()
                .and_then(|(actual, skipped)| {
                    inspection
                        .skipped_bytecode
                        .extend(skipped.into_iter().map(|path| (package.name.clone(), path)));
                    actual
                });
            if actual != package.generated_checksum {
                inspection.drift.push(format!(
                    "{} differs from the generated checksum",
                    path.display()
                ));
            }
        }
        Ok(inspection)
    }

    fn list_native(&self, env: &AgentEnv) -> Result<Native, AdapterError> {
        native_inventory(env, None)
    }

    fn registered_marketplaces(&self, env: &AgentEnv) -> Result<Vec<String>, AdapterError> {
        cli::marketplaces(env).map_err(super::native::redact_command_error)
    }

    fn native_source(
        &self,
        _env: &AgentEnv,
        plugin: &NativePlugin,
    ) -> Result<NativeSource, AdapterError> {
        Ok(plugin
            .marketplace_source
            .clone()
            .unwrap_or_else(|| NativeSource::unknown("the marketplace is no longer registered")))
    }

    fn remove_native(&self, env: &AgentEnv, plugin: &NativePlugin) -> Result<(), AdapterError> {
        let _settings_lock = apply::lock_user_settings(env)?;
        let suffix = format!("@{}", plugin.marketplace);
        if plugin.marketplace.is_empty()
            || plugin.key.strip_suffix(&suffix).is_none_or(str::is_empty)
        {
            return Err(AdapterError::Conflict {
                message: format!(
                    "{} is no longer a native plugin in the selected scope",
                    plugin.key
                ),
            });
        }
        let inventory = native_inventory(env, Some(&plugin.marketplace))?;
        if inventory.require(plugin)?.marketplace_source != plugin.marketplace_source {
            return Err(AdapterError::Conflict {
                message: format!("the native marketplace changed for {}", plugin.key),
            });
        }
        cli::run(
            env,
            &cli::spec(env, ["plugin", "remove", &plugin.key, "--json"]),
        )
        .map_err(super::native::redact_command_error)?;
        Ok(())
    }
}

fn native_inventory(env: &AgentEnv, marketplace: Option<&str>) -> Result<Native, AdapterError> {
    let mut native = Native::default();
    let mut managed = BTreeSet::new();
    for scope in CodexAdapter.scopes(env)? {
        let owner = match CodexAdapter.owned(env, &scope) {
            Ok(Some(owner)) => owner,
            Ok(None) => continue,
            Err(error) => {
                native.warn_marker(Agent::Codex, error);
                continue;
            }
        };
        managed.extend(owner.packages.into_iter().map(|package| package.plugin_key));
        for entry in owner
            .pending
            .into_iter()
            .flat_map(|pending| pending.external)
        {
            if let [group, plugin, leaf] = entry.path.as_slice()
                && group == "plugins"
                && leaf == "enabled"
            {
                managed.insert(plugin.clone());
            }
        }
    }
    let mut seen = BTreeSet::new();
    let listing = match marketplace {
        Some(name) => cli::list_selected(env, name),
        None => cli::list(env),
    }
    .map_err(super::native::redact_command_error)?;
    native.remote_catalogs = listing.remote_catalogs;
    native.plugins = listing
        .plugins
        .into_iter()
        .filter(|row| !managed.contains(&row.plugin_id) && seen.insert(row.plugin_id.clone()))
        .map(|row| NativePlugin {
            key: row.plugin_id,
            name: row.name,
            marketplace: row.marketplace_name,
            scope: NativeScope::User,
            project: None,
            version: row.version,
            enabled: row.enabled,
            install_path: row
                .source
                .as_ref()
                .and_then(|source| source["path"].as_str())
                .map(PathBuf::from),
            read_from_folder: None,
            commit: None,
            subdir: None,
            marketplace_source: row.marketplace_source.map(|source| {
                let kind = source["sourceType"].as_str();
                let address = source["source"].as_str().filter(|value| !value.is_empty());
                match (kind, address) {
                    (Some(kind), Some(address)) if kind.eq_ignore_ascii_case("git") => {
                        NativeSource::git(address, None, None)
                    }
                    (Some(kind), Some(address)) if kind.eq_ignore_ascii_case("local") => {
                        NativeSource::Local {
                            path: address.into(),
                        }
                    }
                    _ => NativeSource::unknown("the marketplace has an unsupported source"),
                }
            }),
        })
        .collect();
    Ok(native)
}

fn verify_components(
    env: &AgentEnv,
    scope: &ScopeId,
    package: &OwnedPackage,
    expected: &super::Parts,
    observed_hooks: &BTreeSet<super::PartId>,
    skills: &mut Option<Vec<rpc::Skill>>,
    issues: &mut Vec<VerifyIssue>,
) -> Result<(), AdapterError> {
    let mut report =
        |kind, detail| issues.push(VerifyIssue::new(kind, Some(&package.plugin_key), detail));
    for hook in expected.hooks_for_agent(Agent::Codex) {
        if !observed_hooks.contains(hook) {
            report(
                VerifyKind::PartMissing,
                format!("{}:{} is missing from Codex", package.plugin_key, hook.id),
            );
        }
    }
    if !expected.skills.is_empty() {
        if skills.is_none() {
            *skills = Some(rpc::skills(env, scope)?);
        }
        let skills = skills.as_ref().expect("skill list was loaded");
        for name in &expected.skills {
            let suffix = Path::new("skills").join(name).join("SKILL.md");
            if !skills.iter().any(|skill| {
                skill.plugin_id.as_deref() == Some(&package.plugin_key)
                    && skill.path.ends_with(&suffix)
            }) {
                report(
                    VerifyKind::PartMissing,
                    format!(
                        "skill {name:?} from {} is missing from Codex",
                        package.plugin_key
                    ),
                );
            }
        }
    }
    // Codex starts MCP servers only from plugins enabled in the user config. A project
    // install enables the plugin in the project, so a missing server there is expected
    // and the install warned about it already.
    let expected_mcp = if scope.root().is_some() {
        &[][..]
    } else {
        expected.mcp.as_slice()
    };
    for server in expected_mcp
        .iter()
        .filter(|part| part.runs_on(Agent::Codex))
    {
        let servers = rpc::mcp(env, scope, &server.id)?;
        match servers.iter().find(|row| {
            row.plugin_id.as_deref() == Some(&package.plugin_key) && row.name == server.id
        }) {
            Some(row) if row.tools_error.is_none() => {}
            Some(_) => report(
                VerifyKind::CouldNotCheck,
                format!(
                    "MCP server {:?} from {} could not list tools",
                    server.id, package.plugin_key
                ),
            ),
            None => report(
                VerifyKind::PartMissing,
                format!(
                    "MCP server {:?} from {} is missing from Codex",
                    server.id, package.plugin_key
                ),
            ),
        }
    }
    Ok(())
}

pub(super) fn marketplace(env: &AgentEnv, scope: &ScopeId, generation: u64) -> PathBuf {
    state::marketplace_dir(&env.state_dir, Agent::Codex, scope, generation)
}

pub(super) fn stamps(
    env: &AgentEnv,
    scope: &ScopeId,
    generation: u64,
    external: &[super::marker::ExternalEntry],
) -> Result<Vec<FileStamp>, AdapterError> {
    let mut files = BTreeSet::from([marketplace(env, scope, generation).join(MANIFEST)]);
    files.extend(external.iter().map(|entry| entry.file.clone()));
    files
        .into_iter()
        .map(|file| FileStamp::read(&file).map_err(|error| AdapterError::io(&file, error)))
        .collect()
}

#[cfg(test)]
mod trust_tests;
