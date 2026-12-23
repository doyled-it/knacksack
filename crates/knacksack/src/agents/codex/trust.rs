use std::{
    cell::OnceCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
};

use crate::{
    agents::{
        Adapter, AdapterError, AdapterWarning, Agent, AgentEnv, ApprovedTrust, HookObservations,
        HookTrust, PartId, ScopeId, TrustItem,
        local_trust::LocalTrust,
        marker::{OwnedPackage, Owner, Pending, TrustedRecord},
        parts,
        state::{self, ScopeLock},
        tree_compare::{SourceCaches, Tree, generated_source},
        types::codex_hook_event_supported,
    },
    checksum::{Checksum, Domain, Entry, EntryKind, checksum, entries_from_dir},
    manifest::normalize_plugin_path,
};
use knacksack_index::{ApprovalKind, names::validate_package_name};

use super::{
    CodexAdapter, TIMEOUT,
    apply::{self, path_str},
    marketplace,
    rpc::{self, Hook},
    settings::{self, Settings},
    stamps,
};

const MIGRATED_SKILLS: &str = ".codex-plugin/migrated-command-skills/";
const ROOT_TOKENS: [(&str, &str); 2] = [
    ("${PLUGIN_ROOT}", "${PLUGIN_ROOT:-"),
    ("${CLAUDE_PLUGIN_ROOT}", "${CLAUDE_PLUGIN_ROOT:-"),
];

impl HookTrust for CodexAdapter {
    fn wrapping_grants(
        &self,
        env: &AgentEnv,
        scope: &ScopeId,
        owner: &Owner,
        desired: &crate::agents::Desired,
    ) -> Result<BTreeSet<(String, Checksum)>, AdapterError> {
        let changing: Vec<_> = owner
            .packages
            .iter()
            .filter(|old| {
                !old.codex_hook_ids.is_empty()
                    && desired
                        .packages
                        .iter()
                        .any(|package| old.changes_wrapping(package))
            })
            .collect();
        if changing.is_empty() {
            return Ok(BTreeSet::new());
        }
        let user = Settings::read(settings::user_path(env))?;
        let project = settings::project_path(scope)
            .map(Settings::read_project)
            .transpose()?;
        let mut grants = BTreeSet::new();
        for package in changing {
            if project
                .as_ref()
                .unwrap_or(&user)
                .plugin_disabled(&package.plugin_key)
            {
                continue;
            }
            for id in &package.codex_hook_ids {
                let key = format!("{}:{id}", package.plugin_key);
                if owner.external.iter().any(|entry| {
                    matches!(entry.path.as_slice(), [hooks, state, owned_key, _]
                        if hooks == "hooks" && state == "state" && owned_key == &key)
                        && user.matches(entry)
                }) {
                    grants.insert((key, package.store_checksum.clone()));
                }
            }
        }
        Ok(grants)
    }

    fn missing_grants(
        &self,
        env: &AgentEnv,
        scope: &ScopeId,
        owner: &Owner,
        include_revoked: bool,
    ) -> Result<BTreeSet<(String, Checksum)>, AdapterError> {
        if owner.packages.iter().all(|p| p.codex_hook_ids.is_empty()) {
            return Ok(BTreeSet::new());
        }
        let user = Settings::read(settings::user_path(env))?;
        let project = settings::project_path(scope)
            .map(Settings::read_project)
            .transpose()?;
        Ok(
            owned_hooks_without_grants(owner, &user, project.as_ref(), include_revoked)
                .map(|(key, package)| (key, package.store_checksum.clone()))
                .collect(),
        )
    }

    fn pending(&self, env: &AgentEnv, scope: &ScopeId) -> Result<Vec<TrustItem>, AdapterError> {
        Ok(self.observe(env, scope)?.pending)
    }

