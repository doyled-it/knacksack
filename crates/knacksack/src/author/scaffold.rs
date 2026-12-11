use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use crate::{ExitCode, manifest, names::validate_package_name, output::diagnostic::Diagnostic};

use super::{Kind, claude, codex, optional};

pub(crate) fn create(
    cwd: &Path,
    name: Option<&str>,
    kind: Kind,
) -> Result<(String, usize), Diagnostic> {
    let package_name = name.or_else(|| cwd.file_name().and_then(|part| part.to_str()));
    let package_name = package_name.filter(|name| validate_package_name(name)).ok_or_else(|| {
        Diagnostic::new("invalid package name", ExitCode::Failure)
            .cause(format!("got `{}`", package_name.unwrap_or_default()))
            .help("use 1 to 64 lowercase letters, digits, dots, underscores or hyphens, starting with a letter or digit")
    })?;
    let root = name.map_or_else(|| cwd.to_path_buf(), |name| cwd.join(name));
    create_root(&root, name.is_some())?;
    let count = write_scaffold(&root, package_name, kind).map_err(|error| {
        let mut diagnostic = io_problem(&root, error);
        if name.is_some()
            && let Err(error) = fs::remove_dir(&root)
        {
            diagnostic =
                diagnostic.cause(format!("could not remove the scaffold directory: {error}"));
        }
        diagnostic
    })?;
    Ok((package_name.to_owned(), count))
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

fn write_scaffold(root: &Path, name: &str, kind: Kind) -> io::Result<usize> {
    let mut created = ScaffoldEntries::default();
    let count = assemble(root, name, kind, &mut created)?;
    created.0.clear();
    Ok(count)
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
    let skill = format!(
        "---\nname: \"{name}\"\ndescription: \"{description}\"\n---\n\nWrite the skill instructions here.\n"
    );
    match kind {
        Kind::Skill => {
            created.file(&root.join("SKILL.md"), skill.as_bytes())?;
            Ok(2)
        }
        Kind::Plugin => {
            let directory = root.join("skills").join(name);
            created.directory(root.join("skills"))?;
            created.directory(directory.clone())?;
            created.file(&directory.join("SKILL.md"), skill.as_bytes())?;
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

        assert!(write_scaffold(root, "sample", Kind::Plugin).is_err());
        assert!(!root.join("ks.toml").exists());
        assert!(!root.join("skills").exists());
        assert!(!root.join(".claude-plugin").exists());
        assert_eq!(
            fs::read_to_string(occupied.join("keep.json")).unwrap(),
            "{}"
        );
    }
}
