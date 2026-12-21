//! Stage trees on the cache filesystem and publish them by atomic rename.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::checksum::{self, Checksum, Domain, Entry, EntryKind};
use crate::fs_lock::FileLock;

use super::{Limits, NamePolicy, Store, StoreError, is_tree, policy};

#[cfg(windows)]
mod windows_kinds;

const STAGE_LOCK: &str = ".ks-stage";
const CHECKSUM_HELP: &str = "the source may have moved or the lock may have been edited. Run `ks lock` or contact the package author";

impl Store {
    /// Verify incoming package contents before publishing them to the shared cache.
    ///
    /// An existing directory at the checksum path wins and is reused without
    /// verification. Use [Store::verify] to check a cached tree.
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

        let stage = {
            let base = self.root.join("tmp");
            create_dirs(&base)?;
            let _registration = self.lock_store()?;
            StagedTree::create(&base)?
        };
        let tree = stage.path.join("tree");
        create_dir(&tree, 0o700)
            .map_err(|error| StoreError::io("create temporary package tree", &tree, error))?;
        extract(entries, &tree)?;
        after_extract(&tree);
        let disk_entries = read_back(&tree, entries)?;
        let actual = checksum::checksum(Domain::Tree, &disk_entries).map_err(|error| {
            StoreError::new(
                "cannot checksum extracted package tree",
                error.to_string(),
                CHECKSUM_HELP,
            )
        })?;
        require_checksum(
            "extracted package tree checksum mismatch",
            expected,
            &actual,
        )?;
        policy::check_disk_symlinks(&tree, &disk_entries)?;

        self.publish(
            &tree,
            &target,
            #[cfg(windows)]
            &disk_entries,
        )?;
        Ok(target)
    }

    /// Read and checksum the published tree to detect missing or changed contents.
    ///
    /// On Windows the store records which package files were executable when
    /// first published, since the filesystem cannot report executable bits.
    pub fn verify(&self, expected: &Checksum) -> Result<(), StoreError> {
        self.verified_entries(expected).map(|_| ())
    }

    /// Read a verified snapshot of the cached tree, including its recorded executable bits.
    pub(crate) fn verified_entries(&self, expected: &Checksum) -> Result<Vec<Entry>, StoreError> {
        let tree = self.tree_path(expected);
        let error = |cause| {
            StoreError::new(
                format!("cannot verify cached package tree at {}", tree.display()),
                cause,
                format!(
                    "remove the cache directory {} and run `ks sync`",
                    tree.display()
                ),
            )
        };
        let metadata = tree
            .symlink_metadata()
            .map_err(|source| error(source.to_string()))?;
        if !metadata.is_dir() {
            return Err(error("the cache entry is not a directory".into()));
        }
        let entries =
            checksum::entries_from_dir(&tree).map_err(|source| error(source.to_string()))?;
        #[cfg(windows)]
        let entries = windows_kinds::read(&self.root, &tree, entries)
            .map_err(|source| error(source.to_string()))?;
        let actual = checksum::checksum(Domain::Tree, &entries)
            .map_err(|source| error(source.to_string()))?;
        if &actual != expected {
            return Err(error(format!("expected {expected}, found {actual}")));
        }
        Ok(entries)
    }

    fn lock_store(&self) -> Result<FileLock, StoreError> {
        let path = self.root.join("publish.lock");
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(|error| StoreError::io("open store lock", &path, error))?;
        lock.lock()
            .map_err(|error| StoreError::io("lock store", &path, error))?;
        Ok(FileLock::from_locked(lock))
    }

    fn publish(
        &self,
        tree: &Path,
        target: &Path,
        #[cfg(windows)] entries: &[Entry],
    ) -> Result<(), StoreError> {
        let parent = target.parent().expect("tree path has a parent");
        create_dirs(parent)?;

        // Serialize the final check and rename. On Unix rename can replace an
        // empty directory, which is itself a valid published tree.
        let _lock = self.lock_store()?;
        if is_tree(target) {
            return Ok(());
        }
        // Windows renames a directory over a stray file; refuse that everywhere.
        if fs::symlink_metadata(target).is_ok_and(|meta| !meta.is_dir()) {
            return Err(self.publish_error(
                target,
                "a file or link already exists where the package tree belongs".to_string(),
            ));
        }
        set_dir_mode(tree, 0o755)
            .map_err(|error| StoreError::io("set published tree permissions on", tree, error))?;
        #[cfg(windows)]
        windows_kinds::write(&self.root, target, entries)?;
        match rename_tree(tree, target) {
            Ok(()) => Ok(()),
            Err(_) if is_tree(target) => Ok(()),
            Err(error) => {
                #[cfg(windows)]
                windows_kinds::discard(&self.root, target);
                Err(self.publish_error(target, error.to_string()))
            }
        }
    }

    fn publish_error(&self, target: &Path, cause: String) -> StoreError {
        let cache = self
            .root
            .parent()
            .and_then(Path::parent)
            .expect("cache root");
        StoreError::new(
            format!("cannot publish package tree at {}", target.display()),
            cause,
            format!(
                "check permissions on {} or set KNACKSACK_CACHE_DIR to a writable directory",
                cache.display()
            ),
        )
    }

    /// Remove unlocked temporary entries older than the supplied age.
    ///
    /// Use at least one minute for routine sweeps so filesystem timestamp
    /// precision and near-simultaneous cleanup do not affect the cutoff.
    /// Stages held by an active extraction are skipped regardless of age.
    pub fn sweep_stale(&self, older_than: Duration) -> Result<(), StoreError> {
        // Stage registration holds this lock from directory creation until the
        // stage lock is held. A sweep cannot mistake that interval for a crash.
        // A cache with no staging folder has nothing to sweep and needs no lock.
        if !self.root.join("tmp").is_dir() {
            return Ok(());
        }
        let _registration = self.lock_store()?;
        self.sweep_stale_locked(older_than)
    }

    /// [`Store::sweep_stale`] for a caller that already holds the store lock.
    pub(crate) fn sweep_stale_locked(&self, older_than: Duration) -> Result<(), StoreError> {
        let tmp = self.root.join("tmp");
        let entries = match fs::read_dir(&tmp) {
            Ok(entries) => entries,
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
        let mut first_error = None;
        for entry in entries {
            let result = match entry {
                Ok(entry) => sweep_entry(&entry.path(), now, older_than),
                Err(error) => Err(StoreError::io(
                    "list temporary store directory",
                    &tmp,
                    error,
                )),
            };
            if let Err(error) = result {
                first_error.get_or_insert(error);
            }
        }
        first_error.map_or(Ok(()), Err)
    }
}

