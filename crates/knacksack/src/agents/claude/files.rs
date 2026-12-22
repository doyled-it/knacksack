use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use serde_json::{Value, json};

use crate::agents::{
    AdapterError, Agent, AgentEnv, ScopeId,
    marker::{ExternalEntry, ExternalKind, FileStamp, OwnedPackage, Owner},
    state,
};

use super::settings::{self, MARKETPLACES, PLUGINS};

pub(super) struct Edit {
    pub path: PathBuf,
    pub entries: Vec<ExternalEntry>,
    pub overrides: Vec<String>,
    pub unconfirmed: Vec<ExternalEntry>,
    original: Option<Snapshot>,
    updated: String,
    remove: bool,
    create_dir: bool,
    prune_dir: bool,
}

struct Snapshot {
    stamp: FileStamp,
    text: String,
}

pub(super) fn user_settings(env: &AgentEnv) -> PathBuf {
    env.claude_dir().join("settings.json")
}

/// Claude Code can start a hook from its recorded install path before it
/// reconciles a changed marketplace path in settings.
pub(super) fn repoint_installed(
    env: &AgentEnv,
    scope: &ScopeId,
    previous: &Owner,
    attempted: u64,
    next: &Owner,
) -> Result<(), AdapterError> {
    let installs = next
        .packages
        .iter()
        .filter(|package| {
            previous.packages.iter().any(|old| {
                old.plugin_key == package.plugin_key
                    && old.source == package.source
                    && old.store_checksum == package.store_checksum
                    && (old.sandbox != package.sandbox || attempted != previous.generation)
            })
        })
        .collect::<Vec<_>>();
    if installs.is_empty() {
        return Ok(());
    }
    let path = env.claude_dir().join("plugins/installed_plugins.json");
    let Some(snapshot) = Snapshot::read(&path)? else {
        return Ok(());
    };
    let mut registry = crate::executable::read_loader_json(snapshot.text.as_bytes())
        .map_err(|error| settings::invalid(&path, error))?;
    let Some(plugins) = registry.get_mut("plugins").and_then(Value::as_object_mut) else {
        return Ok(());
    };
    let plugin_dir = |generation, name: &str| {
        state::marketplace_dir(&env.state_dir, Agent::Claude, scope, generation)
            .join("plugins")
            .join(name)
    };
    let mut updated = false;
    for package in installs {
        let Some(rows) = plugins
            .get_mut(&package.plugin_key)
            .and_then(Value::as_array_mut)
        else {
            continue;
        };
        let former = [previous.generation, attempted].map(|id| plugin_dir(id, &package.name));
        for row in rows {
            let owned_scope = match scope.root() {
                None => row["scope"].as_str() == Some("user"),
                Some(root) => {
                    matches!(row["scope"].as_str(), Some("local" | "project"))
                        && row["projectPath"]
                            .as_str()
                            .is_some_and(|path| Path::new(path) == root)
                }
            };
            if owned_scope
                && let Some(install_path) = row.get_mut("installPath")
                && install_path
                    .as_str()
                    .is_some_and(|value| former.iter().any(|dir| dir == Path::new(value)))
            {
                *install_path = json!(plugin_dir(next.generation, &package.name));
                updated = true;
            }
        }
    }
    if updated {
        let mut bytes = serde_json::to_vec_pretty(&registry)
            .map_err(|error| settings::invalid(&path, error))?;
        bytes.push(b'\n');
        state::write_if_unchanged(&path, &snapshot.stamp, &bytes)?;
    }
    Ok(())
}

fn project_settings(root: &Path) -> PathBuf {
    root.join(".claude/settings.local.json")
}

pub(super) fn target(
    env: &AgentEnv,
    scope: &ScopeId,
    generation: u64,
    packages: &[OwnedPackage],
) -> Result<Vec<ExternalEntry>, AdapterError> {
    if packages.is_empty() {
        return Ok(Vec::new());
    }
    let market = state::marketplace_dir(&env.state_dir, Agent::Claude, scope, generation);
    let market_path = market
        .to_str()
        .ok_or_else(|| AdapterError::io(&market, "marketplace path must be Unicode"))?;
    let registration = json!({"source": {"source": "directory", "path": market_path}});
    let user_file = user_settings(env);
    let enabled_file = scope
        .root()
        .map_or_else(|| user_file.clone(), project_settings);
    let mut entries = vec![ExternalEntry {
        file: user_file,
        kind: ExternalKind::JsonKey,
        path: vec![MARKETPLACES.into(), scope.marketplace_name()],
        value: registration.to_string(),
    }];
    entries.extend(packages.iter().map(|package| ExternalEntry {
        file: enabled_file.clone(),
        kind: ExternalKind::JsonKey,
        path: vec![PLUGINS.into(), package.plugin_key.clone()],
        value: "true".into(),
    }));
    Ok(entries)
}

