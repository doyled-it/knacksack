use std::{collections::BTreeMap, rc::Rc};

use serde_json::{Value, json};

use super::{ExecutableError, JsonObject, PluginFiles};
use crate::source::normalize_subdir;

/// Manifest paths, ordered Claude Code then Codex.
pub const MANIFESTS: [&str; 2] = [".claude-plugin/plugin.json", ".codex-plugin/plugin.json"];
/// Default MCP configuration paths.
pub const MCP_FILES: [&str; 2] = [".mcp.json", ".codex-mcp.json"];
pub const DEFAULT_HOOKS: &str = "hooks/hooks.json";

#[derive(Clone, Copy)]
pub(super) enum Loader {
    Manifest,
    Hooks,
    Mcp,
}

pub type ManifestFiles = Vec<(String, JsonObject)>;

pub(super) type LoadResult = Result<Option<(String, JsonObject)>, ExecutableError>;

/// The definition of one hook, with its original event and group metadata.
#[derive(Debug)]
pub struct HookDefinition {
    pub id: String,
    pub path: String,
    pub event: String,
    pub group: Rc<JsonObject>,
    pub handler: JsonObject,
}

impl HookDefinition {
    pub(super) fn definition(&self) -> Value {
        json!({"event": self.event, "group": self.group.as_ref(), "hook": self.handler})
    }
}

/// The definition of one MCP server and the file that defines it.
#[derive(Debug)]
pub struct McpDefinition {
    pub id: String,
    pub path: String,
    pub server: JsonObject,
}

/// Collect hook definitions from plugin manifests and their conventional and named loaders.
pub fn collect_hooks(
    files: &dyn PluginFiles,
    manifests: &ManifestFiles,
) -> Result<Vec<HookDefinition>, ExecutableError> {
    hooks(manifests, |path, _| read(files, path))
}

/// Collect server definitions from plugin manifests and their conventional and named loaders.
pub fn collect_mcp(
    files: &dyn PluginFiles,
    manifests: &ManifestFiles,
) -> Result<Vec<McpDefinition>, ExecutableError> {
    mcp(manifests, |path, _| read(files, path))
}

fn read(files: &dyn PluginFiles, path: &str) -> LoadResult {
    files
        .resolve_json(path)
        .map_err(|error| ExecutableError::loader(path, error))
}

pub(super) fn hooks(
    manifests: &ManifestFiles,
    load: impl FnMut(&str, Loader) -> LoadResult,
) -> Result<Vec<HookDefinition>, ExecutableError> {
    let mut definitions = Vec::new();
    components(
        manifests,
        "hooks",
        &[DEFAULT_HOOKS],
        Loader::Hooks,
        load,
        |path, object, inline| {
            let events = match object.get("hooks") {
                Some(_) if inline && object.len() != 1 => {
                    return Err(ExecutableError::loader(
                        path,
                        "inline hooks wrapper may only contain `hooks`",
                    ));
                }
                Some(value) => as_object(path, "hooks", value)?,
                None if inline => object,
                None => return Err(ExecutableError::loader(path, "missing hooks object")),
            };
            definitions.extend(hook_events(path, events)?);
            Ok(())
        },
    )?;
    Ok(definitions)
}

/// Enumerate hooks in one event map, ordered by normalized event and numeric indices.
pub fn hook_events(
    file: &str,
    events: &JsonObject,
) -> Result<Vec<HookDefinition>, ExecutableError> {
    let mut result = Vec::new();
    let mut events: Vec<_> = events.iter().collect();
    events.sort_by_cached_key(|(event, _)| (snake_case(event), event.as_str()));
    for (event, groups) in events {
        if event.is_empty() || event.contains(':') {
            return Err(ExecutableError::loader(
                file,
                format!("invalid hook event name {event:?}"),
            ));
        }
        let key = snake_case(event);
        let groups = groups.as_array().ok_or_else(|| {
            ExecutableError::loader(
                file,
                format!("{event} must contain an array of hook groups"),
            )
        })?;
        for (group_index, group) in groups.iter().enumerate() {
            let mut fields = as_object(file, "hook group", group)?.clone();
            let handlers = fields.remove("hooks");
            let handlers = handlers.as_ref().and_then(Value::as_array).ok_or_else(|| {
                ExecutableError::loader(
                    file,
                    format!("{event} group {group_index} must contain a hooks array"),
                )
            })?;
            let fields = Rc::new(fields);
            for (hook_index, hook) in handlers.iter().enumerate() {
                result.push(HookDefinition {
                    id: format!("{file}:{key}:{group_index}:{hook_index}"),
                    path: file.to_owned(),
                    event: event.to_owned(),
                    group: Rc::clone(&fields),
                    handler: as_object(file, "hook handler", hook)?.clone(),
                });
            }
        }
    }
    Ok(result)
}

