//! Inspect available versions without applying an installation.

use serde::Serialize;
use serde_json::{Map, json};

use crate::{
    ExitCode, Globals,
    agents::Agent,
    executable::{PartSource, Runs, runs},
    fetch::FetchOptions,
    lock::{Approval, ApprovalKind, LockedPackage},
    output::{diagnostic::Diagnostic, sanitize, sync},
    registry::{PublishRecord, undeclared_flag},
    resolve::{
        catalog::Catalog,
        composite::CompositeCatalog,
        lockgen::{LockInput, Mode, catalog_for, inspect_root},
        model::{Edge, Origin, Pin},
        registry_status::{self as shared_registry_status, Cause, RegistryStatus},
        version::V,
    },
    store::{Store, StoreEnv, cache_dir},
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
    crate::progress::phase("Reading the lock", None);
    let rows = (|| {
        let retry = if globals.global {
            "ks outdated -g"
        } else {
            "ks outdated"
        };
        let paths = scope::require_paths(globals, "outdated")?;
        let (manifest, lock) = scope::read_graph_at(globals, &paths, "outdated")?;
        let dir = paths.manifest.parent().expect("scope files have a parent");
        crate::marketplace::folder::check_locked_directories(dir, &lock)?;
        let cache = cache_dir(&StoreEnv::from_process())?;
        let store = Store::open(&cache).ok();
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
        let mut notes = Vec::new();
        let mut warnings = Vec::new();
        crate::progress::phase("Checking package versions", Some(lock.packages.len()));
        for package in &lock.packages {
            crate::progress::step(&package.name);
            if let Some(entries) = scope::verified_package_entries(store.as_ref(), dir, package)
                && let Err(error) = scope::local_parts(&entries, package)
            {
                warnings.push(
                    Diagnostic::warning(format!("{}: {}", package.name, scope::PARTS_UNREADABLE))
                        .cause(error.to_string()),
                );
            }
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
                        let mut diagnostic = error.diagnostic(globals.verbose > 0);
                        if let Some(help) =
                            crate::git::process::cache_read_retry(&mut diagnostic, retry)
                        {
                            warnings.push(
                                Diagnostic::warning(format!(
                                    "the version check for {} was interrupted",
                                    package.name
                                ))
                                .help(help),
                            );
                        }
                        std::iter::once(diagnostic.headline)
                            .chain(diagnostic.causes)
                            .collect::<Vec<_>>()
                            .join(": ")
                    })
                    .and_then(|edge| {
                        inspect(&catalog, package, &edge, &mut row, globals.verbose > 0)
                    });
                match result {
                    Ok(package_notes) => notes.extend(package_notes),
                    Err(error) => row.error = Some(error),
                }
            }
            rows.push(row);
        }
        rows.sort_by_key(|row| row.name);
        crate::progress::end();
        if !globals.json {
            if rows.is_empty() {
                sync::lines(["No packages"]);
            } else {
                sync::lines(table(&rows, globals.verbose > 0));
            }
        }
        sync::notices(globals, &warnings, &notes);
        Ok(json!({
            "packages": rows, "outcomes": [], "warnings": warnings.iter().map(sync::diagnostic).collect::<Vec<_>>(), "notes": notes,
        }))
    })();
    crate::progress::end();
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
    let (column, detail) = match shared_registry_status::registry_status(package, get) {
        RegistryStatus::Yanked => return Ok(Some("yanked")),
        RegistryStatus::Malware => return Ok(Some("malware")),
        RegistryStatus::Clear => return Ok(None),
        RegistryStatus::Unavailable(Cause::InvalidLocator(detail)) => ("unavailable", detail),
        RegistryStatus::Unavailable(Cause::NotConfigured) => ("not configured", String::new()),
        RegistryStatus::Unavailable(Cause::LookupFailed(error)) => {
            ("unreachable", error.to_string())
        }
        RegistryStatus::Unavailable(Cause::NotFound(detail)) => ("not found", detail),
    };
    Err(RegistryProblem { column, detail })
}

