//! Sandbox inputs used to build and audit generated plugins.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use crate::{
    agents::{AdapterError, Agent, PartId, build::SandboxRewrite},
    powers::PowerTable,
};

/// Whether the sandbox can start under the calling environment.
pub trait SandboxProbe {
    /// A negative result keeps generated commands in their original form.
    fn usable(&self) -> bool;
}

/// Allow platforms with a backend to generate wrappers before launch probing is implemented.
pub struct NotProbed;

impl SandboxProbe for NotProbed {
    fn usable(&self) -> bool {
        true
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum SandboxMode {
    #[default]
    None,
    Off,
    Enforced,
}

impl SandboxMode {
    pub(crate) fn select(off: bool, probe: &dyn SandboxProbe) -> Self {
        use super::capability::{Capability, Enforcement, Mode};
        let capability = Capability::detect();
        // An environment filter alone cannot reliably launch a sandboxed process.
        if Enforcement::for_capability(&capability).fs != Mode::Enforced {
            Self::None
        } else if off {
            Self::Off
        } else if probe.usable() {
            Self::Enforced
        } else {
            Self::None
        }
    }

    pub(crate) fn is_none(&self) -> bool {
        *self == Self::None
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Generation {
    pub mode: SandboxMode,
    pub launcher: Option<Launcher>,
    pub tables: BTreeMap<PartId, PowerTable>,
}

impl Generation {
    pub(crate) fn rewrite<'a>(
        &'a self,
        agent: Agent,
        codex_root: Option<&'a Path>,
    ) -> Option<SandboxRewrite<'a>> {
        let launcher = self.launcher.as_ref()?;
        Some(SandboxRewrite {
            launcher: &launcher.link,
            tables: &self.tables,
            agent,
            codex_root,
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Launcher {
    pub link: PathBuf,
    pub target: PathBuf,
    pub identity: String,
    long_name: bool,
}

impl Launcher {
    pub(crate) fn inspect(state: &Path, executable: &Path) -> Result<Self, AdapterError> {
        let canonical_target = executable
            .canonicalize()
            .map_err(|error| AdapterError::io(executable, error))?;
        let metadata = canonical_target
            .metadata()
            .map_err(|error| AdapterError::io(&canonical_target, error))?;
        if !metadata.is_file() {
            return Err(AdapterError::io(
                &canonical_target,
                "sandbox launcher must point to a regular file",
            ));
        }
        #[cfg(unix)]
        let identity = {
            use std::os::unix::fs::MetadataExt as _;
            format!(
                "{}:{}:{}",
                canonical_target.display(),
                metadata.dev(),
                metadata.ino()
            )
        };
        #[cfg(not(unix))]
        let identity = String::new();
        let link = state.join("bin/ks");
        let long_name = executable
            .file_name()
            .is_some_and(|name| name == "knacksack");
        let name = if long_name { "knacksack" } else { "ks" };
        let link_dir = link.parent().expect("launcher under bin");
        let target = stable_install_path(
            name,
            executable,
            &canonical_target,
            link_dir,
            std::env::var_os("PATH").as_deref(),
        );
        if !link.is_absolute()
            || link.to_str().is_none()
            || target.to_str().is_none()
            || canonical_target.to_str().is_none()
        {
            return Err(AdapterError::io(
                &link,
                "sandbox launcher paths must be absolute and UTF-8",
            ));
        }
        Ok(Self {
            link,
            target,
            identity,
            long_name,
        })
    }

    pub(crate) fn refresh(&self) -> Result<(), AdapterError> {
        #[cfg(unix)]
        {
            unix::refresh(self)
        }
        #[cfg(not(unix))]
        Ok(())
    }
}

fn stable_install_path(
    name: &str,
    executable: &Path,
    canonical: &Path,
    link_dir: &Path,
    path: Option<&std::ffi::OsStr>,
) -> PathBuf {
    let managed_dir = link_dir
        .canonicalize()
        .unwrap_or_else(|_| link_dir.to_owned());
    path.into_iter()
        .flat_map(std::env::split_paths)
        .map(|dir| dir.join(name))
        .chain(std::iter::once(executable.to_owned()))
        .filter(|path| path.is_absolute() && path.file_name().is_some_and(|file| file == name))
        .find(|path| {
            let parent = path.parent().and_then(|parent| parent.canonicalize().ok());
            parent.as_ref() != Some(&managed_dir)
                && trusted_install_path(path, canonical)
                && path
                    .canonicalize()
                    .is_ok_and(|candidate| candidate == canonical)
        })
        .unwrap_or_else(|| canonical.to_owned())
}

fn trusted_install_path(path: &Path, canonical: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::{fs, os::unix::fs::PermissionsExt as _};
        let trusted = |meta: std::io::Result<fs::Metadata>| {
            meta.is_ok_and(|meta| meta.permissions().mode() & 0o022 == 0)
        };
        trusted(fs::metadata(
            path.parent().expect("absolute executable path"),
        )) && trusted(fs::symlink_metadata(path))
            && trusted(fs::metadata(canonical))
    }
    #[cfg(not(unix))]
    {
        let _ = (path, canonical);
        true
    }
}

#[cfg(unix)]
pub(crate) fn launcher_recorded(state: &Path) -> Result<bool, AdapterError> {
    use crate::agents::{
        marker::{Owner, OwnerIdentity},
        state::{owner_path, scopes},
    };
    use std::{fs, io};
    for name in ["ks", "knacksack"] {
        let path = state.join("bin").join(name);
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_symlink() => return Ok(true),
            Ok(_) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) => {}
            Err(error) => return Err(AdapterError::io(&path, error)),
        }
    }
    for agent in [Agent::Claude, Agent::Codex] {
        for scope in scopes(state, agent)? {
            let path = owner_path(state, agent, &scope);
            if Owner::read(&path, &OwnerIdentity::new(agent, &scope))?.is_some_and(|owner| {
                owner
                    .packages
                    .iter()
                    .any(|package| package.launcher.is_some())
            }) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

#[cfg(unix)]
mod unix {
    use crate::agents::state::ScopeLock;
    use std::{
        fs, io,
        os::unix::fs::{DirBuilderExt, PermissionsExt, symlink},
        time::Duration,
    };

    use super::*;

    pub(super) fn refresh(launcher: &Launcher) -> Result<(), AdapterError> {
        let dir = launcher.link.parent().expect("launcher is inside bin");
        let state = dir.parent().expect("bin is inside state");
        fs::create_dir_all(state).map_err(|error| AdapterError::io(state, error))?;
        match fs::DirBuilder::new().mode(0o700).create(dir) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(AdapterError::io(dir, error)),
        }
        let metadata = fs::symlink_metadata(dir).map_err(|error| AdapterError::io(dir, error))?;
        if !metadata.is_dir() || metadata.permissions().mode() & 0o777 != 0o700 {
            return Err(AdapterError::SandboxLauncherDirectory {
                path: dir.to_owned(),
            });
        }
        let long = dir.join("knacksack");
        let long_present = exists_as_link(&long)?;
        let short_present = exists_as_link(&launcher.link)?;
        if short_present
            && fs::read_link(&launcher.link).ok().as_ref() == Some(&launcher.target)
            && ((!long_present && !launcher.long_name)
                || (long_present && fs::read_link(&long).ok().as_ref() == Some(&launcher.target)))
        {
            return Ok(());
        }
        let _guard = ScopeLock::acquire(dir, Duration::from_secs(10))?;
        let long_present = exists_as_link(&long)?;
        exists_as_link(&launcher.link)?;
        let stage = tempfile::tempdir_in(dir).map_err(|error| AdapterError::io(dir, error))?;
        replace(stage.path(), &launcher.link, &launcher.target)?;
        if launcher.long_name || long_present {
            replace(stage.path(), &long, &launcher.target)?;
        }
        Ok(())
    }

    fn exists_as_link(path: &Path) -> Result<bool, AdapterError> {
        match fs::symlink_metadata(path) {
            Ok(metadata) if metadata.is_symlink() => Ok(true),
            Ok(_) => Err(AdapterError::io(
                path,
                "refusing to replace a non-symlink sandbox launcher",
            )),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(AdapterError::io(path, error)),
        }
    }

    fn replace(stage: &Path, link: &Path, target: &Path) -> Result<(), AdapterError> {
        let temporary = stage.join("launcher");
        symlink(target, &temporary)
            .and_then(|()| fs::rename(&temporary, link))
            .map_err(|error| AdapterError::io(link, error))
    }
}

#[cfg(all(unix, test))]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
    };

    #[test]
    fn stable_install_path_rejects_group_and_world_writable_candidates() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let actual = root.join("versioned/ks");
        let candidate = root.join("path/ks");
        fs::create_dir_all(actual.parent().unwrap()).unwrap();
        fs::create_dir_all(candidate.parent().unwrap()).unwrap();
        crate::exec_support::write_executable(&actual, "#!/bin/sh\nexit 0\n");
        symlink(&actual, &candidate).unwrap();
        let search = std::env::join_paths([candidate.parent().unwrap()]).unwrap();
        for mode in [0o775, 0o757] {
            fs::set_permissions(
                candidate.parent().unwrap(),
                fs::Permissions::from_mode(mode),
            )
            .unwrap();
            assert_eq!(
                stable_install_path("ks", &actual, &actual, &root.join("managed"), Some(&search)),
                actual
            );
        }
        fs::set_permissions(
            candidate.parent().unwrap(),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        fs::set_permissions(&actual, fs::Permissions::from_mode(0o775)).unwrap();
        assert_eq!(
            stable_install_path("ks", &actual, &actual, &root.join("managed"), Some(&search)),
            actual
        );
    }

    #[test]
    fn stable_install_path_skips_unrelated_binaries_and_the_managed_link() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let actual = root.join("versioned/ks");
        let unrelated = root.join("unrelated/ks");
        let stable = root.join("stable/ks");
        let managed = root.join("state/bin/ks");
        for path in [&actual, &unrelated, &stable, &managed] {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
        }
        crate::exec_support::write_executable(&actual, "#!/bin/sh\nexit 0\n");
        crate::exec_support::write_executable(&unrelated, "#!/bin/sh\nexit 0\n");
        symlink(&actual, &stable).unwrap();
        symlink(&actual, &managed).unwrap();
        let search = std::env::join_paths(
            [&unrelated, &managed, &stable].map(|file| file.parent().unwrap()),
        )
        .unwrap();
        assert_eq!(
            stable_install_path(
                "ks",
                &actual,
                &actual,
                managed.parent().unwrap(),
                Some(&search)
            ),
            // Linux symlinks have mode 0777, so they fall back to the
            // canonical executable under the launcher permission check.
            if cfg!(target_os = "linux") {
                actual.clone()
            } else {
                stable
            }
        );
        assert_eq!(
            stable_install_path("ks", &actual, &actual, managed.parent().unwrap(), None),
            actual
        );
    }
}