/// Normalize a hook event to its spelling in part IDs.
pub fn snake_case(event: &str) -> String {
    let mut result = String::new();
    let mut previous = None;
    let mut chars = event.chars().peekable();
    while let Some(current) = chars.next() {
        if current.is_ascii_uppercase()
            && previous.is_some_and(|ch: char| {
                ch.is_ascii_lowercase()
                    || ch.is_ascii_digit()
                    || (ch.is_ascii_uppercase()
                        && chars.peek().is_some_and(char::is_ascii_lowercase))
            })
        {
            result.push('_');
        }
        result.push(current.to_ascii_lowercase());
        previous = Some(current);
    }
    result
}

pub(super) fn mcp(
    manifests: &ManifestFiles,
    load: impl FnMut(&str, Loader) -> LoadResult,
) -> Result<Vec<McpDefinition>, ExecutableError> {
    let mut definitions = Vec::new();
    components(
        manifests,
        "mcpServers",
        &MCP_FILES,
        Loader::Mcp,
        load,
        |path, object, inline| {
            let servers = match object.get("mcpServers") {
                Some(wrapped) if !inline => as_object(path, "mcpServers", wrapped)?,
                _ => object,
            };
            for (name, server) in servers {
                if !valid_server_name(name) {
                    return Err(ExecutableError::loader(
                        path,
                        format!(
                            "invalid MCP server name {name:?}. Expected 1 to 128 ASCII letters, digits, dots, underscores or hyphens"
                        ),
                    ));
                }
                definitions.push(McpDefinition {
                    id: name.clone(),
                    path: path.to_owned(),
                    server: as_object(path, "MCP server", server)?.clone(),
                });
            }
            Ok(())
        },
    )?;
    definitions.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(definitions)
}

pub fn valid_server_name(name: &str) -> bool {
    (1..=128).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

fn components(
    manifests: &ManifestFiles,
    field: &str,
    defaults: &[&str],
    loader: Loader,
    mut load: impl FnMut(&str, Loader) -> LoadResult,
    mut collect: impl FnMut(&str, &JsonObject, bool) -> Result<(), ExecutableError>,
) -> Result<(), ExecutableError> {
    let mut paths: BTreeMap<_, _> = defaults
        .iter()
        .map(|path| (path.to_string(), false))
        .collect();
    let mut objects = BTreeMap::new();
    for (path, manifest) in manifests {
        match manifest.get(field) {
            None => (),
            Some(Value::String(relative)) => {
                let normalized = normalize_subdir(relative)
                    .ok()
                    .filter(|_| !relative.contains(':'))
                    .ok_or_else(|| {
                        ExecutableError::loader(path, format!("invalid component path {relative:?}. Expected a relative file path inside the plugin"))
                    })?;
                paths.insert(normalized, true);
            }
            Some(Value::Object(inline)) => {
                objects.insert((path.clone(), true), inline.clone());
            }
            Some(_) => {
                return Err(ExecutableError::loader(
                    path,
                    format!("{field} must be an object or a relative file path"),
                ));
            }
        }
    }
    // A default path and a reference may resolve to the same entry. Read its parts once.
    for (requested, required) in paths {
        match load(&requested, loader)? {
            Some((path, json)) => {
                objects.insert((path, false), json);
            }
            None if required => {
                return Err(ExecutableError::loader(
                    &requested,
                    format!("the manifest's {field} file is missing"),
                ));
            }
            None => (),
        }
    }
    for ((path, inline), object) in objects {
        collect(&path, &object, inline)?;
    }
    Ok(())
}

fn as_object<'a>(
    path: &str,
    field: &str,
    value: &'a Value,
) -> Result<&'a JsonObject, ExecutableError> {
    value
        .as_object()
        .ok_or_else(|| ExecutableError::loader(path, format!("{field} must be a JSON object")))
}