    fn observe(&self, env: &AgentEnv, scope: &ScopeId) -> Result<HookObservations, AdapterError> {
        let Some(owner) = self.owned(env, scope)? else {
            return Ok(HookObservations::default());
        };
        if owner.packages.is_empty() {
            return Ok(HookObservations::default());
        }
        let hooks = rpc::list(env, scope)?;
        let mut result = HookObservations::default();
        let root = marketplace(env, scope, owner.generation);
        for package in &owner.packages {
            let mut commands = None;
            for hook in owned_hooks(&hooks, package) {
                if hook.handler_type != "command" {
                    continue;
                }
                let part = checked_id(hook, package)?;
                if !package.codex_hook_ids.contains(&part.id) {
                    continue;
                }
                let commands = match &commands {
                    Some(commands) => commands,
                    None => {
                        let built = root.join("plugins").join(&package.name);
                        commands.insert(
                            parts::plugin_hook_commands(&built)
                                .map_err(|error| AdapterError::io(&built, error))?,
                        )
                    }
                };
                if !commands.iter().any(|source| {
                    source.part == part
                        && source
                            .event
                            .as_deref()
                            .is_some_and(codex_hook_event_supported)
                }) {
                    continue;
                }
                if hook.trust_status == "trusted" {
                    result.trusted.push(TrustedRecord {
                        plugin_key: package.plugin_key.clone(),
                        store_checksum: package.store_checksum.clone(),
                        keys: vec![hook.key.clone()],
                    });
                    continue;
                }
                let command = hook
                    .command
                    .clone()
                    .ok_or_else(|| conflict("Codex did not report a hook command"))?;
                result.pending.push(TrustItem {
                    plugin_key: package.plugin_key.clone(),
                    hook: part,
                    command,
                    store_checksum: package.store_checksum.clone(),
                    needs_reprompt: owner.trusted.iter().any(|record| {
                        record.plugin_key == package.plugin_key
                            && record.store_checksum != package.store_checksum
                    }),
                });
            }
        }
        Ok(result)
    }

    fn remember_user_trust(
        &self,
        env: &AgentEnv,
        scope: &ScopeId,
        trusted: &[TrustedRecord],
    ) -> Result<(), AdapterError> {
        if trusted.is_empty() {
            return Ok(());
        }
        let _scope = ScopeLock::acquire(
            &state::scope_dir(&env.state_dir, Agent::Codex, scope),
            TIMEOUT,
        )?;
        let Some(mut owner) = self.owned(env, scope)? else {
            return Ok(());
        };
        let count = owner.user_trusted.len();
        for record in trusted {
            let current = owner.packages.iter().any(|package| {
                package.plugin_key == record.plugin_key
                    && package.store_checksum == record.store_checksum
                    && record.keys.iter().all(|key| {
                        key.strip_prefix(&format!("{}:", record.plugin_key))
                            .is_some_and(|id| {
                                package.codex_hook_ids.iter().any(|known| known == id)
                            })
                    })
            });
            if current && !owner.user_trusted.contains(record) {
                owner.user_trusted.push(record.clone());
            }
        }
        if owner.user_trusted.len() != count {
            owner.write(&state::owner_path(&env.state_dir, Agent::Codex, scope))?;
        }
        Ok(())
    }

