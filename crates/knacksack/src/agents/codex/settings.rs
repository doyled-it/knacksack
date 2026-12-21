use std::{
    fs::{self, OpenOptions},
    io::ErrorKind,
    path::{Path, PathBuf},
};

use toml_edit::{DocumentMut, Item, Table, TableLike, Value};

use crate::agents::{
    AdapterError, AgentEnv, ScopeId,
    marker::{ExternalEntry, ExternalKind, FileStamp},
    parts::is_link,
    state,
};

pub(super) fn user_path(env: &AgentEnv) -> PathBuf {
    env.codex_dir().join("config.toml")
}

pub(super) fn project_path(scope: &ScopeId) -> Option<PathBuf> {
    scope.root().map(|root| root.join(".codex/config.toml"))
}

pub(super) fn entry(file: &Path, keys: &[&str], value: impl Into<Value>) -> ExternalEntry {
    ExternalEntry {
        file: file.to_owned(),
        kind: ExternalKind::TomlKey,
        path: keys.iter().map(|key| (*key).into()).collect(),
        value: value.into().to_string(),
    }
}

pub(super) struct Settings {
    pub(super) file: PathBuf,
    original: Option<String>,
    stamp: Option<FileStamp>,
    document: DocumentMut,
}

impl Settings {
    pub(super) fn read(file: PathBuf) -> Result<Self, AdapterError> {
        Self::read_for_scope(file, false)
    }

    pub(super) fn read_project(file: PathBuf) -> Result<Self, AdapterError> {
        Self::read_for_scope(file, true)
    }

    fn read_for_scope(file: PathBuf, project: bool) -> Result<Self, AdapterError> {
        let parent = file.parent().expect("settings file has a parent");
        for (path, directory) in [(parent, true), (file.as_path(), false)] {
            match fs::symlink_metadata(path) {
                Ok(meta)
                    if is_link(&meta)
                        || (!directory && !meta.is_file())
                        || (directory && !meta.is_dir()) =>
                {
                    return Err(AdapterError::InvalidSettingsPath {
                        path: path.to_owned(),
                        directory,
                        project,
                    });
                }
                Ok(_) => {}
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => return Err(AdapterError::io(path, error)),
            }
        }
        let stamp = match FileStamp::read(&file) {
            Ok(stamp) => Some(stamp),
            Err(error) if error.kind() == ErrorKind::NotFound => None,
            Err(error) => return Err(AdapterError::io(&file, error)),
        };
        let original = stamp
            .as_ref()
            .map(|_| fs::read_to_string(&file))
            .transpose()
            .map_err(|error| AdapterError::io(&file, error))?;
        let document = original
            .as_deref()
            .unwrap_or_default()
            .parse::<DocumentMut>()
            .map_err(|error| AdapterError::Unparsable {
                file: file.clone(),
                message: error.to_string(),
            })?;
        Ok(Self {
            file,
            original,
            stamp,
            document,
        })
    }

    pub(super) fn get(&self, path: &[impl AsRef<str>]) -> Option<&Item> {
        let (last, parents) = path.split_last()?;
        let mut table: &dyn TableLike = self.document.as_table();
        for parent in parents {
            table = table.get(parent.as_ref())?.as_table_like()?;
        }
        table.get(last.as_ref())
    }

    pub(super) fn plugin_disabled(&self, key: &str) -> bool {
        self.get(&["plugins", key, "enabled"])
            .and_then(Item::as_bool)
            == Some(false)
    }

    fn foreign(&self, path: &[impl AsRef<str>]) -> AdapterError {
        AdapterError::Foreign {
            file: self.file.clone(),
            entry: path.iter().map(AsRef::as_ref).collect::<Vec<_>>().join("."),
        }
    }

    pub(super) fn matches(&self, entry: &ExternalEntry) -> bool {
        entry.file == self.file
            && entry.kind == ExternalKind::TomlKey
            && self
                .get(&entry.path)
                .is_some_and(|item| value_matches(item, &entry.value))
    }

