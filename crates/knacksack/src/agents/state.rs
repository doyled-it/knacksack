//! State directory layout, scope discovery, and advisory locking.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use super::{
    AdapterError, Agent, ScopeId,
    marker::{FileStamp, Owner, OwnerIdentity},
};

/// Process settings that affect where managed agent state lives.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct StateEnv {
    /// Explicit state directory override.
    pub knacksack_state_dir: Option<PathBuf>,
    /// Home directory for Unix defaults.
    pub home: Option<PathBuf>,
    /// Local app data directory for Windows defaults.
    pub local_app_data: Option<PathBuf>,
    /// Use the Windows default.
    pub is_windows: bool,
    /// Use the macOS default when Windows is false.
    pub is_macos: bool,
}

impl StateEnv {
    /// Read the process environment. Relative paths are kept so that
    /// `state_dir` can refuse them with an actionable error.
    pub fn from_process() -> Self {
        let var = |name| std::env::var_os(name).map(PathBuf::from);
        Self {
            knacksack_state_dir: var("KNACKSACK_STATE_DIR"),
            home: var("HOME").or_else(|| cfg!(windows).then(|| var("USERPROFILE")).flatten()),
            local_app_data: var("LOCALAPPDATA"),
            is_windows: cfg!(windows),
            is_macos: cfg!(target_os = "macos"),
        }
    }
}

/// Resolve the state location using only the supplied environment.
pub fn state_dir(env: &StateEnv) -> Result<PathBuf, AdapterError> {
    fn absolute<'a>(path: &'a Path, variable: &str) -> Result<&'a Path, AdapterError> {
        if path.is_absolute() {
            Ok(path)
        } else {
            Err(AdapterError::io(
                path,
                format!(
                    "{variable} must be absolute to locate agent state; set KNACKSACK_STATE_DIR"
                ),
            ))
        }
    }

    if let Some(dir) = env
        .knacksack_state_dir
        .as_deref()
        .filter(|path| !path.as_os_str().is_empty())
    {
        return Ok(absolute(dir, "KNACKSACK_STATE_DIR")?.to_owned());
    }

    let (base, variable, suffix): (_, _, &[&str]) = if env.is_windows {
        (&env.local_app_data, "LOCALAPPDATA", &["knacksack", "data"])
    } else if env.is_macos {
        (
            &env.home,
            "home directory",
            &["Library", "Application Support", "knacksack"],
        )
    } else {
        (
            &env.home,
            "home directory",
            &[".local", "share", "knacksack"],
        )
    };
    let base = base.as_deref().ok_or_else(|| {
        AdapterError::io(
            Path::new(variable),
            format!("{variable} is unavailable; set KNACKSACK_STATE_DIR"),
        )
    })?;
    let mut path = absolute(base, variable)?.to_owned();
    path.extend(suffix);
    Ok(path)
}

fn agent_dir(state: &Path, agent: Agent) -> PathBuf {
    state.join("agents").join(agent.as_str())
}

/// Return the directory containing the scope's managed state.
pub fn scope_dir(state: &Path, agent: Agent, scope: &ScopeId) -> PathBuf {
    agent_dir(state, agent).join(scope.directory_name())
}

/// Return the managed marketplace directory for a generation.
pub fn marketplace_dir(state: &Path, agent: Agent, scope: &ScopeId, generation: u64) -> PathBuf {
    scope_dir(state, agent, scope).join(format!("marketplace-{generation}"))
}

/// Return the scope's ownership marker path.
pub fn owner_path(state: &Path, agent: Agent, scope: &ScopeId) -> PathBuf {
    scope_dir(state, agent, scope).join("owner.json")
}

/// Whether a recorded project is absent and its parent directory is accessible.
pub(crate) fn missing_project_with_parent(project: &Path) -> bool {
    project.parent().is_some_and(Path::is_dir)
        && fs::symlink_metadata(project).is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
}

