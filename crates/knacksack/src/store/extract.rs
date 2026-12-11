//! Stage trees on the cache filesystem and publish them by atomic rename.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::checksum::{self, Checksum, Domain, Entry, EntryKind};

use super::{Limits, NamePolicy, Store, StoreError, is_tree, policy};

impl Store {
    /// Verify package contents before publishing them to the shared cache.
    pub fn add_tree(
        &self,
        entries: &[Entry],
        expected: &Checksum,
        policy: NamePolicy,
        limits: Limits,
    ) -> Result<PathBuf, StoreError> {
        self.add_tree_with(entries, expected, policy, limits, |_| {})
    }

    pub(super) fn add_tree_with(
        &self,
        entries: &[Entry],
        expected: &Checksum,
        names: NamePolicy,
        limits: Limits,
        after_extract: impl FnOnce(&Path),
    ) -> Result<PathBuf, StoreError> {
        let actual = checksum::checksum(Domain::Tree, entries)
            .map_err(|error| policy::checksum_error(error, entries))?;
        require_checksum("package tree checksum mismatch", expected, &actual)?;
        policy::check_entries(entries, names, limits)?;
        check_symlink_support(entries)?;

        let target = self.tree_path(expected);
        if is_tree(&target) {
            return Ok(target);
        }

        let tmp = StagedTree::create(&self.root.join("tmp"))?;
        extract(entries, &tmp.path)?;
        after_extract(&tmp.path);
        let disk_entries = read_back(&tmp.path, entries)?;
        let actual = checksum::checksum(Domain::Tree, &disk_entries).map_err(|error| {
            StoreError::new("cannot checksum extracted package tree").cause(error.to_string())
        })?;
        require_checksum(
            "extracted package tree checksum mismatch",
            expected,
            &actual,
        )?;
        policy::check_disk_symlinks(&tmp.path, &disk_entries)?;

        self.publish(tmp, &target)?;
        Ok(target)
    }

    fn publish(&self, mut tmp: StagedTree, target: &Path) -> Result<(), StoreError> {
        let parent = target.parent().expect("tree path has a parent");
        create_dirs(parent)?;

        // Serialize the final check and rename. On Unix rename can replace an
        // empty directory, which is itself a valid published tree.
        let lock_path = self.root.join("publish.lock");
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(|error| StoreError::io("open store lock", &lock_path, error))?;
        lock.lock()
            .map_err(|error| StoreError::io("lock store", &lock_path, error))?;
        if is_tree(target) {
            return Ok(());
        }
        match fs::rename(&tmp.path, target) {
            Ok(()) => {
                tmp.published = true;
                Ok(())
            }
            Err(_) if is_tree(target) => Ok(()),
            Err(error) => Err(StoreError::io("publish package tree at", target, error)),
        }
    }

    /// Remove temporary subdirectories whose last modification exceeds the age.
    pub fn sweep_stale(&self, older_than: Duration) -> Result<(), StoreError> {
        let tmp = self.root.join("tmp");
        let dirs = match fs::read_dir(&tmp) {
            Ok(dirs) => dirs,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => {
                return Err(StoreError::io(
                    "read temporary store directory",
                    &tmp,
                    error,
                ));
            }
        };
        let now = SystemTime::now();
        for item in dirs {
            let item = item
                .map_err(|error| StoreError::io("list temporary store directory", &tmp, error))?;
            let path = item.path();
            let metadata = match fs::symlink_metadata(&path) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(StoreError::io(
                        "inspect temporary store entry",
                        &path,
                        error,
                    ));
                }
            };
            if !metadata.is_dir() {
                continue;
            }
            let modified = metadata
                .modified()
                .map_err(|error| StoreError::io("read modification time of", &path, error))?;
            if now
                .duration_since(modified)
                .is_ok_and(|age| age > older_than)
                && let Err(error) = fs::remove_dir_all(&path)
                && error.kind() != io::ErrorKind::NotFound
            {
                return Err(StoreError::io(
                    "remove stale temporary directory",
                    &path,
                    error,
                ));
            }
        }
        Ok(())
    }
}

