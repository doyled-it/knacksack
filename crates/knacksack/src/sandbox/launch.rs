use std::{convert::Infallible, ffi::OsString, path::PathBuf};

use base64::{
    Engine,
    engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD},
};

use crate::powers::PowerTable;

use super::command::decode_command;

/// Run the part in place. Every return is a failure before exec.
pub(crate) fn start(
    powers: &str,
    part: &str,
    command: Option<&str>,
    argv: Vec<OsString>,
    plugin_dir: Option<PathBuf>,
) -> Result<Infallible, String> {
    let bytes = URL_SAFE_NO_PAD
        .decode(powers)
        .or_else(|_| URL_SAFE.decode(powers))
        .map_err(|_| "invalid powers encoding")?;
    let table: PowerTable = serde_json::from_slice(&bytes).map_err(|_| "invalid powers JSON")?;
    table.check_shape()?;
    if !table.net.is_empty() {
        return Err("net hosts are not supported by this build yet".into());
    }
    let shell = command.map(decode_command).transpose()?;
    #[cfg(target_os = "macos")]
    {
        macos::start(&table, part, shell, argv, plugin_dir)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (part, shell, argv, plugin_dir);
        Err("no sandbox backend on this system yet".into())
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::{
        convert::Infallible,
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

    use sha2::{Digest, Sha256};

    use crate::{
        agents::state::{StateEnv, state_dir},
        powers::PowerTable,
    };

    use super::super::{
        command::{first_program, shebang_chain},
        env::{filter_env, tmpdir_override},
        policy::{Context, Policy, Resolver},
        seatbelt::{SANDBOX_EXEC, profile, sandbox_exec_args},
    };

    pub(super) fn start(
        table: &PowerTable,
        part: &str,
        shell: Option<String>,
        mut argv: Vec<OsString>,
        plugin_dir: Option<PathBuf>,
    ) -> Result<Infallible, String> {
        if !Path::new(SANDBOX_EXEC).is_file() {
            return Err(format!("{SANDBOX_EXEC} is unavailable"));
        }
        let state_env = StateEnv::from_process();
        let state = state_dir(&state_env).map_err(|error| error.to_string())?;
        let home = state_env.home.ok_or("HOME is unavailable")?;
        if !home.is_absolute() {
            return Err("HOME must be absolute".into());
        }
        let cwd = env::current_dir()
            .map_err(|error| format!("cannot get the working directory: {error}"))?;
        // Without a plugin root, an explicit --plugin-dir opts into a tree grant.
        // The working directory alone does not identify the installed plugin.
        let plugin_dir = plugin_dir.or_else(|| {
            ["CLAUDE_PLUGIN_ROOT", "PLUGIN_ROOT"]
                .into_iter()
                .filter_map(env::var_os)
                .find(|value| !value.is_empty())
                .map(PathBuf::from)
        });
        let mut child_env = filter_env(env::vars_os(), &table.env);
        let path = child_env
            .iter()
            .find(|(name, _)| name == "PATH")
            .map(|(_, value)| value.clone());
        let resolver = Filesystem { cwd: &cwd };
        let locate = |program: &str| resolver.locate(program, path.as_deref());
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
                extra_exec.extend(shebang_chain(&original, &read_first_line, &locate)?);
                extra_exec.push(original);
            }
            argv = vec!["/bin/sh".into(), "-c".into(), shell.into()];
            "/bin/sh".to_owned()
        } else {
            argv[0].to_str().ok_or("program is not UTF-8")?.to_owned()
        };
        let original = locate(&program)
            .ok_or_else(|| format!("sandbox executable {program:?} was not found"))?;
        extra_exec.extend(shebang_chain(&original, &read_first_line, &locate)?);
        argv[0] = original.into_os_string();
        let state_tmp = part_tmp(&state, part)?;
        child_env.push(tmpdir_override(&state_tmp));
        let context = Context {
            home,
            cwd: cwd.clone(),
            plugin_dir,
            state_tmp,
            path,
        };
        let policy = Policy::resolve(table, &program, &context, &resolver, extra_exec)
            .map_err(|error| error.to_string())?;
        let args = sandbox_exec_args(&profile(&policy, None), &argv);
        let error = Command::new(SANDBOX_EXEC)
            .args(args)
            .env_clear()
            .envs(child_env)
            .exec();
        Err(format!("cannot run {SANDBOX_EXEC}: {error}"))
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

    fn part_tmp(state: &Path, part: &str) -> Result<PathBuf, String> {
        let hash = format!("{:x}", Sha256::digest(part));
        let result = (|| -> io::Result<PathBuf> {
            fs::create_dir_all(state)?;
            let mut dir = state.canonicalize()?;
            for name in ["sandbox", "tmp", &hash[..32]] {
                dir.push(name);
                match DirBuilder::new().mode(0o700).create(&dir) {
                    Ok(()) => (),
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
                    Err(error) => return Err(error),
                }
                let meta = fs::symlink_metadata(&dir)?;
                if !meta.is_dir() || meta.permissions().mode() & 0o777 != 0o700 {
                    return Err(io::Error::other(format!(
                        "{dir:?} must be a private directory"
                    )));
                }
            }
            Ok(dir)
        })();
        result.map_err(|error| format!("cannot prepare the part's temporary directory: {error}"))
    }
}