fn check_ownership(
    env: &AgentEnv,
    scope: &ScopeId,
    prior_users: &[&Path],
    record: &ExternalEntry,
) -> Result<(), AdapterError> {
    let user_file = record.file == user_settings(env)
        || (prior_users.contains(&record.file.as_path())
            && record
                .file
                .file_name()
                .is_some_and(|name| name == "settings.json"));
    let plugin_file = scope
        .root()
        .map_or(user_file, |root| record.file == project_settings(root));
    let marketplace = scope.marketplace_name();
    let valid = record.file.is_absolute()
        && match record.kind {
            ExternalKind::JsonDirectory => {
                scope.root().is_some()
                    && plugin_file
                    && record.path == ["$directory"]
                    && record.value == "{}"
            }
            ExternalKind::JsonFile => {
                (user_file || plugin_file) && record.path == ["$file"] && record.value == "{}"
            }
            ExternalKind::JsonKey => match record.path.as_slice() {
                [section] => {
                    record.value == "{}"
                        && match section.as_str() {
                            MARKETPLACES => user_file,
                            PLUGINS => plugin_file,
                            _ => false,
                        }
                }
                [section, key] if section == MARKETPLACES => user_file && key == &marketplace,
                [section, key] if section == PLUGINS => {
                    plugin_file
                        && record.value == "true"
                        && key.split_once('@').is_some_and(|(name, _)| {
                            scope
                                .plugin_key(name)
                                .as_ref()
                                .is_ok_and(|expected| expected == key)
                        })
                }
                _ => false,
            },
            _ => false,
        };
    if valid {
        Ok(())
    } else {
        Err(AdapterError::Conflict {
            message: format!(
                "invalid Claude Code ownership entry {} in {}",
                record.path.join("."),
                record.file.display()
            ),
        })
    }
}

pub(super) fn prepare(
    env: &AgentEnv,
    scope: &ScopeId,
    prior: Option<&Owner>,
    owned: &[ExternalEntry],
    wanted: &[ExternalEntry],
) -> Result<Vec<Edit>, AdapterError> {
    let default = env.home.join(".claude/settings.json");
    let mut prior_users = vec![
        prior
            .and_then(|owner| owner.claude_settings.as_deref())
            .unwrap_or(&default),
    ];
    let committed = prior.map_or(&[][..], |owner| owner.external.as_slice());
    if let Some(pending) = prior.and_then(|owner| owner.pending.as_ref()) {
        prior_users.extend(pending.claude_settings.iter().map(PathBuf::as_path));
    }
    for record in owned {
        check_ownership(env, scope, &prior_users, record)?;
    }
    for record in wanted {
        check_ownership(env, scope, &[], record)?;
    }
    let files: BTreeSet<_> = owned
        .iter()
        .chain(wanted)
        .map(|entry| &entry.file)
        .collect();
    files
        .into_iter()
        .map(|path| {
            let mut from: Vec<_> = owned
                .iter()
                .filter(|entry| entry.file == *path)
                .cloned()
                .collect();
            let to: Vec<_> = wanted
                .iter()
                .filter(|entry| entry.file == *path)
                .cloned()
                .collect();
            let original = Snapshot::read(path)?;
            let text = original
                .as_ref()
                .map_or("{}\n", |snapshot| snapshot.text.as_str());
            let unconfirmed = unconfirmed_creations(prior, &from, text);
            from.retain(|entry| entry.path.len() == 2 || !unconfirmed.contains(entry));
            let (updated, mut entries, overrides) =
                settings::edit(path, text, &from, committed, &to)?;
            let parent = path.parent().expect("absolute settings file has a parent");
            let created_dir = from
                .iter()
                .any(|entry| entry.kind == ExternalKind::JsonDirectory);
            let create_dir = !to.is_empty()
                && scope
                    .root()
                    .is_some_and(|root| path == &project_settings(root))
                && !parent
                    .try_exists()
                    .map_err(|error| AdapterError::io(parent, error))?;
            if !to.is_empty() && (create_dir || created_dir) {
                entries.push(ExternalEntry {
                    file: path.clone(),
                    kind: ExternalKind::JsonDirectory,
                    path: vec!["$directory".into()],
                    value: "{}".into(),
                });
            }
            let created = from
                .iter()
                .any(|entry| entry.kind == ExternalKind::JsonFile);
            let remove = created
                && to.is_empty()
                && original.is_some()
                && serde_json::from_str::<Value>(&updated).is_ok_and(|value| value == json!({}));
            let prune_dir =
                created_dir && to.is_empty() && (remove || original.is_none() && parent.is_dir());
            if !to.is_empty() && (created || original.is_none()) {
                entries.push(ExternalEntry {
                    file: path.clone(),
                    kind: ExternalKind::JsonFile,
                    path: vec!["$file".into()],
                    value: "{}".into(),
                });
            }
            Ok(Edit {
                path: path.clone(),
                entries,
                overrides,
                unconfirmed,
                original,
                updated,
                remove,
                create_dir,
                prune_dir,
            })
        })
        .collect()
}

