//! Build the plugin directory that an agent will load.

use std::collections::BTreeSet;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use knacksack_index::{
    Agent,
    executable::{ExecutableParts, PartKind, PartSource, module_path},
    names::validate_package_name,
};
use semver::Version;
use serde_json::{Value, json};

use super::{
    parts::{self, PartsError, View},
    state::rename,
    types::{PackageKind, PartId, Parts},
};
use crate::ExitCode;
use crate::checksum::{
    Checksum, ChecksumError, Domain, Entry, EntryKind, checksum, entries_from_dir,
    fold_package_path,
};
use crate::output::diagnostic::Diagnostic;
use crate::store::{Limits, NamePolicy, StoreError, policy::check_entries};

mod rewrite;
pub(crate) use rewrite::{SandboxRewrite, eligible_part, unwrapped_reason, uses_launcher};

const MAX_FILES: usize = 20_000;
const MAX_BYTES: u64 = 512 * 1024 * 1024;

/// Inputs to one plugin build.
pub struct BuildSpec<'a> {
    /// Validated package name.
    pub name: &'a str,
    /// Locked version, if present.
    pub version: Option<&'a Version>,
    /// Agent whose plugin manifest is required.
    pub agent: Agent,
    /// Layout of the source package.
    pub kind: PackageKind,
    /// Store directory containing the package files.
    pub tree: &'a Path,
    /// Components to omit, with duplicate entries treated as one.
    pub without: &'a [String],
    /// Hook and MCP command transformation.
    pub rewrite: &'a dyn CommandRewrite,
    /// Agent-specific work performed inside the staged plugin.
    pub finish: &'a dyn Fn(FinishCtx<'_>) -> Result<(), BuildError>,
}

/// Package details and staged files passed to the finish callback.
pub struct FinishCtx<'a> {
    /// Package name.
    pub name: &'a str,
    /// Locked version, if present.
    pub version: Option<&'a Version>,
    /// Layout of the source package.
    pub kind: PackageKind,
    /// Component IDs after exclusions and command rewriting.
    pub parts: &'a Parts,
    /// Staged plugin directory.
    pub dir: &'a Path,
}

/// Details of the plugin published by a successful build.
#[derive(Debug)]
pub struct BuildOutput {
    /// Checksum of the complete generated tree.
    pub generated_checksum: Checksum,
    /// Parts in the completed plugin.
    pub parts: Parts,
    /// Result of transforming commands in the generated copy.
    pub rewrite: RewriteResult,
}

/// Declared commands that could not be wrapped during a build.
#[derive(Debug, Default)]
pub struct RewriteResult {
    /// Parts kept as authored, with the reason each could not use the launcher.
    pub unwrapped: Vec<UnwrappedPart>,
}

/// A part kept in its original form by the command rewriter.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UnwrappedPart {
    /// The part's lock identity.
    pub part: PartId,
    /// The restriction that prevents wrapping this part.
    pub reason: UnwrappedReason,
}

/// Reason a declared part keeps its original command.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UnwrappedReason {
    /// The agent cannot substitute user configuration in encoded shell text.
    UserConfigInEncodedCommand,
}

/// A hook for transforming executable commands in the staged plugin.
pub trait CommandRewrite {
    /// Rewrite commands in the directory using the supplied component IDs.
    fn rewrite(&self, dir: &Path, parts: &Parts) -> Result<RewriteResult, BuildError>;

    /// Apply the same transformation to the approved bytes for staged-copy verification.
    fn rewrite_entries(&self, _dir: &Path, _entries: &mut [Entry]) -> Result<(), BuildError> {
        Ok(())
    }
}

/// Leave commands as provided by the package.
pub struct NoRewrite;

impl CommandRewrite for NoRewrite {
    fn rewrite(&self, _: &Path, _: &Parts) -> Result<RewriteResult, BuildError> {
        Ok(RewriteResult::default())
    }
}

