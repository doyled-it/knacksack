use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

use serde_json::{Value, json};

use super::{ExecutableError, JsonObject, PartSource, PluginFiles};
use crate::{checksum::fold_package_path, source::normalize_subdir};

/// Manifest paths, ordered Claude Code then Codex.
pub const MANIFESTS: [&str; 2] = [".claude-plugin/plugin.json", ".codex-plugin/plugin.json"];
/// Default MCP configuration paths.
pub const MCP_FILES: [&str; 2] = [".mcp.json", ".codex-mcp.json"];
pub const DEFAULT_HOOKS: &str = "hooks/hooks.json";
const DEFAULT_LSP: &str = ".lsp.json";
const DEFAULT_MONITORS: &str = "monitors/monitors.json";
const SETTINGS_FILE: &str = "settings.json";
pub(super) const COMMAND_SETTINGS: [&str; 2] = ["statusLine", "subagentStatusLine"];

#[derive(Clone, Copy)]
pub(super) enum Loader {
    Manifest,
    Hooks,
    Mcp,
    Lsp,
    Monitors,
    Settings,
}

pub type ManifestFiles = Vec<(String, JsonObject)>;

pub(super) type LoadResult = Result<Option<(String, Value)>, ExecutableError>;

pub(super) struct Definition {
    pub source: PartSource,
    pub id: String,
    pub path: String,
    pub value: Value,
}

impl Definition {
    fn new(source: PartSource, id: &str, path: &str, value: Value) -> Self {
        Self {
            source,
            id: id.to_owned(),
            path: path.to_owned(),
            value,
        }
    }

    pub(super) fn hook(hook: HookDefinition) -> Self {
        Self::hook_with_source(hook, PartSource::PluginHook)
    }

    pub(super) fn hook_with_source(hook: HookDefinition, source: PartSource) -> Self {
        let value = hook.definition();
        Self {
            source,
            id: hook.id,
            path: hook.path,
            value,
        }
    }
}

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
    hooks(manifests, |path, _| read(files, path)).map(|(hooks, _)| hooks)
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
        .map(|found| found.map(|(path, object)| (path, Value::Object(object))))
        .map_err(|error| ExecutableError::loader(path, error))
}

type Hooks = (Vec<HookDefinition>, Vec<Definition>);

pub(super) fn hooks(
    manifests: &ManifestFiles,
    load: impl FnMut(&str, Loader) -> LoadResult,
) -> Result<Hooks, ExecutableError> {
    let mut hooks = Vec::new();
    let mut modules = Vec::new();
    components(
        manifests,
        "hooks",
        &[DEFAULT_HOOKS],
        Loader::Hooks,
        load,
        |path, object, inline| {
            let listed_modules = object.get("modules");
            if inline
                && (listed_modules.is_some()
                    || object
                        .get("hooks")
                        .and_then(|events| events.get("modules"))
                        .is_some())
            {
                return Err(ExecutableError::loader(
                    path,
                    "modules in an inline hooks object are not supported; list them in hooks/hooks.json",
                ));
            }
            if let Some(value) = listed_modules {
                let paths = as_array(path, "modules", value)?;
                for entry in paths {
                    let relative = entry.as_str().ok_or_else(|| {
                        ExecutableError::loader(path, "modules must contain string paths")
                    })?;
                    let id = module_path(path, relative)?;
                    let definition = Value::String(id.clone());
                    modules.push(Definition::new(PartSource::Module, &id, path, definition));
                }
            }
            let events = match object.get("hooks") {
                Some(_) if inline && object.len() != 1 => {
                    return Err(ExecutableError::loader(
                        path,
                        "inline hooks wrapper may only contain `hooks`",
                    ));
                }
                Some(value) if inline => as_object(path, "hooks", value)?,
                None if inline => object,
                _ => match hook_file_events(object)
                    .map_err(|error| ExecutableError::loader(path, error))?
                {
                    Some(events) => events,
                    None => return Ok(()),
                },
            };
            hooks.extend(hook_events(path, events)?);
            Ok(())
        },
    )?;
    Ok((hooks, modules))
}

