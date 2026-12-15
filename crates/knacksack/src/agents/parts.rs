//! Enumerate plugin components and derive the hook and MCP approval IDs.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use knacksack_index::ApprovalKind;
use serde_json::{Map, Value};

use super::types::{PartId, Parts};
use crate::ExitCode;
use crate::manifest::normalize_plugin_path;
use crate::output::diagnostic::Diagnostic;

const MAX_JSON_BYTES: u64 = 1024 * 1024;
/// Manifest paths, ordered Claude Code then Codex.
pub const MANIFESTS: [&str; 2] = [".claude-plugin/plugin.json", ".codex-plugin/plugin.json"];
/// Default MCP configuration paths.
pub const MCP_FILES: [&str; 2] = [".mcp.json", ".codex-mcp.json"];
pub const DEFAULT_HOOKS: &str = "hooks/hooks.json";

/// A component that could not be read or validated.
#[derive(Debug)]
pub struct PartsError {
    path: PathBuf,
    cause: String,
}

impl PartsError {
    fn new(path: impl Into<PathBuf>, cause: impl ToString) -> Self {
        Self {
            path: path.into(),
            cause: cause.to_string(),
        }
    }
}

impl fmt::Display for PartsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "cannot read plugin parts at {}: {}",
            self.path.display(),
            self.cause
        )
    }
}

impl std::error::Error for PartsError {}

impl From<PartsError> for Diagnostic {
    fn from(error: PartsError) -> Self {
        Self::new(
            format!("cannot read plugin parts at {}", error.path.display()),
            ExitCode::Failure,
        )
        .cause(error.cause)
        .help("fix the reported component in the package source, then run `ks lock`")
    }
}

/// Read the components declared by either supported plugin layout.
pub fn parse(dir: &Path) -> Result<Parts, PartsError> {
    View::new(dir).parse()
}

/// Read hook IDs and command text in the same order as the parts list.
pub fn hook_commands(dir: &Path) -> Result<Vec<(PartId, String)>, PartsError> {
    let view = View::new(dir);
    Ok(collect_hooks(&view, &view.manifests()?)?
        .into_iter()
        .map(|hook| (hook.part, hook.command))
        .collect())
}

/// Source spelling of an executable part shown for review.
pub(crate) struct ExecutableCommand {
    pub(crate) part: PartId,
    pub(crate) event: Option<String>,
    pub(crate) handler: Option<String>,
    pub(crate) command: String,
}

/// JSON object as read from a component file.
pub(super) type JsonObject = Map<String, Value>;
type Manifests = Vec<(&'static str, JsonObject)>;

/// A plugin tree with staged file removals and JSON edits applied in memory.
pub(super) struct View<'a> {
    /// Root of the source tree.
    pub(super) root: &'a Path,
    /// Files and directories masked from the source tree.
    pub(super) removed: BTreeSet<PathBuf>,
    /// Updated JSON objects, keyed by source-relative path.
    pub(super) json: BTreeMap<PathBuf, JsonObject>,
}

impl<'a> View<'a> {
    /// Read the original tree without any edits.
    pub(super) fn new(root: &'a Path) -> Self {
        Self {
            root,
            removed: BTreeSet::new(),
            json: BTreeMap::new(),
        }
    }

    /// Read parts from the current view.
    pub(super) fn parse(&self) -> Result<Parts, PartsError> {
        let manifests = self.manifests()?;
        Ok(Parts {
            skills: self.component_names("skills", true)?,
            commands: self.component_names("commands", false)?,
            agents: self.component_names("agents", false)?,
            hooks: collect_hooks(self, &manifests)?
                .into_iter()
                .map(|hook| hook.part)
                .collect(),
            mcp: collect_mcp(self, &manifests)?.into_keys().collect(),
        })
    }

    pub(super) fn executable_commands(&self) -> Result<Vec<ExecutableCommand>, PartsError> {
        let manifests = self.manifests()?;
        let mut commands = collect_hooks(self, &manifests)?;
        commands.extend(
            collect_mcp(self, &manifests)?
                .into_iter()
                .map(|(part, descriptions)| ExecutableCommand {
                    part,
                    event: None,
                    handler: None,
                    command: descriptions.into_iter().collect::<Vec<_>>().join(" / "),
                }),
        );
        Ok(commands)
    }

    /// Read manifests that are visible in the view.
    pub(super) fn manifests(&self) -> Result<Manifests, PartsError> {
        let dir = self.root;
        let meta = dir
            .symlink_metadata()
            .map_err(|error| PartsError::new(dir, error))?;
        reject_link(dir, &meta)?;
        if !meta.is_dir() {
            return Err(PartsError::new(dir, "the plugin root must be a directory"));
        }
        let mut manifests = Vec::new();
        for path in MANIFESTS {
            if let Some(json) = self.read_json(path)? {
                manifests.push((path, json));
            }
        }
        Ok(manifests)
    }

    /// Read metadata only for paths that remain visible.
    pub(super) fn metadata(&self, relative: &Path) -> Result<Option<Metadata>, PartsError> {
        if relative.ancestors().any(|path| self.removed.contains(path)) {
            return Ok(None);
        }
        component_metadata(self.root, relative)
    }
}

