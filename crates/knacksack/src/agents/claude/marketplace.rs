use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

use crate::agents::{
    AdapterError, AdapterWarning, Agent, AgentEnv, Desired, DesiredPackage, PackageOutcome,
    RestartCode, ScopeId,
    build::{self, BuildError, BuildSpec, CommandRewrite, FinishCtx, MarketplaceEntry, NoRewrite},
    marker::{KS_VERSION, OwnedPackage},
    state, tree_compare,
};
use crate::checksum::{
    Checksum, Domain, Entry, EntryKind, checksum, entries_from_dir, fold_package_path,
};
use crate::executable::{EntryFiles, executable_parts};

use super::files;

pub(super) const MANIFEST: &str = ".claude-plugin/marketplace.json";

pub(super) struct Stage(PathBuf);

pub(super) struct Built {
    pub packages: Vec<OwnedPackage>,
    pub outcomes: Vec<PackageOutcome>,
    pub warnings: Vec<AdapterWarning>,
}

impl Stage {
    pub fn new(parent: &Path, generation: u64) -> Result<Self, AdapterError> {
        let path = parent.join(format!(".marketplace-{generation}.stage"));
        remove_directory(&path)?;
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        #[cfg(not(unix))]
        builder.recursive(false);
        builder
            .create(&path)
            .map_err(|error| AdapterError::io(&path, error))?;
        Ok(Self(path))
    }

    pub fn build(
        &self,
        env: &AgentEnv,
        scope: &ScopeId,
        desired: &Desired,
        previous: &[OwnedPackage],
        previous_dir: &Path,
    ) -> Result<Built, AdapterError> {
        let mut packages = Vec::with_capacity(desired.packages.len());
        let mut outcomes = Vec::with_capacity(desired.packages.len());
        let mut warnings = Vec::new();
        for package in &desired.packages {
            let rewrite = package.sandbox.rewrite(Agent::Claude, None);
            let spec = build_spec(
                package,
                rewrite
                    .as_ref()
                    .map_or(&NoRewrite as &dyn CommandRewrite, |rewrite| rewrite),
            );
            let dest = self.0.join("plugins").join(&package.name);
            let source = entries_from_dir(&package.tree).map_err(|source| BuildError::Io {
                path: package.tree.clone(),
                source,
            });
            let staged = match source {
                Ok(entries) => {
                    verify_store_checksum(&package.tree, &package.checksum, &entries)?;
                    let has_executable_parts =
                        package.parts.for_agent(Agent::Claude).next().is_some();
                    if has_executable_parts {
                        let executable = executable_parts(&entries, &EntryFiles::new(&entries))
                            .map_err(|error| AdapterError::invalid_package(&package.name, error))?;
                        // Expected parts already reflect the tree exclusions, including
                        // removed Markdown containers. Use them to select lock approvals.
                        if package.approvals.iter().any(|approval| {
                            package
                                .parts
                                .for_agent(Agent::Claude)
                                .any(|part| part.kind == approval.kind && part.id == approval.id)
                                && !executable.parts.iter().any(|part| {
                                    approval.kind == part.kind.into()
                                        && approval.id == part.id
                                        && approval.digest == Checksum::from_digest(part.digest)
                                })
                        }) {
                            return Err(AdapterError::Conflict {
                                message: format!(
                                    "source executable content for {:?} differs from its approval",
                                    package.name
                                ),
                            });
                        }
                    }
                    let staged = build::build_plugin(&spec, &dest);
                    verify_store_after_copy(&package.tree, &package.checksum)?;
                    if has_executable_parts && staged.is_ok() {
                        verify_staged_files(&spec, entries, &dest)?;
                    }
                    staged
                }
                Err(error) => Err(error),
            };
            let result = match staged {
                Ok(built) => {
                    package.check_built_parts(&built.parts, Agent::Claude)?;
                    if !built.rewrite.unwrapped.is_empty() {
                        warnings.push(AdapterWarning::UnwrappedCommands {
                            package: package.name.clone(),
                            parts: built.rewrite.unwrapped,
                        });
                    }
                    let mut record = OwnedPackage::from_desired(scope, package, KS_VERSION)?;
                    record.generated_checksum = Some(built.generated_checksum);
                    packages.push(record);
                    Ok(())
                }
                Err(error) => {
                    if let Some(previous) =
                        previous.iter().find(|record| record.name == package.name)
                    {
                        let tree = previous_dir.join("plugins").join(&previous.name);
                        if retain(env, previous, &tree, &dest)? {
                            packages.push(previous.clone());
                        }
                    }
                    Err(error.to_string())
                }
            };
            outcomes.push(PackageOutcome {
                package: package.name.clone(),
                result,
            });
        }
        if !packages.is_empty() {
            let entries: Vec<_> = packages
                .iter()
                .map(|package| MarketplaceEntry {
                    name: package.name.clone(),
                    version: package.version.clone(),
                    relative_dir: Path::new("plugins").join(&package.name),
                })
                .collect();
            build::write_marketplace(Agent::Claude, &scope.marketplace_name(), &self.0, &entries)
                .map_err(|error| AdapterError::io(&self.0, error))?;
        }
        Ok(Built {
            packages,
            outcomes,
            warnings,
        })
    }