    pub(super) fn check_table(
        &self,
        path: &[&str],
        ownership: &[ExternalEntry],
    ) -> Result<(), AdapterError> {
        for length in 1..=path.len() {
            let prefix = &path[..length];
            if self
                .get(prefix)
                .is_some_and(|item| item.as_table_like().is_none())
            {
                return Err(self.foreign(prefix));
            }
        }
        let Some(table) = self.get(path).and_then(Item::as_table_like) else {
            return Ok(());
        };
        if table.is_empty()
            && !ownership
                .iter()
                .any(|entry| parent_matches(entry, &self.file, path))
        {
            return Err(self.foreign(path));
        }
        for (key, item) in table.iter() {
            let owned = ownership.iter().any(|entry| {
                parent_matches(entry, &self.file, path)
                    && entry.path.last().is_some_and(|last| last == key)
                    && value_matches(item, &entry.value)
            });
            if !owned {
                return Err(self.foreign(&[path, &[key]].concat()));
            }
        }
        Ok(())
    }

    pub(super) fn set(&mut self, entry: &ExternalEntry) -> Result<(), AdapterError> {
        if self.matches(entry) {
            return Ok(());
        }
        let (name, parents) = entry.path.split_last().expect("settings key has a path");
        let invalid = self.foreign(&entry.path);
        let mut table: &mut dyn TableLike = self.document.as_table_mut();
        for key in parents {
            if !table.contains_key(key) {
                let mut child = Table::new();
                child.set_implicit(true);
                table.insert(key, Item::Table(child));
            }
            table = table
                .get_mut(key)
                .and_then(Item::as_table_like_mut)
                .ok_or_else(|| invalid.clone())?;
        }
        let mut value = entry.value.parse::<Value>().map_err(|_| invalid)?;
        if let Some(old) = table.get_mut(name).and_then(Item::as_value_mut) {
            *value.decor_mut() = old.decor().clone();
            *old = value;
        } else {
            table.insert(name, Item::Value(value));
        }
        Ok(())
    }

    pub(super) fn remove(&mut self, entry: &ExternalEntry) {
        if self.matches(entry) {
            remove_path(self.document.as_table_mut(), &entry.path);
        }
    }

    pub(super) fn write(self) -> Result<(), AdapterError> {
        let mut bytes = self.document.to_string();
        if self.original.as_deref().unwrap_or_default() == bytes {
            return Ok(());
        }
        let stamp = if let Some(stamp) = self.stamp {
            let current = fs::read_to_string(&self.file)
                .map_err(|error| AdapterError::io(&self.file, error))?;
            if self.original.as_deref() != Some(&current) {
                return Err(AdapterError::Conflict {
                    message: format!("{} changed since it was read", self.file.display()),
                });
            }
            if current.contains("\r\n") && !current.replace("\r\n", "").contains('\n') {
                bytes = bytes.replace("\r\n", "\n").replace('\n', "\r\n");
            }
            stamp
        } else {
            let parent = self.file.parent().expect("settings file has parent");
            fs::create_dir_all(parent).map_err(|error| AdapterError::io(parent, error))?;
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            options
                .open(&self.file)
                .map_err(|error| AdapterError::io(&self.file, error))?;
            FileStamp::read(&self.file).map_err(|error| AdapterError::io(&self.file, error))?
        };
        state::write_if_unchanged(&self.file, &stamp, bytes.as_bytes())
    }
}

fn value_matches(item: &Item, encoded: &str) -> bool {
    match encoded.parse::<Value>() {
        Ok(Value::Boolean(value)) => item.as_bool() == Some(*value.value()),
        Ok(Value::String(value)) => item.as_str() == Some(value.value()),
        _ => false,
    }
}

fn parent_matches(entry: &ExternalEntry, file: &Path, path: &[&str]) -> bool {
    entry.kind == ExternalKind::TomlKey
        && entry.file == file
        && entry
            .path
            .split_last()
            .is_some_and(|(_, parents)| parents == path)
}

fn remove_path(table: &mut dyn TableLike, path: &[String]) {
    let Some((first, rest)) = path.split_first() else {
        return;
    };
    if rest.is_empty() {
        table.remove(first);
    } else if let Some(item) = table.get_mut(first)
        && let Some(child) = item.as_table_like_mut()
    {
        remove_path(child, rest);
        if child.is_empty() && (rest.len() == 1 || item.as_table().is_some_and(Table::is_implicit))
        {
            table.remove(first);
        }
    }
}