/// A checked plugin generated under a marketplace root.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MarketplaceEntry {
    /// Plugin name.
    pub name: String,
    /// Locked version, if present.
    pub version: Option<Version>,
    /// Plugin location relative to the marketplace root.
    pub relative_dir: PathBuf,
}

/// Why a plugin or marketplace could not be generated.
#[derive(Debug)]
pub enum BuildError {
    /// Publishing would overwrite a destination.
    DestinationExists {
        /// Existing destination.
        path: PathBuf,
    },
    /// A source or generated entry is a symlink.
    Symlink {
        /// Path to the symlink.
        path: PathBuf,
    },
    /// A requested exclusion did not match a component.
    UnknownComponent {
        /// Exclusion from the package request.
        name: String,
    },
    /// A file or path does not meet the layout requirements.
    InvalidTree {
        /// Invalid file or path.
        path: PathBuf,
        /// Reason the entry was refused.
        cause: String,
    },
    /// The tree exceeds a size or file count limit.
    Limit {
        /// Entry being inspected when the limit was exceeded.
        path: PathBuf,
        /// Limit enforced by the build.
        limit: &'static str,
    },
    /// Filesystem operation failed.
    Io {
        /// Affected path.
        path: PathBuf,
        /// Operating system error.
        source: io::Error,
    },
    /// Package path policy rejected the tree.
    Store(StoreError),
    /// Components could not be parsed.
    Parts(PartsError),
    /// Generated files could not be checksummed.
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
    build_retained(spec, dest, &BTreeSet::new())
}

/// Copy a previously checked generation without carrying its runtime caches forward.
pub(super) fn build_retained(
    spec: &BuildSpec<'_>,
    dest: &Path,
    skipped: &BTreeSet<String>,
) -> Result<BuildOutput, BuildError> {
    require_absent(dest)?;
    let parent = dest
        .parent()
        .ok_or_else(|| BuildError::invalid(dest, "the destination must have a parent directory"))?;
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    if !validate_package_name(spec.name) {
        return Err(BuildError::invalid(
            spec.tree,
            format!("invalid package name {:?}", spec.name),
        ));
    }

    fs::create_dir_all(parent).map_err(|error| BuildError::io(parent, error))?;
    sweep_stages(parent)?;
    let source = TreePaths::read_ignoring(spec.tree, skipped)?;
    let excluded = exclusions(spec.tree, spec.without)?;
    let stage = Stage::create(parent)?;
    let dir = stage.0.join("plugin");
    fs::create_dir(&dir).map_err(|error| BuildError::io(&dir, error))?;
    source.copy(spec.tree, &dir)?;
    for path in &excluded.removed {
        let path = dir.join(path);
        if path.is_dir() {
            fs::remove_dir_all(&path).map_err(|error| BuildError::io(&path, error))?;
        } else if path.is_file() {
            fs::remove_file(&path).map_err(|error| BuildError::io(&path, error))?;
        }
    }
    for (path, json) in &excluded.json {
        let path = dir.join(path);
        if path.is_file() {
            write_json(&path, json)?;
        }
    }
    let rewrite = spec.rewrite.rewrite(&dir, &parts::parse(&dir)?)?;
    let original_skill = if spec.kind == PackageKind::BareSkill {
        let original_skill = root_skill_file(&dir)?.ok_or_else(|| {
            BuildError::invalid(spec.tree, "a bare skill requires SKILL.md at its root")
        })?;
        if original_skill != "SKILL.md" {
            let temporary = stage.0.join("root-skill.md");
            let canonical = dir.join("SKILL.md");
            rename(&dir.join(&original_skill), &temporary)
                .map_err(|error| BuildError::io(&temporary, error))?;
            rename(&temporary, &canonical).map_err(|error| BuildError::io(&canonical, error))?;
        }
        let wrapped = stage.0.join("bare-skill");
        rename(&dir, &wrapped).map_err(|error| BuildError::io(&wrapped, error))?;
        let skills = dir.join("skills");
        fs::create_dir_all(&skills).map_err(|error| BuildError::io(&skills, error))?;
        let skill = skills.join(spec.name);
        rename(&wrapped, &skill).map_err(|error| BuildError::io(&skill, error))?;
        Some(original_skill)
    } else {
        None
    };

    ensure_manifest(spec, &dir)?;
    let rewritten = parts::parse(&dir)?;
    (spec.finish)(FinishCtx {
        name: spec.name,
        version: spec.version,
        kind: spec.kind,
        parts: &rewritten,
        dir: &dir,
    })?;
    let tree = TreePaths::read(&dir)?;
    let mut parts = parts::parse(&dir)?;
    if let Some(original_skill) = original_skill {
        let prefix = format!("skills/{}/", spec.name);
        for hook in &mut parts.hooks {
            if let Some(original) = hook.id.strip_prefix(&prefix) {
                hook.id = if let Some(suffix) = original.strip_prefix("SKILL.md:") {
                    format!("{original_skill}:{suffix}")
                } else {
                    original.to_owned()
                };
            }
        }
    }
    tree.sync_files(&dir)?;
    let entries = entries_from_dir(&dir).map_err(|error| BuildError::io(&dir, error))?;
    let generated_checksum = checksum(Domain::Tree, &entries).map_err(BuildError::Checksum)?;
    require_absent(dest)?;
    rename(&dir, dest).map_err(|error| BuildError::io(dest, error))?;
    Ok(BuildOutput {
        generated_checksum,
        parts,
        rewrite,
    })
}

