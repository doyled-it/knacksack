//! Removal of cached package data for `ks cache clean`.
//!
//! The cache folder is shared with other processes, and the folder it names
//! may not be one knacksack made. This module therefore removes only entries
//! of the exact shapes knacksack writes, never follows a symlink, never deletes
//! a lock file, and skips what another process holds.

use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::Store;
use crate::{ExitCode, output::diagnostic::Diagnostic};

const STORE_LOCK: &str = "publish.lock";
const GIT_LOCK: &str = "ks.lock";
const MARKETPLACE_LOCK: &str = ".lock";
const STORE_WAIT: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(20);

/// What a clean removed, kept and could not remove.
#[derive(Debug, Default, Eq, PartialEq)]
pub struct CleanReport {
    pub freed_bytes: u64,
    pub trees: usize,
    pub repositories: usize,
    pub marketplaces: usize,
    pub registries: usize,
    /// Entries another process holds a lock on, left in place.
    pub kept_in_use: usize,
    /// Paths (relative to the cache folder) that knacksack does not write.
    pub unrecognised: Vec<String>,
    /// Symlinks that were not followed, relative to the cache folder.
    pub skipped_links: Vec<String>,
    /// Entries that could not be removed, with the reason.
    pub failures: Vec<(PathBuf, String)>,
}

impl CleanReport {
    pub fn removed_anything(&self) -> bool {
        self.trees + self.repositories + self.marketplaces + self.registries > 0
    }
}

/// Remove cached data under `cache`, or count it when `dry_run` is set.
///
/// `cache` must already have passed [`check_cache_folder`].
pub fn clean(cache: &Path, dry_run: bool) -> CleanReport {
    clean_waiting(cache, dry_run, STORE_WAIT)
}

/// [`clean`] with a chosen wait for the store lock, so tests need not wait ten seconds.
pub(crate) fn clean_waiting(cache: &Path, dry_run: bool, store_wait: Duration) -> CleanReport {
    let mut run = Run {
        cache,
        dry_run,
        store_wait,
        report: CleanReport::default(),
    };
    let Ok(entries) = fs::read_dir(cache) else {
        return run.report;
    };
    let mut names: Vec<String> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    for name in names {
        let path = cache.join(&name);
        if !matches!(name.as_str(), "store" | "git" | "marketplaces" | "registry") {
            run.unrecognised(&path);
        } else if run.is_link(&path) {
            continue;
        } else if !path.is_dir() {
            run.unrecognised(&path);
        } else {
            match name.as_str() {
                "store" => run.store(&path),
                "git" => run.git(&path),
                "marketplaces" => run.marketplaces(&path),
                _ => run.registry(&path),
            }
        }
    }
    run.report
}

struct Run<'a> {
    cache: &'a Path,
    dry_run: bool,
    store_wait: Duration,
    report: CleanReport,
}

