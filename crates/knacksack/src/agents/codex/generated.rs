//! Generate the plugin tree for the adapter.
//!
//! Command MCP servers always receive `cwd = "."` so relative arguments resolve
//! inside the plugin. String values, including those inside arrays and objects,
//! rewrite the literal `${CLAUDE_PLUGIN_ROOT}/` and `${PLUGIN_ROOT}/` prefixes to `./`.
use std::{collections::BTreeSet, fs, path::Path};

use serde_json::{Value, json};

use crate::{
    agents::{
        AdapterError, Agent, DesiredPackage,
        build::{self, BuildError, BuildSpec, CommandRewrite, FinishCtx, NoRewrite},
        parts::{DEFAULT_HOOKS, MANIFESTS, MCP_FILES, View, component_path},
    },
    checksum::{Checksum, Domain, checksum, entries_from_dir},
    executable::PartSource,
};

pub(super) fn directory_checksum(path: &Path) -> Result<Checksum, AdapterError> {
    let entries = entries_from_dir(path).map_err(|error| AdapterError::io(path, error))?;
    checksum(Domain::Tree, &entries).map_err(|error| AdapterError::io(path, error))
}

pub(super) fn build(
    package: &DesiredPackage,
    dest: &Path,
    codex_root: Option<&Path>,
) -> Result<Checksum, AdapterError> {
    if directory_checksum(&package.tree)? != package.checksum {
        return Err(AdapterError::Conflict {
            message: format!("store checksum changed for {:?}", package.name),
        });
    }
    let rewrite = package.sandbox.rewrite(Agent::Codex, codex_root);
    let built = build::build_plugin(
        &BuildSpec {
            name: &package.name,
            version: package.version.as_ref(),
            agent: Agent::Codex,
            kind: package.kind,
            tree: &package.tree,
            without: &package.without,
            rewrite: rewrite
                .as_ref()
                .map_or(&NoRewrite as &dyn CommandRewrite, |rewrite| rewrite),
            finish: &finish,
        },
        dest,
    )
    .map_err(|error| AdapterError::io(dest, error))?;
    package.check_built_parts(&built.parts, Agent::Codex)?;
    Ok(built.generated_checksum)
}

