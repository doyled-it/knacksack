use std::{
    fs, io,
    path::{Path, PathBuf},
};

use crate::agents::{
    AdapterError, Agent, Desired, PackageOutcome, ScopeId,
    build::{self, BuildError, BuildSpec, FinishCtx, MarketplaceEntry, NoRewrite},
    marker::{KS_VERSION, OwnedPackage},
    state,
};
use crate::checksum::{Checksum, Domain, checksum, entries_from_dir};
use knacksack_index::executable::executable_parts_digest;

use super::files;

pub(super) const MANIFEST: &str = ".claude-plugin/marketplace.json";

pub(super) struct Stage(PathBuf);

pub(super) struct Built {
    pub packages: Vec<OwnedPackage>,
    pub outcomes: Vec<PackageOutcome>,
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
        scope: &ScopeId,
        desired: &Desired,
        previous: &[OwnedPackage],
        previous_dir: &Path,
    ) -> Result<Built, AdapterError> {
        let mut packages = Vec::with_capacity(desired.packages.len());
        let mut outcomes = Vec::with_capacity(desired.packages.len());
        for package in &desired.packages {
            let spec = BuildSpec {
                name: &package.name,
                version: package.version.as_ref(),
                agent: Agent::Claude,
                kind: package.kind,
                tree: &package.tree,
                without: &package.without,
                rewrite: &NoRewrite,
                finish: &validate_manifest,
            };
            let dest = self.0.join("plugins").join(&package.name);
            let checked = entries_from_dir(&package.tree)
                .map_err(|source| BuildError::Io {
                    path: package.tree.clone(),
                    source,
                })
                .and_then(|entries| checksum(Domain::Tree, &entries).map_err(BuildError::Checksum));
            let staged = match checked {
                Ok(actual) if actual != package.checksum => {
                    return Err(AdapterError::Conflict {
                        message: format!(
                            "store tree for {:?} changed after resolution",
                            package.name
                        ),
                    });
                }
                Ok(_) => build::build_plugin(&spec, &dest),
                Err(error) => Err(error),
            };
            let result = match staged {
                Ok(built) => {
                    package.check_built_parts(&built.parts)?;
                    if !built.parts.hooks.is_empty() || !built.parts.mcp.is_empty() {
                        let entries = entries_from_dir(&dest)
                            .map_err(|error| AdapterError::io(&dest, error))?;
                        let digest = executable_parts_digest(&entries)
                            .map_err(|error| AdapterError::io(&dest, error))?;
                        if package.approvals.iter().any(|approval| {
                            built
                                .parts
                                .hooks
                                .iter()
                                .chain(&built.parts.mcp)
                                .any(|part| part.kind == approval.kind && part.id == approval.id)
                                && approval.digest != digest
                        }) {
                            return Err(AdapterError::Conflict {
                                message: format!(
                                    "staged executable content for {:?} differs from its approval",
                                    package.name
                                ),
                            });
                        }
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
                        if retain(previous, &tree, &dest)? {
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
        Ok(Built { packages, outcomes })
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

fn retain(previous: &OwnedPackage, tree: &Path, dest: &Path) -> Result<bool, AdapterError> {
    let Some(expected) = &previous.generated_checksum else {
        return Ok(false);
    };
    if tree_checksum(tree).as_ref() != Ok(expected) {
        return Ok(false);
    }
    let built = build::build_plugin(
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

pub(super) fn tree_checksum(path: &Path) -> Result<Checksum, AdapterError> {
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
    let entries = entries_from_dir(path).map_err(|error| AdapterError::io(path, error))?;
    checksum(Domain::Tree, &entries).map_err(|error| AdapterError::io(path, error))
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

pub(super) fn has_executables(generation: &Path) -> bool {
    fs::read_dir(generation.join("plugins")).is_ok_and(|mut plugins| {
        plugins.any(|entry| {
            let Ok(entry) = entry else { return true };
            if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                return false;
            }
            crate::agents::parts::parse(&entry.path()).map_or(true, |parts| {
                !parts.hooks.is_empty() || !parts.mcp.is_empty()
            })
        })
    })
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
