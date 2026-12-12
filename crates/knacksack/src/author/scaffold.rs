use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use crate::{
    ExitCode,
    manifest::{self, ManifestDoc, Marketplace},
    names::validate_package_name,
    output::diagnostic::Diagnostic,
};

use super::{Kind, build, claude, codex, detect::detect_kind, generated::write_file, optional};

pub(crate) struct Scaffold {
    pub(crate) name: String,
    pub(crate) files: usize,
    pub(crate) next: String,
}

pub(crate) fn create(
    cwd: &Path,
    name: Option<&str>,
    kind: Kind,
    standalone: bool,
) -> Result<Scaffold, Diagnostic> {
    if kind == Kind::Marketplace {
        for ancestor in cwd.ancestors() {
            if marketplace_manifest(ancestor)?.is_some() {
                return Err(Diagnostic::new(
                    "cannot create a marketplace inside a marketplace",
                    ExitCode::Failure,
                )
                .help("run ks new --marketplace from outside the existing marketplace"));
            }
        }
    }
    let at_marketplace =
        kind != Kind::Marketplace && !standalone && marketplace_manifest(cwd)?.is_some();

    let embedded_skill = kind == Kind::Skill
        && !standalone
        && !at_marketplace
        && detect_kind(cwd, false).ok() == Some(Kind::Plugin);
    if embedded_skill && name.is_none() {
        return Err(
            Diagnostic::new("a plugin skill needs a name", ExitCode::Failure)
                .help("give the skill a name, for example `ks new --skill example`"),
        );
    }
    let package_name = name.or_else(|| cwd.file_name().and_then(|part| part.to_str()));
    let package_name = package_name.filter(|name| validate_package_name(name)).ok_or_else(|| {
        Diagnostic::new("invalid package name", ExitCode::Failure)
            .cause(format!("got `{}`", package_name.unwrap_or_default()))
            .help("use 1 to 64 lowercase letters, digits, dots, underscores or hyphens, starting with a letter or digit")
    })?;

    let mut created = ScaffoldEntries::default();
    let (files, next) = if embedded_skill {
        let directory = Path::new("skills").join(package_name);
        let root = created.child(cwd, &directory)?;
        write_skill(
            &root,
            package_name,
            &skill_description(package_name),
            &mut created,
        )
        .map_err(|error| io_problem(&root, error))?;
        (1, "run ks check".to_owned())
    } else if kind == Kind::Plugin && at_marketplace {
        if name.is_none() {
            return Err(
                Diagnostic::new("a marketplace plugin needs a name", ExitCode::Failure)
                    .help("give the plugin a name, for example `ks new --plugin example`"),
            );
        }
        let count = add_marketplace_plugin(cwd, package_name)?;
        (count, "run ks marketplace build".to_owned())
    } else {
        let root = name.map_or_else(|| cwd.to_path_buf(), |name| cwd.join(name));
        create_root(&root, name.is_some())?;
        if name.is_some() {
            created.0.push(CreatedEntry::Directory(root.clone()));
        }
        let count = assemble(&root, package_name, kind, &mut created)
            .map_err(|error| io_problem(&root, error))?;
        let next = name.map_or_else(
            || "run ks check".to_owned(),
            |name| format!("cd {name} and run ks check"),
        );
        (count, next)
    };
    created.0.clear();
    Ok(Scaffold {
        name: package_name.to_owned(),
        files,
        next,
    })
}

fn marketplace_manifest(root: &Path) -> Result<Option<Marketplace>, Diagnostic> {
    let path = root.join("ks.toml");
    let text = optional(fs::read_to_string(&path)).map_err(|error| io_problem(&path, error))?;
    match text {
        Some(text) => Ok(manifest::parse(&text)?.marketplace),
        None => Ok(None),
    }
}

