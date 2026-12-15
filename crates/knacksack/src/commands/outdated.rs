//! Inspect available versions without applying an installation.

use serde::Serialize;
use serde_json::{Map, json};

use crate::{
    ExitCode, Globals,
    fetch::FetchOptions,
    lock::LockedPackage,
    output::{sanitize, sync},
    registry::YankKind,
    resolve::{
        catalog::Catalog,
        composite::CompositeCatalog,
        lockgen::{LockInput, Mode, catalog_for, inspect_root, locked_registry_key},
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
    registry_status: Option<&'static str>,
    held_by: Vec<&'a str>,
    error: Option<String>,
    #[serde(skip)]
    registry_failed: bool,
}

fn table(rows: &[Row<'_>], verbose: bool) -> Vec<String> {
    use unicode_width::UnicodeWidthStr;

    let heading = ["Package", "Current", "Compatible", "Latest", "Registry", ""].map(str::to_owned);
    let cells = std::iter::once(heading)
        .chain(rows.iter().map(|row| {
            let registry_down = row.registry_status == Some("unreachable");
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
                if registry_down {
                    sanitize::text(error).into_owned()
                } else {
                    format!("unreachable: {}", sanitize::text(error))
                }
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
                row.registry_status.unwrap_or("-").into(),
                note,
            ]
        }))
        .collect::<Vec<_>>();
    let widths: [usize; 5] = std::array::from_fn(|index| {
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
            for (cell, width) in row[..5].iter().zip(widths) {
                line.push_str(cell);
                line.push_str(&" ".repeat(width - cell.width() + 2));
            }
            line.push_str(&row[5]);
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
                registry_status: None,
                held_by: Vec::new(),
                error: None,
                registry_failed: false,
            };
            match registry_status(package, |key| catalog.registry.package(key)) {
                Ok(status) => row.registry_status = status,
                Err(problem) => {
                    row.registry_status = Some(problem.column);
                    row.registry_failed = true;
                    // Nothing to explain when no registry is set up.
                    row.error = (problem.column != "not configured").then_some(problem.detail);
                }
            }
            if !manifest.dependencies.contains_key(&package.name) {
                row.held_by = edit::requirers(&lock, &package.name);
            } else if row.error.is_none()
                && !row.registry_failed
                && let Some(dependency) = manifest.dependencies.get(&package.name)
            {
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

/// A registry lookup that failed, as the Registry column and the note should say it.
#[derive(Debug)]
struct RegistryProblem {
    column: &'static str,
    detail: String,
}

fn registry_status(
    package: &LockedPackage,
    get: impl FnOnce(
        &crate::registry::PackageKey,
    ) -> Result<
        Option<crate::registry::PackageFile>,
        crate::resolve::registry::RegistryProviderError,
    >,
) -> Result<Option<&'static str>, RegistryProblem> {
    use crate::resolve::registry::RegistryProviderError as Failure;
    let problem = |column, detail: String| RegistryProblem { column, detail };
    let Some(key) =
        locked_registry_key(package).map_err(|error| problem("unavailable", error.headline))?
    else {
        return Ok(None);
    };
    let file = get(&key)
        .map_err(|error| match error {
            Failure::NoRegistry(_) => problem("not configured", String::new()),
            Failure::Configuration(diagnostic)
                if diagnostic.headline == "no registry is configured" =>
            {
                problem("not configured", String::new())
            }
            other => problem("unreachable", other.to_string()),
        })?
        .ok_or_else(|| {
            problem(
                "not found",
                format!("registry package {key} is absent from the verified index"),
            )
        })?;
    let record = package
        .version
        .as_ref()
        .and_then(|version| file.version(version))
        .ok_or_else(|| {
            problem(
                "not found",
                format!("locked version of {key} is absent from the verified record"),
            )
        })?;
    Ok(match record.yank {
        Some(YankKind::Yank) => Some("yanked"),
        Some(YankKind::Malware) => Some("malware"),
        None => None,
    })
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
    fn registry_problems_read_in_the_registry_column_and_keep_columns_aligned() {
        let row = |name: &'static str, status: Option<&'static str>, error: Option<&str>| Row {
            name,
            current: "1.0.0".into(),
            compatible: status.is_none().then(|| "1.1.0".into()),
            latest: status.is_none().then(|| "2.0.0".into()),
            newer_commit: None,
            registry_status: status,
            held_by: Vec::new(),
            error: error.map(Into::into),
            registry_failed: status.is_some(),
        };
        let rows = [
            row("alpha", None, None),
            row("regplain", Some("not configured"), None),
            row(
                "remote",
                Some("unreachable"),
                Some("could not fetch registry file v1/keys.json"),
            ),
        ];
        assert_eq!(
            table(&rows, false),
            [
                "Package   Current  Compatible  Latest  Registry",
                "alpha     1.0.0    1.1.0       2.0.0   -",
                "regplain  1.0.0    -           -       not configured",
                "remote    1.0.0    -           -       unreachable     could not fetch registry file v1/keys.json",
            ]
        );
    }

    #[test]
    fn a_registry_lookup_failure_is_classified_for_the_registry_column() {
        use crate::resolve::registry::RegistryProviderError;
        let package = |via: &str| {
            let mut package = crate::lock::LockedPackage {
                name: "alpha".into(),
                source: crate::source::SourceId::parse_git("https://github.com/team/alpha", None)
                    .unwrap(),
                via: Some(via.into()),
                version: Some("1.0.0".parse().unwrap()),
                commit: None,
                checksum: format!("sha256:{}", "1".repeat(64)).parse().unwrap(),
                dependencies: vec![],
                without: vec![],
                agents: vec![],
                approvals: vec![],
                agent_trust: Default::default(),
            };
            package.commit = Some("0".repeat(40));
            package
        };
        let key: crate::registry::PackageKey = "team/alpha".parse().unwrap();
        let none = registry_status(&package("registry:team/alpha"), |_| {
            Err(RegistryProviderError::NoRegistry(key.clone()))
        });
        assert_eq!(none.unwrap_err().column, "not configured");
        let down = registry_status(&package("registry:team/alpha"), |_| {
            Err(RegistryProviderError::Unreachable("offline".into()))
        });
        let down = down.unwrap_err();
        assert_eq!(
            (down.column, down.detail.as_str()),
            ("unreachable", "offline")
        );
    }

    #[test]
    fn lines_align_columns_and_keep_extra_error_detail_for_verbose_output() {
        let row = |name, current: &str, error| Row {
            name,
            current: current.into(),
            compatible: Some("1.1.0".into()),
            latest: Some("2.0.0".into()),
            newer_commit: None,
            registry_status: None,
            held_by: Vec::new(),
            error,
            registry_failed: false,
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

#[cfg(test)]
mod registry_tests {
    use super::*;
    use crate::registry::{PackageFile, PackageKey};
    use knacksack_index::registry::YankKind;

    #[test]
    fn locked_flags_come_from_the_registry_entry_only() {
        let key: PackageKey = "team/alpha".parse().unwrap();
        let mut file = PackageFile::parse(
            &key,
            include_str!("../../tests/fixtures/registry/good.jsonl"),
        )
        .unwrap();
        let version: semver::Version = "1.1.0".parse().unwrap();
        let record = &file.version(&version).unwrap().record;
        let mut package = LockedPackage {
            name: key.name.clone(),
            source: record.source.clone(),
            via: Some(format!("registry:{key}")),
            version: Some(version.clone()),
            commit: Some(record.commit.clone()),
            checksum: record.checksum.clone(),
            dependencies: vec![],
            without: vec![],
            agents: vec![],
            approvals: vec![],
            agent_trust: Default::default(),
        };
        assert_eq!(
            registry_status(&package, |_| Ok(Some(file.clone()))).unwrap(),
            Some("malware")
        );
        file.versions.get_mut(&version).unwrap().yank = Some(YankKind::Yank);
        assert_eq!(
            registry_status(&package, |_| Ok(Some(file))).unwrap(),
            Some("yanked")
        );
        package.via = None;
        assert_eq!(
            registry_status(&package, |_| panic!("Git package contacted registry")).unwrap(),
            None
        );
    }
}