    fn grant(
        &self,
        env: &AgentEnv,
        scope: &ScopeId,
        items: &[ApprovedTrust],
    ) -> Result<(), AdapterError> {
        if items.is_empty() {
            return Ok(());
        }
        let dir = state::scope_dir(&env.state_dir, Agent::Codex, scope);
        let _scope = ScopeLock::acquire(&dir, TIMEOUT)?;
        let _settings = apply::lock_user_settings(env)?;
        let marker = state::owner_path(&env.state_dir, Agent::Codex, scope);
        let mut owner = self
            .owned(env, scope)?
            .ok_or_else(|| conflict("Codex ownership marker is absent"))?;
        if owner.pending.is_some() {
            return Err(conflict(
                "finish the pending Codex update before granting hook trust",
            ));
        }
        let root = marketplace(env, scope, owner.generation);
        let user_file = settings::user_path(env);
        let mut settings = Settings::read(user_file.clone())?;
        check_marketplace(&settings, &owner, &root)?;
        let ownership =
            apply::owned_settings(&owner, &user_file, settings::project_path(scope).as_deref());
        let local = LocalTrust::open(&env.state_dir)?;
        let observed = rpc::list(env, scope)?;
        let mut selected = BTreeMap::new();
        let mut changes = Vec::new();
        for approved in items {
            let package = owner
                .packages
                .iter()
                .find(|package| package.plugin_key == approved.item.plugin_key)
                .ok_or_else(|| conflict("hook approval does not identify an owned plugin"))?;
            if approved.item.store_checksum != package.store_checksum
                || approved.source != package.source
            {
                return Err(AdapterError::Unapproved {
                    package: package.name.clone(),
                });
            }
            let reprompt = approved.item.needs_reprompt
                || owner.trusted.iter().any(|record| {
                    record.plugin_key == package.plugin_key
                        && record.store_checksum != package.store_checksum
                });
            local.require_hook_confirmation(&package.name, approved, reprompt)?;
            let key = format!("{}:{}", package.plugin_key, approved.item.hook.id);
            let mut candidates = owned_hooks(&observed, package).filter(|hook| hook.key == key);
            let hook = candidates
                .next()
                .ok_or_else(|| conflict("the approved hook was not reported by Codex"))?;
            if candidates.next().is_some() || selected.insert(key.clone(), hook).is_some() {
                return Err(conflict(
                    "Codex hook trust request contains a duplicate identity",
                ));
            }
            let built = root.join("plugins").join(&package.name);
            CacheChecks::for_grant(env, &built, package)
                .validate_hook(hook, Some(&approved.item.command))?;
            settings.check_table(&["hooks", "state", &key], &ownership)?;
            let (hash, content) = hash_pair(&hook.current_hash)
                .ok_or_else(|| conflict("Codex returned an invalid hook hash pair"))?;
            changes.push(settings::entry(
                &user_file,
                &["hooks", "state", &key, "trusted_hash"],
                hash,
            ));
            changes.push(settings::entry(
                &user_file,
                &["hooks", "state", &key, "trusted_content_hash"],
                content,
            ));
        }
        let latest = rpc::list(env, scope)?;
        for (key, previous) in &selected {
            let mut matches = latest.iter().filter(|hook| hook.key == *key);
            if matches.next() != Some(*previous) || matches.next().is_some() {
                return Err(conflict(
                    "Codex hook identity or hashes changed before the trust write",
                ));
            }
        }
        let mut recovery = owner.external.clone();
        recovery.extend(changes.iter().cloned());
        owner.pending = Some(Pending {
            claude_settings: Vec::new(),
            generation: owner.generation,
            external: recovery,
        });
        owner.write(&marker)?;

        for approved in items {
            approved.freshly_confirmed.take();
        }
        for entry in &changes {
            settings.set(entry)?;
        }
        settings.write()?;
        let readback = Settings::read(user_file)?;
        check_marketplace(&readback, &owner, &root)?;
        if changes.iter().any(|entry| !readback.matches(entry)) {
            return Err(conflict(
                "Codex settings changed after writing hook trust. Run ks sync --trust to review the missing entries.",
            ));
        }
        owner.external.retain(|entry| {
            !changes
                .iter()
                .any(|new| new.file == entry.file && new.path == entry.path)
        });
        owner.external.extend(changes);
        for approved in items {
            let plugin_key = &approved.item.plugin_key;
            let key = format!("{plugin_key}:{}", approved.item.hook.id);
            for records in [&mut owner.revoked, &mut owner.user_trusted] {
                records.retain_mut(|record| {
                    if &record.plugin_key == plugin_key
                        && record.store_checksum == approved.item.store_checksum
                    {
                        record.keys.retain(|saved| saved != &key);
                    }
                    !record.keys.is_empty()
                });
            }
            if let Some(record) = owner
                .trusted
                .iter_mut()
                .find(|record| &record.plugin_key == plugin_key)
            {
                if record.store_checksum != approved.item.store_checksum {
                    record.keys.clear();
                    record.store_checksum = approved.item.store_checksum.clone();
                }
                if !record.keys.contains(&key) {
                    record.keys.push(key);
                }
            } else {
                owner.trusted.push(TrustedRecord {
                    plugin_key: plugin_key.clone(),
                    store_checksum: approved.item.store_checksum.clone(),
                    keys: vec![key],
                });
            }
        }
        owner.pending = None;
        owner.last_files = stamps(env, scope, owner.generation, &owner.external)?;
        owner.write(&marker)
    }
}