fn unconfirmed_creations(
    prior: Option<&Owner>,
    entries: &[ExternalEntry],
    text: &str,
) -> Vec<ExternalEntry> {
    let Some((owner, pending)) =
        prior.and_then(|owner| owner.pending.as_ref().map(|pending| (owner, pending)))
    else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let committed = |entry: &ExternalEntry| {
        owner
            .external
            .iter()
            .any(|record| record.file == entry.file && record.path == entry.path)
    };
    let written_leaf = |leaf: &ExternalEntry| {
        let [section, key] = leaf.path.as_slice() else {
            return false;
        };
        value
            .get(section)
            .and_then(|section| section.get(key))
            .is_some_and(|actual| {
                (section == PLUGINS && actual.is_boolean() && committed(leaf))
                    || serde_json::from_str::<Value>(&leaf.value)
                        .is_ok_and(|expected| actual == &expected)
            })
    };
    entries
        .iter()
        .filter(|entry| {
            if !pending.external.contains(entry) || committed(entry) {
                return false;
            }
            // Recovery cannot promote a pending leaf or creation without a matching write.
            if entry.path.len() == 2 {
                return !written_leaf(entry);
            }
            !entries.iter().any(|leaf| {
                (entry.kind != ExternalKind::JsonKey || entry.path.first() == leaf.path.first())
                    && written_leaf(leaf)
            })
        })
        .cloned()
        .collect()
}

impl Snapshot {
    fn read(path: &Path) -> Result<Option<Self>, AdapterError> {
        const MAX_SETTINGS_BYTES: u64 = 8 * 1024 * 1024;
        let check = |error| AdapterError::io(path, error);
        let metadata = match path.symlink_metadata() {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(check(error)),
        };
        if crate::agents::parts::is_link(&metadata) {
            return Err(AdapterError::SettingsSymlink { file: path.into() });
        }
        if !metadata.is_file() {
            return Err(AdapterError::io(path, "settings must be a regular file"));
        }
        let stamp = FileStamp::read(path).map_err(check)?;
        let mut bytes = Vec::new();
        File::open(path)
            .map_err(check)?
            .take(MAX_SETTINGS_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(check)?;
        if bytes.len() as u64 > MAX_SETTINGS_BYTES {
            return Err(settings::invalid(path, "file exceeds 8 MiB"));
        }
        let text = String::from_utf8(bytes).map_err(|error| settings::invalid(path, error))?;
        if FileStamp::read(path).map_err(check)? != stamp {
            return Err(changed(path));
        }
        Ok(Some(Self { stamp, text }))
    }
}

impl Edit {
    pub fn changed(&self) -> bool {
        self.remove
            || self.prune_dir
            || self
                .original
                .as_ref()
                .map_or("{}\n", |snapshot| snapshot.text.as_str())
                != self.updated
    }

    pub fn write(&self) -> Result<(), AdapterError> {
        if !self.changed() {
            return Ok(());
        }
        let result = self.write_once();
        if matches!(result, Err(AdapterError::Conflict { .. })) {
            return self.write_once();
        }
        result
    }

    fn write_once(&self) -> Result<(), AdapterError> {
        let parent = self
            .path
            .parent()
            .expect("absolute settings file has a parent");
        match (&self.original, Snapshot::read(&self.path)?) {
            (Some(original), Some(current)) if original.text == current.text => {
                if self.remove {
                    remove_file(&self.path)?;
                    sync_dir(parent)?;
                } else {
                    state::write_if_unchanged(&self.path, &current.stamp, self.updated.as_bytes())?;
                }
            }
            (None, None) if !self.prune_dir => {
                if self.create_dir {
                    fs::create_dir(parent).map_err(|error| {
                        if error.kind() == io::ErrorKind::AlreadyExists {
                            changed(&self.path)
                        } else {
                            AdapterError::io(parent, error)
                        }
                    })?;
                }
                if let Err(error) = write_new(&self.path, self.updated.as_bytes()) {
                    if self.create_dir {
                        let _ = fs::remove_dir(parent);
                    }
                    return Err(error);
                }
                if self.create_dir {
                    sync_dir(
                        parent
                            .parent()
                            .expect("project settings have a project root"),
                    )?;
                }
            }
            (None, None) => (),
            _ => return Err(changed(&self.path)),
        }
        if self.prune_dir {
            match parent.symlink_metadata() {
                Ok(metadata) if metadata.is_dir() && !crate::agents::parts::is_link(&metadata) => {}
                Ok(_) => return Ok(()),
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
                Err(error) => return Err(AdapterError::io(parent, error)),
            }
            match fs::remove_dir(parent) {
                Ok(()) => sync_dir(
                    parent
                        .parent()
                        .expect("project settings have a project root"),
                )?,
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::DirectoryNotEmpty
                    ) => {}
                Err(error) => return Err(AdapterError::io(parent, error)),
            }
        }
        Ok(())
    }
}

