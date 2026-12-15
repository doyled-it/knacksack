//! List packages and recorded install status for each present agent.

use serde_json::{Map, Value, json};

use crate::{
    ExitCode, Globals,
    agents::AgentEnv,
    lock::Lock,
    output::{diagnostic::Diagnostic, sync},
    sync::{desired, engine},
};

use super::{scope, sync::ADAPTERS};

pub(super) fn run(globals: &Globals) -> ExitCode {
    match rows(globals) {
        Ok(rows) => {
            if !globals.json {
                if rows.is_empty() {
                    sync::lines(["No packages"]);
                } else {
                    sync::lines(rows.iter().map(|row| {
                        let outcomes = row["agents"]
                            .as_object()
                            .into_iter()
                            .flatten()
                            .map(|(agent, value)| {
                                format!("{agent}: {}", value.as_str().unwrap_or_default())
                            })
                            .collect::<Vec<_>>()
                            .join("  ");
                        format!(
                            "{}  {}  {}{}{}",
                            row["name"].as_str().unwrap_or_default(),
                            row["version"].as_str().unwrap_or("untagged"),
                            row["source"].as_str().unwrap_or_default(),
                            if outcomes.is_empty() { "" } else { "  " },
                            outcomes
                        )
                    }));
                }
            }
            sync::data(globals, json!({"packages": rows}))
        }
        Err(error) => sync::failure(globals, &error, Map::new()),
    }
}

fn rows(globals: &Globals) -> Result<Vec<Value>, Diagnostic> {
    let paths = match scope::scope_paths(globals) {
        Ok(paths) => paths,
        Err(error) if error.headline == "no ks.toml found" => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let Some(Lock { mut packages, .. }) = scope::read_lock(&paths.lock)? else {
        return Ok(Vec::new());
    };
    let scope = scope::scope_id(globals, &paths)?;
    let env = AgentEnv::from_process_with_real_runner()?;
    let mut agents = Vec::new();
    for adapter in ADAPTERS {
        let agent = adapter.agent();
        if engine::present(&env, &scope, agent) {
            agents.push((agent, adapter.owned(&env, &scope)?));
        }
    }
    packages.sort_by(|a, b| (&a.name, &a.source).cmp(&(&b.name, &b.source)));
    Ok(packages
        .iter()
        .map(|package| {
            let mut row = sync::package(package);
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
                } else if owned.as_ref().is_some_and(|owner| {
                    owner
                        .packages
                        .iter()
                        .any(|p| matches(p) && p.store_checksum == package.checksum)
                }) {
                    "installed"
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
