//! Build the plugin directory that an agent will load.

use std::collections::BTreeSet;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use knacksack_index::{Agent, names::validate_package_name};
use semver::Version;
use serde_json::{Map, Value};

use super::{
    parts::{self, PartsError},
    types::Parts,
};
use crate::ExitCode;
use crate::checksum::{
    Checksum, ChecksumError, Domain, Entry, EntryKind, checksum, entries_from_dir,
};
use crate::output::diagnostic::Diagnostic;
use crate::store::{Limits, NamePolicy, StoreError, policy::check_entries};

const MAX_FILES: usize = 20_000;
const MAX_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SourceKind {
    Plugin,
    BareSkill,
}

pub struct BuildSpec<'a> {
    pub name: &'a str,
    pub version: Option<&'a Version>,
    pub agent: Agent,
    pub kind: SourceKind,
    pub tree: &'a Path,
    pub without: &'a [String],
    pub rewrite: &'a dyn CommandRewrite,
    pub finish: &'a dyn Fn(&Path) -> Result<(), BuildError>,
}

#[derive(Debug)]
pub struct BuildOutput {
    pub generated_checksum: Checksum,
    pub parts: Parts,
}

pub trait CommandRewrite {
    fn rewrite(&self, dir: &Path, parts: &Parts) -> Result<(), BuildError>;
}

pub struct NoRewrite;

impl CommandRewrite for NoRewrite {
    fn rewrite(&self, _: &Path, _: &Parts) -> Result<(), BuildError> {
        Ok(())
    }
}

#[derive(Debug)]
pub enum BuildError {
    DestinationExists { path: PathBuf },
    Symlink { path: PathBuf },
    UnknownComponent { name: String },
    InvalidTree { path: PathBuf, cause: String },
    Limit { path: PathBuf, limit: &'static str },
    Io { path: PathBuf, source: io::Error },
    Store(StoreError),
    Parts(PartsError),
    Checksum(ChecksumError),
}

impl BuildError {
    fn io(path: &Path, source: io::Error) -> Self {
        Self::Io {
            path: path.to_owned(),
            source,
        }
    }

    fn invalid(path: &Path, cause: impl Into<String>) -> Self {
        Self::InvalidTree {
            path: path.to_owned(),
            cause: cause.into(),
        }
    }

    fn limit(path: &Path, limit: &'static str) -> Self {
        Self::Limit {
            path: path.to_owned(),
            limit,
        }
    }
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let diagnostic: Diagnostic = self.into();
        f.write_str(&diagnostic.headline)?;
        for cause in diagnostic.causes {
            write!(f, ": {cause}")?;
        }
        Ok(())
    }
}

impl std::error::Error for BuildError {}

impl From<PartsError> for BuildError {
    fn from(error: PartsError) -> Self {
        Self::Parts(error)
    }
}

impl From<BuildError> for Diagnostic {
    fn from(error: BuildError) -> Self {
        match error {
            BuildError::Parts(error) => error.into(),
            BuildError::Store(error) => error.into(),
            error => (&error).into(),
        }
    }
}

impl From<&BuildError> for Diagnostic {
    fn from(error: &BuildError) -> Self {
        let (headline, cause, help) = match error {
            BuildError::DestinationExists { path } => (
                format!("plugin destination {} already exists", path.display()),
                "a plugin build requires an unused destination".into(),
                "choose an unused destination and run `ks sync` again",
            ),
            BuildError::Symlink { path } => (
                format!("cannot copy plugin symlink {}", path.display()),
                "agent plugin trees may only contain regular files and directories".into(),
                "replace the symlink with a regular file or directory and run `ks lock`",
            ),
            BuildError::UnknownComponent { name } => (
                format!("unknown plugin component {name:?}"),
                "the without entry matched no component in the package".into(),
                "correct the without entry in ks.toml and run `ks lock`",
            ),
            BuildError::InvalidTree { path, cause } => (
                format!("invalid plugin tree entry {}", path.display()),
                cause.clone(),
                "fix the plugin source and run `ks lock`",
            ),
            BuildError::Limit { path, limit } => (
                format!("plugin tree exceeds {limit}"),
                format!("the limit was exceeded while inspecting {}", path.display()),
                "reduce the package size and run `ks lock`",
            ),
            BuildError::Io { path, source } => (
                format!("cannot build plugin at {}", path.display()),
                source.to_string(),
                "check the directory permissions and free space, then run `ks sync` again",
            ),
            BuildError::Store(error) => (
                "cannot copy plugin tree".into(),
                error.to_string(),
                "fix the package paths and run `ks lock`",
            ),
            BuildError::Parts(error) => (
                "cannot parse built plugin parts".into(),
                error.to_string(),
                "fix the reported component in the package source, then run `ks lock`",
            ),
            BuildError::Checksum(error) => (
                "cannot checksum built plugin".into(),
                error.to_string(),
                "fix the package paths and run `ks lock`",
            ),
        };
        Self::new(headline, ExitCode::Failure)
            .cause(cause)
            .help(help)
    }
}