pub(super) fn owned_hooks_without_grants<'a>(
    owner: &'a Owner,
    user: &'a Settings,
    project: Option<&'a Settings>,
    include_revoked: bool,
) -> impl Iterator<Item = (String, &'a OwnedPackage)> {
    owner
        .packages
        .iter()
        .filter(move |package| !project.unwrap_or(user).plugin_disabled(&package.plugin_key))
        .flat_map(move |package| {
            package.codex_hook_ids.iter().filter_map(move |id| {
                let key = format!("{}:{id}", package.plugin_key);
                let has_hash = ["trusted_hash", "trusted_content_hash"].iter().any(|leaf| {
                    user.get(&["hooks", "state", &key, leaf])
                        .and_then(toml_edit::Item::as_str)
                        .is_some()
                });
                // Missing settings for a previously committed grant are a revocation.
                let revoked = !include_revoked
                    && owner
                        .revoked
                        .iter()
                        .chain(&owner.trusted)
                        .chain(&owner.user_trusted)
                        .any(|record| {
                            record.plugin_key == package.plugin_key
                                && record.store_checksum == package.store_checksum
                                && record.keys.contains(&key)
                        });
                (!has_hash && !revoked).then_some((key, package))
            })
        })
}

pub(super) fn owned_hooks<'a>(
    hooks: &'a [Hook],
    package: &'a OwnedPackage,
) -> impl Iterator<Item = &'a Hook> {
    hooks.iter().filter(|hook| {
        hook.source == "plugin" && hook.plugin_id.as_deref() == Some(&package.plugin_key)
    })
}

pub(super) fn parse_key(key: &str) -> Option<(&str, PartId)> {
    let mut fields = key.split(':');
    let (Some(plugin), Some(file), Some(event), Some(group), Some(index), None) = (
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
    ) else {
        return None;
    };
    let (name, market) = plugin.split_once('@')?;
    if !validate_package_name(name)
        || !validate_package_name(market)
        || normalize_plugin_path(file).ok().as_deref() != Some(file)
        || event.is_empty()
        || !event
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
        || !canonical_index(group)
        || !canonical_index(index)
    {
        return None;
    }
    Some((
        plugin,
        PartId {
            kind: ApprovalKind::Hook,
            source: crate::executable::PartSource::PluginHook,
            id: key.split_once(':')?.1.to_owned(),
        },
    ))
}

fn canonical_index(value: &str) -> bool {
    value
        .parse::<usize>()
        .is_ok_and(|index| index.to_string() == value)
}

pub(super) fn checked_id(hook: &Hook, package: &OwnedPackage) -> Result<PartId, AdapterError> {
    let (plugin, part) =
        parse_key(&hook.key).ok_or_else(|| conflict("Codex returned an invalid hook identity"))?;
    if plugin != package.plugin_key {
        return Err(conflict("Codex returned a different plugin for the hook"));
    }
    Ok(part)
}

fn check_marketplace(settings: &Settings, owner: &Owner, root: &Path) -> Result<(), AdapterError> {
    if settings
        .get(&["marketplaces", &owner.marketplace, "source"])
        .and_then(toml_edit::Item::as_str)
        != Some(path_str(root)?)
        || settings
            .get(&["marketplaces", &owner.marketplace, "source_type"])
            .and_then(toml_edit::Item::as_str)
            != Some("local")
    {
        return Err(AdapterError::Foreign {
            file: settings.file.clone(),
            entry: format!("marketplaces.{}", owner.marketplace),
        });
    }
    Ok(())
}

fn hash_pair(hash: &str) -> Option<(&str, &str)> {
    let (first, second) = hash.split_once('/')?;
    for hash in [first, second] {
        let hex = hash.strip_prefix("sha256:")?;
        if hex.len() != 64 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        hash.parse::<Checksum>().ok()?;
    }
    Some((first, second))
}

type CacheResult = Result<BTreeSet<String>, AdapterError>;

/// Checks one package in one verification call without refreshing results.
/// Each hook trust grant uses a fresh, strict instance.
pub(super) struct CacheChecks<'a> {
    env: &'a AgentEnv,
    built: &'a Path,
    package: &'a OwnedPackage,
    strict: bool,
    source: OnceCell<Option<SourceCaches>>,
    expected: OnceCell<Result<ExpectedCache, AdapterError>>,
    hooks: OnceCell<Result<Vec<parts::ExecutableCommand>, AdapterError>>,
    versions: BTreeMap<PathBuf, CacheResult>,
}

struct ExpectedCache {
    entries: Vec<Entry>,
    command_paths: Vec<String>,
    skipped: BTreeSet<String>,
}

