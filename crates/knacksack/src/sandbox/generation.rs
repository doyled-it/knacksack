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
    pub(crate) fn staged(launcher: &Launcher, env: &AgentEnv) -> Self {
        #[cfg(unix)]
        {
            use std::{
                fs, io,
                os::unix::fs::{DirBuilderExt, PermissionsExt, symlink},
                time::Duration,
            };
            let stage = || -> io::Result<_> {
                fs::create_dir_all(&env.state_dir)?;
                let sandbox = env.state_dir.join("sandbox");
                match fs::DirBuilder::new().mode(0o700).create(&sandbox) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(error) => return Err(error),
                }
                let meta = sandbox.symlink_metadata()?;
                if !meta.is_dir() || meta.permissions().mode() & 0o777 != 0o700 {
                    return Err(io::Error::other(
                        "the sandbox state directory must be private",
                    ));
                }
                let scratch = tempfile::Builder::new()
                    .prefix("probe-")
                    .tempdir_in(sandbox)?;
                let link = scratch.path().join("ks");
                symlink(&launcher.target, &link)?;
                Ok((scratch, link))
            };
            match stage() {
                Ok((scratch, link)) => {
                    let mut isolated = env.clone();
                    isolated.state_dir = scratch.path().join("state");
                    Self::run(&link, &isolated, Duration::from_secs(5))
                }
                Err(error) => Self(Some(format!(
                    "the launch probe could not prepare scratch state: {error}"
                ))),
            }
        }
        #[cfg(not(unix))]
        {
            let _ = (launcher, env);
            Self(Some(
                "the launch probe is unavailable on this system".into(),
            ))
        }
    }

    #[cfg(unix)]
    fn run(launcher: &Path, env: &AgentEnv, timeout: std::time::Duration) -> Self {
        use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};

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
        spec.timeout = timeout;
        let reason = match env.runner.run(&spec) {
            Ok(output) if output.status == 0 => None,
            Ok(output) => {
                let mut reason = if output.status < 0 {
                    "the launch probe was terminated by a signal".into()
                } else {
                    format!("the launch probe exited with code {}", output.status)
                };
                let detail: String = output
                    .stderr
                    .lines()
                    .map(crate::output::sanitize::text)
                    .find(|line| !line.trim().is_empty())
                    .map(|line| line.trim().chars().take(240).collect())
                    .unwrap_or_default();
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

pub(crate) fn same_install(left: &Path, right: &Path) -> bool {
    fn canonical_binary(path: &Path) -> Option<PathBuf> {
        let path = path.canonicalize().ok()?;
        path.is_file().then_some(path)
    }
    let (Some(left), Some(right)) = (canonical_binary(left), canonical_binary(right)) else {
        return false;
    };
    let launcher_name = |path: &Path| {
        path.file_name()
            .is_some_and(|name| name == "ks" || name == "knacksack")
    };
    left == right
        || (left.parent() == right.parent() && launcher_name(&left) && launcher_name(&right))
}

impl Launcher {
    pub(crate) fn inspect(state: &Path, executable: &Path) -> Result<Self, AdapterError> {
        let canonical_target = executable
            .canonicalize()
            .map_err(|error| AdapterError::io(executable, error))?;
        let link = state.join("bin/ks");
        let long_name = executable
            .file_name()
            .is_some_and(|name| name == "knacksack");
        let name = if long_name { "knacksack" } else { "ks" };
        let link_dir = link.parent().expect("launcher under bin");
        let preferred = stable_install_path(
            name,
            executable,
            &canonical_target,
            link_dir,
            std::env::var_os("PATH").as_deref(),
        );
        let target = std::fs::read_link(&link)
            .ok()
            .map(|target| link_dir.join(target))
            .filter(|target| same_install(target, &canonical_target))
            .unwrap_or(preferred);
        let canonical_target = target
            .canonicalize()
            .map_err(|error| AdapterError::io(&target, error))?;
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
            unix::refresh(self, false)
        }
        #[cfg(not(unix))]
        Ok(())
    }

    pub(crate) fn repair_missing(&self) -> Result<(), AdapterError> {
        #[cfg(unix)]
        {
            unix::refresh(self, true)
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

    pub(super) fn refresh(launcher: &Launcher, repair_only: bool) -> Result<(), AdapterError> {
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
        let needs_update = |link: &Path, optional: bool| -> Result<bool, AdapterError> {
            if repair_only {
                return Ok(match fs::symlink_metadata(link) {
                    Ok(meta) => {
                        meta.is_symlink()
                            && link
                                .canonicalize()
                                .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
                    }
                    Err(error) => error.kind() == io::ErrorKind::NotFound,
                });
            }
            let present = exists_as_link(link)?;
            Ok((present || !optional) && !same_install(link, &launcher.target))
        };
        if !needs_update(&launcher.link, false)?
            && (repair_only || !needs_update(&long, !launcher.long_name)?)
        {
            return Ok(());
        }
        let _guard = ScopeLock::acquire(dir, Duration::from_secs(10))?;
        let stage = tempfile::tempdir_in(dir).map_err(|error| AdapterError::io(dir, error))?;
        if needs_update(&launcher.link, false)? {
            replace(stage.path(), &launcher.link, &launcher.target)?;
        }
        if !repair_only && needs_update(&long, !launcher.long_name)? {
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
                stderr: "\n  \n sandbox_apply: Operation not permitted\u{202e}\nignored".into(),
            })
        }));
        let env = crate::agents::AgentEnv::new(home.clone(), state.clone(), runner.clone());
        let probe = LaunchProbe::run(&state.join("bin/ks"), &env, Duration::from_secs(5));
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

    #[test]
    fn real_runner_bounds_probe_output_and_reaps_timeouts() {
        use crate::{agents::env::RealRunner, exec_support::write_executable};
        use rustix::process::{Pid, test_kill_process};
        use std::{sync::Arc, time::Duration};

        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path();
        let env = AgentEnv::new(root.to_owned(), root.join("state"), Arc::new(RealRunner));
        let program = root.join("probe");
        let run = |script, seconds| {
            write_executable(&program, script);
            LaunchProbe::run(&program, &env, Duration::from_secs(seconds))
                .failure()
                .unwrap()
        };
        assert_eq!(
            run("#!/missing/probe-interpreter\n", 5),
            "the launch probe could not run: executable not found"
        );
        assert_eq!(
            run("#!/bin/sh\nkill -TERM \"$$\"\n", 5),
            "the launch probe was terminated by a signal"
        );
        assert_eq!(
            run("#!/bin/sh\nexec /usr/bin/yes probe >&2\n", 60),
            "the launch probe could not run: command exceeded the 1 MiB output limit"
        );
        assert_eq!(
            run(
                "#!/bin/sh\nprintf '%s' \"$$\" > \"$HOME/pid\"\nexec /bin/sleep 30\n",
                1
            ),
            "the launch probe could not run: command timed out after 1 seconds"
        );
        let pid = fs::read_to_string(root.join("pid"))
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(
            test_kill_process(Pid::from_raw(pid).unwrap()),
            Err(rustix::io::Errno::SRCH)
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