    pub fn publish(&self, destination: &Path) -> Result<(), AdapterError> {
        match destination.symlink_metadata() {
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(AdapterError::io(destination, error)),
            Ok(_) => {
                return Err(AdapterError::Conflict {
                    message: format!(
                        "marketplace generation already exists at {}",
                        destination.display()
                    ),
                });
            }
        }
        state::rename(&self.0, destination)
            .map_err(|error| AdapterError::io(destination, error))?;
        files::sync_dir(
            destination
                .parent()
                .expect("marketplace has a scope directory"),
        )
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn verify_store_checksum(
    path: &Path,
    expected: &Checksum,
    entries: &[Entry],
) -> Result<(), AdapterError> {
    let actual = checksum(Domain::Tree, entries).map_err(|error| AdapterError::io(path, error))?;
    if &actual != expected {
        return Err(AdapterError::Conflict {
            message: format!("store tree at {} changed after resolution", path.display()),
        });
    }
    Ok(())
}

fn verify_store_after_copy(path: &Path, expected: &Checksum) -> Result<(), AdapterError> {
    let entries = entries_from_dir(path).map_err(|error| AdapterError::Conflict {
        message: format!(
            "store tree at {} could not be re-read after copying ({error})",
            path.display()
        ),
    })?;
    verify_store_checksum(path, expected, &entries)
}

fn verify_staged_files(
    spec: &BuildSpec<'_>,
    mut expected: Vec<Entry>,
    dest: &Path,
) -> Result<(), AdapterError> {
    let exclusions = build::exclusions(spec.tree, spec.without)
        .map_err(|error| AdapterError::io(spec.tree, error))?;
    expected.retain(|entry| {
        !exclusions
            .removed
            .iter()
            .any(|path| Path::new(&entry.path).starts_with(path))
    });
    for entry in &mut expected {
        if let Some(json) = exclusions.json.get(Path::new(&entry.path)) {
            entry.bytes = build::json_bytes(Path::new(&entry.path), json)
                .map_err(|error| AdapterError::io(dest, error))?;
        }
    }
    spec.rewrite
        .rewrite_entries(spec.tree, &mut expected)
        .map_err(|error| AdapterError::io(dest, error))?;
    for entry in &mut expected {
        if spec.kind == crate::agents::PackageKind::BareSkill {
            let path = if fold_package_path(&entry.path) == "skill.md" {
                "SKILL.md"
            } else {
                &entry.path
            };
            entry.path = format!("skills/{}/{path}", spec.name);
        }
    }
    let mut actual = entries_from_dir(dest).map_err(|error| AdapterError::io(dest, error))?;
    let manifest = crate::agents::parts::MANIFESTS[0];
    if !expected.iter().any(|entry| entry.path == manifest) {
        // A generated manifest contributes no executable configuration.
        actual.retain(|entry| {
            !(entry.path == manifest
                && entry.kind == EntryKind::File
                && serde_json::from_slice::<serde_json::Value>(&entry.bytes).is_ok_and(|value| {
                    value.as_object().is_some_and(|object| {
                        object
                            .keys()
                            .all(|key| matches!(key.as_str(), "name" | "version" | "description"))
                    })
                }))
        });
    }
    expected.sort_unstable_by(|left, right| left.path.cmp(&right.path));
    actual.sort_unstable_by(|left, right| left.path.cmp(&right.path));
    if actual != expected {
        return Err(AdapterError::Conflict {
            message: format!(
                "staged files for {:?} differ from the approved source after exclusions",
                spec.name
            ),
        });
    }
    Ok(())
}

fn build_spec<'a>(package: &'a DesiredPackage, rewrite: &'a dyn CommandRewrite) -> BuildSpec<'a> {
    BuildSpec {
        name: &package.name,
        version: package.version.as_ref(),
        agent: Agent::Claude,
        kind: package.kind,
        tree: &package.tree,
        without: &package.without,
        rewrite,
        finish: &validate_manifest,
    }
}

pub(crate) fn build_expected(package: &DesiredPackage, dest: &Path) -> Result<(), AdapterError> {
    let rewrite = package.sandbox.rewrite(Agent::Claude, None);
    let rewrite = rewrite
        .as_ref()
        .map_or(&NoRewrite as &dyn CommandRewrite, |rewrite| rewrite);
    build::build_plugin(&build_spec(package, rewrite), dest)
        .map(|_| ())
        .map_err(|error| AdapterError::io(dest, error))
}

fn validate_manifest(ctx: FinishCtx<'_>) -> Result<(), BuildError> {
    let path = ctx.dir.join(".claude-plugin/plugin.json");
    let bytes = fs::read(&path).map_err(|source| BuildError::Io {
        path: path.clone(),
        source,
    })?;
    let manifest: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|error| BuildError::InvalidTree {
            path: path.clone(),
            cause: error.to_string(),
        })?;
    if manifest["name"].as_str() != Some(ctx.name) {
        return Err(BuildError::InvalidTree {
            path,
            cause: format!("plugin name must match package name {:?}", ctx.name),
        });
    }
    Ok(())
}

fn retain(
    env: &AgentEnv,
    previous: &OwnedPackage,
    tree: &Path,
    dest: &Path,
) -> Result<bool, AdapterError> {
    let Some(expected) = &previous.generated_checksum else {
        return Ok(false);
    };
    let Ok((true, skipped)) = check_generated(env, tree, previous) else {
        return Ok(false);
    };
    let built = build::build_retained(
        &BuildSpec {
            name: &previous.name,
            version: previous.version.as_ref(),
            agent: Agent::Claude,
            kind: crate::agents::PackageKind::Plugin,
            tree,
            without: &[],
            rewrite: &NoRewrite,
            finish: &validate_manifest,
        },
        dest,
        &skipped,
    )
    .map_err(|error| AdapterError::io(dest, error))?;
    if built.generated_checksum != *expected {
        return Err(AdapterError::Conflict {
            message: format!(
                "retained plugin {:?} changed while being copied",
                previous.name
            ),
        });
    }
    Ok(true)
}

fn check_generated_directory(path: &Path) -> Result<(), AdapterError> {
    for directory in path.ancestors().take(3) {
        let metadata = directory
            .symlink_metadata()
            .map_err(|error| AdapterError::io(directory, error))?;
        if !metadata.is_dir() || crate::agents::parts::is_link(&metadata) {
            return Err(AdapterError::io(
                directory,
                "expected a generated directory",
            ));
        }
    }
    Ok(())
}

pub(super) fn check_generated(
    env: &AgentEnv,
    path: &Path,
    package: &OwnedPackage,
) -> Result<(bool, BTreeSet<String>), AdapterError> {
    check_generated_directory(path)?;
    let (actual, skipped) = tree_compare::generated_checksum(env, path, package)?;
    Ok((
        actual.is_some() && actual == package.generated_checksum,
        skipped,
    ))
}

pub(super) fn prune(parent: &Path, committed: u64, attempted: u64) -> Result<(), AdapterError> {
    prune_through(parent, committed.saturating_sub(1), attempted)
}

pub(super) fn remove_all(parent: &Path) -> Result<(), AdapterError> {
    prune_through(parent, u64::MAX, u64::MAX)
}

fn prune_through(parent: &Path, committed: u64, attempted: u64) -> Result<(), AdapterError> {
    for entry in fs::read_dir(parent).map_err(|error| AdapterError::io(parent, error))? {
        let entry = entry.map_err(|error| AdapterError::io(parent, error))?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let (generation, through) = if let Some(generation) = name.strip_prefix("marketplace-") {
            (generation, committed)
        } else if let Some(generation) = name
            .strip_prefix(".marketplace-")
            .and_then(|name| name.strip_suffix(".stage"))
        {
            (generation, attempted)
        } else {
            continue;
        };
        if let Ok(number) = generation.parse::<u64>()
            && number.to_string() == generation
            && number > 0
            && number <= through
        {
            remove_directory(&entry.path())?;
        }
    }
    Ok(())
}

pub(super) fn stray_stages(parent: &Path) -> Result<Vec<PathBuf>, AdapterError> {
    let entries = match fs::read_dir(parent) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(AdapterError::io(parent, error)),
    };
    let mut stages = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| AdapterError::io(parent, error))?;
        let name = entry.file_name();
        if let Some(generation) = name
            .to_str()
            .and_then(|name| name.strip_prefix(".marketplace-")?.strip_suffix(".stage"))
            && generation
                .parse::<u64>()
                .is_ok_and(|number| number > 0 && number.to_string() == generation)
            && entry
                .file_type()
                .map_err(|error| AdapterError::io(&entry.path(), error))?
                .is_dir()
        {
            stages.push(entry.path());
        }
    }
    stages.sort();
    Ok(stages)
}