/// Build into a private stage, then publish the complete plugin by rename.
///
/// The caller serializes installation into the destination's scope.
pub fn build_plugin(spec: &BuildSpec<'_>, dest: &Path) -> Result<BuildOutput, BuildError> {
    require_absent(dest)?;
    let parent = dest
        .parent()
        .ok_or_else(|| BuildError::invalid(dest, "the destination must have a parent directory"))?;
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    if spec.kind == SourceKind::BareSkill && !validate_package_name(spec.name) {
        return Err(BuildError::invalid(
            spec.tree,
            format!("invalid skill package name {:?}", spec.name),
        ));
    }

    let source = TreePaths::read(spec.tree)?;
    let stage = Stage::create(parent)?;
    let dir = stage.0.join("plugin");
    fs::create_dir(&dir).map_err(|error| BuildError::io(&dir, error))?;
    source.copy(spec.tree, &dir)?;
    for name in spec.without {
        exclude(&dir, name)?;
    }
    if spec.kind == SourceKind::BareSkill {
        if !dir.join("SKILL.md").is_file() {
            return Err(BuildError::invalid(
                spec.tree,
                "a bare skill requires SKILL.md at its root",
            ));
        }
        let wrapped = stage.0.join("bare-skill");
        fs::rename(&dir, &wrapped).map_err(|error| BuildError::io(&wrapped, error))?;
        let skills = dir.join("skills");
        fs::create_dir_all(&skills).map_err(|error| BuildError::io(&skills, error))?;
        let skill = skills.join(spec.name);
        fs::rename(&wrapped, &skill).map_err(|error| BuildError::io(&skill, error))?;
    }

    spec.rewrite.rewrite(&dir, &parts::parse(&dir)?)?;
    (spec.finish)(&dir)?;
    TreePaths::read(&dir)?;
    let parts = parts::parse(&dir)?;
    let entries = entries_from_dir(&dir).map_err(|error| BuildError::io(&dir, error))?;
    let generated_checksum = checksum(Domain::Tree, &entries).map_err(BuildError::Checksum)?;
    require_absent(dest)?;
    fs::rename(&dir, dest).map_err(|error| BuildError::io(dest, error))?;
    Ok(BuildOutput {
        generated_checksum,
        parts,
    })
}

fn require_absent(path: &Path) -> Result<(), BuildError> {
    match path.symlink_metadata() {
        Ok(_) => Err(BuildError::DestinationExists {
            path: path.to_owned(),
        }),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(BuildError::io(path, error)),
    }
}

struct Stage(PathBuf);

impl Stage {
    fn create(parent: &Path) -> Result<Self, BuildError> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let pid = std::process::id();
        let epoch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        #[cfg(not(unix))]
        builder.recursive(false);
        loop {
            let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!(".ks-plugin-{pid}-{epoch}-{sequence}"));
            match builder.create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(BuildError::io(&path, error)),
            }
        }
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Default)]
struct TreePaths {
    directories: Vec<PathBuf>,
    files: Vec<PathBuf>,
}

impl TreePaths {
    fn read(root: &Path) -> Result<Self, BuildError> {
        let mut tree = Self::default();
        let mut leaves = Vec::new();
        let mut total = 0;
        let mut pending = vec![(PathBuf::new(), String::new())];
        while let Some((relative, entry_name)) = pending.pop() {
            let path = if relative.as_os_str().is_empty() {
                root.to_owned()
            } else {
                root.join(&relative)
            };
            let meta = path
                .symlink_metadata()
                .map_err(|error| BuildError::io(&path, error))?;
            if parts::is_link(&meta) {
                return Err(BuildError::Symlink { path });
            }
            if meta.is_dir() {
                let children = fs::read_dir(&path).map_err(|error| BuildError::io(&path, error))?;
                let before = pending.len();
                for child in children {
                    let child = child.map_err(|error| BuildError::io(&path, error))?;
                    let name = child.file_name().into_string().map_err(|name| {
                        BuildError::invalid(
                            &child.path(),
                            format!("file name {name:?} must be UTF-8"),
                        )
                    })?;
                    let child_name = if entry_name.is_empty() {
                        name.clone()
                    } else {
                        format!("{entry_name}/{name}")
                    };
                    pending.push((relative.join(name), child_name));
                }
                if relative.as_os_str().is_empty() {
                    continue;
                }
                tree.directories.push(relative);
                if pending.len() != before {
                    continue;
                }
            } else if meta.is_file() && !relative.as_os_str().is_empty() {
                if tree.files.len() >= MAX_FILES {
                    return Err(BuildError::limit(&path, "20,000 files"));
                }
                if meta.len() > MAX_BYTES - total {
                    return Err(BuildError::limit(&path, "512 MiB"));
                }
                total += meta.len();
                tree.files.push(relative);
            } else {
                return Err(BuildError::invalid(
                    &path,
                    "expected a regular file or directory",
                ));
            }
            // A directory's name is checked through its leaves. Empty
            // directories act as leaves as well so none can bypass the policy.
            leaves.push(Entry {
                path: entry_name,
                kind: EntryKind::File,
                bytes: Vec::new(),
            });
        }
        check_entries(
            &leaves,
            NamePolicy::Host,
            Limits {
                max_entries: usize::MAX,
                ..Limits::default()
            },
        )
        .map_err(BuildError::Store)?;
        Ok(tree)
    }

