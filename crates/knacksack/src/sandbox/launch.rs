use std::{ffi::OsString, path::PathBuf};

use base64::{
    Engine,
    engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD},
};

use crate::powers::PowerTable;

use super::command::decode_command;

pub(crate) struct Outcome {
    pub(crate) code: i32,
    pub(crate) supervision_error: Option<String>,
}

/// Run the part in place or supervise it when it uses the network. Only failures
/// before starting the launcher can use the blocking exit status. The OS
/// launcher reports later failures itself, for example
/// exit 71 if the calling agent is sandboxed.
///
/// Per-part temporary directories persist. Seatbelt may deny fstat on inherited
/// stdout redirected to a regular file outside the grants. Inherited descriptors
/// are passed through, so callers must close any descriptors the part cannot use.
pub(crate) fn start(
    powers: &str,
    part: &str,
    command: Option<&str>,
    expand_agent_tokens: bool,
    argv: Vec<OsString>,
    plugin_dir: Option<PathBuf>,
) -> Result<Outcome, String> {
    let bytes = URL_SAFE_NO_PAD
        .decode(powers)
        .or_else(|_| URL_SAFE.decode(powers))
        .map_err(|_| "invalid powers encoding")?;
    let table: PowerTable = serde_json::from_slice(&bytes).map_err(|_| "invalid powers JSON")?;
    table.check_shape()?;
    let shell = command.map(decode_command).transpose()?.map(|shell| {
        if expand_agent_tokens {
            super::command::expand_agent_tokens(&shell)
        } else {
            shell
        }
    });
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        unix::start(&table, part, shell, argv, plugin_dir)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (part, shell, argv, plugin_dir);
        Err("no sandbox backend on this system yet".into())
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod unix {
    use std::{
        env,
        ffi::{OsStr, OsString},
        fs::{self, DirBuilder, File},
        io::{self, BufRead, BufReader, Read},
        os::unix::{
            fs::{DirBuilderExt, PermissionsExt},
            process::CommandExt,
        },
        path::{Component, Path, PathBuf},
        process::Command,
    };
    #[cfg(target_os = "macos")]
    use std::{
        os::unix::process::ExitStatusExt,
        process::{Child, Stdio},
        sync::{Condvar, Mutex},
        thread,
        time::Duration,
    };

    use super::Outcome;

    use sha2::{Digest, Sha256};
    #[cfg(target_os = "macos")]
    use signal_hook::{
        consts::{SIGCHLD, SIGHUP, SIGINT, SIGTERM},
        iterator::Signals,
    };

    use crate::{
        agents::state::{StateEnv, state_dir},
        powers::PowerTable,
    };

    #[cfg(target_os = "linux")]
    use super::super::landlock;
    use super::super::{
        capability::Capability,
        command::{first_program, shebang_chain},
        env::{filter_env, tmpdir_override},
        policy::{Context, Policy, PolicyError, Resolver, can_infer_shebang, write_paths},
    };
    #[cfg(target_os = "macos")]
    use super::super::{
        env::{REMOVE_WITH_PROXY, proxy_env},
        hosts::Allowlist,
        proxy::{Proxy, Upstreams},
        seatbelt::{SANDBOX_EXEC, profile, sandbox_exec_args},
    };

    pub(super) fn start(
        table: &PowerTable,
        part: &str,
        shell: Option<String>,
        mut argv: Vec<OsString>,
        plugin_dir: Option<PathBuf>,
    ) -> Result<Outcome, String> {
        #[cfg(target_os = "linux")]
        let parent = rustix::process::getppid();
        let capability = Capability::detect();
        #[cfg(target_os = "linux")]
        let abi = capability
            .landlock_abi
            .ok_or("Linux Landlock is unavailable")?;
        #[cfg(target_os = "macos")]
        if !capability.sandbox_exec {
            return Err("macOS sandbox launcher is unavailable".into());
        }
        let state_env = StateEnv::from_process();
        let state =
            state_dir(&state_env).map_err(|_| "cannot locate the launcher state directory")?;
        let home = state_env.home.ok_or("HOME is unavailable")?;
        if !home.is_absolute() {
            return Err("HOME must be absolute".into());
        }
        let cwd = env::current_dir()
            .map_err(|error| format!("cannot get the working directory: {error}"))?;
        // Without a plugin root, an explicit --plugin-dir opts into a tree grant.
        // The working directory alone does not identify the installed plugin.
        let plugin_dir = plugin_dir
            .or_else(|| {
                ["CLAUDE_PLUGIN_ROOT", "PLUGIN_ROOT"]
                    .into_iter()
                    .filter_map(env::var_os)
                    .find(|value| !value.is_empty())
                    .map(PathBuf::from)
            })
            .map(|path| {
                if !path.is_absolute() || path.components().any(|part| part == Component::ParentDir)
                {
                    return Err(
                        "the plugin directory must be an absolute path without parent components",
                    );
                }
                path.canonicalize()
                    .ok()
                    .filter(|path| path.is_dir())
                    .ok_or("cannot resolve the plugin directory")
            })
            .transpose()?;
        let mut child_env = filter_env(env::vars_os(), &table.env);
        let path = child_env
            .iter()
            .find(|(name, _)| name == "PATH")
            .map(|(_, value)| value.clone());
        let developer_dir = child_env
            .iter()
            .position(|(name, _)| name == "DEVELOPER_DIR")
            .map(|index| PathBuf::from(child_env.remove(index).1));
        let state_tmp = part_tmp(&state, part, plugin_dir.as_deref())?;
        child_env.push(tmpdir_override(&state_tmp));
        let context = Context {
            home,
            cwd,
            plugin_dir,
            state_tmp,
            path,
            developer_dir,
        };
        let resolver = Filesystem { cwd: &context.cwd };
        let write = write_paths(table, &context, &resolver).map_err(policy_error)?;
        let read_shebang = |path: &Path| {
            let canonical = path.canonicalize()?;
            if can_infer_shebang(
                &canonical,
                context.plugin_dir.as_deref(),
                &context.cwd,
                &write,
                &resolver,
            ) {
                read_first_line(&canonical)
            } else {
                Ok(Vec::new())
            }
        };
        let locate = |program: &str| resolver.locate(program, context.path.as_deref());
        let mut extra_exec = Vec::new();
        let program = if let Some(shell) = shell {
            let lookup = |name: &str| {
                child_env
                    .iter()
                    .find(|(key, _)| key == name)
                    .and_then(|(_, value)| value.to_str())
                    .map(str::to_owned)
            };
            if let Some(original) = first_program(&shell, &lookup).and_then(|name| locate(&name)) {
                extra_exec.extend(shebang_chain(&original, &read_shebang, &locate)?);
                extra_exec.push(original);
            }
            argv = vec!["/bin/sh".into(), "-c".into(), shell.into()];
            "/bin/sh".to_owned()
        } else {
            argv[0].to_str().ok_or("program is not UTF-8")?.to_owned()
        };
        let original = locate(&program).ok_or("the part executable was not found")?;
        extra_exec.extend(shebang_chain(&original, &read_shebang, &locate)?);
        argv[0] = original.into_os_string();
        let policy = Policy::resolve(table, &program, &context, &resolver, extra_exec)
            .map_err(policy_error)?;
        #[cfg(target_os = "macos")]
        {
            let mut command = Command::new(SANDBOX_EXEC);
            command.env_clear().envs(child_env).envs(
                policy
                    .developer_dir
                    .as_ref()
                    .map(|dir| ("DEVELOPER_DIR", dir)),
            );
            if table.net.is_empty() {
                let error = command
                    .args(sandbox_exec_args(&profile(&policy, None), &argv))
                    .exec();
                return Err(format!("cannot run the macOS sandbox launcher: {error}"));
            }

            let upstream = Upstreams::from_vars(|name| {
                env::var_os(name).map(|value| value.to_string_lossy().into_owned())
            });
            let allowlist = Allowlist::new(&table.net)?;
            let proxy = Proxy::start(allowlist, part, &state.join("sandbox"), upstream)
                .map_err(|error| format!("cannot start the network proxy: {error}"))?;
            for name in REMOVE_WITH_PROXY {
                command.env_remove(name);
            }
            command
                .args(sandbox_exec_args(
                    &profile(&policy, Some(proxy.port())),
                    &argv,
                ))
                .envs(proxy_env(proxy.port(), proxy.token()));
            supervise(&mut command)
        }
        #[cfg(target_os = "linux")]
        {
            let mut command = Command::new(&argv[0]);
            command.args(&argv[1..]).env_clear().envs(child_env);
            let cannot_start = |error| {
                format!(
                    "cannot start {} under Landlock: {error}",
                    program.escape_debug()
                )
            };
            let original = Path::new(&argv[0]).canonicalize().ok();
            let interpreter =
                landlock::apply(&policy, abi, parent, original.as_deref()).map_err(cannot_start)?;
            let error = command.exec();
            let detail = match interpreter {
                Some(path) => format!("{error} (ELF interpreter {path:?})"),
                None => error.to_string(),
            };
            Err(cannot_start(detail))
        }
    }

    #[cfg(target_os = "macos")]
    #[derive(Default)]
    struct ChildState {
        process: Option<Child>,
        signal_error: Option<String>,
    }

    #[cfg(target_os = "macos")]
    fn supervise(command: &mut Command) -> Result<Outcome, String> {
        let mut signals = Signals::new([SIGTERM, SIGINT, SIGHUP, SIGCHLD])
            .map_err(|error| format!("cannot register sandbox signal handlers: {error}"))?;
        let handle = signals.handle();
        let child = Mutex::new(ChildState::default());
        let child_changed = Condvar::new();

        thread::scope(|scope| {
            let mut starting = child.lock().unwrap();
            thread::Builder::new()
                .spawn_scoped(scope, || {
                    for signal in signals.forever() {
                        // The lock prevents the waiter from reaping the child
                        // and releasing its PID while a signal is being sent.
                        let mut slot = child.lock().unwrap();
                        if signal == SIGCHLD {
                            child_changed.notify_one();
                        } else if let Some(child) = slot.process.as_ref() {
                            let status = Command::new("/bin/kill")
                                .args([format!("-{signal}"), child.id().to_string()])
                                .env_clear()
                                .stdin(Stdio::null())
                                .stdout(Stdio::null())
                                .stderr(Stdio::null())
                                .status();
                            let failure = match status {
                                Ok(status) if status.success() => continue,
                                Ok(status) => status.to_string(),
                                Err(error) => error.to_string(),
                            };
                            slot.signal_error.get_or_insert_with(|| {
                                format!("cannot forward signal {signal}: {failure}")
                            });
                            child_changed.notify_one();
                        }
                    }
                })
                .map_err(|error| format!("cannot start the sandbox signal thread: {error}"))?;

            let result = match command.spawn() {
                Ok(process) => {
                    starting.process = Some(process);
                    drop(starting);
                    Ok(wait_for_child(&child, &child_changed))
                }
                Err(error) => {
                    drop(starting);
                    Err(format!("cannot run the macOS sandbox launcher: {error}"))
                }
            };
            handle.close();
            result
        })
    }

    #[cfg(target_os = "macos")]
    fn wait_for_child(child: &Mutex<ChildState>, changed: &Condvar) -> Outcome {
        let mut slot = child.lock().unwrap();
        let error = loop {
            if let Some(error) = slot.signal_error.take() {
                break error;
            }
            match slot.process.as_mut().unwrap().try_wait() {
                Ok(None) => {
                    // Recheck occasionally if the caller blocked SIGCHLD.
                    (slot, _) = changed.wait_timeout(slot, Duration::from_secs(1)).unwrap();
                }
                Ok(Some(status)) => {
                    slot.process = None;
                    return Outcome {
                        code: status
                            .code()
                            .unwrap_or_else(|| 128 + status.signal().unwrap_or_default()),
                        supervision_error: None,
                    };
                }
                Err(error) => break format!("cannot wait for the macOS sandbox launcher: {error}"),
            }
        };
        // Clean up a still-running child after a supervision failure.
        let mut process = slot.process.take().unwrap();
        let _ = process.kill();
        let _ = process.wait();
        Outcome {
            code: 126,
            supervision_error: Some(error),
        }
    }

    fn policy_error(error: PolicyError) -> String {
        match error {
            PolicyError::InvalidPath(_) => "the sandbox policy contains an invalid path".into(),
            PolicyError::InvalidCommand(_) => {
                "the sandbox policy contains an invalid executable".into()
            }
            PolicyError::MissingExecutable(name) if Path::new(&name).is_absolute() => {
                "a sandbox executable was not found".into()
            }
            PolicyError::MissingExecutable(_) => error.to_string(),
        }
    }

    struct Filesystem<'a> {
        cwd: &'a Path,
    }

    impl Filesystem<'_> {
        fn locate(&self, program: &str, path: Option<&OsStr>) -> Option<PathBuf> {
            if program.is_empty()
                || Path::new(program)
                    .components()
                    .any(|p| p == Component::ParentDir)
            {
                return None;
            }
            if program.contains('/') {
                let candidate = self.cwd.join(program);
                return is_executable(&candidate).then_some(candidate);
            }
            self.which(program, path)
        }
    }

    impl Resolver for Filesystem<'_> {
        fn canonicalize(&self, path: &Path) -> Option<PathBuf> {
            path.canonicalize().ok()
        }

        fn which(&self, name: &str, path: Option<&OsStr>) -> Option<PathBuf> {
            env::split_paths(path?)
                .map(|dir| self.cwd.join(dir).join(name))
                .find(|path| is_executable(path))
        }

        fn children(&self, path: &Path) -> Vec<PathBuf> {
            fs::read_dir(path)
                .into_iter()
                .flatten()
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .collect()
        }

        fn is_file(&self, path: &Path) -> bool {
            path.is_file()
        }

        fn is_regular_executable(&self, path: &Path) -> bool {
            fs::symlink_metadata(path)
                .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        }

        fn read_link(&self, path: &Path) -> Option<PathBuf> {
            fs::read_link(path).ok()
        }
    }

    fn is_executable(path: &Path) -> bool {
        fs::metadata(path)
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    }

    fn read_first_line(path: &Path) -> io::Result<Vec<u8>> {
        let mut reader = BufReader::new(File::open(path)?.take(1024));
        let mut line = Vec::new();
        reader.read_until(b'\n', &mut line)?;
        if line.starts_with(b"#!") && line.len() == 1024 && !line.ends_with(b"\n") {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "shebang is too long",
            ));
        }
        Ok(line)
    }

    fn part_tmp(state: &Path, part: &str, plugin_dir: Option<&Path>) -> Result<PathBuf, String> {
        let mut hash = Sha256::new();
        hash.update(part);
        hash.update([0]);
        if let Some(plugin_dir) = plugin_dir {
            hash.update(plugin_dir.as_os_str().as_encoded_bytes());
        }
        // Keep 32 hexadecimal digits of the hash of the part ID and canonical plugin directory.
        let hash = format!("{:x}", hash.finalize());
        let result = (|| -> io::Result<PathBuf> {
            fs::create_dir_all(state)?;
            let mut dir = state.canonicalize()?;
            for name in super::super::TEMP_COMPONENTS
                .into_iter()
                .chain([&hash[..32]])
            {
                dir.push(name);
                match DirBuilder::new().mode(0o700).create(&dir) {
                    Ok(()) => (),
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
                    Err(error) => return Err(error),
                }
                let meta = fs::symlink_metadata(&dir)?;
                if !meta.is_dir() || meta.permissions().mode() & 0o777 != 0o700 {
                    return Err(io::Error::other(
                        "the temporary path must be a private directory",
                    ));
                }
            }
            Ok(dir)
        })();
        result.map_err(|error| format!("cannot prepare the part's temporary directory: {error}"))
    }
}
