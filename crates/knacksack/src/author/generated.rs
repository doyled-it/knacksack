use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use serde_json::{Map, Value};

use super::{file_error, invalid, json_object, optional};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Generation {
    Written,
    Unchanged,
}

/// A prepared file can be compared without creating its parent directory.
pub struct GeneratedFile {
    path: PathBuf,
    bytes: Vec<u8>,
    generation: Generation,
}

impl GeneratedFile {
    pub(super) fn merge(
        path: PathBuf,
        owned: &[&str],
        mut fields: Map<String, Value>,
    ) -> io::Result<Self> {
        fields.values_mut().for_each(Value::sort_all_objects);
        Self::edit(path, |document| {
            for key in owned {
                document.shift_remove(*key);
            }
            merge_fields(document, fields);
        })
    }

    pub(super) fn edit(
        path: PathBuf,
        edit: impl FnOnce(&mut Map<String, Value>),
    ) -> io::Result<Self> {
        let existing = read_destination(&path)?;
        let mut document = match &existing {
            Some(bytes) => json_object(&path, bytes)?,
            None => Map::new(),
        };
        edit(&mut document);
        Self::prepare(path, document, existing)
    }

    pub(super) fn replace(path: PathBuf, document: Map<String, Value>) -> io::Result<Self> {
        let existing = read_destination(&path)?;
        Self::prepare(path, document, existing)
    }

    fn prepare(
        path: PathBuf,
        document: Map<String, Value>,
        existing: Option<Vec<u8>>,
    ) -> io::Result<Self> {
        let mut bytes =
            serde_json::to_vec_pretty(&document).map_err(|error| invalid(&path, error))?;
        bytes.push(b'\n');
        let generation = if existing.as_deref() == Some(&bytes) {
            Generation::Unchanged
        } else {
            Generation::Written
        };
        Ok(Self {
            path,
            bytes,
            generation,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn generation(&self) -> Generation {
        self.generation
    }

    pub fn write(&self) -> io::Result<Generation> {
        if self.generation == Generation::Written {
            write_file(&self.path, &self.bytes, None)?;
        }
        Ok(self.generation)
    }

    pub(super) fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

pub(super) fn merge_fields(document: &mut Map<String, Value>, mut fields: Map<String, Value>) {
    fields.sort_keys();
    for (key, mut value) in fields {
        if let (Some(Value::Object(current)), Value::Object(next)) =
            (document.get_mut(&key), &mut value)
        {
            current.retain(|key, _| next.contains_key(key));
            merge_fields(current, std::mem::take(next));
        } else {
            document.insert(key, value);
        }
    }
}

pub(super) fn read_document(path: &Path) -> io::Result<Option<Map<String, Value>>> {
    read_destination(path)?
        .map(|bytes| json_object(path, &bytes))
        .transpose()
}

fn read_destination(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let with_path = |error: io::Error| file_error(path, error.kind(), error);
    let Some(metadata) = optional(fs::symlink_metadata(path)).map_err(with_path)? else {
        return Ok(None);
    };
    if !metadata.is_file() {
        return Err(invalid(path, "expected a regular output file"));
    }
    fs::read(path).map(Some).map_err(with_path)
}

pub(super) fn write_file(
    path: &Path,
    bytes: &[u8],
    permissions: Option<fs::Permissions>,
) -> io::Result<()> {
    static NEXT_FILE: AtomicU64 = AtomicU64::new(0);

    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let (mut file, temporary) = loop {
        let sequence = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
        let temporary = parent.join(format!(".ks-build-{}-{sequence}.tmp", std::process::id()));
        match fs::File::create_new(&temporary) {
            Ok(file) => break (file, temporary),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    };
    let result = file.write_all(bytes).and_then(|()| {
        if let Some(permissions) = permissions {
            file.set_permissions(permissions)?;
        }
        Ok(())
    });
    drop(file);
    let result = result.and_then(|()| fs::rename(&temporary, path));
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}
