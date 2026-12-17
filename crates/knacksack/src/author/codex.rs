use std::{io, path::Path};

use serde_json::{Map, Value, json};

use crate::manifest::{Marketplace, Package};

use super::{
    GeneratedFile, HOOKS, ListedPlugin, MCP,
    catalog::{entries_by_name, merge_entries},
    claude,
    generated::{merge_fields, read_document},
    invalid, mcp_servers, plugin_fields, read_object, remote_source,
};

pub(super) const PLUGIN_DIR: &str = ".codex-plugin";
pub const PLUGIN_FILE: &str = ".codex-plugin/plugin.json";
pub const MARKETPLACE_FILE: &str = ".agents/plugins/marketplace.json";
pub const MCP_FILE: &str = ".codex-mcp.json";

pub fn plugin(root: &Path, package: &Package) -> io::Result<GeneratedFile> {
    let mut fields = plugin_fields(package);
    for (key, present, value) in [
        ("skills", root.join("skills").is_dir(), "./skills/"),
        ("hooks", root.join(HOOKS).is_file(), "./hooks/hooks.json"),
        ("mcpServers", root.join(MCP).is_file(), "./.codex-mcp.json"),
    ] {
        if present {
            fields.insert(key.into(), json!(value));
        }
    }
    GeneratedFile::merge(
        root.join(PLUGIN_FILE),
        &[
            "name",
            "version",
            "description",
            "skills",
            "hooks",
            "mcpServers",
        ],
        fields,
    )
}

pub fn marketplace(
    root: &Path,
    marketplace: &Marketplace,
    plugins: &[ListedPlugin<'_>],
) -> io::Result<GeneratedFile> {
    let claude = read_document(&root.join(claude::MARKETPLACE_FILE))?;
    let claude_entries =
        entries_by_name(claude.as_ref().and_then(|catalog| catalog.get("plugins")));
    let mut plugins = plugins
        .iter()
        .map(|plugin| {
            let source = match plugin {
                ListedPlugin::Local { path, .. } => {
                    json!({"path": format!("./{path}"), "source": "local"})
                }
                ListedPlugin::Remote(remote) => remote_source(remote)?,
            };
            Ok(Map::from_iter([
                ("name".into(), json!(plugin.name())),
                ("source".into(), source),
                (
                    "policy".into(),
                    json!({"authentication": "ON_INSTALL", "installation": "AVAILABLE"}),
                ),
            ]))
        })
        .collect::<io::Result<Vec<_>>>()?;
    GeneratedFile::edit(root.join(MARKETPLACE_FILE), |document| {
        let existing = document.get("plugins");
        let codex_entries = entries_by_name(existing);
        for entry in &mut plugins {
            let name = entry["name"].as_str().expect("generated plugin has a name");
            let category = claude_entries
                .get(name)
                .and_then(|entry| entry.get("category"))
                .or_else(|| {
                    codex_entries
                        .get(name)
                        .and_then(|entry| entry.get("category"))
                });
            entry.insert(
                "category".into(),
                category.cloned().unwrap_or_else(|| json!("Productivity")),
            );
        }
        let fields = Map::from_iter([
            ("name".into(), json!(marketplace.name)),
            ("plugins".into(), merge_entries(existing, plugins, &[])),
        ]);
        merge_fields(document, fields);
    })
}

pub fn mcp(root: &Path) -> io::Result<Option<GeneratedFile>> {
    let input = root.join(MCP);
    let Some(document) = read_object(&input)? else {
        return Ok(None);
    };
    let mut servers = mcp_servers(&input, &document)?.clone();
    for (name, server) in &mut servers {
        let server = server
            .as_object_mut()
            .ok_or_else(|| invalid(&input, format!("expected an object for server {name}")))?;
        for value in server.values_mut() {
            rewrite_mcp_paths(value);
        }
        if server.get("command").is_some_and(Value::is_string) {
            server.insert("cwd".into(), json!("."));
        }
    }
    let mut output = if document.contains_key("mcpServers") {
        document
    } else {
        Map::new()
    };
    output.insert("mcpServers".into(), Value::Object(servers));
    GeneratedFile::replace(root.join(MCP_FILE), output).map(Some)
}

fn rewrite_mcp_paths(value: &mut Value) {
    match value {
        Value::String(text) => {
            const PLUGIN_ROOT: &str = "${CLAUDE_PLUGIN_ROOT}/";
            if text.contains(PLUGIN_ROOT) {
                *text = text.replace(PLUGIN_ROOT, "./");
            }
        }
        Value::Array(values) => values.iter_mut().for_each(rewrite_mcp_paths),
        Value::Object(fields) => fields.values_mut().for_each(rewrite_mcp_paths),
        _ => {}
    }
}
