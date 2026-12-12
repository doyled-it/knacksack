//! State directory layout, scope discovery, and advisory locking.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use super::{AdapterError, Agent, ScopeId, marker::Owner};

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

    let (base, variable, suffix) = if env.is_windows {
        (&env.local_app_data, "LOCALAPPDATA", "knacksack/data")
    } else if env.is_macos {
        (
            &env.home,
            "home directory",
            "Library/Application Support/knacksack",
        )
    } else {
        (&env.home, "home directory", ".local/share/knacksack")
    };
    let base = base.as_deref().ok_or_else(|| {
        AdapterError::io(
            Path::new(variable),
            format!("{variable} is unavailable; set KNACKSACK_STATE_DIR"),
        )
    })?;
    Ok(absolute(base, variable)?.join(suffix))
}

fn agent_dir(state: &Path, agent: Agent) -> PathBuf {
    state.join("agents").join(agent.as_str())
}

/// Return the directory containing the scope's managed state.
pub fn scope_dir(state: &Path, agent: Agent, scope: &ScopeId) -> PathBuf {
    agent_dir(state, agent).join(scope.key())
}

/// Return the managed marketplace directory for a generation.
pub fn marketplace_dir(state: &Path, agent: Agent, scope: &ScopeId, generation: u64) -> PathBuf {
    scope_dir(state, agent, scope).join(format!("marketplace-{generation}"))
}

/// Return the scope's ownership marker path.
pub fn owner_path(state: &Path, agent: Agent, scope: &ScopeId) -> PathBuf {
    scope_dir(state, agent, scope).join("owner.json")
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
        let name = entry.file_name();
        let key = name.to_str().ok_or_else(|| {
            AdapterError::io(&entry.path(), "the scope directory name is not Unicode")
        })?;
        let marker = Owner::read(&entry.path().join("owner.json")).ok().flatten();
        let scope = marker
            .filter(|owner| owner.agent == agent && owner.scope == key)
            .and_then(|owner| owner.scope_id())
            .unwrap_or_else(|| ScopeId::Project {
                root: PathBuf::new(),
                key: key.into(),
            });
        scopes.push(scope);
    }
    scopes.sort_by(|left, right| left.key().cmp(right.key()));
    Ok(scopes)
}

/// An exclusive advisory lock released when the guard is dropped.
#[derive(Debug)]
pub struct ScopeLock {
    _file: File,
}

impl ScopeLock {
    /// Create the scope directory as needed and wait up to the given duration for its lock.
    pub fn acquire(scope_dir: &Path, timeout: Duration) -> Result<Self, AdapterError> {
        fs::create_dir_all(scope_dir).map_err(|error| AdapterError::io(scope_dir, error))?;
        let path = scope_dir.join("scope.lock");
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(|error| AdapterError::io(&path, error))?;
        let start = Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Self { _file: file }),
                Err(TryLockError::WouldBlock) => (),
                Err(TryLockError::Error(error)) => return Err(AdapterError::io(&path, error)),
            }
            let remaining = timeout.saturating_sub(start.elapsed());
            if remaining.is_zero() {
                return Err(AdapterError::Conflict {
                    message: format!("timed out waiting for {}", path.display()),
                });
            }
            thread::sleep(remaining.min(Duration::from_millis(10)));
        }
    }
}

pub(super) fn write_json(path: &Path, value: &impl serde::Serialize) -> Result<(), AdapterError> {
    let mut bytes =
        serde_json::to_vec_pretty(value).map_err(|error| AdapterError::io(path, error))?;
    bytes.push(b'\n');
    atomic_write(path, &bytes).map_err(|error| AdapterError::io(path, error))
}

fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    static NEXT_FILE: AtomicU64 = AtomicU64::new(0);

    let (mut file, temporary) = loop {
        let sequence = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
        let temporary =
            path.with_file_name(format!(".ks-state-{}-{sequence}.tmp", std::process::id()));
        match File::create_new(&temporary) {
            Ok(file) => break (file, temporary),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    };
    let result = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let result = result.and_then(|()| fs::rename(&temporary, path));
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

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