impl<'a> CacheChecks<'a> {
    pub(super) fn new(env: &'a AgentEnv, built: &'a Path, package: &'a OwnedPackage) -> Self {
        Self {
            env,
            built,
            package,
            strict: false,
            source: OnceCell::new(),
            expected: OnceCell::new(),
            hooks: OnceCell::new(),
            versions: BTreeMap::new(),
        }
    }

    fn for_grant(env: &'a AgentEnv, built: &'a Path, package: &'a OwnedPackage) -> Self {
        Self {
            strict: true,
            ..Self::new(env, built, package)
        }
    }

    pub(super) fn validate_hook(
        &mut self,
        hook: &Hook,
        approved_command: Option<&str>,
    ) -> Result<BTreeSet<String>, AdapterError> {
        if hook.handler_type != "command" {
            return Err(conflict(
                "Codex returned an unsupported handler for the hook",
            ));
        }
        let part = checked_id(hook, self.package)?;
        let (file, _) = part
            .id
            .split_once(':')
            .expect("parsed hook identity includes file");
        let base = cache_base(self.env, self.package);
        let relative = hook
            .source_path
            .strip_prefix(&base)
            .map_err(|_| conflict("Codex hook source is outside the owned cache"))?;
        let mut components = relative.components();
        let Some(Component::Normal(version)) = components.next() else {
            return Err(conflict("Codex hook source has no cache version"));
        };
        let cache = base.join(version);
        if components.as_path() != Path::new(file) {
            return Err(conflict(
                "Codex hook source path differs from the approved hook file",
            ));
        }
        let skipped = self.check(&cache)?;
        let commands = self
            .hooks
            .get_or_init(|| {
                parts::plugin_hook_commands(self.built)
                    .map_err(|error| AdapterError::io(self.built, error))
            })
            .as_ref()
            .map_err(Clone::clone)?;
        let source = commands
            .iter()
            .find(|source| source.part == part)
            .ok_or_else(|| conflict("Codex hook identity is absent from the generated plugin"))?;
        if !source
            .event
            .as_deref()
            .is_some_and(codex_hook_event_supported)
        {
            return Err(AdapterError::UntestedHookEvent);
        }
        if hook.command.as_deref() != Some(&expand_command(&source.command, &cache)?)
            || approved_command.is_some_and(|command| hook.command.as_deref() != Some(command))
        {
            return Err(conflict(
                "Codex hook command differs from the approved command",
            ));
        }
        Ok(skipped)
    }

    pub(super) fn verify_mcp_cache(
        &mut self,
        version: Option<&str>,
    ) -> Result<BTreeSet<String>, AdapterError> {
        let mut components = Path::new(version.unwrap_or_default()).components();
        let (Some(Component::Normal(version)), None) = (components.next(), components.next())
        else {
            return Err(conflict(
                "Codex did not report a cache version for MCP verification",
            ));
        };
        self.check(&cache_base(self.env, self.package).join(version))
    }

    pub(super) fn check(&mut self, cache: &Path) -> CacheResult {
        if let Some(result) = self.versions.get(cache) {
            return result.clone();
        }
        let result = self.check_version(cache);
        self.versions.insert(cache.to_path_buf(), result.clone());
        result
    }

    fn read_filtered(&self, root: &Path) -> Result<(Vec<Entry>, BTreeSet<String>), AdapterError> {
        let entries = checked_entries(root)?;
        if self.strict {
            return Ok((entries, BTreeSet::new()));
        }
        let mut tree =
            Tree::with_entries(root, entries).map_err(|error| AdapterError::io(root, error))?;
        let source = if tree.has_cache() {
            self.source
                .get_or_init(|| generated_source(self.env, self.package))
                .as_ref()
        } else {
            None
        };
        let filter = tree.filter(source, false);
        if filter.unexpected_children {
            return Err(conflict("Codex cache differs from the generated plugin"));
        }
        tree.entries.retain(|entry| filter.retains(entry));
        Ok((tree.entries, filter.skipped))
    }

    fn read_expected(&self) -> Result<ExpectedCache, AdapterError> {
        let (entries, skipped) = self.read_filtered(self.built)?;
        let digest = checksum(Domain::Tree, &entries)
            .map_err(|error| AdapterError::io(self.built, error))?;
        if Some(&digest) != self.package.generated_checksum.as_ref() {
            return Err(conflict("Codex cache differs from the generated plugin"));
        }
        Ok(ExpectedCache {
            entries,
            skipped,
            command_paths: command_paths(self.built)?,
        })
    }