fn sweep_entry(path: &Path, now: SystemTime, older_than: Duration) -> Result<(), StoreError> {
    let result = (|| -> io::Result<()> {
        let metadata = path.symlink_metadata()?;
        let mut modified = metadata.modified()?;
        if metadata.is_dir() {
            let marker = path.join(STAGE_LOCK);
            match marker.symlink_metadata() {
                Ok(info) if info.is_file() => {
                    let lock = OpenOptions::new().read(true).write(true).open(marker)?;
                    let lock = match lock.try_lock() {
                        Ok(()) => FileLock::from_locked(lock),
                        Err(TryLockError::WouldBlock) => return Ok(()),
                        Err(TryLockError::Error(error)) => return Err(error),
                    };
                    modified = modified.max(lock.file().metadata()?.modified()?);
                    // The registration lock prevents another sweep or stage
                    // creation here. Close the marker before deleting on Windows.
                }
                Ok(_) => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "stage lock is not a regular file",
                    ));
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => (),
                Err(error) => return Err(error),
            }
        }
        if now
            .duration_since(modified)
            .is_ok_and(|age| age > older_than)
        {
            if metadata.is_dir() {
                fs::remove_dir_all(path)?;
            } else {
                fs::remove_file(path)?;
            }
        }
        Ok(())
    })();
    match result {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(StoreError::io("sweep temporary store entry", path, error)),
    }
}

#[cfg(not(windows))]
fn rename_tree(tree: &Path, target: &Path) -> io::Result<()> {
    fs::rename(tree, target)
}