    fn copy(&self, from: &Path, to: &Path) -> Result<(), BuildError> {
        for relative in &self.directories {
            let path = to.join(relative);
            fs::create_dir(&path).map_err(|error| BuildError::io(&path, error))?;
        }
        let mut remaining = MAX_BYTES;
        for relative in &self.files {
            let source = from.join(relative);
            let dest = to.join(relative);
            let input = File::open(&source).map_err(|error| BuildError::io(&source, error))?;
            #[cfg(unix)]
            let permissions = input
                .metadata()
                .map_err(|error| BuildError::io(&source, error))?
                .permissions();
            let mut output = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&dest)
                .map_err(|error| BuildError::io(&dest, error))?;
            let copied = io::copy(&mut input.take(remaining + 1), &mut output)
                .map_err(|error| BuildError::io(&dest, error))?;
            if copied > remaining {
                return Err(BuildError::limit(&source, "512 MiB"));
            }
            remaining -= copied;
            #[cfg(unix)]
            output
                .set_permissions(permissions)
                .map_err(|error| BuildError::io(&dest, error))?;
        }
        Ok(())
    }
}

fn exclude(dir: &Path, name: &str) -> Result<(), BuildError> {
    let matched = if name == "hooks" {
        exclude_hooks(dir)?
    } else if let Some(server) = name
        .strip_prefix("mcp:")
        .filter(|server| parts::valid_server_name(server))
    {
        exclude_mcp(dir, server)?
    } else if let Some((kind, part)) = name.split_once('/')
        && !part.is_empty()
        && !part.contains(['/', '\\', ':', '\0'])
        && !matches!(part, "." | "..")
    {
        let skill = kind == "skills";
        if !matches!(kind, "skills" | "commands" | "agents")
            || !parts::component_names(dir, kind, skill)?
                .iter()
                .any(|name| name == part)
        {
            false
        } else if skill {
            let path = dir.join(kind).join(part);
            remove(&path, fs::remove_dir_all(&path))?
        } else {
            let path = dir.join(kind).join(format!("{part}.md"));
            remove(&path, fs::remove_file(&path))?
        }
    } else {
        false
    };
    if matched {
        Ok(())
    } else {
        Err(BuildError::UnknownComponent {
            name: name.to_owned(),
        })
    }
}

fn exclude_hooks(dir: &Path) -> Result<bool, BuildError> {
    let hooks = dir.join("hooks");
    let mut matched = hooks.is_dir() && remove(&hooks, fs::remove_dir_all(&hooks))?;
    for (manifest, mut json) in parts::read_manifests(dir)? {
        if json.remove("hooks").is_some() {
            write_json(&dir.join(manifest), &json)?;
            matched = true;
        }
    }
    Ok(matched)
}

fn exclude_mcp(dir: &Path, server: &str) -> Result<bool, BuildError> {
    let mut manifests = parts::read_manifests(dir)?;
    let mut paths = BTreeSet::from(parts::MCP_FILES.map(str::to_owned));
    for (path, manifest) in &manifests {
        if let Some(Value::String(relative)) = manifest.get("mcpServers") {
            paths.insert(parts::component_path(&dir.join(path), relative)?);
        }
    }
    let mut deleted = BTreeSet::new();
    let mut matched = false;
    for path in paths {
        let Some(mut json) = parts::read_json(dir, &path)? else {
            continue;
        };
        let file = dir.join(&path);
        let servers = match json.get_mut("mcpServers") {
            Some(value) => value
                .as_object_mut()
                .ok_or_else(|| BuildError::invalid(&file, "mcpServers must be an object"))?,
            None => &mut json,
        };
        if servers.remove(server).is_none() {
            continue;
        }
        matched = true;
        if servers.is_empty() {
            remove(&file, fs::remove_file(&file))?;
            deleted.insert(path);
        } else {
            write_json(&file, &json)?;
        }
    }
    for (path, json) in &mut manifests {
        let disk = dir.join(path);
        match json.get_mut("mcpServers") {
            Some(Value::String(relative))
                if deleted.contains(&parts::component_path(&disk, relative)?) =>
            {
                json.remove("mcpServers");
            }
            Some(Value::Object(servers)) if servers.contains_key(server) => {
                servers.remove(server);
                matched = true;
            }
            _ => continue,
        }
        write_json(&disk, json)?;
    }
    Ok(matched)
}

fn write_json(path: &Path, json: &Map<String, Value>) -> Result<(), BuildError> {
    let bytes = serde_json::to_vec_pretty(json)
        .map_err(|error| BuildError::invalid(path, error.to_string()))?;
    fs::write(path, bytes).map_err(|error| BuildError::io(path, error))
}

fn remove(path: &Path, result: io::Result<()>) -> Result<bool, BuildError> {
    match result {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(BuildError::io(path, error)),
    }
}

#[cfg(test)]
mod tests;