pub(super) fn remove_file(path: &Path) -> Result<(), AdapterError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(AdapterError::io(path, error)),
    }
}

fn changed(path: &Path) -> AdapterError {
    AdapterError::Conflict {
        message: format!("{} changed since it was read", path.display()),
    }
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<(), AdapterError> {
    let parent = path.parent().expect("absolute settings file has a parent");
    fs::create_dir_all(parent).map_err(|error| AdapterError::io(parent, error))?;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let pid = std::process::id();
    let staged = loop {
        let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
        let staged = parent.join(format!(".ks-claude-settings-{pid}-{sequence}"));
        match fs::create_dir(&staged) {
            Ok(()) => break staged,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
            Err(error) => return Err(AdapterError::io(parent, error)),
        }
    };
    let private = staged.join("settings.json");
    let result = (|| {
        state::atomic_write(&private, bytes).map_err(|error| AdapterError::io(&private, error))?;
        // Publish the complete temporary file without replacing anything created meanwhile.
        match fs::hard_link(&private, path) {
            Ok(()) => (),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                return Err(changed(path));
            }
            Err(error) => return Err(AdapterError::io(path, error)),
        }
        sync_dir(parent)?;
        Ok(())
    })();
    let _ = fs::remove_dir_all(staged);
    result
}

pub(super) fn sync_dir(_path: &Path) -> Result<(), AdapterError> {
    #[cfg(unix)]
    File::open(_path)
        .and_then(|file| file.sync_all())
        .map_err(|error| AdapterError::io(_path, error))?;
    Ok(())
}

pub(super) fn disabled(
    env: &AgentEnv,
    scope: &ScopeId,
    owner: &Owner,
) -> Result<Vec<String>, AdapterError> {
    let settings = plugin_settings(env, scope)?;
    Ok(owner
        .packages
        .iter()
        .filter(|package| settings[&package.plugin_key].as_bool() == Some(false))
        .map(|package| package.plugin_key.clone())
        .collect())
}

pub(super) fn plugin_settings(env: &AgentEnv, scope: &ScopeId) -> Result<Value, AdapterError> {
    let file = scope
        .root()
        .map_or_else(|| user_settings(env), project_settings);
    let Some(snapshot) = Snapshot::read(&file)? else {
        return Ok(Value::Null);
    };
    let settings: Value =
        serde_json::from_str(&snapshot.text).map_err(|error| settings::invalid(&file, error))?;
    Ok(settings.get(PLUGINS).cloned().unwrap_or(Value::Null))
}

pub(super) fn orphans(
    env: &AgentEnv,
    scope: &ScopeId,
    owned: &[ExternalEntry],
) -> Result<Vec<String>, AdapterError> {
    let user_file = user_settings(env);
    let plugin_file = scope
        .root()
        .map_or_else(|| user_file.clone(), project_settings);
    let market = scope.marketplace_name();
    let mut orphans = Vec::new();
    for (file, section) in [(user_file, MARKETPLACES), (plugin_file, PLUGINS)] {
        let Some(snapshot) = Snapshot::read(&file)? else {
            continue;
        };
        let contents: Value = serde_json::from_str(&snapshot.text)
            .map_err(|error| settings::invalid(&file, error))?;
        let Some(table) = contents.get(section).and_then(Value::as_object) else {
            continue;
        };
        for key in table.keys().filter(|key| match section {
            MARKETPLACES => **key == market,
            _ => key
                .split_once('@')
                .is_some_and(|(_, marketplace)| marketplace == market),
        }) {
            if !owned.iter().any(|entry| {
                entry.file == file
                    && entry.path.first().is_some_and(|value| value == section)
                    && entry.path.get(1) == Some(key)
            }) {
                orphans.push(format!("{}: {section}.{key}", file.display()));
            }
        }
    }
    Ok(orphans)
}
