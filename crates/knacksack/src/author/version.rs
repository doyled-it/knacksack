use std::{
    fs, io,
    path::{Path, PathBuf},
};

use semver::Version;

use crate::{
    ExitCode,
    cli::VersionChange,
    manifest::{self, ManifestDoc},
    output::diagnostic::Diagnostic,
};

use super::{
    Kind, build, claude, codex,
    generated::{Generation, write_file},
    optional,
    package::Selection,
    relative_error,
};

pub(crate) fn next(current: &Version, change: VersionChange) -> Result<Version, Diagnostic> {
    let increment = |part: u64| {
        part.checked_add(1).ok_or_else(|| {
            Diagnostic::new("version component would overflow", ExitCode::Failure)
                .cause(format!("current version is {current}"))
                .help("choose a greater version with ks version <version>")
        })
    };
    Ok(match change {
        VersionChange::Major => Version::new(increment(current.major)?, 0, 0),
        VersionChange::Minor => Version::new(current.major, increment(current.minor)?, 0),
        VersionChange::Patch => {
            Version::new(current.major, current.minor, increment(current.patch)?)
        }
        VersionChange::Exact(version) if version.cmp_precedence(current).is_gt() => version,
        VersionChange::Exact(version) => {
            return Err(Diagnostic::new(
                "the new version must be greater than the current version",
                ExitCode::Failure,
            )
            .cause(format!("requested {version}, current version is {current}"))
            .help("run ks version <version> with a greater SemVer, or use ks version patch"));
        }
    })
}

pub(crate) fn update(
    selected: &Selection,
    version: &Version,
    dry_run: bool,
) -> Result<Vec<String>, Diagnostic> {
    let root = &selected.root;
    let _lock = if dry_run {
        None
    } else {
        Some(VersionLock::acquire(root)?)
    };
    let path = root.join("ks.toml");
    let first =
        FileEdit::snapshot(path.clone()).map_err(|error| file_problem(root, &path, &error))?;
    let original = first.original.as_ref().ok_or_else(|| {
        Diagnostic::new("cannot read ks.toml", ExitCode::Failure).help("restore ks.toml and retry")
    })?;
    let text =
        std::str::from_utf8(&original.0).map_err(|error| invalid_input(error.to_string()))?;
    if manifest::parse(text)?.package.as_ref() != Some(&selected.package) {
        return Err(Diagnostic::new(
            "the package changed during version preparation",
            ExitCode::Failure,
        )
        .help("retry ks version after the other edit finishes"));
    }
    let mut doc = ManifestDoc::parse(text).map_err(|error| invalid_input(error.to_string()))?;
    doc.set_package_version(version)
        .map_err(|error| invalid_input(error.to_string()))?;
    let mut edits = vec![(first, doc.to_string().into_bytes())];
    if selected.kind == Kind::Plugin {
        let mut package = selected.package.clone();
        package.version = version.clone();
        for (name, generate) in [
            (claude::PLUGIN_FILE, claude::plugin as fn(_, _) -> _),
            (codex::PLUGIN_FILE, codex::plugin),
        ] {
            build::check_destination(root, Path::new(name))?;
            let file = generate(root, &package).map_err(|error| {
                Diagnostic::new("cannot prepare plugin metadata", ExitCode::Failure)
                    .cause(relative_error(root, &error))
                    .help("repair the plugin JSON and retry")
            })?;
            if file.generation() == Generation::Written {
                let edit = FileEdit::snapshot(file.path().into())
                    .map_err(|error| file_problem(root, file.path(), &error))?;
                edits.push((edit, file.bytes().into()));
            }
        }
    }

    let paths = edits
        .iter()
        .map(|(edit, _)| build::relative_path(root, &edit.path))
        .collect();
    if !dry_run {
        let mut applied: Vec<&FileEdit> = Vec::new();
        for (file, bytes) in &edits {
            if let Err(error) = file.write(bytes) {
                let mut diagnostic = file_problem(root, &file.path, &error);
                for written in applied.into_iter().rev() {
                    if let Err(error) = written.restore() {
                        diagnostic = diagnostic.cause(format!(
                            "could not restore `{}`: {error}",
                            build::relative_path(root, &written.path)
                        ));
                    }
                }
                return Err(diagnostic);
            }
            applied.push(file);
        }
    }
    Ok(paths)
}

fn invalid_input(cause: String) -> Diagnostic {
    Diagnostic::new("cannot edit ks.toml", ExitCode::Failure)
        .cause(cause)
        .help("repair ks.toml and retry")
}

struct FileEdit {
    path: PathBuf,
    original: Option<(Vec<u8>, fs::Permissions)>,
    create_parent: bool,
}

impl FileEdit {
    fn snapshot(path: PathBuf) -> io::Result<Self> {
        let original = if let Some(metadata) = optional(fs::symlink_metadata(&path))? {
            if !metadata.is_file() {
                return Err(io::Error::other("expected a regular file"));
            }
            Some((fs::read(&path)?, metadata.permissions()))
        } else {
            None
        };
        let create_parent = !path.parent().expect("package file has a parent").is_dir();
        Ok(Self {
            path,
            original,
            create_parent,
        })
    }

    fn write(&self, bytes: &[u8]) -> io::Result<()> {
        let permissions = self.original.as_ref().map(|(_, permissions)| permissions);
        if permissions.is_some_and(fs::Permissions::readonly) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "file is read-only",
            ));
        }
        let parent = self.path.parent().expect("package file has a parent");
        if self.create_parent {
            fs::create_dir(parent)?;
        }
        let result = write_file(&self.path, bytes, permissions.cloned());
        if result.is_err() && self.create_parent {
            let _ = fs::remove_dir(parent);
        }
        result
    }

    fn restore(&self) -> io::Result<()> {
        if let Some((bytes, permissions)) = &self.original {
            return write_file(&self.path, bytes, Some(permissions.clone()));
        }
        fs::remove_file(&self.path)?;
        if self.create_parent {
            fs::remove_dir(self.path.parent().expect("package file has a parent"))?;
        }
        Ok(())
    }
}

fn file_problem(root: &Path, path: &Path, error: &io::Error) -> Diagnostic {
    Diagnostic::new("cannot update package version", ExitCode::Failure)
        .cause(format!("`{}`: {error}", build::relative_path(root, path)))
        .help("check the file and directory permissions, then retry")
}

struct VersionLock(PathBuf);

impl VersionLock {
    fn acquire(root: &Path) -> Result<Self, Diagnostic> {
        let path = root.join(".ks-version.lock");
        fs::File::create_new(&path).map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                Diagnostic::new("another version edit may be in progress", ExitCode::Failure)
                    .cause("`.ks-version.lock` already exists")
                    .help("retry after the edit finishes. If it was interrupted, check the package files and remove .ks-version.lock")
            } else {
                file_problem(root, &path, &error)
            }
        })?;
        Ok(Self(path))
    }
}

impl Drop for VersionLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
