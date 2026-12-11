use std::{
    fs,
    io::{self, Write},
    path::Path,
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
    let result = create_root(&root, name.is_some());
    result?;
    let count =
        write_scaffold(&root, package_name, kind).map_err(|error| io_problem(&root, error))?;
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
    create_text(&root.join("ks.toml"), &manifest_text)?;
    let skill = format!(
        "---\nname: \"{name}\"\ndescription: \"{description}\"\n---\n\nWrite the skill instructions here.\n"
    );
    match kind {
        Kind::Skill => {
            create_text(&root.join("SKILL.md"), &skill)?;
            Ok(2)
        }
        Kind::Plugin => {
            let directory = root.join("skills").join(name);
            fs::create_dir(root.join("skills"))?;
            fs::create_dir(&directory)?;
            create_text(&directory.join("SKILL.md"), &skill)?;
            let package = manifest.package.as_ref().expect("scaffold has a package");
            fs::create_dir(root.join(".claude-plugin"))?;
            fs::create_dir(root.join(".codex-plugin"))?;
            claude::plugin(root, package)?.create()?;
            codex::plugin(root, package)?.create()?;
            Ok(4)
        }
        Kind::Marketplace => {
            let marketplace = manifest
                .marketplace
                .as_ref()
                .expect("scaffold has a marketplace");
            for directory in ["plugins", ".claude-plugin", ".agents", ".agents/plugins"] {
                fs::create_dir(root.join(directory))?;
            }
            claude::marketplace(root, marketplace, &[])?.create()?;
            codex::marketplace(root, marketplace, &[])?.create()?;
            Ok(3)
        }
    }
}

fn create_text(path: &Path, text: &str) -> io::Result<()> {
    fs::File::create_new(path)?.write_all(text.as_bytes())
}

fn io_problem(root: &Path, error: io::Error) -> Diagnostic {
    Diagnostic::new("cannot create scaffold", ExitCode::Failure)
        .cause(format!("`{}`: {error}", root.display()))
}