    fn check_version(&self, cache: &Path) -> CacheResult {
        let expected = self
            .expected
            .get_or_init(|| self.read_expected())
            .as_ref()
            .map_err(Clone::clone)?;
        let (installed, mut skipped) = self.read_filtered(cache)?;
        if !matches_cache(&expected.entries, &installed, &expected.command_paths) {
            return Err(conflict("Codex cache differs from the generated plugin"));
        }
        skipped.extend(expected.skipped.iter().cloned());
        Ok(skipped)
    }
}

pub(super) fn cache_base(env: &AgentEnv, package: &OwnedPackage) -> PathBuf {
    let (_, market) = package
        .plugin_key
        .split_once('@')
        .expect("validated owner plugin key");
    env.codex_dir()
        .join("plugins/cache")
        .join(market)
        .join(&package.name)
}

pub(in crate::agents) fn hook_command_supported(command: &str) -> bool {
    unverified_expansion(command, None).is_none()
}

fn unverified_expansion<'a>(mut command: &'a str, cache: Option<&str>) -> Option<&'a str> {
    while let Some(start) = command.find("${") {
        let expression = &command[start..];
        let rest = ROOT_TOKENS
            .iter()
            .enumerate()
            .find_map(|(index, (token, default))| {
                if cache.is_none()
                    && let Some(rest) = expression.strip_prefix(token)
                {
                    return Some(rest);
                }
                // At staging, match the inner token itself so a literal lookalike
                // cannot stand in for a substitution. At verification, match its exact expansion.
                let fallback = match cache {
                    Some(path) if path.contains('}') => return None,
                    Some(path) => path,
                    None => ROOT_TOKENS[1 - index].0,
                };
                expression
                    .strip_prefix(default)?
                    .strip_prefix(fallback)?
                    .strip_prefix('}')
                    .filter(|rest| !rest.starts_with('}'))
            });
        let Some(rest) = rest else {
            return Some(expression);
        };
        command = rest;
    }
    None
}

pub(super) fn supported_hook_ids(built: &Path) -> Result<Vec<String>, AdapterError> {
    let commands = parts::View::new(built)
        .executable_commands()
        .map_err(|error| AdapterError::io(built, error))?;
    Ok(commands
        .into_iter()
        .filter(super::supports_hook_command)
        .map(|source| source.part.id)
        .collect())
}

pub(super) fn unsupported_hooks(built: &Path) -> Result<Vec<(String, String)>, AdapterError> {
    let commands =
        parts::plugin_hook_commands(built).map_err(|error| AdapterError::io(built, error))?;
    Ok(commands
        .into_iter()
        .filter(|source| {
            source
                .event
                .as_deref()
                .is_some_and(codex_hook_event_supported)
        })
        .filter_map(|source| {
            let expression = unverified_expansion(&source.command, None)?;
            Some((source.part.id, braced_expression(expression).to_owned()))
        })
        .collect())
}

fn braced_expression(expression: &str) -> &str {
    let mut depth = 0;
    for (index, byte) in expression.bytes().enumerate() {
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    let rest = expression[index + 1..].trim_start_matches('}');
                    return &expression[..expression.len() - rest.len()];
                }
            }
            _ => {}
        }
    }
    expression
}

pub(super) fn command_warning(
    package: &str,
    hooks: Vec<(String, String)>,
) -> Option<AdapterWarning> {
    (!hooks.is_empty()).then(|| AdapterWarning::HookCommandUnsupported {
        package: package.into(),
        hooks,
    })
}

pub(in crate::agents) fn expand_command(
    command: &str,
    cache: &Path,
) -> Result<String, AdapterError> {
    let cache = path_str(cache)?;
    let mut expanded = command.to_owned();
    for (token, _) in ROOT_TOKENS {
        expanded = expanded.replace(token, cache);
    }
    if !hook_command_supported(command)
        || (cache.contains("${") && expanded != command)
        || unverified_expansion(&expanded, Some(cache)).is_some()
    {
        return Err(conflict(
            "Codex hook command has an unverified variable substitution",
        ));
    }
    Ok(expanded)
}

