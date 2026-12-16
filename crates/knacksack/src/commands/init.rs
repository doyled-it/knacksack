//! `ks init`: create an empty manifest without resolving, locking or installing.

use std::{
    env,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

use anstream::AutoStream;
use serde_json::{Map, json};

use crate::{
    ExitCode, Globals,
    manifest::{self, ManifestDoc},
    output::{diagnostic::Diagnostic, json::success_document, status::Status, theme::Theme},
    scope::{Scope, ScopeEnv, ScopeError, canonical_path, global_dir, paths_for},
};

const PROJECT_MANIFEST: &str =
    "# Packages this project installs. Add one with `ks add <name>`.\n[dependencies]\n";
const GLOBAL_MANIFEST: &str = "# Packages installed for your user account, in every project. Add one with `ks add -g <name>`.\n[dependencies]\n";

pub(super) fn run(globals: &Globals) -> ExitCode {
    let target = match target(globals) {
        Ok(target) => target,
        Err(diagnostic) => return super::report(globals, &diagnostic, None),
    };
    if let Err(diagnostic) = create(&target) {
        return super::report(globals, &diagnostic, None);
    }
    let scope = if globals.global { "global" } else { "project" };
    if globals.json {
        let document = success_document(Some(Map::from_iter([
            ("path".into(), json!(target.manifest.to_string_lossy())),
            ("scope".into(), json!(scope)),
            ("created".into(), json!(true)),
        ])));
        let _ = writeln!(io::stdout().lock(), "{document}");
    } else if !globals.quiet {
        let directory = target.manifest.parent().expect("manifest has a parent");
        let next = if globals.global {
            "run `ks add -g <package>` to install one"
        } else {
            "run `ks add <package>` to install one"
        };
        let status = Status::new("Created")
            .suffix(format!(" ks.toml in {}", directory.display()))
            .next(next);
        let (theme, colour) = Theme::stderr_with_stream_colour(globals);
        let _ = status.render(&mut AutoStream::new(io::stderr().lock(), colour), &theme);
    }
    ExitCode::Success
}

struct Target {
    manifest: PathBuf,
    lock: PathBuf,
    content: &'static str,
    global: bool,
}

fn target(globals: &Globals) -> Result<Target, Diagnostic> {
    let env = ScopeEnv::from_process();
    if globals.global {
        let dir = global_dir(&env)?;
        return Ok(Target {
            manifest: dir.join("ks.toml"),
            lock: dir.join("ks.lock"),
            content: GLOBAL_MANIFEST,
            global: true,
        });
    }
    let cwd = env::current_dir().map_err(|error| {
        Diagnostic::new("cannot open the current directory", ExitCode::Failure)
            .cause(error.to_string())
            .help("run `ks init` from the project directory")
    })?;
    let cwd = normalize(&cwd);
    if env.home.as_deref().map(normalize).as_ref() == Some(&cwd) {
        return Err(
            Diagnostic::new("cannot create a project manifest here", ExitCode::Failure)
                .help("run `ks init -g` for the global manifest"),
        );
    }
    if global_dir(&env).is_ok_and(|global| cwd.starts_with(normalize(&global))) {
        return Err(Diagnostic::new(
            "cannot create a project manifest in the global config folder",
            ExitCode::Failure,
        )
        .help("run `ks init -g`"));
    }
    let manifest = cwd.join("ks.toml");
    match paths_for(Scope::Project, &cwd, &env) {
        Ok(found) if normalize(&found.manifest) != normalize(&manifest) => {
            return Err(inside_project(&found.manifest));
        }
        Ok(_) => return Err(already_exists(&manifest, false)),
        Err(ScopeError::BrokenManifest { path, .. }) => {
            if normalize(&path) == normalize(&manifest) {
                return Err(already_exists(&manifest, false));
            }
            return Err(inside_project(&path));
        }
        Err(ScopeError::NoProject) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(Target {
        lock: cwd.join("ks.lock"),
        manifest,
        content: PROJECT_MANIFEST,
        global: false,
    })
}

fn normalize(path: &Path) -> PathBuf {
    canonical_path(path)
}

fn create(target: &Target) -> Result<(), Diagnostic> {
    if exists(&target.manifest) {
        return Err(already_exists(&target.manifest, target.global));
    }
    if exists(&target.lock) {
        return Err(
            Diagnostic::new("ks.lock exists without ks.toml", ExitCode::Failure)
                .cause(format!(
                    "a new empty manifest would not match `{}`, which is left from a manifest that is gone",
                    target.lock.display()
                ))
                .help("restore ks.toml, or delete the lock to start again"),
        );
    }
    let directory = target.manifest.parent().expect("manifest has a parent");
    fs::create_dir_all(directory).map_err(|error| write_error(&target.manifest, &error))?;
    match write_new(directory, &target.manifest, target.content) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            Err(already_exists(&target.manifest, target.global))
        }
        Err(error) => Err(write_error(&target.manifest, &error)),
    }
}

