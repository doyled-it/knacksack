//! Discover a command scope and read its files.

use std::{env, fs, io, path::Path};

use crate::{
    ExitCode, Globals,
    agents::ScopeId,
    lock::Lock,
    manifest,
    output::diagnostic::Diagnostic,
    scope::{Scope, ScopeEnv, ScopeError, ScopePaths, paths_for},
};

pub(super) fn scope_id(globals: &Globals, paths: &ScopePaths) -> Result<ScopeId, Diagnostic> {
    if globals.global {
        Ok(ScopeId::global())
    } else {
        Ok(ScopeId::project(
            paths.manifest.parent().expect("scope paths have a parent"),
        )?)
    }
}

pub(super) fn read_graph(
    globals: &Globals,
    command: &str,
) -> Result<(manifest::Manifest, Lock), Diagnostic> {
    let paths = require_paths(globals, command)?;
    let manifest = manifest::parse(&manifest_bytes(&paths.manifest, command)?)?;
    let lock = read_lock(&paths.lock)?.ok_or_else(|| {
        Diagnostic::new("no ks.lock found", ExitCode::Failure).help(if globals.global {
            "run `ks lock -g`"
        } else {
            "run `ks lock`"
        })
    })?;
    Ok((manifest, lock))
}

const CREATE_MANIFEST: &str = "create a ks.toml with a [dependencies] table";

pub(super) fn scope_paths(globals: &Globals) -> Result<ScopePaths, Diagnostic> {
    require_paths(globals, "lock")
}

pub(super) fn require_paths(globals: &Globals, command: &str) -> Result<ScopePaths, Diagnostic> {
    find_paths(globals, command)?.ok_or_else(|| {
        missing_manifest(
            "no project manifest was found before the repository or home boundary",
            command,
        )
    })
}

pub(super) fn find_paths(
    globals: &Globals,
    command: &str,
) -> Result<Option<ScopePaths>, Diagnostic> {
    let env = ScopeEnv::from_process();
    if globals.global {
        return Ok(Some(paths_for(Scope::Global, Path::new("."), &env)?));
    }
    let cwd = env::current_dir().map_err(|error| {
        Diagnostic::new("cannot open the current directory", ExitCode::Failure)
            .cause(error.to_string())
            .help(format!("run `ks {command}` from the project directory"))
    })?;
    match paths_for(Scope::Project, &cwd, &env) {
        Ok(paths) => Ok(Some(paths)),
        Err(ScopeError::NoProject) => {
            // A malformed dependencies value can prevent discovery of this manifest.
            let path = cwd.join("ks.toml");
            if path.is_file() {
                let text = fs::read_to_string(&path).map_err(|error| read_error(&path, error))?;
                manifest::parse(&text)?;
            }
            Ok(None)
        }
        // Keep the nearest broken manifest so the parser can report its diagnostic.
        Err(ScopeError::BrokenManifest { path, .. }) => Ok(Some(ScopePaths {
            lock: path.with_file_name("ks.lock"),
            manifest: path,
        })),
        Err(error) => Err(error.into()),
    }
}

fn missing_manifest(cause: impl Into<String>, command: &str) -> Diagnostic {
    Diagnostic::new("no ks.toml found", ExitCode::Failure)
        .cause(cause)
        .help(if command == "lock" {
            CREATE_MANIFEST
        } else {
            "run `ks add` in a project or `ks add -g` for the global scope"
        })
}

fn read_error(path: &Path, error: io::Error) -> Diagnostic {
    let name = path.file_name().expect("scope file has a name");
    Diagnostic::new(
        format!("cannot read {}", name.to_string_lossy()),
        ExitCode::Failure,
    )
    .cause(format!("`{}`: {error}", path.display()))
    .help("check that the file is readable")
}

pub(super) fn manifest_bytes(path: &Path, command: &str) -> Result<String, Diagnostic> {
    fs::read_to_string(path).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            missing_manifest(format!("no manifest at `{}`", path.display()), command)
        } else {
            read_error(path, error)
        }
    })
}

pub(super) fn lock_bytes(path: &Path) -> Result<Option<String>, Diagnostic> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(read_error(path, error)),
    }
}

pub(super) fn read_lock(path: &Path) -> Result<Option<Lock>, Diagnostic> {
    lock_bytes(path)?
        .as_deref()
        .map(Lock::parse)
        .transpose()
        .map_err(Into::into)
}