/// Read the parts of a plugin tree after exclusions without creating a copy.
///
/// For a bare skill wrapper, use `BuildSpec::expected_parts` to include the
/// generated skill name.
pub fn parts_after_without(tree: &Path, without: &[String]) -> Result<Parts, BuildError> {
    TreePaths::read(tree)?;
    Ok(exclusions(tree, without)?.parse()?)
}

/// Read the commands or URLs of executable parts that survive exclusions.
pub(crate) fn commands_after_without(
    tree: &Path,
    without: &[String],
) -> Result<Vec<parts::ExecutableCommand>, BuildError> {
    Ok(exclusions(tree, without)?.executable_commands()?)
}

/// Read the executable digests of the file view left after exclusions.
pub(crate) fn executable_after_without(
    tree: &Path,
    without: &[String],
) -> Result<ExecutableParts, BuildError> {
    Ok(exclusions(tree, without)?.executable()?)
}

pub(crate) fn package_kind(is_file: impl Fn(&str) -> bool) -> PackageKind {
    if !parts::MANIFESTS.into_iter().any(&is_file) && is_file("SKILL.md") {
        PackageKind::BareSkill
    } else {
        PackageKind::Plugin
    }
}

pub(crate) fn root_skill_file(root: &Path) -> Result<Option<String>, PartsError> {
    View::new(root).file_path("SKILL.md").map_err(|error| {
        if error.is_symlink() {
            error.relative_to(root)
        } else {
            error
        }
    })
}

pub(crate) fn validate_root_skill_entry(entries: &[Entry]) -> Result<(), PartsError> {
    if let Some(entry) = entries
        .iter()
        .find(|entry| fold_package_path(&entry.path) == "skill.md")
    {
        parts::reject_symlink(Path::new(&entry.path), entry.kind == EntryKind::Symlink)?;
    }
    Ok(())
}

pub(crate) fn package_kind_on_disk(root: &Path) -> Result<PackageKind, PartsError> {
    if root_skill_file(root)?.is_none() {
        return Ok(PackageKind::Plugin);
    }
    let view = View::new(root);
    for manifest in parts::MANIFESTS {
        if view.file_path(manifest)?.is_some() {
            return Ok(PackageKind::Plugin);
        }
    }
    Ok(PackageKind::BareSkill)
}