fn exists(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

/// Publish the whole file at `path` or fail, and never replace anything there.
///
/// The text goes to a temporary file first and is then hard-linked into place.
/// A hard link fails when anything is at the path, including a dangling
/// symlink, and the new name appears complete or not at all. Filesystems
/// without hard links fall back to create-new plus write.
fn write_new(directory: &Path, path: &Path, content: &str) -> io::Result<()> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(".ks-init-").suffix(".tmp");
    // A temporary file is private by default. A manifest is not: use the mode
    // `File::create` would give it, which the umask then narrows.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o666));
    }
    let mut temporary = builder.tempfile_in(directory)?;
    temporary.write_all(content.as_bytes())?;
    temporary.as_file().sync_all()?;
    match fs::hard_link(temporary.path(), path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Err(error),
        Err(_) => {
            let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
            let written = file
                .write_all(content.as_bytes())
                .and_then(|()| file.sync_all());
            if written.is_err() {
                drop(file);
                let _ = fs::remove_file(path);
            }
            written
        }
    }
}

fn already_exists(path: &Path, global: bool) -> Diagnostic {
    let package_only = fs::read_to_string(path).ok().is_some_and(|text| {
        manifest::parse(&text).is_ok_and(|parsed| parsed.package.is_some())
            && ManifestDoc::parse(&text).is_ok_and(|doc| !doc.has_dependencies_table())
    });
    let diagnostic = Diagnostic::new("ks.toml already exists", ExitCode::Failure).cause(format!(
        "ks init never changes an existing manifest, and `{}` is already there",
        path.display()
    ));
    if package_only {
        diagnostic
            .help("this folder holds a package you author; run ks init in a project folder instead")
    } else {
        let (add, lock) = if global {
            ("ks add -g <package>", "ks lock -g")
        } else {
            ("ks add <package>", "ks lock")
        };
        diagnostic.help(format!(
            "run `{add}` to add to it, or `{lock}` to lock what it lists"
        ))
    }
}

fn inside_project(manifest: &Path) -> Diagnostic {
    Diagnostic::new("this folder is already inside a project", ExitCode::Failure)
        .cause(format!(
            "`{}` is the manifest of the project that holds this folder",
            manifest.display()
        ))
        .help("run `ks add <package>` to add to that project, or run `ks init` in a folder outside it")
}

fn write_error(path: &Path, error: &io::Error) -> Diagnostic {
    Diagnostic::new("cannot create ks.toml", ExitCode::Failure)
        .cause(format!("`{}`: {error}", path.display()))
        .help("check that the folder is writable")
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::write_new;

    fn names(dir: &std::path::Path) -> Vec<String> {
        let mut found: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        found.sort();
        found
    }

    #[test]
    fn writes_the_whole_file_and_leaves_no_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ks.toml");
        write_new(dir.path(), &path, "[dependencies]\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "[dependencies]\n");
        assert_eq!(names(dir.path()), ["ks.toml"]);
    }

    #[test]
    fn the_link_step_refuses_anything_already_there_and_cleans_up() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ks.toml");
        fs::write(&path, "mine").unwrap();
        let error = write_new(dir.path(), &path, "[dependencies]\n").unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&path).unwrap(), "mine");
        assert_eq!(names(dir.path()), ["ks.toml"]);

        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        let error = write_new(dir.path(), &path, "x").unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(names(dir.path()), ["ks.toml"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_dangling_symlink_is_refused_and_its_target_is_not_created() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ks.toml");
        let target = dir.path().join("target");
        std::os::unix::fs::symlink(&target, &path).unwrap();
        let error = write_new(dir.path(), &path, "x").unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
        assert!(!target.exists());
        assert_eq!(names(dir.path()), ["ks.toml"]);
    }
}