fn require_checksum(
    headline: &str,
    expected: &Checksum,
    actual: &Checksum,
) -> Result<(), StoreError> {
    if actual == expected {
        Ok(())
    } else {
        Err(StoreError::new(headline).cause(format!("expected {expected}, found {actual}")))
    }
}

fn check_symlink_support(entries: &[Entry]) -> Result<(), StoreError> {
    if !cfg!(unix)
        && let Some(entry) = entries
            .iter()
            .find(|entry| entry.kind == EntryKind::Symlink)
    {
        let path = &entry.path;
        return Err(StoreError::new(format!(
            "cannot extract package symlink {path:?} on Windows"
        ))
        .help("enable Developer Mode or remove the symlink"));
    }
    Ok(())
}

fn create_dirs(path: &Path) -> Result<(), StoreError> {
    fs::create_dir_all(path).map_err(|error| StoreError::io("create directory", path, error))
}

fn extract(entries: &[Entry], root: &Path) -> Result<(), StoreError> {
    for entry in entries {
        let path = root.join(&entry.path);
        create_dirs(path.parent().expect("entry has a parent"))?;
        if entry.kind != EntryKind::Symlink {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .map_err(|error| StoreError::io("create package file", &path, error))?;
            file.write_all(&entry.bytes)
                .map_err(|error| StoreError::io("write package file", &path, error))?;
            set_file_mode(&file, entry.kind)
                .map_err(|error| StoreError::io("set package file permissions on", &path, error))?;
        }
    }

    // Install links only after all directories and regular files exist. Even
    // a filesystem alias missed by the name rules cannot redirect a write.
    #[cfg(unix)]
    for entry in entries
        .iter()
        .filter(|entry| entry.kind == EntryKind::Symlink)
    {
        use std::os::unix::ffi::OsStrExt;
        let path = root.join(&entry.path);
        let target = std::ffi::OsStr::from_bytes(&entry.bytes);
        std::os::unix::fs::symlink(target, &path)
            .map_err(|error| StoreError::io("create package symlink", &path, error))?;
    }
    Ok(())
}

fn set_file_mode(file: &File, kind: EntryKind) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if kind == EntryKind::Executable {
            0o755
        } else {
            0o644
        };
        file.set_permissions(fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    let _ = (file, kind);
    Ok(())
}

fn read_back(root: &Path, input: &[Entry]) -> Result<Vec<Entry>, StoreError> {
    let mut entries = checksum::entries_from_dir(root)
        .map_err(|error| StoreError::io("read extracted package tree", root, error))?;
    #[cfg(not(unix))]
    {
        // Windows has no executable mode to read back. Carry over the expected
        // kind only for regular files whose exact paths survived extraction.
        use std::collections::HashSet;
        let executables: HashSet<_> = input
            .iter()
            .filter(|entry| entry.kind == EntryKind::Executable)
            .map(|entry| entry.path.as_str())
            .collect();
        for entry in &mut entries {
            if entry.kind == EntryKind::File && executables.contains(entry.path.as_str()) {
                entry.kind = EntryKind::Executable;
            }
        }
    }
    #[cfg(unix)]
    let _ = (input, &mut entries);
    Ok(entries)
}

struct StagedTree {
    path: PathBuf,
    published: bool,
}

impl StagedTree {
    fn create(base: &Path) -> Result<Self, StoreError> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        create_dirs(base)?;
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        #[cfg(not(unix))]
        builder.recursive(false);
        let pid = std::process::id();
        let epoch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        loop {
            let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = base.join(format!("tree-{pid}-{epoch}-{sequence}"));
            match builder.create(&path) {
                Ok(()) => {
                    return Ok(Self {
                        path,
                        published: false,
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => {
                    return Err(StoreError::io(
                        "create temporary package directory",
                        &path,
                        error,
                    ));
                }
            }
        }
    }
}

impl Drop for StagedTree {
    fn drop(&mut self) {
        if !self.published {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}