pub(crate) fn part_survives_wrapping(kind: PackageKind, source: PartSource) -> bool {
    kind == PackageKind::Plugin || source == PartSource::SkillFrontmatterHook
}

impl BuildSpec<'_> {
    /// Preview parts after exclusions and wrapping, before callbacks.
    pub fn expected_parts(&self) -> Result<Parts, BuildError> {
        if self.kind == PackageKind::Plugin {
            return parts_after_without(self.tree, self.without);
        }
        TreePaths::read(self.tree)?;
        let view = exclusions(self.tree, self.without)?;
        if !validate_package_name(self.name) || view.file_path("SKILL.md")?.is_none() {
            return Err(BuildError::invalid(
                self.tree,
                "a bare skill requires a valid package name and SKILL.md at its root",
            ));
        }
        let mut parts = view.parse()?;
        parts
            .hooks
            .retain(|part| part_survives_wrapping(self.kind, part.source));
        Ok(Parts {
            skills: vec![self.name.into()],
            hooks: parts.hooks,
            ..Parts::default()
        })
    }
}

fn ensure_manifest(spec: &BuildSpec<'_>, dir: &Path) -> Result<(), BuildError> {
    let relative = match spec.agent {
        Agent::Claude => parts::MANIFESTS[0],
        Agent::Codex => parts::MANIFESTS[1],
    };
    let path = dir.join(relative);
    if path.exists() {
        return Ok(());
    }
    let description = if spec.kind == PackageKind::BareSkill {
        crate::author::read_skill(&dir.join("skills").join(spec.name).join("SKILL.md"))
            .ok()
            .map(|skill| skill.description)
    } else {
        plugin_description(dir)?
    };
    let mut manifest = json!({"name": spec.name});
    if let Some(version) = spec.version {
        manifest["version"] = json!(version.to_string());
    }
    if let Some(description) = description {
        manifest["description"] = json!(description);
    }
    write_json(&path, &manifest)
}

fn plugin_description(dir: &Path) -> Result<Option<String>, BuildError> {
    Ok(View::new(dir)
        .manifests()?
        .into_iter()
        .find_map(|(_, manifest)| {
            manifest
                .get("description")
                .and_then(Value::as_str)
                .map(str::to_owned)
        }))
}

/// Write the selected agent's marketplace manifest with stable entry order.
pub fn write_marketplace(
    agent: Agent,
    marketplace_name: &str,
    root: &Path,
    entries: &[MarketplaceEntry],
) -> Result<(), BuildError> {
    let mut plugins = Vec::with_capacity(entries.len());
    let mut entries: Vec<_> = entries.iter().collect();
    entries.sort_by(|left, right| left.name.cmp(&right.name));
    for entry in entries {
        let mut segments = Vec::new();
        for component in entry.relative_dir.components() {
            match component {
                std::path::Component::Normal(name) => {
                    let name = name
                        .to_str()
                        .filter(|name| !name.contains(['\\', ':']))
                        .ok_or_else(|| {
                            BuildError::invalid(
                                &entry.relative_dir,
                                "invalid marketplace plugin path",
                            )
                        })?;
                    segments.push(name);
                }
                std::path::Component::CurDir if segments.is_empty() => (),
                _ => {
                    return Err(BuildError::invalid(
                        &entry.relative_dir,
                        "marketplace plugin paths must be relative to the marketplace",
                    ));
                }
            }
        }
        if segments.is_empty() || !validate_package_name(&entry.name) {
            return Err(BuildError::invalid(
                &entry.relative_dir,
                "a marketplace plugin requires a valid name and relative directory",
            ));
        }
        let source = format!("./{}", segments.join("/"));
        let plugin = match agent {
            Agent::Claude => {
                let dir = root.join(&entry.relative_dir);
                let description = match dir
                    .try_exists()
                    .map_err(|error| BuildError::io(&dir, error))?
                {
                    true => plugin_description(&dir)?.unwrap_or_else(|| entry.name.clone()),
                    false => entry.name.clone(),
                };
                let mut plugin =
                    json!({"name": entry.name, "source": source, "description": description});
                if let Some(version) = &entry.version {
                    plugin["version"] = json!(version.to_string());
                }
                plugin
            }
            Agent::Codex => json!({
                "name": entry.name,
                "source": {"source": "local", "path": source},
                "policy": {"installation": "AVAILABLE", "authentication": "ON_INSTALL"},
                "category": "Productivity",
            }),
        };
        plugins.push(plugin);
    }
    let (path, manifest) = match agent {
        Agent::Claude => (
            root.join(".claude-plugin").join("marketplace.json"),
            json!({"name": marketplace_name, "owner": {"name": "knacksack"}, "plugins": plugins}),
        ),
        Agent::Codex => (
            root.join(".agents")
                .join("plugins")
                .join("marketplace.json"),
            json!({"name": marketplace_name, "plugins": plugins}),
        ),
    };
    write_json(&path, &manifest)
}