#[cfg(windows)]
fn rename_tree(tree: &Path, target: &Path) -> io::Result<()> {
    const ERROR_SHARING_VIOLATION: i32 = 32;
    const ERROR_LOCK_VIOLATION: i32 = 33;
    for delay in [20, 40, 80, 160] {
        match fs::rename(tree, target) {
            Err(error)
                if error.kind() == io::ErrorKind::PermissionDenied
                    || matches!(
                        error.raw_os_error(),
                        Some(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)
                    ) =>
            {
                std::thread::sleep(Duration::from_millis(delay));
            }
            result => return result,
        }
    }
    fs::rename(tree, target)
}

fn require_checksum(
    headline: &str,
    expected: &Checksum,
    actual: &Checksum,
) -> Result<(), StoreError> {
    if actual == expected {
        Ok(())
    } else {
        Err(StoreError::new(
            headline,
            format!("expected {expected}, found {actual}"),
            CHECKSUM_HELP,
        ))
    }
}

fn check_symlink_support(entries: &[Entry]) -> Result<(), StoreError> {
    if !cfg!(unix)
        && let Some(entry) = entries
            .iter()
            .find(|entry| entry.kind == EntryKind::Symlink)
    {
        let path = &entry.path;
        return Err(StoreError::new(
            format!("cannot extract package symlink {path} on Windows"),
            "the Windows package store does not support symlinks",
            "ask the package author to replace the symlink with a file or directory",
        ));
    }
    Ok(())
}

fn create_dirs(path: &Path) -> Result<(), StoreError> {
    let create = || match create_dir(path, 0o755) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists && path.is_dir() => Ok(()),
        result => result,
    };
    let mut result = create();
    if result
        .as_ref()
        .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
        && let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
    {
        create_dirs(parent)?;
        result = create();
    }
    result.map_err(|error| StoreError::io("create directory", path, error))
}

fn create_dir(path: &Path, mode: u32) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(mode);
    }
    #[cfg(not(unix))]
    builder.recursive(false);
    builder.create(path)?;
    set_dir_mode(path, mode)
}

pub(super) fn set_dir_mode(path: &Path, mode: u32) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    let _ = (path, mode);
    Ok(())
}

pub(super) fn extract(entries: &[Entry], root: &Path) -> Result<(), StoreError> {
    for entry in entries {
        let path = root.join(&entry.path);
        create_dirs(path.parent().expect("entry has a parent"))?;
        if entry.kind != EntryKind::Symlink {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .map_err(|error| extraction_error("create package file", entry, error))?;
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
            .map_err(|error| extraction_error("create package symlink", entry, error))?;
    }
    Ok(())
}

fn extraction_error(action: &str, entry: &Entry, error: io::Error) -> StoreError {
    if error.kind() == io::ErrorKind::AlreadyExists {
        StoreError::new(
            format!("package path {} collides during extraction", entry.path),
            "another package entry maps to the same file name on this filesystem",
            "ask the package author to rename one path and publish a corrected version",
        )
    } else {
        StoreError::io(action, Path::new(&entry.path), error)
    }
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
    #[cfg(windows)]
    {
        windows_kinds::restore(windows_kinds::executables(input), &mut entries);
    }
    #[cfg(not(windows))]
    let _ = (input, &mut entries);
    Ok(entries)
}

struct StagedTree {
    path: PathBuf,
    lock: Option<FileLock>,
}

impl StagedTree {
    fn create(base: &Path) -> Result<Self, StoreError> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let pid = std::process::id();
        let epoch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        loop {
            let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = base.join(format!("tree-{pid}-{epoch}-{sequence}"));
            match create_dir(&path, 0o700) {
                Ok(()) => {
                    let mut stage = Self { path, lock: None };
                    let marker = stage.path.join(STAGE_LOCK);
                    let lock = OpenOptions::new()
                        .read(true)
                        .write(true)
                        .create_new(true)
                        .open(&marker)
                        .map_err(|error| StoreError::io("create stage lock", &marker, error))?;
                    lock.lock()
                        .map_err(|error| StoreError::io("lock stage", &marker, error))?;
                    stage.lock = Some(FileLock::from_locked(lock));
                    return Ok(stage);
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
        drop(self.lock.take());
        let _ = fs::remove_dir_all(&self.path);
    }
}
