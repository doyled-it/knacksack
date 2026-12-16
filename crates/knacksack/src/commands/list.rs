//! List packages and recorded install status for each present agent.

use std::fs;

use serde_json::{Map, Value, json};

use crate::{
    ExitCode, Globals,
    agents::{AgentEnv, PartId},
    executable::{EntryFiles, executable_parts, runs_on_any},
    lock::Lock,
    output::{diagnostic::Diagnostic, sync},
    store::{Store, StoreEnv, cache_dir},
    sync::{
        desired, engine,
        session::{Session, Stamp},
    },
};

use super::{scope, sync::ADAPTERS};

pub(super) fn run(globals: &Globals) -> ExitCode {
    match rows(globals) {
        Ok(rows) => {
            if !globals.json {
                if rows.is_empty() {
                    sync::lines(["No packages"]);
                } else {
                    let lines = table(&rows);
                    sync::lines(lines.into_iter().zip(&rows).flat_map(|(line, row)| {
                        std::iter::once(line).chain(
                            row["executable_labels"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(Value::as_str)
                                .map(|label| format!("  {label}")),
                        )
                    }));
                }
            }
            sync::data(globals, json!({"packages": rows}))
        }
        Err(error) => sync::failure(globals, &error, Map::new()),
    }
}

/// One line per package with every column padded to the widest cell, as `ks outdated` does.
fn table(rows: &[Value]) -> Vec<String> {
    use unicode_width::UnicodeWidthStr;

    let cells: Vec<Vec<String>> =
        rows.iter()
            .map(|row| {
                let mut cells = vec![
                    crate::output::sanitize::entry(row["name"].as_str().unwrap_or_default()),
                    row["version"].as_str().unwrap_or("untagged").to_owned(),
                    row["source"].as_str().unwrap_or_default().to_owned(),
                ];
                cells.extend(row["agents"].as_object().into_iter().flatten().map(
                    |(agent, value)| format!("{agent}: {}", value.as_str().unwrap_or_default()),
                ));
                cells
            })
            .collect();
    let columns = cells.iter().map(Vec::len).max().unwrap_or(0);
    let widths: Vec<usize> = (0..columns)
        .map(|index| {
            cells
                .iter()
                .filter_map(|row| row.get(index))
                .map(|cell| cell.width())
                .max()
                .unwrap_or(0)
        })
        .collect();
    cells
        .iter()
        .map(|row| {
            let mut line = String::new();
            for (cell, width) in row.iter().zip(&widths) {
                line.push_str(cell);
                line.push_str(&" ".repeat(width - cell.width() + 2));
            }
            line.trim_end().to_owned()
        })
        .collect()
}

fn rows(globals: &Globals) -> Result<Vec<Value>, Diagnostic> {
    let Some(paths) = scope::find_paths(globals, "list")? else {
        return Ok(Vec::new());
    };
    let Some(lock_bytes) = scope::lock_bytes(&paths.lock)? else {
        return Ok(Vec::new());
    };
    let lock = Lock::parse(&lock_bytes)?;
    let scope = scope::scope_id(globals, &paths)?;
    let env = AgentEnv::from_process_with_real_runner()?;
    let session = Session::new(paths, scope, &env.state_dir);
    let stamp = fs::read_to_string(&session.paths.manifest)
        .ok()
        .and_then(|manifest| {
            Stamp::matching(
                &session.stamp_path(),
                &session,
                &manifest,
                &lock_bytes,
                &lock,
            )
        });
    let mut agents = Vec::new();
    for adapter in ADAPTERS {
        let agent = adapter.agent();
        if engine::present(&env, &session.scope, agent) {
            agents.push((agent, adapter.owned(&env, &session.scope)?));
        }
    }
    let store = (globals.verbose > 0 && !globals.json)
        .then(|| {
            cache_dir(&StoreEnv::from_process())
                .and_then(Store::open)
                .ok()
        })
        .flatten();
    let mut packages = lock.packages;
    packages.sort_by(|a, b| (&a.name, &a.source).cmp(&(&b.name, &b.source)));
    Ok(packages
        .iter()
        .map(|package| {
            let mut row = sync::package(package);
            if globals.verbose > 0 && !globals.json {
                let manifest_dir = session.paths.manifest.parent().expect("scope has a parent");
                let labels = scope::verified_package_entries(store.as_ref(), manifest_dir, package)
                    .and_then(|entries| executable_parts(&entries, &EntryFiles::new(&entries)).ok())
                    .map_or_else(
                        || {
                            package
                                .approvals
                                .iter()
                                .map(|part| sync::part_label(part.kind, &part.id, None, true))
                                .collect::<Vec<_>>()
                        },
                        |parts| {
                            parts
                                .parts
                                .iter()
                                .filter_map(|part| {
                                    let id = PartId::from(part);
                                    ((if package.agents.is_empty() {
                                        runs_on_any(part.source)
                                    } else {
                                        package.agents.iter().any(|&agent| id.runs_on(agent))
                                    }) && !package
                                        .without
                                        .iter()
                                        .any(|selector| id.excluded_by(selector)))
                                    .then(|| {
                                        sync::part_label(
                                            id.kind,
                                            &id.id,
                                            Some((part.source, &part.definition_path)),
                                            true,
                                        )
                                    })
                                })
                                .collect()
                        },
                    );
                row["executable_labels"] = json!(labels);
            }
            let mut outcomes = Map::new();
            for (agent, owned) in &agents {
                let matches = |p: &crate::agents::marker::OwnedPackage| {
                    p.name == package.name && p.source == package.source
                };
                let status = if !desired::targets(package, *agent) {
                    "-"
                } else if owned
                    .as_ref()
                    .is_some_and(|owner| owner.failures.iter().any(|f| matches(&f.package)))
                {
                    "failed"
                } else if let Some(installed) = owned
                    .as_ref()
                    .and_then(|owner| owner.packages.iter().find(|p| matches(p)))
                {
                    if installed.store_checksum == package.checksum {
                        "installed"
                    } else {
                        "missing"
                    }
                } else if stamp
                    .as_ref()
                    .is_some_and(|stamp| stamp.is_skipped(*agent, &package.name))
                {
                    "skipped"
                } else {
                    "missing"
                };
                outcomes.insert(agent.as_str().into(), json!(status));
            }
            row["agents"] = Value::Object(outcomes);
            row
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_line_up_across_rows_of_different_length() {
        let row = |name, version, source, claude, codex| {
            json!({
                "name": name, "version": version, "source": source,
                "agents": {"claude": claude, "codex": codex},
            })
        };
        let rows = [
            row(
                "hooky",
                json!("1.1.0"),
                "git+https://example.test/hooky",
                "installed",
                "installed",
            ),
            row(
                "regplain",
                json!(null),
                "git+https://github.com/team/regplain",
                "missing",
                "missing",
            ),
        ];
        assert_eq!(
            table(&rows),
            [
                "hooky     1.1.0     git+https://example.test/hooky        claude: installed  codex: installed",
                "regplain  untagged  git+https://github.com/team/regplain  claude: missing    codex: missing",
            ]
        );
        assert!(table(&[]).is_empty());
    }
}