/// Read a hook file's wrapped events. A module-only file has no event map.
pub fn hook_file_events(object: &JsonObject) -> Result<Option<&JsonObject>, String> {
    if let Some(key) = object
        .keys()
        .find(|key| !matches!(key.as_str(), "hooks" | "description" | "modules"))
    {
        return Err(format!("unexpected key {key:?} next to hooks"));
    }
    match object.get("hooks") {
        Some(Value::Object(events)) => Ok(Some(events)),
        Some(_) => Err("hooks must be a JSON object".into()),
        None if object.contains_key("modules") => Ok(None),
        None => Err("missing hooks object".into()),
    }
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
                Some(_) if inline => {
                    return Err(ExecutableError::loader(
                        path,
                        "inline mcpServers must be a server map without a `mcpServers` wrapper",
                    ));
                }
                Some(wrapped) => as_object(path, "mcpServers", wrapped)?,
                None => object,
            };
            for (name, server) in servers {
                check_name(path, "MCP server", name)?;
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

pub(super) fn lsp(
    manifests: &ManifestFiles,
    mut load: impl FnMut(&str, Loader) -> LoadResult,
) -> Result<Vec<Definition>, ExecutableError> {
    let mut definitions = Vec::new();
    let mut loaded_paths = BTreeSet::new();
    if let Some((path, value)) = load(DEFAULT_LSP, Loader::Lsp)? {
        lsp_servers(&mut definitions, &path, &value, false)?;
        loaded_paths.insert(fold_package_path(&path));
    }
    for (path, manifest) in manifests {
        let Some(value) = manifest.get("lspServers") else {
            continue;
        };
        let entries = value
            .as_array()
            .map_or_else(|| std::slice::from_ref(value), Vec::as_slice);
        for entry in entries {
            if let Some(relative) = entry.as_str() {
                let requested = component_path(path, relative)?;
                if loaded_paths.insert(fold_package_path(&requested)) {
                    let (loader, value) =
                        load_required(&requested, "lspServers", Loader::Lsp, &mut load)?;
                    lsp_servers(&mut definitions, &loader, &value, false)?;
                }
            } else {
                lsp_servers(&mut definitions, path, entry, true)?;
            }
        }
    }
    Ok(definitions)
}

fn lsp_servers(
    definitions: &mut Vec<Definition>,
    path: &str,
    value: &Value,
    inline: bool,
) -> Result<(), ExecutableError> {
    let servers = if inline {
        if value.get("lspServers").is_some() {
            return Err(ExecutableError::loader(
                path,
                "inline lspServers must be a server map without a `lspServers` wrapper",
            ));
        }
        value
    } else {
        unwrap_loader(path, value, "lspServers")?
    };
    for (name, server) in as_object(path, "lspServers", servers)? {
        check_name(path, "LSP server", name)?;
        as_object(path, "LSP server", server)?;
        definitions.push(Definition::new(PartSource::Lsp, name, path, server.clone()));
    }
    Ok(())
}

pub(super) fn monitors(
    manifests: &ManifestFiles,
    mut load: impl FnMut(&str, Loader) -> LoadResult,
) -> Result<Vec<Definition>, ExecutableError> {
    let mut definitions = Vec::new();
    if let Some((path, value)) = load(DEFAULT_MONITORS, Loader::Monitors)? {
        add_monitors(
            &mut definitions,
            &path,
            unwrap_loader(&path, &value, "monitors")?,
        )?;
    }
    for (path, manifest) in manifests {
        for value in [
            manifest.get("monitors"),
            manifest
                .get("experimental")
                .and_then(|value| value.get("monitors")),
        ]
        .into_iter()
        .flatten()
        {
            if let Some(relative) = value.as_str() {
                let requested = component_path(path, relative)?;
                let (loader, value) =
                    load_required(&requested, "monitors", Loader::Monitors, &mut load)?;
                add_monitors(
                    &mut definitions,
                    &loader,
                    unwrap_loader(&loader, &value, "monitors")?,
                )?;
            } else {
                add_monitors(&mut definitions, path, value)?;
            }
        }
    }
    Ok(definitions)
}

fn unwrap_loader<'a>(
    path: &str,
    value: &'a Value,
    field: &str,
) -> Result<&'a Value, ExecutableError> {
    let Some(object) = value.as_object() else {
        return Ok(value);
    };
    match object.get(field) {
        Some(_) if object.len() != 1 => Err(ExecutableError::loader(
            path,
            format!("{field} wrapper may only contain `{field}`"),
        )),
        Some(wrapped) => Ok(wrapped),
        None => Ok(value),
    }
}

fn add_monitors(
    definitions: &mut Vec<Definition>,
    path: &str,
    value: &Value,
) -> Result<(), ExecutableError> {
    for monitor in as_array(path, "monitors", value)? {
        let fields = as_object(path, "monitor", monitor)?;
        let name = fields
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| ExecutableError::loader(path, "monitor must have a string name"))?;
        check_name(path, "monitor", name)?;
        if fields.get("command").and_then(Value::as_str).is_none() {
            return Err(ExecutableError::loader(
                path,
                format!("monitor {name:?} must have a string command"),
            ));
        }
        definitions.push(Definition::new(
            PartSource::Monitor,
            name,
            path,
            monitor.clone(),
        ));
    }
    Ok(())
}

