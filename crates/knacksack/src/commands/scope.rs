//! Discover a command scope and read its files.

use std::{env, fs, io, path::Path};

use crate::{
    ExitCode, Globals,
    agents::{PackageKind, PartId, ScopeId, build},
    checksum::{Entry, EntryKind, fold_package_path},
    executable::{EntryFiles, ExecPart, ExecutableError, ExecutableParts, executable_parts},
    lock::{Lock, LockedPackage},
    manifest::{self, ManifestScope},
    output::{diagnostic::Diagnostic, sync},
    resolve::lockgen::verified_path_entries,
    scope::{Scope, ScopeEnv, ScopeError, ScopePaths, paths_for},
    store::Store,
};

pub(super) const PARTS_UNREADABLE: &str =
    "could not read this package to list the parts that run code";

pub(super) fn sandbox_status(
    globals: &Globals,
    paths: &ScopePaths,
) -> Result<crate::sandbox::part::ScopeStatus, Diagnostic> {
    use crate::{
        agents::AgentEnv,
        sync::session::{Session, Stamp},
    };
    let scope = scope_id(globals, paths)?;
    let env = AgentEnv::from_process_with_real_runner()?;
    let session = Session::new(paths.clone(), scope, &env.state_dir);
    let stamp = fs::read_to_string(&paths.lock).ok().and_then(|lock_bytes| {
        let lock = Lock::parse(&lock_bytes).ok()?;
        let manifest = fs::read_to_string(&paths.manifest).ok()?;
        Stamp::matching(
            &session.stamp_path(),
            &session,
            &manifest,
            &lock_bytes,
            &lock,
        )
    });
    Ok(crate::sandbox::part::ScopeStatus::read(
        &env.state_dir,
        &session.scope,
        stamp.as_ref(),
    ))
}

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
    read_graph_at(globals, &paths, command)
}

pub(super) fn read_graph_at(
    globals: &Globals,
    paths: &ScopePaths,
    command: &str,
) -> Result<(manifest::Manifest, Lock), Diagnostic> {
    let manifest = manifest::parse(&manifest_bytes(&paths.manifest, command)?)?;
    manifest.check_marketplace_scope(globals.global)?;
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

pub(super) fn add_paths(globals: &Globals) -> Result<ScopePaths, Diagnostic> {
    if globals.global {
        return require_paths(globals, "add");
    }
    let cwd = env::current_dir().map_err(|error| {
        Diagnostic::new("cannot open the current directory", ExitCode::Failure)
            .cause(error.to_string())
            .help("run `ks add` from the project directory")
    })?;
    let env = ScopeEnv::from_process();
    let normalize = |path: std::path::PathBuf| path.canonicalize().unwrap_or(path);
    let cwd = normalize(cwd);
    if crate::scope::global_dir(&env).is_ok_and(|global| cwd.starts_with(normalize(global))) {
        return Err(Diagnostic::new(
            "cannot add to the global scope without `-g`",
            ExitCode::Failure,
        )
        .help("run ks add -g"));
    }
    let manifest = cwd.join("ks.toml");
    if manifest.is_file() {
        let text = manifest_bytes(&manifest, "add")?;
        if manifest::parse(&text)?.package.is_some()
            && !manifest::ManifestDoc::parse(&text)?.has_dependencies_table()
        {
            return Err(crate::sync::edit::package_folder());
        }
    }
    match paths_for(Scope::Project, &cwd, &env) {
        Ok(paths) => return Ok(paths),
        Err(ScopeError::NoProject) => {}
        Err(ScopeError::BrokenManifest { path, .. }) => {
            return Ok(ScopePaths {
                lock: path.with_file_name("ks.lock"),
                manifest: path,
            });
        }
        Err(error) => return Err(error.into()),
    }
    if env.home.map(normalize).as_ref() == Some(&cwd) {
        return Err(
            Diagnostic::new("cannot create a project manifest here", ExitCode::Failure)
                .help("run ks add -g"),
        );
    }
    Ok(ScopePaths {
        manifest: cwd.join("ks.toml"),
        lock: cwd.join("ks.lock"),
    })
}

pub(super) fn adopt_paths(globals: &Globals) -> Result<ScopePaths, Diagnostic> {
    if let Some(paths) = find_paths(globals, "adopt")? {
        return Ok(paths);
    }
    let home = ScopeEnv::from_process()
        .home
        .and_then(|path| path.canonicalize().ok());
    if std::env::current_dir()
        .ok()
        .and_then(|path| path.canonicalize().ok())
        == home
        && home.is_some()
    {
        return Err(Diagnostic::new(
            "cannot create ks.toml in your home folder",
            ExitCode::Failure,
        )
        .help("run `ks adopt -g` for user-scope plugins"));
    }
    let fallback = add_paths(globals)?;
    let cwd = fallback
        .manifest
        .parent()
        .expect("scope paths have a parent");
    let root = cwd
        .ancestors()
        .take_while(|path| home.as_deref() != Some(*path))
        .find(|path| path.join(".git").exists())
        .unwrap_or(cwd);
    Ok(ScopePaths {
        manifest: root.join("ks.toml"),
        lock: root.join("ks.lock"),
    })
}

pub(super) fn add_manifest_bytes(path: &Path) -> Result<String, Diagnostic> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok("[dependencies]\n".into()),
        Err(error) => Err(read_error(path, error)),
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

pub(super) fn verified_package_entries(
    store: Option<&Store>,
    manifest_dir: &Path,
    package: &LockedPackage,
) -> Option<Vec<Entry>> {
    store
        .and_then(|store| store.verified_entries(&package.checksum).ok())
        .or_else(|| verified_path_entries(manifest_dir, package))
}

/// Keep the parts the build can load, retaining the definitions from the verified tree.
pub(super) fn local_parts(
    entries: &[Entry],
    package: &LockedPackage,
) -> Result<(PackageKind, ExecutableParts), ExecutableError> {
    let kind = build::package_kind(|path| {
        let path = fold_package_path(path);
        entries
            .iter()
            .any(|entry| fold_package_path(&entry.path) == path && entry.kind != EntryKind::Symlink)
    });
    let mut parts = executable_parts(entries, &EntryFiles::new(entries))?;
    parts.parts.retain(|part| {
        let id = PartId::from(part);
        build::part_survives_wrapping(kind, part.source)
            && !package
                .without
                .iter()
                .any(|selector| id.excluded_by(selector))
    });
    Ok((kind, parts))
}

pub(super) fn local_part_label(kind: PackageKind, part: &ExecPart, verbose: bool) -> String {
    let mut label = sync::part_label(
        part.kind.into(),
        &part.id,
        Some((part.source, &part.definition_path)),
        verbose,
    );
    if kind == PackageKind::BareSkill && PartId::from(part).selector().is_none() {
        label.push_str(" (cannot be skipped on its own)");
    }
    label
}

pub(super) fn read_lock(path: &Path) -> Result<Option<Lock>, Diagnostic> {
    lock_bytes(path)?
        .as_deref()
        .map(Lock::parse)
        .transpose()
        .map_err(Into::into)
}