fn checked_entries(root: &Path) -> Result<Vec<Entry>, AdapterError> {
    for dir in root.ancestors() {
        let meta = fs::symlink_metadata(dir).map_err(|error| AdapterError::io(dir, error))?;
        if !meta.is_dir() || parts::is_link(&meta) {
            return Err(AdapterError::io(
                dir,
                "Codex hook trust requires real directories",
            ));
        }
    }
    let mut directories = vec![root.to_owned()];
    let mut count = 0;
    let mut size = 0u64;
    while let Some(dir) = directories.pop() {
        for child in fs::read_dir(&dir).map_err(|error| AdapterError::io(&dir, error))? {
            let child = child.map_err(|error| AdapterError::io(&dir, error))?;
            let path = child.path();
            let meta =
                fs::symlink_metadata(&path).map_err(|error| AdapterError::io(&path, error))?;
            count += 1;
            size = size.saturating_add(meta.len());
            if count > 20_000 || size > 512 * 1024 * 1024 {
                return Err(AdapterError::io(
                    root,
                    "Codex plugin exceeds the tree size limit",
                ));
            }
            if parts::is_link(&meta) || child.file_name().eq_ignore_ascii_case(".git") {
                return Err(AdapterError::io(
                    &path,
                    "Codex plugin contains a link or a Git entry",
                ));
            }
            if meta.is_dir() {
                directories.push(path);
            } else if !meta.is_file() {
                return Err(AdapterError::io(
                    &path,
                    "Codex plugin contains a special file",
                ));
            }
        }
    }
    entries_from_dir(root).map_err(|error| AdapterError::io(root, error))
}

fn command_paths(built: &Path) -> Result<Vec<String>, AdapterError> {
    let view = parts::View::new(built);
    let manifest = view
        .read_json(parts::MANIFESTS[1])
        .map_err(|error| AdapterError::io(built, error))?
        .unwrap_or_default();
    let paths = match manifest.get("commands") {
        None => return Ok(vec!["commands".into()]),
        Some(serde_json::Value::String(path)) => vec![path.as_str()],
        Some(serde_json::Value::Array(paths)) => paths
            .iter()
            .map(serde_json::Value::as_str)
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| conflict("Codex command paths must be strings"))?,
        _ => return Err(conflict("Codex command paths have an unexpected shape")),
    };
    paths
        .into_iter()
        .map(|path| {
            normalize_plugin_path(path)
                .map_err(|_| conflict("Codex command path is outside the generated plugin"))
        })
        .collect()
}

pub(super) fn matches_cache(
    built: &[Entry],
    installed: &[Entry],
    command_paths: &[String],
) -> bool {
    if built
        .iter()
        .chain(installed)
        .any(|entry| entry.kind == EntryKind::Symlink)
    {
        return false;
    }
    let expected: BTreeMap<_, _> = built
        .iter()
        .map(|entry| (entry.path.as_str(), entry))
        .collect();
    let installed: BTreeMap<_, _> = installed
        .iter()
        .map(|entry| (entry.path.as_str(), entry))
        .collect();
    if !expected
        .iter()
        .all(|(path, entry)| installed.get(path) == Some(entry))
    {
        return false;
    }
    let mut migrated = BTreeMap::<String, BTreeSet<&str>>::new();
    for entry in built {
        for root in command_paths {
            if let Some(relative) = entry
                .path
                .strip_prefix(root)
                .and_then(|path| path.strip_prefix('/'))
                .or_else(|| {
                    (entry.path == *root).then(|| entry.path.rsplit('/').next().unwrap_or_default())
                })
                .and_then(|path| path.strip_suffix(".md"))
            {
                let slug = relative
                    .split(|ch: char| !ch.is_ascii_alphanumeric())
                    .filter(|word| !word.is_empty())
                    .collect::<Vec<_>>()
                    .join("-")
                    .to_ascii_lowercase();
                if !slug.is_empty() {
                    migrated
                        .entry(format!("{MIGRATED_SKILLS}source-command-{slug}/SKILL.md"))
                        .or_default()
                        .insert(&entry.path);
                }
            }
        }
    }
    installed.iter().all(|(path, entry)| {
        expected.contains_key(path)
            || (entry.kind == EntryKind::File
                && entry.bytes.len() <= 4_000
                && migrated
                    .get(*path)
                    .is_some_and(|sources| sources.len() == 1))
    })
}

fn conflict(message: &str) -> AdapterError {
    AdapterError::Conflict {
        message: message.into(),
    }
}
