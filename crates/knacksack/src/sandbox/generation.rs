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
        use super::capability::{Capability, Enforcement, Mode, Os};
        if off {
            return Self::Off;
        }
        let capability = Capability {
            os: Os::current(),
            landlock_abi: None,
            sandbox_exec: cfg!(target_os = "macos") && Path::new("/usr/bin/sandbox-exec").is_file(),
        };
        // An environment filter alone cannot reliably launch a sandboxed process.
        if Enforcement::for_capability(&capability).fs == Mode::Enforced && probe.usable() {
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
        let target = executable
            .canonicalize()
            .map_err(|error| AdapterError::io(executable, error))?;
        let metadata = target
            .metadata()
            .map_err(|error| AdapterError::io(&target, error))?;
        if !metadata.is_file() {
            return Err(AdapterError::io(
                &target,
                "sandbox launcher must point to a regular file",
            ));
        }
        #[cfg(unix)]
        let identity = {
            use std::os::unix::fs::MetadataExt as _;
            format!("{}:{}", metadata.dev(), metadata.ino())
        };
        #[cfg(not(unix))]
        let identity = String::new();
        let link = state.join("bin/ks");
        if !link.is_absolute() || link.to_str().is_none() || target.to_str().is_none() {
            return Err(AdapterError::io(
                &link,
                "sandbox launcher paths must be absolute and UTF-8",
            ));
        }
        let long_name = executable
            .file_name()
            .is_some_and(|name| name == "knacksack");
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
            return Err(AdapterError::io(
                dir,
                "sandbox launcher directory must be a real directory with mode 0700",
            ));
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
