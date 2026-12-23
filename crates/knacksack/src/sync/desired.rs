//! Build adapter inputs from the same set of locked packages in both modes.

use std::{collections::BTreeMap, path::Path};

use crate::{
    agents::{
        AdapterError, Agent, Desired, DesiredPackage, PartId, build,
        codex::has_multiple_hook_files, support::loadable,
    },
    checksum::{Domain, Entry, checksum, entries_from_dir},
    executable::{EntryFiles, ExecutableParts, applicability::approval_parts, executable_parts},
    lock::{Approval, Lock, LockedPackage, approval_manifest},
    manifest,
    powers::PowerTable,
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
            skip_reason(agent, package).map(|reason| (package.name.clone(), reason))
        })
        .collect();
    let mut skips = Skips::new();
    if !packages.is_empty() {
        skips.insert(agent.as_str().into(), packages);
    }
    skips
}

pub(crate) fn skip_reason(agent: Agent, package: &DesiredPackage) -> Option<SkipReason> {
    if agent == Agent::Codex && has_multiple_hook_files(&package.parts) {
        Some(SkipReason::HookFiles)
    } else if !loadable(agent, &package.tree, &package.parts) {
        Some(SkipReason::AgentsOnly)
    } else {
        None
    }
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
            let kind = build::package_kind_on_disk(&tree)
                .map_err(|error| AdapterError::invalid_package(&locked.name, error))?;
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
            .map_err(|error| match &error {
                build::BuildError::Parts(_) => AdapterError::invalid_package(&locked.name, error),
                _ => AdapterError::Conflict {
                    message: error.to_string(),
                },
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
        sandbox: Default::default(),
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
    if package.approvals.is_empty() {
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
    if parts.executable().next().is_none() {
        return Ok(Vec::new());
    }
    let (executable, manifest) = verified_executables(name, expected, tree)?;
    Ok(approval_parts(&executable)
        .filter(|definition| {
            parts.executable().any(|part| {
                part.kind == definition.kind.into()
                    && part.id == definition.id
                    && part.source == definition.source
            })
        })
        .map(|definition| {
            let (approval, powers) = Approval::for_part(definition, &manifest);
            (approval, powers.cloned())
        })
        .collect())
}

pub(super) fn sandbox_tables(
    package: &DesiredPackage,
    agent: Agent,
    project: bool,
) -> Result<BTreeMap<PartId, PowerTable>, AdapterError> {
    if package.parts.for_agent(agent).next().is_none() {
        return Ok(BTreeMap::new());
    }
    let (executable, manifest) =
        verified_executables(&package.name, &package.checksum, &package.tree)?;
    let parts: std::collections::BTreeSet<_> = package.parts.for_agent(agent).collect();
    Ok(approval_parts(&executable)
        .filter(|part| build::eligible_part(agent, part))
        .filter(|part| {
            !(agent == Agent::Codex && project && part.kind == crate::executable::PartKind::Mcp)
        })
        .filter_map(|part| {
            let (_, powers) = Approval::for_part(part, &manifest);
            let id = PartId::from(part);
            parts.contains(&id).then_some(())?;
            Some((id, powers?.table()))
        })
        .collect())
}

fn verified_executables(
    name: &str,
    expected: &crate::checksum::Checksum,
    tree: &Path,
) -> Result<(ExecutableParts, manifest::Manifest), AdapterError> {
    let entries = verified_entries(name, expected, tree)?;
    let executable = executable_parts(&entries, &EntryFiles::new(&entries))
        .map_err(|error| AdapterError::invalid_package(name, error))?;
    let manifest =
        approval_manifest(&entries).map_err(|error| AdapterError::invalid_package(name, error))?;
    Ok((executable, manifest))
}

pub(super) fn verified_entries(
    name: &str,
    expected: &crate::checksum::Checksum,
    tree: &Path,
) -> Result<Vec<Entry>, AdapterError> {
    let entries = entries_from_dir(tree).map_err(|error| AdapterError::io(tree, error))?;
    let unapproved = || AdapterError::Unapproved {
        package: name.to_owned(),
    };
    if checksum(Domain::Tree, &entries).map_err(|_| unapproved())? != *expected {
        return Err(unapproved());
    }
    Ok(entries)
}