pub(super) fn settings(
    mut load: impl FnMut(&str, Loader) -> LoadResult,
) -> Result<Vec<Definition>, ExecutableError> {
    let Some((path, value)) = load(SETTINGS_FILE, Loader::Settings)? else {
        return Ok(Vec::new());
    };
    if value.get("hooks").is_some() {
        return Err(ExecutableError::loader(
            &path,
            "hooks in plugin settings.json are not supported",
        ));
    }
    let mut definitions = Vec::new();
    for key in COMMAND_SETTINGS {
        if let Some(setting) = value.get(key).filter(|value| command_setting(value)) {
            definitions.push(Definition::new(
                PartSource::Setting,
                key,
                &path,
                setting.clone(),
            ));
        }
    }
    Ok(definitions)
}

pub(super) fn command_setting(value: &Value) -> bool {
    value.get("command").is_some_and(Value::is_string)
}

fn check_name(path: &str, kind: &str, name: &str) -> Result<(), ExecutableError> {
    if valid_server_name(name) {
        Ok(())
    } else {
        Err(ExecutableError::loader(
            path,
            format!(
                "invalid {kind} name {name:?}. Expected 1 to 128 ASCII letters, digits, dots, underscores or hyphens"
            ),
        ))
    }
}

fn load_required(
    path: &str,
    field: &str,
    loader: Loader,
    load: &mut impl FnMut(&str, Loader) -> LoadResult,
) -> Result<(String, Value), ExecutableError> {
    load(path, loader)?.ok_or_else(|| {
        ExecutableError::loader(path, format!("the manifest's {field} file is missing"))
    })
}

pub(super) fn component_path(path: &str, relative: &str) -> Result<String, ExecutableError> {
    normalize_subdir(relative)
        .ok()
        .filter(|_| !relative.contains(':'))
        .ok_or_else(|| {
            ExecutableError::loader(path, format!("invalid component path {relative:?}. Expected a relative file path inside the plugin"))
        })
}

/// Resolve a module entry from its hooks file to a path relative to the plugin root.
pub fn module_path(loader: &str, relative: &str) -> Result<String, ExecutableError> {
    let invalid =
        |rule| ExecutableError::loader(loader, format!("invalid module path {relative:?}. {rule}"));
    let outside =
        || invalid("Expected a path relative to the hooks file that stays inside the plugin");
    if relative.is_empty()
        || relative.starts_with('/')
        || relative.contains([':', '?', '#', '\\'])
        || relative.chars().any(char::is_control)
    {
        return Err(outside());
    }
    if relative.contains(['$', '~', '%']) {
        return Err(invalid("Module paths cannot contain '$', '~', or '%'"));
    }
    if relative.ends_with('/') {
        return Err(invalid("Module paths cannot end with '/'"));
    }
    let mut segments: Vec<_> = loader
        .rsplit_once('/')
        .map_or_else(Vec::new, |(parent, _)| parent.split('/').collect());
    let mut seen_name = false;
    for segment in relative.split('/') {
        match segment {
            "" | "." => (),
            ".." if seen_name => {
                return Err(invalid(
                    "Parent segments ('..') must precede all named segments",
                ));
            }
            ".." => {
                segments.pop().ok_or_else(outside)?;
            }
            name => {
                segments.push(name);
                seen_name = true;
            }
        }
    }
    if segments.is_empty() {
        return Err(outside());
    }
    Ok(segments.join("/"))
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
                paths.insert(component_path(path, relative)?, true);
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
            Some((path, Value::Object(json))) => {
                objects.insert((path, false), json);
            }
            Some((path, _)) => {
                return Err(ExecutableError::loader(&path, "expected a JSON object"));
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

pub(super) fn as_object<'a>(
    path: &str,
    field: &str,
    value: &'a Value,
) -> Result<&'a JsonObject, ExecutableError> {
    value
        .as_object()
        .ok_or_else(|| ExecutableError::loader(path, format!("{field} must be a JSON object")))
}

fn as_array<'a>(path: &str, field: &str, value: &'a Value) -> Result<&'a [Value], ExecutableError> {
    value
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| ExecutableError::loader(path, format!("{field} must be a JSON array")))
}
