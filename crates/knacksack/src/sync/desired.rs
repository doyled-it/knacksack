//! Build adapter inputs from the same set of locked packages in both modes.

use std::{collections::BTreeMap, path::Path};

use crate::{
    agents::{
        AdapterError, Agent, Desired, DesiredPackage, PackageKind, build,
        codex::has_multiple_hook_files, parts::MANIFESTS, support::loadable,
    },
    checksum::{Domain, EntryKind, checksum, entries_from_dir},
    executable::executable_parts_digest,
    lock::{Approval, Lock, LockedPackage, powers_digest},
    manifest,
    store::Store,
};

use super::session::{Kinds, SkipReason, Skips};

/// Select inputs for fingerprint comparison or for materialisation.
pub enum Mode<'a> {
    /// Use the layouts recorded in the stamp, with empty parts and approvals.
    Light(&'a Kinds),
    /// Read the package layout and parts for planning without checking approvals.
    Preview,
    /// Read the tree and verify approvals for surviving executable parts.
    Full,
}

/// Whether the package targets this agent.
pub fn targets(package: &LockedPackage, agent: Agent) -> bool {
    package.agents.is_empty() || package.agents.contains(&agent)
}

/// Prepare the full input once per package, independent of requested targets.
pub fn prepare(
    lock: &Lock,
    store: &Store,
    mode: Mode<'_>,
) -> Result<Vec<DesiredPackage>, AdapterError> {
    lock.packages
        .iter()
        .map(|p| package(p, store, &mode))
        .collect()
}

/// Read Preview parts for cached packages. Ignore missing trees and report errors
/// from trees that remain in the store.
pub fn prepare_available(lock: &Lock, store: &Store) -> Result<Vec<DesiredPackage>, AdapterError> {
    lock.packages
        .iter()
        .filter_map(|locked| {
            let prepared = package(locked, store, &Mode::Preview);
            if prepared.is_err()
                && store
                    .tree_path(&locked.checksum)
                    .symlink_metadata()
                    .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
            {
                return None;
            }
            Some(prepared)
        })
        .collect()
}

/// Find the targeted packages Codex cannot load, using their Preview parts.
pub(super) fn skips(lock: &Lock, preview: &[DesiredPackage]) -> Skips {
    let agent = Agent::Codex;
    let packages: BTreeMap<_, _> = lock
        .packages
        .iter()
        .zip(preview)
        .filter(|(locked, _)| targets(locked, agent))
        .filter_map(|(_, package)| {
            let reason = if has_multiple_hook_files(&package.parts) {
                SkipReason::HookFiles
            } else if !loadable(agent, &package.tree, &package.parts) {
                SkipReason::AgentsOnly
            } else {
                return None;
            };
            Some((package.name.clone(), reason))
        })
        .collect();
    let mut skips = Skips::new();
    if !packages.is_empty() {
        skips.insert(agent.as_str().into(), packages);
    }
    skips
}

/// Select the requested, loadable targets from prepared packages in lock order.
pub(super) fn for_agent(
    lock: &Lock,
    prepared: &[DesiredPackage],
    agent: Agent,
    skips: &Skips,
) -> Result<Desired, AdapterError> {
    let skipped = skips.get(agent.as_str());
    Desired::new(
        lock.packages
            .iter()
            .zip(prepared)
            .filter(|(package, _)| {
                targets(package, agent)
                    && !skipped.is_some_and(|names| names.contains_key(&package.name))
            })
            .map(|(_, package)| package.clone())
            .collect(),
    )
}

/// Record the layout of each prepared package under its source and checksum.
pub fn kinds(prepared: &[DesiredPackage]) -> Kinds {
    let mut result = Kinds::new();
    for package in prepared {
        result
            .entry(package.source.to_string())
            .or_default()
            .insert(package.checksum.to_string(), package.kind);
    }
    result
}