fn sweep_stages(parent: &Path) -> Result<(), BuildError> {
    let entries = fs::read_dir(parent).map_err(|error| BuildError::io(parent, error))?;
    for entry in entries {
        let entry = entry.map_err(|error| BuildError::io(parent, error))?;
        if !entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with(".ks-plugin-"))
        {
            continue;
        }
        let path = entry.path();
        let meta = match path.symlink_metadata() {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(BuildError::io(&path, error)),
        };
        if meta.is_dir()
            && !parts::is_link(&meta)
            && meta
                .modified()
                .ok()
                .and_then(|time| time.elapsed().ok())
                .is_some_and(|age| age > Duration::from_secs(3600))
        {
            match fs::remove_dir_all(&path) {
                Ok(()) => (),
                Err(error) if error.kind() == io::ErrorKind::NotFound => (),
                Err(error) => return Err(BuildError::io(&path, error)),
            }
        }
    }
    Ok(())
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
        Self::read_ignoring(root, &BTreeSet::new())
    }

    fn read_ignoring(root: &Path, skipped: &BTreeSet<String>) -> Result<Self, BuildError> {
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
                if skipped.contains(&entry_name) {
                    continue;
                }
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

    fn sync_files(&self, dir: &Path) -> Result<(), BuildError> {
        for relative in &self.files {
            let path = dir.join(relative);
            OpenOptions::new()
                .read(true)
                .write(cfg!(windows))
                .open(&path)
                .and_then(|file| file.sync_all())
                .map_err(|error| BuildError::io(&path, error))?;
        }
        Ok(())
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

pub(super) fn exclusions<'a>(root: &'a Path, without: &[String]) -> Result<View<'a>, BuildError> {
    let mut view = View::new(root);
    let original = (!without.is_empty())
        .then(|| view.executable())
        .transpose()?;
    for name in without.iter().collect::<BTreeSet<_>>() {
        if !exclude(&mut view, name, original.as_ref())? && !name.starts_with("hook:") {
            return Err(BuildError::UnknownComponent { name: name.clone() });
        }
    }
    Ok(view)
}

/// Review each selector against the original tree, then find files left by all selectors.
pub(crate) fn inspect_exclusions<'a>(
    root: &Path,
    without: &'a [String],
) -> Result<(Vec<&'a str>, BTreeSet<PathBuf>), BuildError> {
    let mut unmatched = Vec::new();
    let mut view = View::new(root);
    let original = (!without.is_empty())
        .then(|| view.executable())
        .transpose()?;
    for selector in without.iter().collect::<BTreeSet<_>>() {
        if !exclude(&mut View::new(root), selector, original.as_ref())? {
            unmatched.push(selector.as_str());
        }
        exclude(&mut view, selector, original.as_ref())?;
    }
    let mut markdown = BTreeSet::new();
    if let Some(path) = view.file_path("SKILL.md")? {
        markdown.insert(PathBuf::from(path));
    }
    for kind in ["skills", "commands", "agents"] {
        let skills = kind == "skills";
        for name in view.component_names(kind, skills)? {
            let path = if skills {
                Path::new(kind).join(name).join("SKILL.md")
            } else {
                Path::new(kind).join(format!("{name}.md"))
            };
            markdown.insert(path);
        }
    }
    Ok((unmatched, markdown))
}