/// Enumerate scope directories in key order, including missing projects.
///
/// A directory without a matching readable marker is returned as a project
/// scope with an empty root and its directory key.
pub fn scopes(state: &Path, agent: Agent) -> Result<Vec<ScopeId>, AdapterError> {
    let base = agent_dir(state, agent);
    let entries = match fs::read_dir(&base) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(AdapterError::io(&base, error)),
    };
    let mut scopes = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| AdapterError::io(&base, error))?;
        if !entry
            .file_type()
            .map_err(|error| AdapterError::io(&entry.path(), error))?
            .is_dir()
        {
            continue;
        }
        let directory = entry.path();
        let mut children =
            fs::read_dir(&directory).map_err(|error| AdapterError::io(&directory, error))?;
        if let Some(first) = children
            .next()
            .transpose()
            .map_err(|error| AdapterError::io(&directory, error))?
            && first.file_name() == "scope.lock"
            && children
                .next()
                .transpose()
                .map_err(|error| AdapterError::io(&directory, error))?
                .is_none()
        {
            continue;
        }

        let name = entry.file_name();
        if name == "global" {
            scopes.push(ScopeId::global());
            continue;
        }
        let scope = name
            .to_str()
            .and_then(|key| {
                let identity = OwnerIdentity {
                    agent,
                    scope_key: key.into(),
                    marketplace: format!("ks-{key}"),
                };
                Owner::read(&directory.join("owner.json"), &identity)
                    .ok()
                    .flatten()
                    .and_then(|owner| owner.scope_id())
            })
            .unwrap_or_else(|| ScopeId::orphan(name));
        scopes.push(scope);
    }
    scopes.sort_by(|left, right| left.key().cmp(right.key()));
    Ok(scopes)
}

/// An exclusive advisory lock released when the guard is dropped.
#[derive(Debug)]
pub struct ScopeLock {
    file: File,
}

impl ScopeLock {
    /// Create the scope directory as needed and wait up to the given duration for its lock.
    pub fn acquire(scope_dir: &Path, timeout: Duration) -> Result<Self, AdapterError> {
        Self::wait(scope_dir, timeout)?.ok_or_else(|| AdapterError::Conflict {
            message: format!(
                "timed out waiting for {}",
                scope_dir.join("scope.lock").display()
            ),
        })
    }

    /// Return an empty result if the scope lock stays busy through the deadline.
    pub(crate) fn wait(scope_dir: &Path, timeout: Duration) -> Result<Option<Self>, AdapterError> {
        let path = scope_dir.join("scope.lock");
        let start = Instant::now();
        loop {
            fs::create_dir_all(scope_dir).map_err(|error| AdapterError::io(scope_dir, error))?;
            let lock = match OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&path)
            {
                Ok(file) => Self::try_lock_file(file, &path)?,
                Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                Err(error) => return Err(AdapterError::io(&path, error)),
            };
            if lock.is_some() {
                return Ok(lock);
            }
            let remaining = timeout.saturating_sub(start.elapsed());
            if remaining.is_zero() {
                return Ok(None);
            }
            thread::sleep(remaining.min(Duration::from_millis(10)));
        }
    }

    fn try_lock_file(file: File, path: &Path) -> Result<Option<Self>, AdapterError> {
        match file.try_lock() {
            Ok(()) => (),
            Err(TryLockError::WouldBlock) => return Ok(None),
            Err(TryLockError::Error(error)) => return Err(AdapterError::io(path, error)),
        }
        // Stale cleanup can unlink a scope lock between open and try_lock on Unix.
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;
            if file
                .metadata()
                .map_err(|error| AdapterError::io(path, error))?
                .nlink()
                == 0
            {
                return Ok(None);
            }
        }
        Ok(Some(Self { file }))
    }
}

impl Drop for ScopeLock {
    fn drop(&mut self) {
        // A concurrent fork can briefly retain a copy of the file descriptor.
        let _ = self.file.unlock();
    }
}

pub(super) fn write_json(path: &Path, value: &impl serde::Serialize) -> Result<(), AdapterError> {
    let mut bytes =
        serde_json::to_vec_pretty(value).map_err(|error| AdapterError::io(path, error))?;
    bytes.push(b'\n');
    atomic_write(path, &bytes).map_err(|error| AdapterError::io(path, error))
}