fn inspect(
    catalog: &CompositeCatalog,
    package: &LockedPackage,
    edge: &Edge,
    row: &mut Row<'_>,
    verbose: bool,
) -> Result<Vec<String>, String> {
    let candidates = catalog
        .candidates(&edge.source)
        .map_err(|error| error.to_string())?;
    let tagged =
        candidates
            .tagged
            .iter()
            .filter_map(|candidate| match (&candidate.v, &candidate.origin) {
                (_, Origin::Registry(state)) if state.yank.is_some() => None,
                (V::Tagged(version), origin) => Some((version, origin)),
                _ => None,
            });
    row.latest = tagged
        .clone()
        .map(|(version, _)| version)
        .max()
        .map(ToString::to_string);
    let compatible = tagged
        .filter(|(version, _)| edge.req.matches(version))
        .max_by_key(|(version, _)| *version);
    row.compatible = compatible.map(|(version, _)| version.to_string());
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
    Ok(match compatible {
        Some((version, Origin::Registry(state)))
            if package
                .version
                .as_ref()
                .is_some_and(|current| version > current) =>
        {
            executable_notes(package, version, &state.record, verbose)
        }
        _ => Vec::new(),
    })
}

fn executable_notes(
    package: &LockedPackage,
    version: &semver::Version,
    record: &PublishRecord,
    verbose: bool,
) -> Vec<String> {
    let targets = |source| {
        [Agent::Claude, Agent::Codex].into_iter().any(|agent| {
            (package.agents.is_empty() || package.agents.contains(&agent))
                && (record.agents.is_empty() || record.agents.contains(&agent))
                && runs(agent, source) == Runs::Yes
        })
    };
    let mut notes = Vec::new();
    for part in &record.executables {
        let source = PartSource::from_approval(part.kind, &part.id);
        let approval = Approval {
            kind: part.kind,
            id: part.id.clone(),
            digest: part.digest.clone(),
            powers: part.powers.clone(),
        };
        let id = crate::agents::PartId {
            kind: part.kind,
            source,
            id: part.id.clone(),
        };
        if targets(source)
            && !package
                .without
                .iter()
                .any(|selector| id.excluded_by(selector))
            && (package.source != record.source || !package.approvals.contains(&approval))
        {
            notes.push(format!(
                "{} {version} adds or changes {}",
                package.name,
                sync::part_label(part.kind, &part.id, None, verbose)
            ));
        }
    }
    for kind in ApprovalKind::ALL {
        for flag in &record.checks.flagged {
            let Some(ids) = flag.strip_prefix(undeclared_flag(kind)) else {
                continue;
            };
            if ids
                .split(", ")
                .any(|id| targets(PartSource::from_approval(kind, id)))
            {
                let label = super::registry_read::undeclared_flag_label(flag).unwrap_or(flag);
                notes.push(format!(
                    "{} {version} contains {}",
                    package.name,
                    if verbose { flag } else { label }
                ));
            }
        }
    }
    notes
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
    fn newer_registry_executable_notes_name_declared_and_undeclared_kinds() {
        use crate::lock::{Approval, ApprovalKind};

        let key: PackageKey = "team/alpha".parse().unwrap();
        let file = PackageFile::parse(
            &key,
            include_str!("../../tests/fixtures/registry/good.jsonl"),
        )
        .unwrap();
        let version = "1.1.0".parse().unwrap();
        let earlier = &file.version(&version).unwrap().record;
        let mut newer = earlier.clone();
        let part = &mut newer.executables[0];
        part.kind = ApprovalKind::Lsp;
        part.id = "pyright".into();
        let part = part.clone();
        newer.checks.flagged = vec!["undeclared monitors: watch".into()];
        let mut package = LockedPackage {
            name: key.name.clone(),
            source: earlier.source.clone(),
            via: Some(format!("registry:{key}")),
            version: Some(version),
            commit: Some(earlier.commit.clone()),
            checksum: earlier.checksum.clone(),
            dependencies: vec![],
            without: vec![],
            agents: vec![],
            approvals: vec![],
            agent_trust: Default::default(),
        };
        let newer_version = "1.2.0".parse().unwrap();
        assert_eq!(
            executable_notes(&package, &newer_version, &newer, false),
            [
                "alpha 1.2.0 adds or changes language server: pyright",
                "alpha 1.2.0 contains undeclared monitors",
            ]
        );
        package.approvals.push(Approval {
            kind: part.kind,
            id: part.id,
            digest: part.digest,
            powers: part.powers,
        });
        package.agents.push(crate::agents::Agent::Codex);
        newer
            .checks
            .flagged
            .push("undeclared hooks: skills/s1/SKILL.md:pre_tool_use:0:0".into());
        assert!(executable_notes(&package, &newer_version, &newer, false).is_empty());
    }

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