fn exclude(
    view: &mut View<'_>,
    name: &str,
    original: Option<&ExecutableParts>,
) -> Result<bool, BuildError> {
    let matched = if name == "hooks" {
        exclude_hooks(view)?
    } else if matches!(name, "commands" | "agents") {
        match view.loader_path(name)? {
            Some(path) if !view.component_names(&path, false)?.is_empty() => {
                view.removed.insert(path.into())
            }
            _ => false,
        }
    } else if let Some(event) = name.strip_prefix("hook:") {
        view.exclude_hook_event(event)?
    } else if let Some(server) = name
        .strip_prefix("mcp:")
        .filter(|server| parts::valid_server_name(server))
    {
        exclude_mcp(view, server)?
    } else if let Some((kind, id)) = name.split_once(':')
        && let Some(kind) = match kind {
            "lsp" => Some(PartKind::Lsp),
            "monitor" => Some(PartKind::Monitor),
            "module" => Some(PartKind::Module),
            "setting" => Some(PartKind::Setting),
            _ => None,
        }
    {
        exclude_executable(
            view,
            original.expect("selectors have an original part list"),
            kind,
            id,
        )?
    } else if let Some((kind, part)) = name.split_once('/')
        && !part.is_empty()
        && !part.contains(['/', '\\', ':', '\0'])
        && !matches!(part, "." | "..")
    {
        let requested = match kind {
            "skills" => format!("skills/{part}/SKILL.md"),
            "commands" | "agents" => format!("{kind}/{part}.md"),
            _ => return Ok(false),
        };
        match view.loader_path(&requested)? {
            Some(path)
                if view
                    .metadata(Path::new(&path))?
                    .is_some_and(|meta| meta.is_file()) =>
            {
                let path = PathBuf::from(path);
                let removed = if kind == "skills" {
                    path.parent().expect("skill directory").to_owned()
                } else {
                    path
                };
                view.removed.insert(removed)
            }
            _ => false,
        }
    } else {
        false
    };
    Ok(matched)
}

fn exclude_hooks(view: &mut View<'_>) -> Result<bool, BuildError> {
    let mut matched = false;
    if let Some(hooks) = view.loader_path("hooks")? {
        let hooks = PathBuf::from(hooks);
        matched =
            view.metadata(&hooks)?.is_some_and(|meta| meta.is_dir()) && view.removed.insert(hooks);
    }
    for (manifest, mut json) in view.manifests()? {
        if json.shift_remove("hooks").is_some() {
            view.json.insert(manifest.into(), Value::Object(json));
            matched = true;
        }
    }
    Ok(matched)
}

fn exclude_mcp(view: &mut View<'_>, server: &str) -> Result<bool, BuildError> {
    let dir = view.root;
    let mut manifests = view.manifests()?;
    let mut paths = BTreeSet::from(parts::MCP_FILES.map(str::to_owned));
    for (path, manifest) in &manifests {
        if let Some(Value::String(relative)) = manifest.get("mcpServers") {
            paths.insert(parts::component_path(&dir.join(path), relative)?);
        }
    }
    let paths = paths
        .into_iter()
        .map(|path| view.loader_path(&path))
        .collect::<Result<BTreeSet<_>, _>>()?;
    let mut deleted = BTreeSet::new();
    let mut matched = false;
    for path in paths.into_iter().flatten() {
        let Some(mut json) = view.read_json(&path)? else {
            continue;
        };
        let file = dir.join(&path);
        let servers = match json.get_mut("mcpServers") {
            Some(value) => value
                .as_object_mut()
                .ok_or_else(|| BuildError::invalid(&file, "mcpServers must be an object"))?,
            None => &mut json,
        };
        if servers.shift_remove(server).is_none() {
            continue;
        }
        matched = true;
        if servers.is_empty() {
            view.removed.insert(PathBuf::from(&path));
            deleted.insert(fold_package_path(&path));
        } else {
            view.json.insert(path.into(), Value::Object(json));
        }
    }
    for (path, json) in &mut manifests {
        let disk = dir.join(path.as_str());
        match json.get_mut("mcpServers") {
            Some(Value::String(relative))
                if deleted
                    .contains(&fold_package_path(&parts::component_path(&disk, relative)?)) =>
            {
                json.shift_remove("mcpServers");
            }
            Some(Value::Object(servers)) if servers.contains_key(server) => {
                servers.shift_remove(server);
                matched = true;
            }
            _ => continue,
        }
        view.json.insert(
            PathBuf::from(path.as_str()),
            Value::Object(std::mem::take(json)),
        );
    }
    Ok(matched)
}

