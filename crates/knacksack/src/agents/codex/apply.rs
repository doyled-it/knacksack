use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::ErrorKind,
    path::Path,
};

use crate::agents::{
    Adapter, AdapterError, AdapterWarning, Agent, AgentEnv, Applied, Current, Desired,
    PackageOutcome, Plan, ScopeId,
    build::{self, BuildSpec, MarketplaceEntry, NoRewrite},
    marker::{ExternalEntry, FileStamp, OwnedPackage, Owner, PackageFailure, Pending},
    state::{self, ScopeLock},
    tree_compare,
};

use super::{
    CodexAdapter, MANIFEST, TIMEOUT, cli, generated, marketplace,
    settings::{self, Settings},
    stamps, trust,
};

pub(super) fn next_generation(owner: Option<&Owner>) -> Result<u64, AdapterError> {
    let generation = owner.map_or(0, |owner| {
        owner.pending.as_ref().map_or(owner.generation, |pending| {
            pending.generation.max(owner.generation)
        })
    });
    generation
        .checked_add(1)
        .ok_or_else(|| AdapterError::Conflict {
            message: "marketplace generation overflow".into(),
        })
}

pub(super) fn reusable_layout(
    scope: &ScopeId,
    desired: &Desired,
    owner: &Owner,
) -> Result<bool, AdapterError> {
    use crate::agents::marker::{GENERATOR_VERSION, KS_VERSION};
    if desired.repair
        || owner.pending.is_some()
        || owner.failures.is_empty()
        || owner.generator_version != GENERATOR_VERSION
        || owner.ks_version != KS_VERSION
    {
        return Ok(false);
    }
    let previous: BTreeMap<_, _> = owner
        .packages
        .iter()
        .chain(owner.failures.iter().map(|failure| &failure.package))
        .map(|package| (package.name.as_str(), package))
        .collect();
    if previous.len() != desired.packages.len() {
        return Ok(false);
    }
    for package in &desired.packages {
        let wanted = OwnedPackage::from_desired(scope, package, KS_VERSION)?;
        if !previous.get(package.name.as_str()).is_some_and(|previous| {
            previous.source == wanted.source && previous.fingerprint == wanted.fingerprint
        }) {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) fn drift(
    env: &AgentEnv,
    scope: &ScopeId,
    owner: &Owner,
    allow_enablement_override: bool,
) -> Result<Vec<String>, AdapterError> {
    let user = Settings::read(settings::user_path(env))?;
    let project = settings::project_path(scope)
        .map(Settings::read_project)
        .transpose()?;
    drift_with_settings(
        env,
        scope,
        owner,
        allow_enablement_override,
        &user,
        project.as_ref(),
    )
}

pub(super) fn drift_with_settings(
    env: &AgentEnv,
    scope: &ScopeId,
    owner: &Owner,
    allow_enablement_override: bool,
    user: &Settings,
    project: Option<&Settings>,
) -> Result<Vec<String>, AdapterError> {
    let mut findings = Vec::new();
    if owner.pending.is_some() {
        findings.push("Codex update is pending".into());
    }
    if !owner.packages.is_empty()
        || owner
            .failures
            .iter()
            .any(|failure| failure.package.generated_checksum.is_some())
    {
        let manifest = marketplace(env, scope, owner.generation).join(MANIFEST);
        let matches = FileStamp::read(&manifest)
            .ok()
            .is_some_and(|current| owner.last_files.contains(&current));
        if !matches {
            findings.push(format!("{} changed or is missing", manifest.display()));
        }
    }
    for entry in &owner.external {
        let override_exists = [user].into_iter().chain(project).any(|doc| {
            observed_enablement(doc, entry, owner)
                .is_some_and(|enabled| allow_enablement_override || !enabled)
        });
        if !override_exists
            && !user.matches(entry)
            && !project.is_some_and(|doc| doc.matches(entry))
        {
            findings.push(format!(
                "{} in {} changed or is missing",
                entry.path.join("."),
                entry.file.display()
            ));
        }
    }
    Ok(findings)
}

fn observed_enablement(doc: &Settings, entry: &ExternalEntry, owner: &Owner) -> Option<bool> {
    let [group, key, leaf] = entry.path.as_slice() else {
        return None;
    };
    if entry.file != doc.file
        || group != "plugins"
        || leaf != "enabled"
        || !owner
            .packages
            .iter()
            .any(|package| &package.plugin_key == key)
    {
        return None;
    }
    doc.get(&entry.path).and_then(toml_edit::Item::as_bool)
}

pub(super) fn lock_user_settings(env: &AgentEnv) -> Result<ScopeLock, AdapterError> {
    ScopeLock::acquire(&env.state_dir.join("codex-settings"), TIMEOUT)
}

pub(super) fn apply(
    env: &AgentEnv,
    scope: &ScopeId,
    desired: &Desired,
    plan: &Plan,
) -> Result<Applied, AdapterError> {
    if !plan.is_stale_cleanup()
        && (!desired.repair || desired.packages.is_empty())
        && CodexAdapter.installation_current(
            env,
            scope,
            desired,
            &CodexAdapter.owned(env, scope)?,
            false,
        )? == Current::Yes
    {
        return Ok(Applied {
            warnings: plan.warnings.clone(),
            ..Applied::default()
        });
    }
    if !desired.packages.is_empty() && scope.is_orphan() {
        return Err(AdapterError::Conflict {
            message: format!("project for Codex scope {:?} is missing", scope.key()),
        });
    }
    desired.check_local_approvals(&env.state_dir, Agent::Codex)?;
    let state = state::scope_dir(&env.state_dir, Agent::Codex, scope);
    let _scope_lock = ScopeLock::acquire(&state, TIMEOUT)?;
    let _settings_lock = lock_user_settings(env)?;
    plan.check_stale_cleanup(scope)?;
    let marker = state::owner_path(&env.state_dir, Agent::Codex, scope);
    let mut owner = CodexAdapter
        .owned(env, scope)?
        .unwrap_or_else(|| Owner::new(Agent::Codex, scope));
    let user_file = settings::user_path(env);
    let project_file = settings::project_path(scope);
    let user = Settings::read(user_file.clone())?;
    let project = project_file
        .clone()
        .map(Settings::read_project)
        .transpose()?;
    let mut applied = Applied {
        warnings: plan.warnings.clone(),
        ..Applied::default()
    };
    if let Some(root) = scope.root().filter(|_| !desired.packages.is_empty())
        && user
            .get(&["projects", path_str(root)?, "trust_level"])
            .and_then(toml_edit::Item::as_str)
            != Some("trusted")
    {
        applied.warnings.push(AdapterWarning::ProjectNotTrusted {
            project: root.to_owned(),
        });
    }
    let mut ownership = owned_settings(&owner, &user_file, project_file.as_deref());
    let preserved: Vec<_> = ownership
        .iter()
        .filter(|entry| owner.external.contains(entry))
        .filter_map(|entry| {
            let value = [&user]
                .into_iter()
                .chain(project.as_ref())
                .find_map(|doc| observed_enablement(doc, entry, &owner))?;
            if value && !desired.repair {
                return None;
            }
            let keys = entry.path.iter().map(String::as_str).collect::<Vec<_>>();
            Some(settings::entry(&entry.file, &keys, value))
        })
        .collect();
    ownership.extend(preserved.iter().cloned());
    let mut owned_keys: BTreeSet<_> = owner
        .packages
        .iter()
        .map(|package| package.plugin_key.clone())
        .collect();
    let mut keys = owned_keys.clone();
    for entry in &ownership {
        if let [group, key, leaf] = entry.path.as_slice()
            && group == "plugins"
            && leaf == "enabled"
        {
            keys.insert(key.clone());
            if user.matches(entry) || project.as_ref().is_some_and(|doc| doc.matches(entry)) {
                owned_keys.insert(key.clone());
            }
        }
    }
    for package in &desired.packages {
        let plugin = scope.plugin_key(&package.name)?;
        keys.insert(plugin.clone());
        for part in package.parts.hooks_for_agent(Agent::Codex) {
            let key = format!("{plugin}:{}", part.id);
            user.check_table(&["hooks", "state", &key], &ownership)?;
        }
    }
    user.check_table(&["marketplaces", &owner.marketplace], &ownership)?;
    for key in &keys {
        user.check_table(&["plugins", key], &ownership)?;
        if let Some(project) = &project {
            project.check_table(&["plugins", key], &ownership)?;
        }
    }
    for entry in &ownership {
        if let [hooks, state, key, _] = entry.path.as_slice() {
            user.check_table(&[hooks, state, key], &ownership)?;
        }
    }
    if !desired.repair
        && !plan.is_stale_cleanup()
        && CodexAdapter.installation_current(
            env,
            scope,
            desired,
            &CodexAdapter.owned(env, scope)?,
            false,
        )? == Current::Yes
    {
        return Ok(applied);
    }

    let active = marketplace(env, scope, owner.generation);
    let reuse = reusable_layout(scope, desired, &owner)?
        && drift(env, scope, &owner, false)?.is_empty()
        && owner.failures.iter().all(|failure| {
            failure
                .package
                .generated_checksum
                .as_ref()
                .is_none_or(|hash| {
                    tree_compare::generated_checksum(
                        env,
                        &active.join("plugins").join(&failure.package.name),
                        &failure.package,
                    )
                    .is_ok_and(|(actual, _)| actual.as_ref() == Some(hash))
                })
        });
    let generation = if reuse {
        owner.generation
    } else {
        next_generation(Some(&owner))?
    };
    let selected_root = marketplace(env, scope, generation);
    let packages = if reuse {
        let mut packages = owner.packages.clone();
        for failure in &owner.failures {
            if failure.package.generated_checksum.is_some() {
                packages.push(failure.package.clone());
            } else {
                applied.outcomes.push(PackageOutcome {
                    package: failure.package.name.clone(),
                    result: Err(failure.message.clone()),
                });
            }
        }
        packages.sort_by(|left, right| left.name.cmp(&right.name));
        packages
    } else {
        stage(env, scope, desired, &owner, generation, &mut applied)?
    };
    let user_enabled = project.is_none();
    let keep_enabled = |file: &Path, key: &str, default| {
        let path = ["plugins", key, "enabled"];
        preserved
            .iter()
            .find(|entry| entry.file == file && entry.path == path)
            .map_or(default, |entry| entry.value == "true")
    };
    let mut external = Vec::new();
    if !packages.is_empty() {
        external.push(settings::entry(
            &user_file,
            &["marketplaces", &owner.marketplace, "source_type"],
            "local",
        ));
        external.push(settings::entry(
            &user_file,
            &["marketplaces", &owner.marketplace, "source"],
            path_str(&selected_root)?,
        ));
    }
    for package in &packages {
        let built = selected_root.join("plugins").join(&package.name);
        applied.warnings.extend(trust::command_warning(
            &package.name,
            trust::unsupported_hooks(&built)?,
        ));
        external.push(settings::entry(
            &user_file,
            &["plugins", &package.plugin_key, "enabled"],
            keep_enabled(&user_file, &package.plugin_key, user_enabled),
        ));
        if let Some(project) = &project_file {
            external.push(settings::entry(
                project,
                &["plugins", &package.plugin_key, "enabled"],
                keep_enabled(project, &package.plugin_key, true),
            ));
        }
    }
    let mut kept_keys = retained_trust(&owner, &packages);
    let previous_keys = kept_keys.clone();
    // An absent trust setting is a revocation. Stop tracking the missing keys.
    kept_keys.retain(|key| {
        owner.external.iter().filter(|entry| matches!(entry.path.as_slice(),
            [hooks, state, entry_key, _] if hooks == "hooks" && state == "state" && entry_key == key))
            .filter(|entry| user.matches(entry)).count() == 2
    });
    let mut revoked = owner.revoked.clone();
    for record in &owner.trusted {
        let mut revoked_record = record.clone();
        revoked_record
            .keys
            .retain(|key| previous_keys.contains(key) && !kept_keys.contains(key));
        if !revoked_record.keys.is_empty() {
            revoked.push(revoked_record);
        }
    }
    external.extend(ownership.iter().filter(|entry| matches!(entry.path.as_slice(),
        [hooks, _, key, _] if hooks == "hooks" && kept_keys.contains(key) && owner.external.contains(entry))).cloned());
    let mut recovery = ownership.clone();
    for entry in &external {
        if !recovery.contains(entry) {
            recovery.push(entry.clone());
        }
    }
    if !user_enabled {
        recovery.extend(packages.iter().map(|package| {
            settings::entry(
                &user_file,
                &["plugins", &package.plugin_key, "enabled"],
                true,
            )
        }));
    }
    owner.pending = Some(Pending {
        claude_settings: Vec::new(),
        generation,
        external: recovery,
    });
    owner.write(&marker)?;
    let allowed = &owner
        .pending
        .as_ref()
        .expect("pending ownership was written")
        .external;

    let mut user = Settings::read(user_file.clone())?;
    for entry in &ownership {
        if let [hooks, state, key, _] = entry.path.as_slice() {
            user.check_table(&[hooks, state, key], &ownership)?;
            if !external.contains(entry) && user.matches(entry) {
                applied.needs_restart = true;
                user.remove(entry);
            }
        }
    }
    user.write()?;
    let wanted: BTreeSet<_> = packages
        .iter()
        .map(|package| package.plugin_key.as_str())
        .collect();
    for key in owned_keys
        .iter()
        .filter(|key| !wanted.contains(key.as_str()))
    {
        let settings = Settings::read(user_file.clone())?;
        settings.check_table(&["plugins", key], &ownership)?;
        if plan.is_stale_cleanup() && settings.get(&["plugins", key]).is_none() {
            continue;
        }
        cli::run(env, &cli::spec(env, ["plugin", "remove", key, "--json"]))?;
        applied.needs_restart = true;
        let name = key.split_once('@').map_or(key.as_str(), |(name, _)| name);
        if !applied
            .outcomes
            .iter()
            .any(|outcome| outcome.package == name)
        {
            record(&mut applied, name, Ok(()));
        }
    }
    let settings = Settings::read(user_file.clone())?;
    settings.check_table(&["marketplaces", &owner.marketplace], &ownership)?;
    let old_source = settings
        .get(&["marketplaces", &owner.marketplace, "source"])
        .and_then(toml_edit::Item::as_str);
    let desired_source = (!packages.is_empty())
        .then(|| path_str(&selected_root))
        .transpose()?;
    if old_source != desired_source
        || plan.is_stale_cleanup()
            && settings
                .get(&["marketplaces", &owner.marketplace])
                .is_some()
    {
        applied.needs_restart = true;
        if settings
            .get(&["marketplaces", &owner.marketplace])
            .is_some()
        {
            cli::run(
                env,
                &cli::spec(env, ["plugin", "marketplace", "remove", &owner.marketplace]),
            )?;
        }
        if let Some(path) = desired_source {
            let dir = env.codex_dir();
            fs::create_dir_all(&dir).map_err(|error| AdapterError::io(&dir, error))?;
            cli::run(env, &cli::spec(env, ["plugin", "marketplace", "add", path]))?;
        }
    }

    for package in &packages {
        if applied
            .outcomes
            .iter()
            .any(|outcome| outcome.package == package.name && outcome.result.is_err())
        {
            continue;
        }
        let user = Settings::read(user_file.clone())?;
        user.check_table(&["plugins", &package.plugin_key], allowed)?;
        if user
            .get(&["marketplaces", &owner.marketplace, "source"])
            .and_then(toml_edit::Item::as_str)
            != desired_source
            || user
                .get(&["marketplaces", &owner.marketplace, "source_type"])
                .and_then(toml_edit::Item::as_str)
                != Some("local")
        {
            return Err(AdapterError::Foreign {
                file: user.file,
                entry: format!("marketplaces.{}", owner.marketplace),
            });
        }
        let before = owner
            .packages
            .iter()
            .find(|before| before.plugin_key == package.plugin_key);
        let installed = user
            .get(&["plugins", &package.plugin_key, "enabled"])
            .and_then(toml_edit::Item::as_bool)
            .is_some();
        let enable_at_user = keep_enabled(&user_file, &package.plugin_key, user_enabled);
        let disabled = if let Some(file) = &project_file {
            !keep_enabled(file, &package.plugin_key, true)
        } else {
            !enable_at_user
        };
        let add = !disabled
            && (desired.repair
                || !installed
                || before
                    .is_none_or(|before| before.generated_checksum != package.generated_checksum));
        let result = if add {
            cli::run(
                env,
                &cli::spec(env, ["plugin", "add", &package.plugin_key, "--json"]),
            )
            .map(|_| ())
        } else {
            Ok(())
        };
        if result.is_err() {
            let user = Settings::read(user_file.clone())?;
            let path = ["plugins", &package.plugin_key];
            user.check_table(&path, allowed)?;
            if user.get(&path).is_some() {
                cli::run(
                    env,
                    &cli::spec(env, ["plugin", "remove", &package.plugin_key, "--json"]),
                )?;
                applied.needs_restart = true;
            }
            let mut user = Settings::read(user_file.clone())?;
            for entry in &ownership {
                if let [group, state, key, _] = entry.path.as_slice()
                    && group == "hooks"
                    && key
                        .split_once(':')
                        .is_some_and(|(plugin, _)| plugin == package.plugin_key)
                {
                    user.check_table(&[group, state, key], &ownership)?;
                    applied.needs_restart |= user.matches(entry);
                    user.remove(entry);
                    kept_keys.remove(key);
                }
            }
            user.write()?;
            external.retain(|entry| {
                !matches!(entry.path.as_slice(), [group, key, _] if group == "plugins" && *key == package.plugin_key)
                    && !matches!(entry.path.as_slice(), [group, _, key, _] if group == "hooks" && key.split_once(':').is_some_and(|(plugin, _)| plugin == package.plugin_key))
            });
            record(&mut applied, &package.name, result);
            continue;
        }
        applied.needs_restart |= add;
        if !enable_at_user {
            let mut user = Settings::read(user_file.clone())?;
            let path = ["plugins", &package.plugin_key, "enabled"];
            if user.get(&path).is_some() {
                user.check_table(&path[..2], allowed)?;
                user.set(&settings::entry(&user_file, &path, false))?;
                user.write()?;
            }
        }
        record(&mut applied, &package.name, result);
    }
    plan.check_stale_cleanup(scope)?;
    if let Some(mut project) = project_file.map(Settings::read_project).transpose()? {
        for key in &keys {
            project.check_table(&["plugins", key], &ownership)?;
        }
        for entry in &ownership {
            if entry.file == project.file && !external.contains(entry) {
                applied.needs_restart |= project.matches(entry);
                project.remove(entry);
            }
        }
        for entry in &external {
            if entry.file == project.file {
                applied.needs_restart |= !project.matches(entry);
                project.set(entry)?;
            }
        }
        project.write()?;
    }
    if applied.needs_restart {
        add_restart(&mut applied);
    }
    let failures: Vec<_> = desired
        .packages
        .iter()
        .filter_map(|wanted| {
            let error = applied
                .outcomes
                .iter()
                .find(|outcome| outcome.package == wanted.name)?
                .result
                .as_ref()
                .err()?;
            Some((wanted, error.clone()))
        })
        .map(|(wanted, message)| {
            let mut package =
                OwnedPackage::from_desired(scope, wanted, super::super::marker::KS_VERSION)?;
            package.generated_checksum = packages
                .iter()
                .find(|staged| staged.fingerprint == package.fingerprint)
                .and_then(|staged| staged.generated_checksum.clone());
            Ok(PackageFailure { package, message })
        })
        .collect::<Result<_, AdapterError>>()?;

    let user = Settings::read(user_file)?;
    let project = settings::project_path(scope)
        .map(Settings::read_project)
        .transpose()?;
    if let Some(entry) = external.iter().find(|entry| {
        !user.matches(entry) && !project.as_ref().is_some_and(|doc| doc.matches(entry))
    }) {
        return Err(AdapterError::Conflict {
            message: format!("{} changed during Codex setup", entry.file.display()),
        });
    }
    if packages.is_empty() && failures.is_empty() {
        if plan.is_stale_cleanup()
            && let Some(entry) = ownership
                .iter()
                .find(|entry| user.get(&entry.path).is_some() && entry.file == user.file)
        {
            return Err(AdapterError::OwnedValueChanged {
                file: user.file.clone(),
                entry: entry.path.join("."),
            });
        }
        collect_generations(&state, owner.generation, generation, true)?;
        fs::remove_file(&marker).map_err(|error| AdapterError::io(&marker, error))?;
        return Ok(applied);
    }
    let mut next = Owner::new(Agent::Codex, scope);
    next.generation = generation;
    if !packages.is_empty() {
        next.last_files = stamps(env, scope, generation, &external)?;
    }
    next.external = external;
    next.trusted = owner
        .trusted
        .into_iter()
        .filter_map(|mut record| {
            if wanted.contains(record.plugin_key.as_str()) {
                record.keys.retain(|key| kept_keys.contains(key));
                Some(record)
            } else {
                None
            }
        })
        .collect();
    next.packages = packages
        .into_iter()
        .filter(|package| {
            !failures
                .iter()
                .any(|failure| failure.package.fingerprint == package.fingerprint)
        })
        .collect();
    next.revoked = retain_hook_records(revoked, &next.packages, |_| true);
    next.user_trusted = retain_hook_records(owner.user_trusted, &next.packages, |new| {
        owner.packages.iter().any(|old| {
            old.plugin_key == new.plugin_key && old.generated_checksum == new.generated_checksum
        })
    });
    next.failures = failures;
    next.write(&marker)?;
    if !desired.repair {
        collect_generations(&state, owner.generation, generation, false)?;
    }
    Ok(applied)
}

fn retain_hook_records(
    mut records: Vec<crate::agents::marker::TrustedRecord>,
    packages: &[OwnedPackage],
    current: impl Fn(&OwnedPackage) -> bool,
) -> Vec<crate::agents::marker::TrustedRecord> {
    records.retain_mut(|record| {
        let Some(package) = packages.iter().find(|package| {
            package.plugin_key == record.plugin_key
                && package.store_checksum == record.store_checksum
                && current(package)
        }) else {
            return false;
        };
        record.keys.retain(|key| {
            key.strip_prefix(&format!("{}:", package.plugin_key))
                .is_some_and(|id| package.codex_hook_ids.iter().any(|known| known == id))
        });
        !record.keys.is_empty()
    });
    records
}

fn stage(
    env: &AgentEnv,
    scope: &ScopeId,
    desired: &Desired,
    owner: &Owner,
    generation: u64,
    applied: &mut Applied,
) -> Result<Vec<OwnedPackage>, AdapterError> {
    if desired.packages.is_empty() {
        return Ok(Vec::new());
    }
    let dir = marketplace(env, scope, generation);
    let private = dir.with_extension("staging");
    remove_dir(&private)?;
    remove_dir(&dir)?;
    let plugin_dir = private.join("plugins");
    fs::create_dir_all(&plugin_dir).map_err(|error| AdapterError::io(&plugin_dir, error))?;
    let result = (|| {
        let mut packages = Vec::new();
        for package in &desired.packages {
            let mut entry =
                OwnedPackage::from_desired(scope, package, super::super::marker::KS_VERSION)?;
            let dest = plugin_dir.join(&package.name);
            let cache = package
                .sandbox
                .launcher
                .as_ref()
                .map(|_| {
                    let version = generated::cache_version(package)?;
                    Ok::<_, AdapterError>(trust::cache_base(env, &entry).join(version))
                })
                .transpose()?;
            match generated::build(package, &dest, cache.as_deref()) {
                Ok(hash) => {
                    entry.generated_checksum = Some(hash);
                    entry.codex_hook_ids = trust::supported_hook_ids(&dest)?;
                    packages.push(entry);
                }
                Err(error) => {
                    record(applied, &package.name, Err(error));
                    remove_dir(&dest)?;
                    if let Some(previous) = owner
                        .packages
                        .iter()
                        .find(|previous| previous.plugin_key == entry.plugin_key)
                    {
                        let tree = marketplace(env, scope, owner.generation)
                            .join("plugins")
                            .join(&previous.name);
                        let (actual, skipped) =
                            tree_compare::generated_checksum(env, &tree, previous)?;
                        if actual.is_none() || actual != previous.generated_checksum {
                            return Err(AdapterError::io(&tree, "previous generation has changed"));
                        }
                        let output = build::build_retained(
                            &BuildSpec {
                                name: &previous.name,
                                version: previous.version.as_ref(),
                                agent: Agent::Codex,
                                kind: crate::agents::PackageKind::Plugin,
                                tree: &tree,
                                without: &[],
                                rewrite: &NoRewrite,
                                finish: &|_| Ok(()),
                            },
                            &dest,
                            &skipped,
                        )
                        .map_err(|error| AdapterError::io(&dest, error))?;
                        if Some(output.generated_checksum) != previous.generated_checksum {
                            return Err(AdapterError::io(&tree, "previous generation has changed"));
                        }
                        packages.push(previous.clone());
                    }
                }
            }
        }
        if !packages.is_empty() {
            let items: Vec<_> = packages
                .iter()
                .map(|package| MarketplaceEntry {
                    name: package.name.clone(),
                    version: package.version.clone(),
                    relative_dir: Path::new("plugins").join(&package.name),
                })
                .collect();
            build::write_marketplace(Agent::Codex, &scope.marketplace_name(), &private, &items)
                .map_err(|error| AdapterError::io(&private, error))?;
            state::rename(&private, &dir).map_err(|error| AdapterError::io(&dir, error))?;
        }
        Ok(packages)
    })();
    remove_dir(&private)?;
    result
}

fn retained_trust(owner: &Owner, packages: &[OwnedPackage]) -> BTreeSet<String> {
    owner
        .trusted
        .iter()
        .filter(|record| {
            let old = owner
                .packages
                .iter()
                .find(|package| package.plugin_key == record.plugin_key);
            let new = packages
                .iter()
                .find(|package| package.plugin_key == record.plugin_key);
            old.zip(new).is_some_and(|(old, new)| {
                old.store_checksum == new.store_checksum
                    && old.generated_checksum == new.generated_checksum
                    && record.store_checksum == new.store_checksum
            })
        })
        .flat_map(|record| record.keys.iter().cloned())
        .collect()
}

pub(super) fn owned_settings(
    owner: &Owner,
    user: &Path,
    project: Option<&Path>,
) -> Vec<ExternalEntry> {
    let mut seen = BTreeSet::new();
    let valid_plugin = |key: &str| {
        key.split_once('@').is_some_and(|(name, market)| {
            knacksack_index::names::validate_package_name(name) && market == owner.marketplace
        })
    };
    owner
        .external
        .iter()
        .chain(owner.pending.iter().flat_map(|pending| &pending.external))
        .filter(|entry| match entry.path.as_slice() {
            [group, name, leaf] if group == "marketplaces" => {
                entry.file == user
                    && name == &owner.marketplace
                    && matches!(leaf.as_str(), "source" | "source_type")
            }
            [group, key, leaf] if group == "plugins" => {
                (entry.file == user || project == Some(entry.file.as_path()))
                    && valid_plugin(key)
                    && leaf == "enabled"
            }
            [group, state, key, leaf] if group == "hooks" => {
                entry.file == user
                    && state == "state"
                    && key
                        .split_once(':')
                        .is_some_and(|(plugin, _)| valid_plugin(plugin))
                    && matches!(leaf.as_str(), "trusted_hash" | "trusted_content_hash")
            }
            _ => false,
        })
        .filter(|entry| seen.insert((&entry.file, &entry.path, &entry.value)))
        .cloned()
        .collect()
}

fn collect_generations(
    state: &Path,
    previous: u64,
    current: u64,
    uninstall: bool,
) -> Result<(), AdapterError> {
    let files = fs::read_dir(state).map_err(|error| AdapterError::io(state, error))?;
    for file in files {
        let file = file.map_err(|error| AdapterError::io(state, error))?;
        let name = file.file_name();
        let generation = name
            .to_str()
            .and_then(|name| name.strip_prefix("marketplace-"));
        let remove = generation.is_some_and(|number| {
            if let Some(number) = number.strip_suffix(".staging") {
                return number.parse::<u64>().is_ok_and(|number| number <= current);
            }
            number.parse::<u64>().is_ok_and(|number| {
                number <= current && (uninstall || number != previous && number != current)
            })
        });
        if remove {
            remove_dir(&file.path())?;
        }
    }
    Ok(())
}

fn remove_dir(path: &Path) -> Result<(), AdapterError> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(AdapterError::io(path, error)),
    }
}

pub(super) fn path_str(path: &Path) -> Result<&str, AdapterError> {
    path.to_str()
        .ok_or_else(|| AdapterError::io(path, "Codex requires a Unicode path"))
}

fn record(applied: &mut Applied, package: &str, result: Result<(), AdapterError>) {
    applied.outcomes.push(PackageOutcome {
        package: package.into(),
        result: result.map_err(|error| error.to_string()),
    });
}

fn add_restart(applied: &mut Applied) {
    if !applied.warnings.contains(&AdapterWarning::NeedsRestart) {
        applied.warnings.push(AdapterWarning::NeedsRestart);
    }
}