type HookKey = (String, String, usize, usize);
type HookSource = (String, String, Option<String>);

fn collect_hooks(
    view: &View<'_>,
    manifests: &Manifests,
) -> Result<Vec<ExecutableCommand>, PartsError> {
    let dir = view.root;
    let mut result = BTreeMap::new();
    let mut files = BTreeMap::from([(DEFAULT_HOOKS.to_owned(), false)]);
    for (path, manifest) in manifests {
        match manifest.get("hooks") {
            None => (),
            Some(Value::String(relative)) => {
                files.insert(component_path(&dir.join(path), relative)?, true);
            }
            Some(Value::Object(inline)) => {
                let events = match inline.get("hooks") {
                    Some(value) => object(&dir.join(path), "hooks.hooks", value)?,
                    None => inline,
                };
                add_hooks(dir, path, events, &mut result)?;
            }
            Some(_) => {
                return Err(PartsError::new(
                    dir.join(path),
                    "hooks must be an object or a relative file path",
                ));
            }
        }
    }
    for (file, required) in files {
        let disk = dir.join(&file);
        if let Some(json) = view.read_json(&file)? {
            let events = json
                .get("hooks")
                .ok_or_else(|| PartsError::new(&disk, "missing hooks object"))?;
            add_hooks(dir, &file, object(&disk, "hooks", events)?, &mut result)?;
        } else if required {
            return Err(PartsError::new(
                disk,
                "the manifest's hooks file is missing",
            ));
        }
    }
    Ok(result
        .into_iter()
        .map(
            |((file, event, group, hook), (original_event, command, handler))| ExecutableCommand {
                part: PartId {
                    kind: ApprovalKind::Hook,
                    id: format!("{file}:{event}:{group}:{hook}"),
                },
                event: Some(original_event),
                handler,
                command,
            },
        )
        .collect())
}

fn add_hooks(
    dir: &Path,
    file: &str,
    events: &JsonObject,
    result: &mut BTreeMap<HookKey, HookSource>,
) -> Result<(), PartsError> {
    let disk = dir.join(file);
    for (event, groups) in events {
        if event.is_empty() || event.contains(':') {
            return Err(PartsError::new(
                &disk,
                format!("invalid hook event name {event:?}"),
            ));
        }
        let original_event = event;
        let event = snake_case(event);
        let groups = groups.as_array().ok_or_else(|| {
            PartsError::new(
                &disk,
                format!("{event} must contain an array of hook groups"),
            )
        })?;
        for (group_index, group) in groups.iter().enumerate() {
            let hooks = group
                .get("hooks")
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    PartsError::new(
                        &disk,
                        format!("{event} group {group_index} must contain a hooks array"),
                    )
                })?;
            for (hook_index, hook) in hooks.iter().enumerate() {
                let key = (file.to_owned(), event.clone(), group_index, hook_index);
                let command = hook
                    .get("command")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let handler = hook.get("type").and_then(Value::as_str).map(str::to_owned);
                if let Some((_, previous, old_handler)) = result.get(&key) {
                    if previous == command && old_handler == &handler {
                        continue;
                    }
                    return Err(PartsError::new(
                        &disk,
                        format!(
                            "conflicting commands for hook ID {file}:{event}:{group_index}:{hook_index}"
                        ),
                    ));
                }
                result.insert(key, (original_event.clone(), command.to_owned(), handler));
            }
        }
    }
    Ok(())
}

