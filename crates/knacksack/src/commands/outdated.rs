//! Inspect available versions without applying an installation.

use serde::Serialize;
use serde_json::{Map, json};

use crate::{
    ExitCode, Globals,
    fetch::FetchOptions,
    lock::LockedPackage,
    output::{sanitize, sync},
    resolve::{
        catalog::Catalog,
        composite::CompositeCatalog,
        lockgen::{LockInput, Mode, catalog_for, inspect_root},
        model::{Edge, Origin, Pin},
        version::V,
    },
    store::{StoreEnv, cache_dir},
    sync::{diff, edit},
};

use super::{lock::ProcessRegistry, scope};

#[derive(Serialize)]
struct Row<'a> {
    name: &'a str,
    current: String,
    compatible: Option<String>,
    latest: Option<String>,
    newer_commit: Option<String>,
    held_by: Vec<&'a str>,
    error: Option<String>,
}

impl Row<'_> {
    fn line(&self) -> String {
        let name = sanitize::entry(self.name);
        let current = sanitize::text(&self.current);
        if let Some(error) = &self.error {
            return format!("{name}  {current}  unreachable: {}", sanitize::text(error));
        }
        if !self.held_by.is_empty() {
            return format!("{name}  {current}  held by {}", self.held_by.join(", "));
        }
        let current = self.newer_commit.as_ref().map_or_else(
            || current.into_owned(),
            |commit| format!("{} -> {commit}", sanitize::text(&self.current)),
        );
        format!(
            "{name}  {current}  {}  {}",
            self.compatible.as_deref().unwrap_or("-"),
            self.latest.as_deref().unwrap_or("-"),
        )
    }
}

pub(super) fn run(globals: &Globals) -> ExitCode {
    let rows = (|| {
        let paths = scope::require_paths(globals, "outdated")?;
        let (manifest, lock) = scope::read_graph_at(globals, &paths, "outdated")?;
        let dir = paths.manifest.parent().expect("scope files have a parent");
        let cache = cache_dir(&StoreEnv::from_process())?;
        let catalog = catalog_for(
            &manifest,
            &cache,
            FetchOptions::default().git,
            dir,
            Box::<ProcessRegistry>::default(),
            Some(&lock),
        );
        let input = LockInput {
            manifest: &manifest,
            manifest_dir: dir,
            existing: Some(&lock),
            mode: Mode::PreferLocked,
        };
        let mut rows = Vec::new();
        for package in &lock.packages {
            let mut row = Row {
                name: &package.name,
                current: diff::revision(package),
                compatible: None,
                latest: None,
                newer_commit: None,
                held_by: Vec::new(),
                error: None,
            };
            if let Some(dependency) = manifest.dependencies.get(&package.name) {
                let result = inspect_root(&input, &catalog, &package.name, dependency)
                    .map_err(|error| {
                        let diagnostic = error.diagnostic(globals.verbose > 0);
                        std::iter::once(diagnostic.headline)
                            .chain(diagnostic.causes)
                            .collect::<Vec<_>>()
                            .join(": ")
                    })
                    .and_then(|edge| inspect(&catalog, package, &edge, &mut row));
                row.error = result.err();
            } else {
                row.held_by = edit::requirers(&lock, &package.name);
            }
            rows.push(row);
        }
        rows.sort_by_key(|row| row.name);
        if !globals.json {
            if rows.is_empty() {
                sync::lines(["No packages"]);
            } else {
                sync::lines(
                    std::iter::once("Package  Current  Compatible  Latest".to_owned())
                        .chain(rows.iter().map(Row::line)),
                );
            }
        }
        Ok(json!({
            "packages": rows, "outcomes": [], "warnings": [], "notes": [],
        }))
    })();
    match rows {
        Ok(document) => sync::data(globals, document),
        Err(error) => sync::failure(globals, &error, Map::new()),
    }
}

fn inspect(
    catalog: &CompositeCatalog,
    package: &LockedPackage,
    edge: &Edge,
    row: &mut Row<'_>,
) -> Result<(), String> {
    let candidates = catalog
        .candidates(&edge.source)
        .map_err(|error| error.to_string())?;
    let versions: Vec<_> = candidates
        .tagged
        .iter()
        .filter_map(|candidate| {
            if matches!(&candidate.origin, Origin::Registry(state) if state.yank.is_some()) {
                return None;
            }
            match &candidate.v {
                V::Tagged(version) => Some(version),
                V::Fixed(_) => None,
            }
        })
        .collect();
    row.latest = versions.iter().copied().max().map(ToString::to_string);
    row.compatible = versions
        .into_iter()
        .filter(|version| edge.req.matches(version))
        .max()
        .map(ToString::to_string);
    if package.version.is_none()
        && let Some(locked) = package.commit.as_deref()
    {
        let tip = match (&edge.pin, candidates.default) {
            (Some(pin @ Pin::Branch(_)), _) => Some(
                catalog
                    .resolve_pin(&edge.source, pin)
                    .map_err(|error| error.to_string())?,
            ),
            (None, Some(candidate)) => Some(candidate.commit),
            (None, None) if edge.source.fetch.is_some() => Some(
                catalog
                    .git
                    .default_head(&edge.source)
                    .map_err(|error| error.to_string())?,
            ),
            _ => None,
        };
        row.newer_commit = tip
            .filter(|tip| tip.as_str() != locked)
            .map(|tip| diff::short_commit(tip.as_str()));
    }
    Ok(())
}