impl Run<'_> {
    fn relative(&self, path: &Path) -> String {
        // Names read the same on every system, so output and tests do not depend on `\\`.
        path.strip_prefix(self.cache)
            .unwrap_or(path)
            .components()
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/")
    }

    fn unrecognised(&mut self, path: &Path) {
        let name = self.relative(path);
        self.report.unrecognised.push(name);
    }

    /// True (and recorded) when `path` is a symlink. It is never entered.
    fn is_link(&mut self, path: &Path) -> bool {
        let link = fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink());
        if link {
            let name = self.relative(path);
            self.report.skipped_links.push(name);
        }
        link
    }

    fn fail(&mut self, path: &Path, error: impl ToString) {
        self.report
            .failures
            .push((path.to_owned(), error.to_string()));
    }

    /// Entries of `dir` as (name, path), sorted by name.
    fn children(&mut self, dir: &Path) -> Vec<(String, PathBuf)> {
        let Ok(entries) = fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut found: Vec<_> = entries
            .filter_map(|entry| entry.ok())
            .map(|entry| {
                (
                    entry.file_name().to_string_lossy().into_owned(),
                    entry.path(),
                )
            })
            .collect();
        found.sort();
        found
    }

    /// Remove `path` and add the size that left the disk to the total.
    fn remove(&mut self, path: &Path) -> bool {
        let before = size(path);
        if self.dry_run {
            self.report.freed_bytes += before;
            return true;
        }
        match remove_all(path) {
            Ok(()) => {
                self.report.freed_bytes += before;
                true
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => true,
            Err(error) => {
                self.fail(path, error);
                self.report.freed_bytes += before.saturating_sub(size(path));
                false
            }
        }
    }

    fn store(&mut self, dir: &Path) {
        for (name, path) in self.children(dir) {
            if name != "v1" {
                self.unrecognised(&path);
            } else if !self.is_link(&path) {
                self.store_v1(&path);
            }
        }
    }

    fn store_v1(&mut self, v1: &Path) {
        let foreign = self
            .children(v1)
            .into_iter()
            .any(|(name, _)| !matches!(name.as_str(), "trees" | "tmp" | "exec" | STORE_LOCK));
        if foreign || !v1.is_dir() {
            self.unrecognised(v1);
            return;
        }
        let trees = v1.join("trees");
        let tmp = v1.join("tmp");
        let exec = v1.join("exec");
        for path in [&trees, &tmp, &exec] {
            if fs::symlink_metadata(path).is_ok() && self.is_link(path) {
                return;
            }
        }
        if self.dry_run {
            // Held stages cannot be told apart without the lock; count them as removable.
            self.report.freed_bytes += size(&tmp);
            for (shard, shard_path) in self.children(&trees) {
                if !is_hex(&shard, 2) || self.is_link(&shard_path) || !shard_path.is_dir() {
                    self.unrecognised(&shard_path);
                    continue;
                }
                for (name, tree) in self.children(&shard_path) {
                    if !is_hex(&name, 64) || self.is_link(&tree) || !tree.is_dir() {
                        self.unrecognised(&tree);
                        continue;
                    }
                    self.report.trees += 1;
                    self.report.freed_bytes += size(&tree) + size(&exec.join(&name));
                }
            }
            return;
        }

        // Every writer takes this lock before it publishes or registers a stage.
        let lock = v1.join(STORE_LOCK);
        let guard = match hold(&lock, self.store_wait, true) {
            Held::Yes(file) => file,
            Held::Busy => {
                self.report.kept_in_use += 1;
                return;
            }
            Held::Error(error) => {
                self.fail(&lock, error);
                return;
            }
        };
        let before = size(&tmp);
        let swept =
            Store::open(self.cache).and_then(|store| store.sweep_stale_locked(Duration::ZERO));
        self.report.freed_bytes += before.saturating_sub(size(&tmp));
        if let Err(error) = swept {
            self.fail(&tmp, error);
        }
        let mut moved = Vec::new();
        for (shard, shard_path) in self.children(&trees) {
            if !is_hex(&shard, 2) || self.is_link(&shard_path) || !shard_path.is_dir() {
                self.unrecognised(&shard_path);
                continue;
            }
            for (name, tree) in self.children(&shard_path) {
                if !is_hex(&name, 64) || self.is_link(&tree) || !tree.is_dir() {
                    self.unrecognised(&tree);
                    continue;
                }
                if let Ok(target) = self.park(&tmp, &tree) {
                    self.report.trees += 1;
                    moved.extend(target);
                    // Windows keeps a record of executable bits beside each tree.
                    self.remove(&exec.join(&name));
                }
            }
        }
        drop(guard);
        for path in moved {
            self.remove(&path);
        }
    }

    /// Move a tree out of sight under the store lock, so it is never half visible.
    ///
    /// `Ok(Some(path))` is where it went and must be removed later. `Ok(None)`
    /// means it was removed in place, and `Err` means it could not be removed.
    fn park(&mut self, tmp: &Path, tree: &Path) -> Result<Option<PathBuf>, ()> {
        let name = tree.file_name().expect("tree has a name").to_string_lossy();
        let target = tmp.join(format!(".clean-{}-{name}", std::process::id()));
        if fs::create_dir_all(tmp)
            .and_then(|()| fs::rename(tree, &target))
            .is_ok()
        {
            return Ok(Some(target));
        }
        if self.remove(tree) { Ok(None) } else { Err(()) }
    }

    fn git(&mut self, dir: &Path) {
        for (name, path) in self.children(dir) {
            if !is_hex(&name, 16) || self.is_link(&path) || !path.is_dir() {
                self.unrecognised(&path);
                continue;
            }
            self.locked_entry(&path, GIT_LOCK, Kind::Repository);
        }
    }

    fn marketplaces(&mut self, dir: &Path) {
        for (name, path) in self.children(dir) {
            if name != "v1" {
                self.unrecognised(&path);
                continue;
            }
            if self.is_link(&path) {
                continue;
            }
            for (_, entry) in self.children(&path) {
                if !entry.is_dir() || self.is_link(&entry) || !marketplace_shape(&entry) {
                    self.unrecognised(&entry);
                    continue;
                }
                self.locked_entry(&entry, MARKETPLACE_LOCK, Kind::Marketplace);
            }
        }
    }

    fn registry(&mut self, dir: &Path) {
        for (name, path) in self.children(dir) {
            let shape = fs::read_dir(&path).is_ok_and(|entries| {
                entries.filter_map(|entry| entry.ok()).all(|entry| {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    name.starts_with("http-") || name.starts_with(".tmp")
                })
            });
            if !is_hex(&name, 16) || self.is_link(&path) || !path.is_dir() || !shape {
                self.unrecognised(&path);
                continue;
            }
            if self.remove(&path) {
                self.report.registries += 1;
            }
        }
    }

    /// Empty a folder that holds a lock file, while holding that lock.
    fn locked_entry(&mut self, dir: &Path, lock_name: &str, kind: Kind) {
        let lock = dir.join(lock_name);
        let regular = fs::symlink_metadata(&lock).is_ok_and(|meta| meta.is_file());
        if !regular {
            self.unrecognised(dir);
            return;
        }
        let guard = match hold(&lock, Duration::ZERO, false) {
            Held::Yes(file) => file,
            Held::Busy => {
                self.report.kept_in_use += 1;
                return;
            }
            Held::Error(error) => {
                self.fail(&lock, error);
                return;
            }
        };
        // A link swapped in after the first check must not be entered.
        if fs::symlink_metadata(dir).is_ok_and(|meta| meta.file_type().is_symlink()) {
            self.is_link(dir);
            return;
        }
        let mut any = false;
        for (name, path) in self.children(dir) {
            if name == lock_name {
                continue;
            }
            any = true;
            self.remove(&path);
        }
        drop(guard);
        if any {
            match kind {
                Kind::Repository => self.report.repositories += 1,
                Kind::Marketplace => self.report.marketplaces += 1,
            }
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Kind {
    Repository,
    Marketplace,
}

fn marketplace_shape(dir: &Path) -> bool {
    fs::read_dir(dir).is_ok_and(|entries| {
        entries.filter_map(|entry| entry.ok()).all(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            matches!(
                name.as_str(),
                "manifest.json" | "meta.json" | "previous-manifest.json" | MARKETPLACE_LOCK
            ) || (name.starts_with(".marketplace-") && name.ends_with(".tmp"))
        })
    })
}

fn is_hex(name: &str, length: usize) -> bool {
    name.len() == length
        && name
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

enum Held {
    /// The lock is held, or there is no lock file to hold.
    Yes(Option<CleanLock>),
    Busy,
    Error(io::Error),
}

struct CleanLock {
    file: File,
}

impl Drop for CleanLock {
    fn drop(&mut self) {
        // A forked child can inherit the descriptor until exec. Unlock before
        // closing so that copy cannot make the next clean see a busy entry.
        let _ = self.file.unlock();
    }
}

/// Take an advisory lock on an existing file, waiting at most `wait`.
///
/// With `create`, a missing lock file is made, so no writer can slip in unguarded.
fn hold(path: &Path, wait: Duration, create: bool) -> Held {
    let file = match fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(create)
        .truncate(false)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Held::Yes(None),
        Err(error) => return Held::Error(error),
    };
    let start = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Held::Yes(Some(CleanLock { file })),
            Err(TryLockError::WouldBlock) => {
                if start.elapsed() >= wait {
                    return Held::Busy;
                }
                std::thread::sleep(POLL);
            }
            Err(TryLockError::Error(error)) => return Held::Error(error),
        }
    }
}