fn add_marketplace_plugin(cwd: &Path, name: &str) -> Result<usize, Diagnostic> {
    let path = cwd.join("ks.toml");
    let manifest_error = |error: io::Error| {
        Diagnostic::new("cannot edit ks.toml", ExitCode::Failure)
            .cause(error.to_string())
            .help("ensure the marketplace manifest and its directory are writable")
    };
    let mut lock = ScaffoldEntries::default();
    lock.file(&cwd.join(".ks-new.lock"), b"").map_err(|error| {
        Diagnostic::new(
            "cannot lock the marketplace for scaffolding",
            ExitCode::Failure,
        )
        .cause(error.to_string())
        .help("wait for other scaffolding commands to finish and retry")
    })?;
    let metadata = fs::symlink_metadata(&path).map_err(manifest_error)?;
    let before = fs::read_to_string(&path).map_err(manifest_error)?;
    let marketplace = manifest::parse(&before)?
        .marketplace
        .ok_or_else(|| Diagnostic::from(manifest::EditError::MissingMarketplace))?;
    let relative = marketplace_plugin_path(cwd, &marketplace, name)?;
    let mut created = ScaffoldEntries::default();
    let root = created.child(cwd, Path::new(&relative))?;
    let count = assemble(&root, name, Kind::Plugin, &mut created)
        .map_err(|error| io_problem(&root, error))?;

    let mut document = ManifestDoc::parse(&before)?;
    document.append_marketplace_plugin(&relative)?;
    if !metadata.is_file() || metadata.permissions().readonly() {
        return Err(manifest_error(io::Error::other(
            "expected a writable regular file",
        )));
    }
    if fs::read_to_string(&path).map_err(manifest_error)? != before {
        return Err(
            Diagnostic::new("ks.toml changed during scaffolding", ExitCode::Failure)
                .help("run ks new again with the updated marketplace manifest"),
        );
    }
    write_file(
        &path,
        document.to_string().as_bytes(),
        Some(metadata.permissions()),
    )
    .map_err(manifest_error)?;
    created.0.clear();
    Ok(count)
}

fn marketplace_plugin_path(
    cwd: &Path,
    marketplace: &Marketplace,
    name: &str,
) -> Result<String, Diagnostic> {
    let paths = marketplace
        .plugin
        .iter()
        .map(|plugin| plugin.normalized_path())
        .collect::<Result<Vec<_>, _>>()?;
    fn parent_of(path: &str) -> &str {
        path.rsplit_once('/').map_or("", |(parent, _)| parent)
    }

    let parent = paths
        .first()
        .map(|path| parent_of(path))
        .filter(|parent| paths.iter().all(|path| parent_of(path) == *parent))
        .unwrap_or("plugins");
    let relative = if parent.is_empty() {
        name.to_owned()
    } else {
        format!("{parent}/{name}")
    };
    for path in paths {
        let already_listed = || {
            Diagnostic::new("marketplace plugin already listed", ExitCode::Failure)
                .cause(format!(
                    "`{path}` conflicts with the requested plugin `{name}`"
                ))
                .help("choose a different name or remove the existing marketplace entry")
        };
        if path == relative {
            return Err(already_listed());
        }
        build::check_directories(cwd, Path::new(&path))?;
        let manifest_path = cwd.join(&path).join("ks.toml");
        if let Some(text) = optional(fs::read_to_string(&manifest_path))
            .map_err(|error| io_problem(&manifest_path, error))?
            && manifest::parse(&text)?
                .package
                .is_some_and(|package| package.name == name)
        {
            return Err(already_listed());
        }
    }
    Ok(relative)
}

fn create_root(root: &Path, named: bool) -> Result<(), Diagnostic> {
    let metadata = optional(fs::symlink_metadata(root)).map_err(|error| io_problem(root, error))?;
    if named && metadata.is_none() {
        return fs::create_dir(root).map_err(|error| io_problem(root, error));
    }
    let mut entries = Vec::new();
    if metadata.is_some_and(|metadata| metadata.is_dir()) {
        let listing = fs::read_dir(root).map_err(|error| io_problem(root, error))?;
        for entry in listing {
            let entry = entry.map_err(|error| io_problem(root, error))?;
            entries.push(entry.file_name());
        }
        if !named && entries.is_empty() {
            return Ok(());
        }
    }
    entries.sort_unstable();
    let mut diagnostic = Diagnostic::new("scaffold destination already exists", ExitCode::Failure)
        .cause(format!("`{}`", root.display()))
        .help("choose a new name or run ks new without a name from an empty directory");
    diagnostic.causes.extend(
        entries
            .iter()
            .map(|entry| entry.to_string_lossy().into_owned()),
    );
    Err(diagnostic)
}

fn skill_description(name: &str) -> String {
    format!("Describe the {name} skill.")
}

fn write_skill(
    root: &Path,
    name: &str,
    description: &str,
    created: &mut ScaffoldEntries,
) -> io::Result<()> {
    let skill = format!(
        "---\nname: \"{name}\"\ndescription: \"{description}\"\n---\n\nWrite the skill instructions here.\n"
    );
    created.file(&root.join("SKILL.md"), skill.as_bytes())
}

