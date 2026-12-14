//! Generate the plugin tree for the adapter.
//!
//! Command MCP servers always receive `cwd = "."` so relative arguments resolve
//! inside the plugin. String values, including those inside arrays and objects,
//! rewrite the literal `${CLAUDE_PLUGIN_ROOT}/` and `${PLUGIN_ROOT}/` prefixes to `./`.
use std::{fs, path::Path};

use serde_json::{Value, json};

use crate::{
    agents::{
        AdapterError, Agent, DesiredPackage,
        build::{self, BuildError, BuildSpec, FinishCtx, NoRewrite},
        parts::{MANIFESTS, MCP_FILES, View},
    },
    checksum::{Checksum, Domain, checksum, entries_from_dir},
};

pub(super) fn directory_checksum(path: &Path) -> Result<Checksum, AdapterError> {
    let entries = entries_from_dir(path).map_err(|error| AdapterError::io(path, error))?;
    checksum(Domain::Tree, &entries).map_err(|error| AdapterError::io(path, error))
}

pub(super) fn build(package: &DesiredPackage, dest: &Path) -> Result<Checksum, AdapterError> {
    if directory_checksum(&package.tree)? != package.checksum {
        return Err(AdapterError::Conflict {
            message: format!("store checksum changed for {:?}", package.name),
        });
    }
    let built = build::build_plugin(
        &BuildSpec {
            name: &package.name,
            version: package.version.as_ref(),
            agent: Agent::Codex,
            kind: package.kind,
            tree: &package.tree,
            without: &package.without,
            rewrite: &NoRewrite,
            finish: &finish,
        },
        dest,
    )
    .map_err(|error| AdapterError::io(dest, error))?;
    package.check_built_parts(&built.parts)?;
    Ok(built.generated_checksum)
}

fn finish(context: FinishCtx<'_>) -> Result<(), BuildError> {
    let dir = context.dir;
    let view = View::new(dir);
    let invalid = |reason: String| BuildError::InvalidTree {
        path: dir.to_owned(),
        cause: reason,
    };
    let codex_path = dir.join(MANIFESTS[1]);
    let mut manifest = view.read_json(MANIFESTS[1])?.unwrap_or_default();
    let claude = view.read_json(MANIFESTS[0])?.unwrap_or_default();
    manifest.insert("name".into(), json!(context.name));
    if let Some(version) = context.version {
        manifest.insert("version".into(), json!(version.to_string()));
    }
    if !context.parts.skills.is_empty() && !manifest.contains_key("skills") {
        manifest.insert("skills".into(), json!("./skills/"));
    }
    let hook_source = context
        .parts
        .hooks
        .first()
        .and_then(|part| part.id.split_once(':'))
        .map(|(path, _)| path);
    if let Some(path) = hook_source {
        if context.parts.hooks.iter().any(|part| {
            !part
                .id
                .split_once(':')
                .is_some_and(|(file, _)| file == path)
        }) {
            return Err(invalid("Codex skipped the whole plugin because it has hooks in multiple files. Move the hooks to one file and run ks lock.".into()));
        }
        if path == MANIFESTS[0] {
            let inline = claude
                .get("hooks")
                .ok_or_else(|| invalid("missing inline hook configuration".into()))?;
            let events = inline.get("hooks").unwrap_or(inline);
            // Keep the approved source path while making the generated copy a
            // standalone hook config that Codex's strict loader accepts.
            let bytes =
                pretty(&json!({"hooks": events})).map_err(|error| invalid(error.to_string()))?;
            fs::write(dir.join(path), bytes).map_err(|error| invalid(error.to_string()))?;
        }
        if path != MANIFESTS[1] {
            manifest.insert("hooks".into(), json!(format!("./{path}")));
        }
    } else {
        manifest.remove("hooks");
    }
    if !context.parts.mcp.is_empty() {
        let servers = mcp_servers(&view, [&claude, &manifest]).map_err(invalid)?;
        let native = view.read_json(MCP_FILES[1])?.unwrap_or_default();
        let mut document = if native.contains_key("mcpServers") {
            native
        } else {
            serde_json::Map::new()
        };
        document.insert("mcpServers".into(), Value::Object(servers));
        let bytes = pretty(&document).map_err(|error| invalid(error.to_string()))?;
        fs::write(dir.join(MCP_FILES[1]), bytes).map_err(|error| invalid(error.to_string()))?;
        manifest.insert("mcpServers".into(), json!("./.codex-mcp.json"));
    } else {
        manifest.remove("mcpServers");
    }
    let bytes = pretty(&manifest).map_err(|error| invalid(error.to_string()))?;
    fs::write(&codex_path, bytes).map_err(|error| invalid(error.to_string()))
}

fn pretty(value: &impl serde::Serialize) -> Result<Vec<u8>, serde_json::Error> {
    let mut bytes = serde_json::to_vec_pretty(value)?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn mcp_servers(
    view: &View<'_>,
    manifests: [&serde_json::Map<String, Value>; 2],
) -> Result<serde_json::Map<String, Value>, String> {
    let mut servers = serde_json::Map::new();
    for (index, manifest) in manifests.into_iter().enumerate() {
        let file = view
            .read_json(MCP_FILES[index])
            .map_err(|error| error.to_string())?;
        if let Some(file) = file {
            servers.extend(server_map(file)?);
        }
        match manifest.get("mcpServers") {
            Some(Value::Object(inline)) => servers.extend(inline.clone()),
            Some(Value::String(path)) => {
                let path =
                    crate::agents::parts::component_path(&view.root.join(MANIFESTS[index]), path)
                        .map_err(|error| error.to_string())?;
                let file = view
                    .read_json(&path)
                    .map_err(|error| error.to_string())?
                    .ok_or_else(|| format!("missing MCP configuration {path}"))?;
                servers.extend(server_map(file)?);
            }
            _ => {}
        }
    }
    for (name, server) in &mut servers {
        let Some(fields) = server.as_object_mut() else {
            return Err(format!("expected an object for MCP server {name:?}"));
        };
        for value in fields.values_mut() {
            rewrite_mcp(value);
        }
        if fields.get("command").is_some_and(Value::is_string) {
            fields.insert("cwd".into(), json!("."));
        }
    }
    Ok(servers)
}

fn server_map(
    mut object: serde_json::Map<String, Value>,
) -> Result<serde_json::Map<String, Value>, String> {
    match object.shift_remove("mcpServers") {
        Some(Value::Object(servers)) => Ok(servers),
        Some(_) => Err("expected an MCP server map".into()),
        None => Ok(object),
    }
}

fn rewrite_mcp(value: &mut Value) {
    match value {
        Value::String(text) => {
            *text = text
                .replace("${CLAUDE_PLUGIN_ROOT}/", "./")
                .replace("${PLUGIN_ROOT}/", "./");
        }
        Value::Array(values) => values.iter_mut().for_each(rewrite_mcp),
        Value::Object(values) => values.values_mut().for_each(rewrite_mcp),
        _ => {}
    }
}