fn exclude_executable(
    view: &mut View<'_>,
    original: &ExecutableParts,
    kind: PartKind,
    id: &str,
) -> Result<bool, PartsError> {
    let Some(part) = original
        .parts
        .iter()
        .find(|part| part.kind == kind && part.id == id)
    else {
        return Ok(false);
    };
    for path in &part.definition_paths {
        let Some(mut json) = view.read_json_value(path)? else {
            continue;
        };
        let is_manifest = parts::MANIFESTS.contains(&fold_package_path(path).as_str());
        match kind {
            PartKind::Lsp => {
                if is_manifest {
                    if let Some(servers) = json.get_mut("lspServers") {
                        if let Some(entries) = servers.as_array_mut() {
                            for entry in entries {
                                remove_key(entry, id);
                            }
                        } else {
                            remove_key(servers, id);
                        }
                    }
                } else if let Some(servers) = json.get_mut("lspServers") {
                    remove_key(servers, id);
                } else {
                    remove_key(&mut json, id);
                }
            }
            PartKind::Monitor => {
                if let Some(monitors) = json.get_mut("monitors") {
                    remove_monitor(monitors, id);
                } else if !is_manifest {
                    remove_monitor(&mut json, id);
                }
                if is_manifest
                    && let Some(monitors) = json
                        .get_mut("experimental")
                        .and_then(|value| value.get_mut("monitors"))
                {
                    remove_monitor(monitors, id);
                }
            }
            PartKind::Module => {
                if let Some(modules) = json.get_mut("modules").and_then(Value::as_array_mut) {
                    modules.retain(|value| {
                        value.as_str().is_none_or(|relative| {
                            !module_path(path, relative).is_ok_and(|resolved| resolved == id)
                        })
                    });
                }
            }
            PartKind::Setting => remove_key(&mut json, id),
            PartKind::Hook | PartKind::Mcp => {
                unreachable!("these parts have their own exclusion paths")
            }
        }
        view.json.insert(path.into(), json);
    }
    Ok(true)
}

fn remove_key(value: &mut Value, key: &str) {
    if let Some(object) = value.as_object_mut() {
        object.shift_remove(key);
    }
}

fn remove_monitor(value: &mut Value, name: &str) {
    if let Some(monitors) = value.as_array_mut() {
        monitors.retain(|monitor| monitor["name"].as_str() != Some(name));
    }
}

pub(super) fn json_bytes(path: &Path, json: &impl serde::Serialize) -> Result<Vec<u8>, BuildError> {
    let mut bytes = serde_json::to_vec_pretty(json)
        .map_err(|error| BuildError::invalid(path, error.to_string()))?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn write_json(path: &Path, json: &impl serde::Serialize) -> Result<(), BuildError> {
    let bytes = json_bytes(path, json)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| BuildError::io(parent, error))?;
    }
    super::state::atomic_write(path, &bytes).map_err(|error| BuildError::io(path, error))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod rewrite_tests;