/// Replace a file with synced content, keeping existing permissions.
///
/// On Unix, sync the containing directory after the rename as well.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    static NEXT_FILE: AtomicU64 = AtomicU64::new(0);

    let permissions = match fs::metadata(path) {
        Ok(metadata) => Some(metadata.permissions()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let (mut file, temporary) = loop {
        let sequence = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
        let temporary =
            path.with_file_name(format!(".ks-state-{}-{sequence}.tmp", std::process::id()));
        match options.open(&temporary) {
            Ok(file) => break (file, temporary),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    };
    let result = (|| {
        file.write_all(bytes)?;
        if let Some(permissions) = permissions {
            file.set_permissions(permissions)?;
        }
        file.sync_all()
    })();
    drop(file);
    let result = result.and_then(|()| rename(&temporary, path));
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result?;
    #[cfg(unix)]
    {
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        File::open(parent)?.sync_all()?;
    }
    Ok(())
}

/// Replace the file only if its size and modification time still match.
/// The caller holds its scope lock. Other writers can still race the rename.
pub fn write_if_unchanged(
    path: &Path,
    expected: &FileStamp,
    bytes: &[u8],
) -> Result<(), AdapterError> {
    match FileStamp::read(path) {
        Ok(actual) if actual == *expected => {
            atomic_write(path, bytes).map_err(|error| AdapterError::io(path, error))
        }
        Ok(_) => Err(settings_changed(path)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Err(settings_changed(path)),
        Err(error) => Err(AdapterError::io(path, error)),
    }
}

fn settings_changed(path: &Path) -> AdapterError {
    AdapterError::Conflict {
        message: format!("{} changed since it was read", path.display()),
    }
}

pub(super) fn rename(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(windows)]
    for _ in 0..3 {
        if fs::rename(from, to).is_ok() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(50));
    }
    fs::rename(from, to)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_waiter_cannot_take_a_removed_scope_lock() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scope.lock");
        let old = ScopeLock::acquire(dir.path(), Duration::ZERO).unwrap();
        let waiter = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        fs::remove_file(&path).unwrap();
        drop(old);
        let current = ScopeLock::acquire(dir.path(), Duration::ZERO).unwrap();

        assert!(ScopeLock::try_lock_file(waiter, &path).unwrap().is_none());
        assert!(
            ScopeLock::wait(dir.path(), Duration::ZERO)
                .unwrap()
                .is_none()
        );
        drop(current);
        assert!(
            ScopeLock::wait(dir.path(), Duration::ZERO)
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn state_location_uses_platform_defaults_and_absolute_override() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        for (is_windows, is_macos, suffix) in [
            (false, false, ".local/share/knacksack"),
            (false, true, "Library/Application Support/knacksack"),
            (true, false, "knacksack/data"),
        ] {
            let mut env = StateEnv {
                home: Some(base.to_owned()),
                local_app_data: Some(base.to_owned()),
                is_windows,
                is_macos,
                ..StateEnv::default()
            };
            assert_eq!(state_dir(&env).unwrap(), base.join(suffix));
            env.knacksack_state_dir = Some(base.join("override"));
            assert_eq!(state_dir(&env).unwrap(), base.join("override"));
            env.knacksack_state_dir = Some(PathBuf::from("relative"));
            assert!(state_dir(&env).is_err());
            env.knacksack_state_dir = Some(PathBuf::new());
            assert_eq!(state_dir(&env).unwrap(), base.join(suffix));
        }
        assert!(state_dir(&StateEnv::default()).is_err());
    }

    #[test]
    fn scope_lock_times_out_and_is_released_on_drop() {
        let dir = tempfile::tempdir().unwrap();
        let scope = scope_dir(dir.path(), Agent::Codex, &ScopeId::global());
        let lock = ScopeLock::acquire(&scope, Duration::ZERO).unwrap();
        assert!(matches!(
            ScopeLock::acquire(&scope, Duration::from_millis(20)),
            Err(AdapterError::Conflict { message }) if message.contains("scope.lock")
        ));
        drop(lock);
        assert!(ScopeLock::acquire(&scope, Duration::ZERO).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn dropping_scope_lock_releases_it_even_with_an_inherited_descriptor() {
        let dir = tempfile::tempdir().unwrap();
        let lock = ScopeLock::acquire(dir.path(), Duration::ZERO).unwrap();
        let inherited = lock.file.try_clone().unwrap();
        drop(lock);
        let acquired = ScopeLock::acquire(dir.path(), Duration::ZERO);
        drop(inherited);
        assert!(acquired.is_ok(), "{acquired:?}");
    }

    #[test]
    fn enumerates_missing_projects_and_markers_as_orphans() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        fs::create_dir(&project).unwrap();
        let scope = ScopeId::project(&project).unwrap();
        let marker = owner_path(dir.path(), Agent::Claude, &scope);
        fs::create_dir_all(marker.parent().unwrap()).unwrap();
        super::super::marker::Owner::new(Agent::Claude, &scope)
            .write(&marker)
            .unwrap();
        fs::remove_dir(&project).unwrap();
        let broken =
            scope_dir(dir.path(), Agent::Claude, &ScopeId::global()).with_file_name("p-12345678");
        fs::create_dir(&broken).unwrap();
        fs::write(broken.join("owner.json"), "{").unwrap();
        let found = scopes(dir.path(), Agent::Claude).unwrap();
        assert!(found.contains(&scope));
        assert!(
            found
                .iter()
                .any(|scope| scope.key() == "p-12345678" && scope.is_orphan())
        );
        assert!(scopes(dir.path(), Agent::Codex).unwrap().is_empty());
        assert!(marketplace_dir(dir.path(), Agent::Claude, &scope, 12).ends_with("marketplace-12"));
    }
}

#[cfg(test)]
mod review_tests {
    use super::*;

    #[test]
    fn keeps_global_with_unreadable_marker_and_ignores_lock_only_folders() {
        let dir = tempfile::tempdir().unwrap();
        let global = scope_dir(dir.path(), Agent::Codex, &ScopeId::global());
        let lock_only = global.with_file_name("p-12345678");
        let _lock = ScopeLock::acquire(&lock_only, Duration::ZERO).unwrap();
        fs::create_dir_all(&global).unwrap();
        fs::write(global.join("owner.json"), "{").unwrap();
        assert_eq!(
            scopes(dir.path(), Agent::Codex).unwrap(),
            [ScopeId::global()]
        );
    }

    #[test]
    fn reports_empty_scopes_as_orphans_or_global() {
        let dir = tempfile::tempdir().unwrap();
        let global = scope_dir(dir.path(), Agent::Claude, &ScopeId::global());
        fs::create_dir_all(&global).unwrap();
        fs::create_dir(global.with_file_name("p-12345678")).unwrap();
        let found = scopes(dir.path(), Agent::Claude).unwrap();
        assert_eq!(found.len(), 2);
        assert_eq!(found[0], ScopeId::global());
        assert!(found[1].is_orphan());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn preserves_the_directory_of_a_non_unicode_orphan() {
        use std::os::unix::ffi::OsStrExt;
        let dir = tempfile::tempdir().unwrap();
        let orphan =
            agent_dir(dir.path(), Agent::Claude).join(std::ffi::OsStr::from_bytes(b"p-\xff"));
        fs::create_dir_all(&orphan).unwrap();
        fs::write(orphan.join("owner.json"), "{").unwrap();
        let found = scopes(dir.path(), Agent::Claude).unwrap();
        assert_eq!(found.len(), 1);
        assert!(found[0].is_orphan());
        assert_eq!(scope_dir(dir.path(), Agent::Claude, &found[0]), orphan);
    }

    #[cfg(unix)]
    #[test]
    fn orphan_retains_raw_directory_name() {
        use std::os::unix::ffi::OsStrExt;
        let name = std::ffi::OsStr::from_bytes(b"p-\xff");
        let orphan = ScopeId::orphan(name.to_owned());
        assert!(orphan.is_orphan());
        assert_eq!(orphan.directory_name(), name);
        assert!(orphan.root().is_none());
    }

    #[test]
    fn conditional_write_refuses_changed_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, "old").unwrap();
        let stamp = FileStamp::read(&path).unwrap();
        fs::write(&path, "outside edit").unwrap();
        assert!(matches!(
            write_if_unchanged(&path, &stamp, b"replacement"),
            Err(AdapterError::Conflict { .. })
        ));
        assert_eq!(fs::read(&path).unwrap(), b"outside edit");
        let stamp = FileStamp::read(&path).unwrap();
        write_if_unchanged(&path, &stamp, b"replacement").unwrap();
        assert_eq!(fs::read(path).unwrap(), b"replacement");
    }

    #[cfg(unix)]
    #[test]
    fn atomic_write_preserves_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        fs::write(&path, "old").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        atomic_write(&path, b"new").unwrap();
        assert_eq!(
            fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }
}
