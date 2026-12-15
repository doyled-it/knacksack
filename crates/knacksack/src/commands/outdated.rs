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

fn table(rows: &[Row<'_>], verbose: bool) -> Vec<String> {
    use unicode_width::UnicodeWidthStr;

    let heading = ["Package", "Current", "Compatible", "Latest", ""].map(str::to_owned);
    let cells = std::iter::once(heading)
        .chain(rows.iter().map(|row| {
            let note = if let Some(error) = &row.error {
                let error = if verbose {
                    error
                } else {
                    error
                        .split(['\r', '\n'])
                        .next()
                        .unwrap_or(error)
                        .split("; ")
                        .next()
                        .unwrap_or(error)
                };
                format!("unreachable: {}", sanitize::text(error))
            } else if row.held_by.is_empty() {
                String::new()
            } else {
                format!("held by {}", row.held_by.join(", "))
            };
            let current = sanitize::text(&row.current);
            let current = match &row.newer_commit {
                Some(commit) => format!("{current} -> {commit}"),
                None => current.into_owned(),
            };
            [
                sanitize::entry(row.name),
                current,
                row.compatible.clone().unwrap_or_else(|| "-".into()),
                row.latest.clone().unwrap_or_else(|| "-".into()),
                note,
            ]
        }))
        .collect::<Vec<_>>();
    let widths: [usize; 4] = std::array::from_fn(|index| {
        cells
            .iter()
            .map(|row| row[index].width())
            .max()
            .unwrap_or(0)
    });
    cells
        .into_iter()
        .map(|row| {
            let mut line = String::new();
            for (cell, width) in row[..4].iter().zip(widths) {
                line.push_str(cell);
                line.push_str(&" ".repeat(width - cell.width() + 2));
            }
            line.push_str(&row[4]);
            line.trim_end().to_owned()
        })
        .collect()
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
                sync::lines(table(&rows, globals.verbose > 0));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_align_columns_and_keep_extra_error_detail_for_verbose_output() {
        let row = |name, current: &str, error| Row {
            name,
            current: current.into(),
            compatible: Some("1.1.0".into()),
            latest: Some("2.0.0".into()),
            newer_commit: None,
            held_by: Vec::new(),
            error,
        };
        let rows = [
            row("a", "1.0.0", None),
            row("long-name", "v123.0.0", None),
            row(
                "broken",
                "1.0.0",
                Some("cannot read repository; fatal: extra details".into()),
            ),
        ];
        let lines = table(&rows, false);
        for column in ["1.1.0", "2.0.0"] {
            assert_eq!(lines[1].find(column), lines[2].find(column));
        }
        assert!(!lines[3].contains("extra details"));
        assert!(table(&rows, true)[3].contains("extra details"));
    }
}
