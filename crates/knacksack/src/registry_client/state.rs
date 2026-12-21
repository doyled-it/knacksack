use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, Write},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize, Serializer};
use sha2::{Digest, Sha256};

use crate::{
    ExitCode,
    agents::state::{StateEnv, state_dir},
    fs_lock::FileLock,
    output::diagnostic::Diagnostic,
    registry::Timestamp,
};

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub keys_serial: Option<u64>,
    pub meta_serial: Option<u64>,
    #[serde(serialize_with = "serialize_timestamp")]
    pub generated_at_high_water: Option<Timestamp>,
    pub pins: BTreeMap<String, IdentityPin>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct IdentityPin {
    pub owner_id: u64,
    pub repo_id: u64,
}

impl State {
    pub fn floor_now(&self, local: Timestamp) -> Timestamp {
        self.generated_at_high_water
            .map_or(local, |high_water| local.max(high_water))
    }
}

/// The folder that holds every registry's state, or an error that names the
/// registry client's own need for it rather than agent settings.
pub fn state_root(env: &StateEnv) -> Result<PathBuf, Diagnostic> {
    state_dir(env).map_err(|error| {
        Diagnostic::new(
            "cannot access the knacksack state folder",
            ExitCode::Failure,
        )
        .cause(error.to_string())
        .help("set KNACKSACK_STATE_DIR to an absolute path")
    })
}

fn registry_folder(url: &str, root: &Path) -> PathBuf {
    let digest = format!("{:x}", Sha256::digest(url));
    root.join("registry").join(&digest[..16])
}

/// Serial floors and identity pins. The state folder survives a cache clean.
pub fn state_folder(url: &str, state_root: &Path) -> PathBuf {
    registry_folder(url, state_root)
}

/// Conditional-request bodies, which are only transfer hints.
pub fn cache_folder(url: &str, cache_root: &Path) -> PathBuf {
    registry_folder(url, cache_root)
}

pub struct LockedState {
    pub state: State,
    directory: PathBuf,
    _lock: FileLock,
}

impl LockedState {
    pub fn open(directory: &Path, deadline: Instant) -> io::Result<Self> {
        create_private_dir(directory)?;
        let lock_path = directory.join(".state.lock");
        require_regular_or_missing(&lock_path)?;
        let mut options = OpenOptions::new();
        options.create(true).truncate(false).read(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let lock = options.open(lock_path)?;
        let lock = loop {
            match lock.try_lock() {
                Ok(()) => break FileLock::from_locked(lock),
                Err(TryLockError::WouldBlock) => {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "timed out waiting for the registry state lock",
                        ));
                    }
                    thread::sleep(remaining.min(Duration::from_millis(20)));
                }
                Err(TryLockError::Error(error)) => return Err(error),
            }
        };
        let path = directory.join("state.json");
        require_regular_or_missing(&path)?;
        let state = match File::open(&path) {
            Ok(file) => serde_json::from_reader(file)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => State::default(),
            Err(error) => return Err(error),
        };
        Ok(Self {
            state,
            directory: directory.to_owned(),
            _lock: lock,
        })
    }

    pub fn save(&self) -> io::Result<()> {
        write_atomic(
            &self.directory.join("state.json"),
            &serde_json::to_vec(&self.state)?,
        )
    }
}

/// Seed scratch state from the live, atomically published state file without taking its lock.
pub(super) fn copy_for_preview(live: &Path, scratch: &Path) -> io::Result<()> {
    match check_private_dir(live) {
        Ok(()) => (),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    }
    let source = live.join("state.json");
    require_regular_or_missing(&source)?;
    let bytes = match fs::read(&source) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    create_private_dir(scratch)?;
    write_atomic(&scratch.join("state.json"), &bytes)
}

fn serialize_timestamp<S: Serializer>(
    timestamp: &Option<Timestamp>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    timestamp
        .map(|value| value.to_string())
        .serialize(serializer)
}

fn require_regular_or_missing(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if !metadata.is_file() => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "expected a regular registry state file",
        )),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

pub(super) fn create_private_dir(directory: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(directory)?;
    check_private_dir(directory)
}

fn check_private_dir(directory: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(directory)?;
    if !metadata.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "expected a registry state directory",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o777 != 0o700 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "registry state directory must have mode 0700",
            ));
        }
    }
    Ok(())
}

pub(super) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let builder = tempfile::Builder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::PermissionsExt;
        let mut builder = builder;
        builder.permissions(fs::Permissions::from_mode(0o600));
        builder
    };
    let mut file = builder.tempfile_in(parent)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    #[cfg(unix)]
    File::open(parent)?.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scratch_copy_reads_registry_floors_without_locking_or_changing_live_state() {
        let temp = tempfile::tempdir().unwrap();
        let live = temp.path().join("live");
        let scratch = temp.path().join("scratch");
        copy_for_preview(&live, &scratch).unwrap();
        assert!(!live.exists());
        assert!(!scratch.exists());
        create_private_dir(&live).unwrap();
        let original = State {
            keys_serial: Some(7),
            meta_serial: Some(12),
            ..State::default()
        };
        let bytes = serde_json::to_vec(&original).unwrap();
        fs::write(live.join("state.json"), &bytes).unwrap();
        copy_for_preview(&live, &scratch).unwrap();
        let mut preview = LockedState::open(&scratch, Instant::now()).unwrap();
        assert_eq!(preview.state.keys_serial, Some(7));
        assert_eq!(preview.state.meta_serial, Some(12));
        preview.state.meta_serial = Some(13);
        preview.save().unwrap();
        assert_eq!(fs::read(live.join("state.json")).unwrap(), bytes);
        assert!(!live.join(".state.lock").exists());
    }

    #[test]
    fn a_missing_state_folder_is_reported_as_the_knacksack_state_folder() {
        let error = state_root(&StateEnv {
            is_windows: true,
            ..StateEnv::default()
        })
        .unwrap_err();
        assert_eq!(error.headline, "cannot access the knacksack state folder");
        assert!(
            error.causes[0].contains("LOCALAPPDATA"),
            "{:?}",
            error.causes
        );
        assert!(error.help[0].contains("KNACKSACK_STATE_DIR"));
        let dir = tempfile::tempdir().unwrap();
        let root = state_root(&StateEnv {
            knacksack_state_dir: Some(dir.path().into()),
            ..StateEnv::default()
        })
        .unwrap();
        assert_eq!(root, dir.path());
    }
}