fn snake_case(event: &str) -> String {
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

fn collect_mcp(
    view: &View<'_>,
    manifests: &Manifests,
) -> Result<BTreeMap<PartId, BTreeSet<String>>, PartsError> {
    let dir = view.root;
    let mut files = BTreeMap::from(MCP_FILES.map(|path| (path.to_owned(), false)));
    let mut result = BTreeMap::new();
    for (path, manifest) in manifests {
        let disk = dir.join(path);
        match manifest.get("mcpServers") {
            None => (),
            Some(Value::String(relative)) => {
                files.insert(component_path(&disk, relative)?, true);
            }
            Some(Value::Object(servers)) => add_mcp(&disk, servers, &mut result)?,
            Some(_) => {
                return Err(PartsError::new(
                    disk,
                    "mcpServers must be an object or a relative file path",
                ));
            }
        }
    }
    for (file, required) in files {
        let disk = dir.join(&file);
        match view.read_json(&file)? {
            Some(json) => {
                let servers = match json.get("mcpServers") {
                    Some(wrapped) => object(&disk, "mcpServers", wrapped)?,
                    None => &json,
                };
                add_mcp(&disk, servers, &mut result)?;
            }
            None if required => {
                return Err(PartsError::new(disk, "the manifest's MCP file is missing"));
            }
            None => (),
        }
    }
    Ok(result)
}

fn add_mcp(
    path: &Path,
    servers: &JsonObject,
    result: &mut BTreeMap<PartId, BTreeSet<String>>,
) -> Result<(), PartsError> {
    for (name, server) in servers {
        if !valid_server_name(name) {
            return Err(PartsError::new(
                path,
                format!(
                    "invalid MCP server name {name:?}; expected 1 to 128 ASCII letters, digits, dots, underscores or hyphens"
                ),
            ));
        }
        let mut display = server
            .get("command")
            .and_then(Value::as_str)
            .or_else(|| server.get("url").and_then(Value::as_str))
            .unwrap_or("command or URL not declared")
            .to_owned();
        if let Some(args) = server.get("args").and_then(Value::as_array) {
            for arg in args.iter().filter_map(Value::as_str) {
                display.push(' ');
                if arg.is_empty() || arg.chars().any(char::is_whitespace) {
                    display.push_str(&serde_json::to_string(arg).expect("argument serializes"));
                } else {
                    display.push_str(arg);
                }
            }
        }
        if let Some(env) = server
            .get("env")
            .and_then(Value::as_object)
            .filter(|env| !env.is_empty())
        {
            display.push_str(" (env keys: ");
            display.push_str(
                &env.keys()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .join(", "),
            );
            display.push(')');
        }
        result
            .entry(PartId {
                kind: ApprovalKind::Mcp,
                id: name.clone(),
            })
            .or_default()
            .insert(display);
    }
    Ok(())
}

/// Check the shared MCP identifier syntax.
pub(super) fn valid_server_name(name: &str) -> bool {
    (1..=128).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

/// Validate and normalize a manifest-relative component path.
pub(super) fn component_path(manifest: &Path, relative: &str) -> Result<String, PartsError> {
    normalize_plugin_path(relative).map_err(|_| PartsError::new(manifest, format!("invalid component path {relative:?}; expected a relative file path inside the plugin")))
}

impl View<'_> {
    /// Read an edited or unchanged JSON component if it is visible.
    pub(super) fn read_json(&self, relative: &str) -> Result<Option<JsonObject>, PartsError> {
        let path = self.root.join(relative);
        let Some(meta) = self.metadata(Path::new(relative))? else {
            return Ok(None);
        };
        if !meta.is_file() {
            return Err(PartsError::new(path, "expected a regular JSON file"));
        }

        if let Some(json) = self.json.get(Path::new(relative)) {
            return Ok(Some(json.clone()));
        }
        let mut bytes = Vec::new();
        File::open(&path)
            .and_then(|file| file.take(MAX_JSON_BYTES + 1).read_to_end(&mut bytes))
            .map_err(|error| PartsError::new(&path, error))?;
        if bytes.len() as u64 > MAX_JSON_BYTES {
            return Err(PartsError::new(
                path,
                format!("JSON file exceeds the {MAX_JSON_BYTES} byte limit"),
            ));
        }
        let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
        serde_json::from_slice(bytes)
            .map(Some)
            .map_err(|error| PartsError::new(path, error))
    }

    /// Enumerate visible components in a conventional directory.
    pub(super) fn component_names(
        &self,
        subdir: &str,
        skills: bool,
    ) -> Result<Vec<String>, PartsError> {
        let mut names = BTreeSet::new();
        let path = self.root.join(subdir);
        if !self
            .metadata(Path::new(subdir))?
            .is_some_and(|meta| meta.is_dir())
        {
            return Ok(Vec::new());
        }
        for entry in fs::read_dir(&path).map_err(|error| PartsError::new(&path, error))? {
            let entry = entry.map_err(|error| PartsError::new(&path, error))?;
            let name = entry.file_name().into_string().map_err(|name| {
                PartsError::new(&path, format!("component name {name:?} must be UTF-8"))
            })?;
            let entry_path = Path::new(subdir).join(&name);
            let Some(meta) = self.metadata(&entry_path)? else {
                continue;
            };
            if skills
                && meta.is_dir()
                && self
                    .metadata(&entry_path.join("SKILL.md"))?
                    .is_some_and(|meta| meta.is_file())
            {
                names.insert(name);
            } else if !skills
                && meta.is_file()
                && let Some(stem) = name.strip_suffix(".md").filter(|stem| !stem.is_empty())
            {
                names.insert(stem.to_owned());
            }
        }
        Ok(names.into_iter().collect())
    }
}

fn object<'a>(path: &Path, field: &str, value: &'a Value) -> Result<&'a JsonObject, PartsError> {
    value
        .as_object()
        .ok_or_else(|| PartsError::new(path, format!("{field} must be a JSON object")))
}

fn component_metadata(dir: &Path, relative: &Path) -> Result<Option<Metadata>, PartsError> {
    let mut path = dir.to_owned();
    let mut result = None;
    for component in relative.components() {
        path.push(component);
        match path.symlink_metadata() {
            Ok(meta) => {
                reject_link(&path, &meta)?;
                result = Some(meta);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(PartsError::new(path, error)),
        }
    }
    Ok(result)
}

/// Identify symlinks and Windows reparse points.
pub(super) fn is_link(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    meta.is_symlink()
}

fn reject_link(path: &Path, meta: &Metadata) -> Result<(), PartsError> {
    if is_link(meta) {
        return Err(PartsError::new(
            path,
            "plugin components cannot be symlinks",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