fn assemble(
    root: &Path,
    name: &str,
    kind: Kind,
    created: &mut ScaffoldEntries,
) -> io::Result<usize> {
    let description = format!("Describe the {name} {}.", kind.as_str());
    let manifest_text = match kind {
        Kind::Marketplace => format!(
            "[marketplace]\nname = \"{name}\"\nowner = \"Your name\"\ndescription = \"{description}\"\n"
        ),
        _ => format!(
            "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\ndescription = \"{description}\"\n"
        ),
    };
    let manifest = manifest::parse(&manifest_text)
        .map_err(|error| super::invalid(&root.join("ks.toml"), error))?;
    created.file(&root.join("ks.toml"), manifest_text.as_bytes())?;
    match kind {
        Kind::Skill => {
            write_skill(root, name, &description, created)?;
            Ok(2)
        }
        Kind::Plugin => {
            let directory = root.join("skills").join(name);
            created.directory(root.join("skills"))?;
            created.directory(directory.clone())?;
            write_skill(&directory, name, &description, created)?;
            let package = manifest.package.as_ref().expect("scaffold has a package");
            created.directory(root.join(".claude-plugin"))?;
            created.directory(root.join(".codex-plugin"))?;
            for file in [
                claude::plugin(root, package)?,
                codex::plugin(root, package)?,
            ] {
                created.file(file.path(), file.bytes())?;
            }
            Ok(4)
        }
        Kind::Marketplace => {
            let marketplace = manifest
                .marketplace
                .as_ref()
                .expect("scaffold has a marketplace");
            for directory in ["plugins", ".claude-plugin", ".agents", ".agents/plugins"] {
                created.directory(root.join(directory))?;
            }
            for file in [
                claude::marketplace(root, marketplace, &[])?,
                codex::marketplace(root, marketplace, &[])?,
            ] {
                created.file(file.path(), file.bytes())?;
            }
            Ok(3)
        }
    }
}

enum CreatedEntry {
    File(PathBuf),
    Directory(PathBuf),
}

/// Roll back in reverse order so directories are empty when removed.
#[derive(Default)]
struct ScaffoldEntries(Vec<CreatedEntry>);

impl ScaffoldEntries {
    fn child(&mut self, cwd: &Path, relative: &Path) -> Result<PathBuf, Diagnostic> {
        let parent = relative.parent().expect("named scaffold has a parent");
        build::check_directories(cwd, parent)?;
        let mut directory = cwd.to_path_buf();
        for part in parent {
            directory.push(part);
            if optional(fs::symlink_metadata(&directory))
                .map_err(|error| io_problem(&directory, error))?
                .is_none()
            {
                self.directory(directory.clone())
                    .map_err(|error| io_problem(&directory, error))?;
            }
        }
        let root = cwd.join(relative);
        create_root(&root, true)?;
        self.0.push(CreatedEntry::Directory(root.clone()));
        Ok(root)
    }

    fn directory(&mut self, path: PathBuf) -> io::Result<()> {
        fs::create_dir(&path)?;
        self.0.push(CreatedEntry::Directory(path));
        Ok(())
    }

    fn file(&mut self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let mut file = fs::File::create_new(path)?;
        self.0.push(CreatedEntry::File(path.to_owned()));
        file.write_all(bytes)
    }
}

impl Drop for ScaffoldEntries {
    fn drop(&mut self) {
        for entry in self.0.iter().rev() {
            let _ = match entry {
                CreatedEntry::File(path) => fs::remove_file(path),
                CreatedEntry::Directory(path) => fs::remove_dir(path),
            };
        }
    }
}

fn io_problem(root: &Path, error: io::Error) -> Diagnostic {
    Diagnostic::new("cannot create scaffold", ExitCode::Failure)
        .cause(format!("`{}`: {error}", root.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_write_removes_only_entries_created_by_the_scaffold() {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path();
        let occupied = root.join(".codex-plugin");
        fs::create_dir(&occupied).unwrap();
        fs::write(occupied.join("keep.json"), "{}").unwrap();

        {
            let mut created = ScaffoldEntries::default();
            assert!(assemble(root, "sample", Kind::Plugin, &mut created).is_err());
        }
        assert!(!root.join("ks.toml").exists());
        assert!(!root.join("skills").exists());
        assert!(!root.join(".claude-plugin").exists());
        assert_eq!(
            fs::read_to_string(occupied.join("keep.json")).unwrap(),
            "{}"
        );
    }
}