pub(super) fn cache_version(package: &DesiredPackage) -> Result<String, AdapterError> {
    if let Some(version) = &package.version {
        return Ok(version.to_string());
    }
    let version = View::new(&package.tree)
        .read_json(MANIFESTS[1])
        .map_err(|error| AdapterError::invalid_package(&package.name, error))?
        .and_then(|manifest| manifest.get("version")?.as_str().map(str::to_owned))
        .unwrap_or_else(|| "local".into());
    // Codex PluginStore uses the manifest version or "local" as a path segment.
    if version.is_empty()
        || matches!(version.as_str(), "." | "..")
        || !version
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b'+'))
    {
        return Err(AdapterError::invalid_package(
            &package.name,
            "invalid Codex cache version",
        ));
    }
    Ok(version)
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
        .iter()
        .find(|part| part.source == PartSource::PluginHook)
        .and_then(|part| part.id.split_once(':'))
        .map(|(path, _)| path);
    let mut loaders = BTreeSet::from([DEFAULT_HOOKS.to_owned()]);
    for (path, config) in MANIFESTS.into_iter().zip([&claude, &manifest]) {
        if let Some(relative) = config.get("hooks").and_then(Value::as_str) {
            loaders.insert(component_path(&dir.join(path), relative)?);
        }
    }
    for requested in loaders {
        if let Some(path) = view.loader_path(&requested)? {
            omit_hook_modules(&view, &path)?;
        }
    }
    if let Some(path) = hook_source {
        if super::has_multiple_hook_files(context.parts) {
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
    if context
        .parts
        .mcp
        .iter()
        .any(|part| part.runs_on(Agent::Codex))
    {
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

fn omit_hook_modules(view: &View<'_>, path: &str) -> Result<(), BuildError> {
    // Codex rejects the whole hook loader if it sees the Claude-only modules key.
    if let Some(mut loader) = view.read_json(path)?
        && loader.shift_remove("modules").is_some()
    {
        loader.entry("hooks").or_insert_with(|| json!({}));
        let path = view.root.join(path);
        let bytes = build::json_bytes(&path, &loader)?;
        fs::write(&path, bytes).map_err(|source| BuildError::Io { path, source })?;
    }
    Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::{PackageKind, parts};

    #[test]
    fn generated_hook_loaders_omit_claude_modules() {
        for (path, manifest, has_hook, inline) in [
            ("hooks/hooks.json", None, true, false),
            ("config/extra-hooks.json", Some(MANIFESTS[0]), true, false),
            ("config/extra-hooks.json", Some(MANIFESTS[0]), false, false),
            ("config/extra-hooks.json", Some(MANIFESTS[1]), true, false),
            ("hooks/hooks.json", None, false, false),
            ("hooks/hooks.json", Some(MANIFESTS[0]), false, true),
        ] {
            let scratch = tempfile::tempdir().unwrap();
            let tree = scratch.path().join("tree");
            let loader_path = tree.join(path);
            let module_dir = loader_path.parent().unwrap().join("code");
            fs::create_dir_all(&module_dir).unwrap();
            fs::write(module_dir.join("mod.js"), "export {};").unwrap();
            let mut source = json!({"description": "proof", "modules": ["./code/mod.js"]});
            let hooks = if has_hook {
                json!({"Stop": [{"hooks": [{"type": "command", "command": "fixture"}]}]})
            } else {
                json!({})
            };
            if has_hook {
                source["hooks"] = hooks.clone();
            }
            fs::write(&loader_path, pretty(&source).unwrap()).unwrap();
            if let Some(manifest) = manifest {
                let hooks = if inline {
                    json!({"Stop": [{"hooks": [{"type": "command", "command": "fixture"}]}]})
                } else {
                    json!(path)
                };
                let manifest_path = tree.join(manifest);
                fs::create_dir(manifest_path.parent().unwrap()).unwrap();
                fs::write(
                    manifest_path,
                    pretty(&json!({"name": "demo", "hooks": hooks})).unwrap(),
                )
                .unwrap();
            }
            let package = DesiredPackage {
                sandbox: Default::default(),
                name: "demo".into(),
                version: None,
                source: crate::source::SourceId::path("tree").unwrap(),
                checksum: directory_checksum(&tree).unwrap(),
                parts: parts::parse(&tree).unwrap(),
                tree,
                without: vec![],
                kind: PackageKind::Plugin,
                approvals: vec![],
            };
            let dest = scratch.path().join("generated");
            build(&package, &dest, None).unwrap();
            let generated = View::new(&dest).read_json(path).unwrap().unwrap();
            assert!(parts::parse(&dest).unwrap().modules.is_empty());
            assert_eq!(
                Value::Object(generated),
                json!({"description": "proof", "hooks": hooks})
            );
            assert_eq!(
                fs::read_to_string(&loader_path).unwrap(),
                String::from_utf8(pretty(&source).unwrap()).unwrap()
            );
            assert_eq!(
                parts::parse(&dest).unwrap().for_agent(Agent::Codex).count(),
                usize::from(has_hook || inline)
            );
            if inline {
                let view = View::new(&dest);
                assert_eq!(
                    view.read_json(MANIFESTS[1]).unwrap().unwrap()["hooks"],
                    "./.claude-plugin/plugin.json"
                );
                let parts = parts::parse(&dest).unwrap();
                assert_eq!(parts.hooks[0].id, ".claude-plugin/plugin.json:stop:0:0");
            }
        }
    }

    #[test]
    fn a_frontmatter_hook_and_an_inline_lsp_do_not_block_codex_generation() {
        let scratch = tempfile::tempdir().unwrap();
        let tree = scratch.path().join("tree");
        for (path, content) in [
            (
                ".claude-plugin/plugin.json",
                r#"{"name":"demo","hooks":{"Stop":[{"hooks":[{"command":"fixture"}]}]},"lspServers":{"fixture":{"command":"fixture"}}}"#,
            ),
            (
                "skills/fixture/SKILL.md",
                "---\nhooks: {Stop: [{hooks: [{command: fixture}]}]}\n---\n",
            ),
        ] {
            let file = tree.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, content).unwrap();
        }
        let package = DesiredPackage {
            sandbox: Default::default(),
            name: "demo".into(),
            version: None,
            source: crate::source::SourceId::path("tree").unwrap(),
            checksum: directory_checksum(&tree).unwrap(),
            parts: parts::parse(&tree).unwrap(),
            tree,
            without: vec![],
            kind: PackageKind::Plugin,
            approvals: vec![],
        };
        assert_eq!(package.parts.hooks.len(), 2);
        assert_eq!(package.parts.lsp.len(), 1);
        let dest = scratch.path().join("generated");
        build(&package, &dest, None).unwrap();
        let generated = parts::parse(&dest).unwrap();
        assert_eq!(generated.for_agent(Agent::Codex).count(), 1);
        assert!(dest.join("skills/fixture/SKILL.md").is_file());
    }
}
