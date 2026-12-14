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
}

struct Snapshot {
    stamp: FileStamp,
    text: String,
}

pub(super) fn user_settings(env: &AgentEnv) -> PathBuf {
    env.claude_dir().join("settings.json")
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
    prior_user: Option<&Path>,
    record: &ExternalEntry,
) -> Result<(), AdapterError> {
    let user_file = record.file == user_settings(env)
        || (prior_user == Some(record.file.as_path())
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
    let prior_user = prior
        .and_then(|owner| owner.claude_settings.as_deref())
        .unwrap_or(&default);
    for record in owned {
        check_ownership(env, scope, Some(prior_user), record)?;
    }
    for record in wanted {
        check_ownership(env, scope, None, record)?;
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
            from.retain(|entry| !unconfirmed.contains(entry));
            let (updated, mut entries, overrides) = settings::edit(path, text, &from, &to)?;
            let created = from
                .iter()
                .any(|entry| entry.kind == ExternalKind::JsonFile);
            let remove = created
                && original.is_some()
                && to.is_empty()
                && serde_json::from_str::<Value>(&updated).is_ok_and(|value| value == json!({}));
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
    entries
        .iter()
        .filter(|entry| {
            let is_file = entry.kind == ExternalKind::JsonFile;
            let is_container = entry.kind == ExternalKind::JsonKey && entry.path.len() == 1;
            // Pending creation alone cannot establish ownership. Another writer may
            // have created an empty file or container before the publish succeeded.
            (is_file || is_container)
                && pending.external.contains(entry)
                && !owner.external.contains(entry)
                && !entries.iter().any(|leaf| {
                    let [section, key] = leaf.path.as_slice() else {
                        return false;
                    };
                    if !is_file && entry.path.first() != Some(section) {
                        return false;
                    }
                    value
                        .get(section)
                        .and_then(|section| section.get(key))
                        .is_some_and(|actual| {
                            (section == PLUGINS && actual.is_boolean())
                                || serde_json::from_str::<Value>(&leaf.value)
                                    .is_ok_and(|expected| actual == &expected)
                        })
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
        match (&self.original, Snapshot::read(&self.path)?) {
            (Some(original), Some(current)) if original.text == current.text => {
                if self.remove {
                    remove_file(&self.path)?;
                    sync_dir(
                        self.path
                            .parent()
                            .expect("absolute settings file has a parent"),
                    )
                } else {
                    state::write_if_unchanged(&self.path, &current.stamp, self.updated.as_bytes())
                }
            }
            (None, None) => write_new(&self.path, self.updated.as_bytes()),
            _ => Err(changed(&self.path)),
        }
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