pub(super) fn remove_stray_stages(parent: &Path) -> Result<(), AdapterError> {
    for stage in stray_stages(parent)? {
        remove_directory(&stage)?;
    }
    Ok(())
}

pub(super) fn restart_code(generation: &Path) -> Option<RestartCode> {
    fs::read_dir(generation.join("plugins"))
        .ok()?
        .filter_map(|entry| {
            let Ok(entry) = entry else {
                return Some(RestartCode::HookOrMcp);
            };
            if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                return None;
            }
            crate::agents::parts::parse(&entry.path()).map_or(
                Some(RestartCode::HookOrMcp),
                |parts| {
                    parts
                        .for_agent(Agent::Claude)
                        .map(|part| RestartCode::for_kind(part.kind))
                        .max()
                },
            )
        })
        .max()
}

fn remove_directory(path: &Path) -> Result<(), AdapterError> {
    let metadata = match path.symlink_metadata() {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(AdapterError::io(path, error)),
    };
    if !metadata.is_dir() || crate::agents::parts::is_link(&metadata) {
        return Err(AdapterError::io(path, "expected a marketplace directory"));
    }
    fs::remove_dir_all(path).map_err(|error| AdapterError::io(path, error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn post_copy_source_check_detects_a_changed_tree() {
        let tree = tempfile::tempdir().unwrap();
        let file = tree.path().join("SKILL.md");
        fs::write(&file, "before copy").unwrap();
        let expected = checksum(Domain::Tree, &entries_from_dir(tree.path()).unwrap()).unwrap();
        let staged = tempfile::tempdir().unwrap();
        let copied = staged.path().join("SKILL.md");
        fs::copy(&file, &copied).unwrap();
        fs::write(&file, "after copy").unwrap();
        assert!(matches!(
            verify_store_after_copy(tree.path(), &expected),
            Err(AdapterError::Conflict { .. })
        ));
        assert_eq!(fs::read_to_string(copied).unwrap(), "before copy");
    }
}