/// Prepare one package in the requested mode.
pub fn package(
    locked: &LockedPackage,
    store: &Store,
    mode: &Mode<'_>,
) -> Result<DesiredPackage, AdapterError> {
    let tree = store.tree_path(&locked.checksum);
    let (kind, parts, approvals) = match mode {
        Mode::Light(kinds) => {
            let kind = kinds
                .get(locked.source.as_str())
                .and_then(|entry| entry.get(&locked.checksum.to_string()))
                .copied()
                .ok_or_else(|| AdapterError::Conflict {
                    message: format!("missing recorded layout for {:?}", locked.name),
                })?;
            (kind, Default::default(), Vec::new())
        }
        Mode::Preview | Mode::Full => {
            let kind = if !MANIFESTS.iter().any(|p| tree.join(p).is_file())
                && tree.join("SKILL.md").is_file()
            {
                PackageKind::BareSkill
            } else {
                PackageKind::Plugin
            };
            let parts = build::BuildSpec {
                name: &locked.name,
                version: locked.version.as_ref(),
                agent: Agent::Claude,
                kind,
                tree: &tree,
                without: &locked.without,
                rewrite: &build::NoRewrite,
                finish: &|_| Ok(()),
            }
            .expected_parts()
            .map_err(|error| AdapterError::Conflict {
                message: error.to_string(),
            })?;
            let approvals = if matches!(mode, Mode::Full) {
                verified_approvals(locked, &parts, &tree)?
            } else {
                Vec::new()
            };
            (kind, parts, approvals)
        }
    };
    Ok(DesiredPackage {
        name: locked.name.clone(),
        version: locked.version.clone(),
        source: locked.source.clone(),
        checksum: locked.checksum.clone(),
        tree,
        without: locked.without.clone(),
        kind,
        parts,
        approvals,
    })
}

fn verified_approvals(
    package: &LockedPackage,
    parts: &crate::agents::Parts,
    tree: &Path,
) -> Result<Vec<Approval>, AdapterError> {
    if (parts.hooks.is_empty() && parts.mcp.is_empty()) || package.approvals.is_empty() {
        return Ok(Vec::new());
    }
    let computed = computed_approvals(&package.name, &package.checksum, parts, tree)?;
    Ok(package
        .approvals
        .iter()
        .filter(|approval| computed.iter().any(|(candidate, _)| candidate == *approval))
        .cloned()
        .collect())
}

pub(super) fn computed_approvals(
    name: &str,
    expected: &crate::checksum::Checksum,
    parts: &crate::agents::Parts,
    tree: &Path,
) -> Result<Vec<(Approval, Option<manifest::Powers>)>, AdapterError> {
    if parts.hooks.is_empty() && parts.mcp.is_empty() {
        return Ok(Vec::new());
    }
    let unapproved = || AdapterError::Unapproved {
        package: name.to_owned(),
    };
    let entries = entries_from_dir(tree).map_err(|error| AdapterError::io(tree, error))?;
    if checksum(Domain::Tree, &entries).map_err(|_| unapproved())? != *expected {
        return Err(unapproved());
    }
    let digest = executable_parts_digest(&entries).map_err(|_| unapproved())?;
    let manifest = if let Some(entry) = entries.iter().find(|entry| entry.path == "ks.toml") {
        if entry.kind == EntryKind::Symlink {
            return Err(unapproved());
        }
        let text = std::str::from_utf8(&entry.bytes).map_err(|_| unapproved())?;
        manifest::parse(text).map_err(|_| unapproved())?
    } else {
        manifest::Manifest::default()
    };
    let approvals = |ids: &[crate::agents::PartId], powers: &BTreeMap<String, manifest::Powers>| {
        ids.iter()
            .map(|part| {
                let declaration = powers.get(&part.id);
                (
                    Approval {
                        kind: part.kind,
                        id: part.id.clone(),
                        digest: digest.clone(),
                        powers: powers_digest(declaration.unwrap_or(&manifest::Powers::default())),
                    },
                    declaration.cloned(),
                )
            })
            .collect::<Vec<_>>()
    };
    let mut result = approvals(&parts.hooks, &manifest.hooks);
    result.extend(approvals(&parts.mcp, &manifest.mcp));
    Ok(result)
}