/// The sum of regular-file sizes under `path`, without following symlinks.
pub fn size(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.is_file() {
        return meta.len();
    }
    if !meta.is_dir() {
        return 0;
    }
    fs::read_dir(path).map_or(0, |entries| {
        entries
            .filter_map(|entry| entry.ok())
            .map(|entry| size(&entry.path()))
            .sum()
    })
}

fn remove_all(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    let result = if meta.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    };
    #[cfg(windows)]
    if result.is_err() {
        clear_read_only(path);
        return if meta.is_dir() {
            fs::remove_dir_all(path)
        } else {
            fs::remove_file(path)
        };
    }
    result
}

#[cfg(windows)]
fn clear_read_only(path: &Path) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if meta.file_type().is_symlink() {
        return;
    }
    let mut permissions = meta.permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    permissions.set_readonly(false);
    let _ = fs::set_permissions(path, permissions);
    if meta.is_dir()
        && let Ok(entries) = fs::read_dir(path)
    {
        for entry in entries.filter_map(|entry| entry.ok()) {
            clear_read_only(&entry.path());
        }
    }
}

/// Folders a clean must never touch or sit inside.
#[derive(Clone, Debug)]
pub struct Protected {
    pub home: PathBuf,
    /// Equal, inside and containing are all refused: the state, config and agent folders.
    pub folders: Vec<(&'static str, PathBuf)>,
}

/// Refuse a cache folder that could hold more than cached package data.
///
/// Returns the cache folder with symlinks resolved. Every path is resolved
/// before comparison, so a symlink to the home or state folder is caught.
pub fn check_cache_folder(cache: &Path, protected: &Protected) -> Result<PathBuf, Diagnostic> {
    let resolved = resolve(cache);
    let refuse = |causes: Vec<String>| {
        let mut diagnostic = Diagnostic::new(
            format!(
                "refusing to clean `{}` as the cache folder",
                cache.display()
            ),
            ExitCode::Failure,
        );
        for cause in causes {
            diagnostic = diagnostic.cause(cause);
        }
        diagnostic.help("set KNACKSACK_CACHE_DIR to a folder only knacksack uses, or unset it")
    };
    if resolved.parent().is_none() {
        return Err(refuse(vec!["it is the root of the file system".into()]));
    }
    let home = resolve(&protected.home);
    if resolved == home {
        return Err(refuse(vec![
            "it is your home folder, which holds more than knacksack data".into(),
        ]));
    }
    if home.starts_with(&resolved) {
        return Err(refuse(vec![format!(
            "it contains your home folder `{}`",
            protected.home.display()
        )]));
    }
    for (label, folder) in &protected.folders {
        let folder_resolved = resolve(folder);
        let why = if resolved == folder_resolved {
            format!("it is the {label} `{}`", folder.display())
        } else if folder_resolved.starts_with(&resolved) {
            format!("it contains the {label} `{}`", folder.display())
        } else if resolved.starts_with(&folder_resolved) {
            format!("it is inside the {label} `{}`", folder.display())
        } else {
            continue;
        };
        let mut causes = vec![why];
        if label.contains("state") {
            causes.push("Claude Code loads plugins from the state folder".into());
        }
        return Err(refuse(causes));
    }
    Ok(resolved)
}

/// Resolve symlinks in the part of `path` that exists and append the rest.
pub fn resolve(path: &Path) -> PathBuf {
    let mut missing = Vec::new();
    let mut current = path.to_owned();
    loop {
        match current.canonicalize() {
            Ok(mut found) => {
                found.extend(missing.iter().rev());
                return strip_verbatim(found);
            }
            Err(_) => match (current.file_name().map(ToOwned::to_owned), current.parent()) {
                (Some(name), Some(parent)) => {
                    missing.push(name);
                    current = parent.to_owned();
                }
                _ => return path.to_owned(),
            },
        }
    }
}

fn strip_verbatim(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let text = path.to_string_lossy();
        if let Some(rest) = text.strip_prefix(r"\\?\")
            && rest.as_bytes().get(1) == Some(&b':')
        {
            return PathBuf::from(rest.to_owned());
        }
    }
    path
}

#[cfg(test)]
mod tests;
