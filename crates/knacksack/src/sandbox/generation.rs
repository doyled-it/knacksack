//! Sandbox inputs used to build and audit generated plugins.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use crate::{
    agents::{AdapterError, Agent, AgentEnv, PartId, build::SandboxRewrite},
    powers::PowerTable,
};

/// Whether the sandbox can start under the calling environment.
pub trait SandboxProbe {
    /// A negative result keeps generated commands in their original form.
    fn usable(&self) -> bool;

    /// A plain description of the failure for the sync warning.
    fn failure(&self) -> Option<String> {
        (!self.usable()).then(|| "the launch probe failed".into())
    }
}

/// Select the candidate backend without starting a process.
pub struct NotProbed;

impl SandboxProbe for NotProbed {
    fn usable(&self) -> bool {
        true
    }
}

pub(crate) struct LaunchProbe(Option<String>);

impl LaunchProbe {
    pub(crate) fn run(launcher: &Path, env: &AgentEnv) -> Self {
        use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
        use std::time::Duration;

        let programs = if cfg!(target_os = "macos") {
            &["/usr/bin/true"][..]
        } else {
            &["/usr/bin/true", "/bin/true"][..]
        };
        let Some(program) = programs.iter().find(|path| Path::new(path).is_file()) else {
            return Self(Some(
                "the launch probe could not find the system true command".into(),
            ));
        };
        let powers = URL_SAFE_NO_PAD
            .encode(serde_json::to_vec(&PowerTable::default()).expect("powers serialize"));
        let mut spec = env.spec(
            launcher.to_string_lossy(),
            vec![
                "exec".into(),
                "--powers".into(),
                powers,
                "--part".into(),
                "probe".into(),
                "--".into(),
                (*program).into(),
            ],
        );
        spec.env.push((
            "KNACKSACK_STATE_DIR".into(),
            env.state_dir.to_string_lossy().into_owned(),
        ));
        spec.timeout = Duration::from_secs(5);
        let reason = match env.runner.run(&spec) {
            Ok(output) if output.status == 0 => None,
            Ok(output) => {
                let mut reason = if output.status < 0 {
                    "the launch probe was terminated by a signal".into()
                } else {
                    format!("the launch probe exited with code {}", output.status)
                };
                let detail =
                    crate::output::sanitize::text(output.stderr.lines().next().unwrap_or_default());
                let detail: String = detail.trim().chars().take(240).collect();
                if !detail.is_empty() {
                    reason.push_str(": ");
                    reason.push_str(&detail);
                }
                Some(reason)
            }
            Err(error) => Some(format!("the launch probe could not run: {error}")),
        };
        Self(reason)
    }
}

impl SandboxProbe for LaunchProbe {
    fn usable(&self) -> bool {
        self.0.is_none()
    }

    fn failure(&self) -> Option<String> {
        self.0.clone()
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
    pub retained_fingerprint: Option<String>,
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
                && path
                    .canonicalize()
                    .is_ok_and(|candidate| candidate == canonical)
        })
        .unwrap_or_else(|| canonical.to_owned())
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
    use std::{fs, os::unix::fs::symlink};

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn launch_probe_reports_a_sanitized_first_line_and_uses_the_agent_environment() {
        use crate::agents::env::{CommandOutput, FakeRunner};
        use std::{sync::Arc, time::Duration};

        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let state = root.path().join("state");
        let runner = Arc::new(FakeRunner::with_handler(|spec| {
            assert_eq!(spec.timeout, Duration::from_secs(5));
            assert_eq!(&spec.args[..2], ["exec", "--powers"]);
            assert_eq!(&spec.args[3..6], ["--part", "probe", "--"]);
            let value = &spec.args[2];
            use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
            let table: PowerTable =
                serde_json::from_slice(&URL_SAFE_NO_PAD.decode(value).unwrap()).unwrap();
            assert_eq!(table, PowerTable::default());
            Ok(CommandOutput {
                status: 71,
                stdout: String::new(),
                stderr: "sandbox_apply: Operation not permitted\u{202e}\nignored".into(),
            })
        }));
        let env = crate::agents::AgentEnv::new(home.clone(), state.clone(), runner.clone());
        let probe = LaunchProbe::run(&state.join("bin/ks"), &env);
        assert!(!probe.usable());
        assert_eq!(
            probe.failure().as_deref(),
            Some("the launch probe exited with code 71: sandbox_apply: Operation not permitted")
        );
        let calls = runner.calls();
        assert!(
            calls[0]
                .env
                .contains(&("HOME".into(), home.display().to_string()))
        );
        assert!(
            calls[0]
                .env
                .contains(&("KNACKSACK_STATE_DIR".into(), state.display().to_string()))
        );
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn launch_probe_contract() {
        use crate::agents::env::RealRunner;
        use std::sync::Arc;
        let required = std::env::var("KS_REQUIRE_SANDBOX").as_deref() == Ok("1");
        let this = std::env::current_exe().unwrap();
        let Some(executable) = this
            .ancestors()
            .skip(1)
            .map(|directory| directory.join("ks"))
            .find(|binary| binary.is_file())
        else {
            assert!(!required, "the compiled ks binary is required");
            eprintln!("Skipping sandbox launch probe contract because ks has not been built");
            return;
        };
        let root = tempfile::tempdir_in("/tmp").unwrap();
        let root = root.path().canonicalize().unwrap();
        let mut env = AgentEnv::new(root.join("home"), root.join("state"), Arc::new(RealRunner));
        env.path = Some("/usr/bin:/bin".into());
        fs::create_dir(&env.home).unwrap();
        let launcher = Launcher::inspect(&env.state_dir, &executable);
        let probe = launcher
            .and_then(|launcher| launcher.refresh().map(|()| launcher))
            .map(|launcher| LaunchProbe::run(&launcher.link, &env));
        let available = probe.as_ref().is_ok_and(SandboxProbe::usable);
        if !available {
            let reason =
                probe.map_or_else(|error| error.to_string(), |probe| probe.failure().unwrap());
            assert!(!required, "{reason}");
            eprintln!("Skipping sandbox launch probe contract: {reason}");
        }

        #[cfg(target_os = "macos")]
        if available {
            use crate::agents::env::{CommandOutput, CommandRunner, CommandSpec, RunError};

            struct InsideSeatbelt;
            impl CommandRunner for InsideSeatbelt {
                fn run(&self, spec: &CommandSpec) -> Result<CommandOutput, RunError> {
                    let mut outer = spec.clone();
                    outer.program = "/usr/bin/sandbox-exec".into();
                    outer.args = [
                        "-p".into(),
                        "(version 1) (allow default)".into(),
                        spec.program.clone(),
                    ]
                    .into_iter()
                    .chain(spec.args.iter().cloned())
                    .collect();
                    RealRunner.run(&outer)
                }
            }
            env.runner = Arc::new(InsideSeatbelt);
            let failure = LaunchProbe::run(&env.state_dir.join("bin/ks"), &env)
                .failure()
                .expect("an already sandboxed process must report that it cannot start Seatbelt");
            assert!(
                failure.contains("exit") && failure.contains("71"),
                "{failure}"
            );
        }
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
            stable
        );
        assert_eq!(
            stable_install_path("ks", &actual, &actual, managed.parent().unwrap(), None),
            actual
        );
    }
}
