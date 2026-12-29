//! Read plugin components and their approval IDs.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use knacksack_index::{
    ApprovalKind,
    checksum::{entries_from_dir, fold_package_path},
    executable::{
        self, EntryFiles, ExecutableError, ExecutableParts, PartKind, PartSource, PluginFiles,
    },
};

use executable::ManifestFiles;
pub use executable::{DEFAULT_HOOKS, MANIFESTS, MCP_FILES};
pub(super) use executable::{JsonObject, valid_server_name};
use serde_json::Value;

use super::{
    Agent,
    types::{PartId, Parts, codex_hook_event_supported},
};
use crate::manifest::normalize_plugin_path;
use crate::output::{capabilities, diagnostic::Diagnostic};
use crate::{ExitCode, output::sanitize::display_url};

const MAX_JSON_BYTES: u64 = executable::MAX_LOADER_BYTES as u64;
const SYMLINK_CAUSE: &str = "plugin components cannot be symlinks";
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

    pub(crate) fn is_symlink(&self) -> bool {
        self.cause == SYMLINK_CAUSE
    }

    pub(crate) fn relative_to(&self, root: &Path) -> Self {
        Self::new(
            self.path.strip_prefix(root).unwrap_or(&self.path),
            &self.cause,
        )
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
    Ok(plugin_hook_commands(dir)?
        .into_iter()
        .map(|hook| (hook.part, hook.command))
        .collect())
}

pub(super) fn plugin_hook_commands(dir: &Path) -> Result<Vec<ExecutableCommand>, PartsError> {
    let view = View::new(dir);
    collect_hooks(&view, &view.manifests()?)
}

pub(crate) fn unsupported_codex_hook_event(part: &executable::ExecPart) -> Option<&str> {
    if part.source != PartSource::PluginHook {
        return None;
    }
    part.definitions[0].1["event"]
        .as_str()
        .filter(|event| !codex_hook_event_supported(event))
}

/// Source spelling of an executable part shown for review.
pub(crate) struct ExecutableCommand {
    pub(crate) part: PartId,
    pub(crate) path: String,
    pub(crate) event: Option<String>,
    pub(crate) handler: Option<String>,
    pub(crate) command: String,
    pub(crate) review_detail: Option<String>,
    pub(crate) hook_launch: Vec<HookLaunch>,
    pub(crate) launch_warnings: Vec<capabilities::Capability>,
    pub(crate) sandbox_launch: [(Agent, crate::sandbox::part::Launch); 2],
    pub(crate) agent_address: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) enum HookLaunch {
    Exec(Vec<String>),
    Script(Vec<String>),
    Http(String),
    Unknown {
        handler: String,
        command: Option<String>,
        args: Vec<String>,
    },
}

impl HookLaunch {
    fn from_definition(hook: &Value) -> Option<Self> {
        match hook.get("type").and_then(Value::as_str) {
            Some("http") => Some(Self::Http(display_url(hook.get("url")?.as_str()?))),
            None | Some("command") => {
                if let Some(args) = hook.get("args").and_then(Value::as_array) {
                    return Some(Self::Exec(hook_arguments(args)));
                }
                match crate::output::script::parse(hook.get("command")?.as_str()?) {
                    crate::output::script::Launch::Script { args, .. } => Some(Self::Script(args)),
                    crate::output::script::Launch::Other => None,
                }
            }
            Some(handler) if unknown_hook_type(handler) => Some(Self::Unknown {
                handler: handler.to_owned(),
                command: hook_command(hook.as_object()?).map(str::to_owned),
                args: hook
                    .get("args")
                    .and_then(Value::as_array)
                    .map_or_else(Vec::new, |args| hook_arguments(args)),
            }),
            Some(_) => None,
        }
    }
}

fn hook_arguments(args: &[Value]) -> Vec<String> {
    args.iter()
        .map(|arg| arg.as_str().map_or_else(|| arg.to_string(), str::to_owned))
        .collect()
}

impl From<&executable::ExecPart> for ExecutableCommand {
    fn from(part: &executable::ExecPart) -> Self {
        let definition = &part.definitions[0].1;
        let hook = definition
            .get("hook")
            .filter(|_| part.kind == PartKind::Hook);
        let command = match part.kind {
            PartKind::Hook => hook
                .and_then(|hook| hook.get("command"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            PartKind::Mcp => part
                .definitions
                .iter()
                .filter_map(|(_, definition)| definition.as_object())
                .map(mcp_description)
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>()
                .join(" / "),
            PartKind::Lsp | PartKind::Monitor | PartKind::Setting => definition
                .as_object()
                .map_or_else(String::new, mcp_description),
            PartKind::Module => "loads code into Claude Code".to_owned(),
        };
        Self {
            part: part.into(),
            path: part.definition_path.clone(),
            event: definition
                .get("event")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .filter(|_| part.kind == PartKind::Hook),
            handler: hook
                .and_then(|hook| hook.get("type"))
                .and_then(Value::as_str)
                .map(str::to_owned),
            command,
            review_detail: Some(execution_detail(part)),
            hook_launch: if part.kind == PartKind::Hook {
                part.definitions
                    .iter()
                    .filter_map(|(_, definition)| {
                        HookLaunch::from_definition(definition.get("hook")?)
                    })
                    .collect()
            } else {
                Vec::new()
            },
            launch_warnings: launch_warnings(part),
            sandbox_launch: [Agent::Claude, Agent::Codex]
                .map(|agent| (agent, crate::sandbox::part::Launch::for_part(part, agent))),
            agent_address: crate::sandbox::part::agent_address(part).map(str::to_owned),
        }
    }
}

fn launch_warnings(part: &executable::ExecPart) -> Vec<capabilities::Capability> {
    if part.kind == PartKind::Module {
        return Vec::new();
    }
    let mut warnings = Vec::new();
    for (_, definition) in &part.definitions {
        let fields = if part.kind == PartKind::Hook {
            definition.get("hook").and_then(Value::as_object)
        } else {
            definition.as_object()
        };
        let Some(fields) = fields else {
            continue;
        };
        let args: Vec<_> = fields
            .get("args")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let command = fields.get("command").and_then(Value::as_str);
        warnings.extend(capabilities::launch_warnings(command, &args, None));
        if part.kind == PartKind::Hook
            && fields.get("type").and_then(Value::as_str) == Some("http")
            && let Some(url) = fields.get("url").and_then(Value::as_str)
        {
            warnings.extend(capabilities::hook_http_warning(url));
        }
        if part.kind == PartKind::Mcp {
            let url = fields.get("url").and_then(Value::as_str);
            warnings.extend(capabilities::launch_warnings(None, &[], url));
            warnings.extend(
                header_helpers(fields)
                    .filter_map(|helper| capabilities::launch_warnings(Some(helper), &[], None)),
            );
        }
    }
    warnings
}

/// Describe a verified part the same way in the prompt and local queries.
pub(crate) fn execution_detail(part: &executable::ExecPart) -> String {
    use crate::output::sanitize::entry;

    if part.kind == PartKind::Module {
        return "loads code into Claude Code".into();
    }

    let definitions = part.definitions.iter().filter_map(|(_, definition)| {
        if part.kind == PartKind::Hook {
            definition.get("hook")?.as_object()
        } else {
            definition.as_object()
        }
    });
    let details = definitions.map(|definition| {
        let mut action = if part.kind == PartKind::Hook {
            hook_action(definition)
        } else {
            let display = mcp_description(definition);
            if part.kind == PartKind::Mcp
                && !definition.get("command").is_some_and(Value::is_string)
                && definition.get("url").is_some_and(Value::is_string)
            {
                format!("connects to `{}`", entry(&display))
            } else if display == "command or URL not declared" {
                String::new()
            } else {
                format!("runs `{}`", entry(&display))
            }
        };
        if part.kind == PartKind::Mcp {
            for helper in header_helpers(definition) {
                if !action.is_empty() {
                    action.push_str(" and ");
                }
                action.push_str(&format!("runs `{}` for its headers", entry(helper)));
            }
        }
        if action.is_empty() {
            action.push_str("does not declare its command");
        }
        let mut separator = " with ";
        for key in ["cwd", "envFile"] {
            if let Some(value) = definition.get(key) {
                let display = value
                    .as_str()
                    .map_or_else(|| value.to_string(), str::to_owned);
                action.push_str(&format!("{separator}{key} `{}`", entry(&display)));
                separator = " and ";
            }
        }
        action
    });
    details
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>()
        .join(" / ")
}

fn hook_action(hook: &JsonObject) -> String {
    use crate::output::sanitize::entry;

    match hook.get("type").and_then(Value::as_str) {
        None | Some("command") => {}
        Some(handler) => {
            if let Some(mut description) = unknown_hook_description(handler, hook) {
                if let Some(args) = hook.get("args").and_then(Value::as_array) {
                    description
                        .push_str(&format!(" Arguments `{}`.", displayed_hook_arguments(args)));
                }
                return description;
            }
            if handler == "http"
                && let Some(url) = hook.get("url").and_then(Value::as_str)
            {
                return format!("sends an HTTP request to `{}`", entry(&display_url(url)));
            }
            let article = if handler == "agent" { "an" } else { "a" };
            return format!("is {article} `{}` hook that ks cannot show", entry(handler));
        }
    }
    let mut action = hook
        .get("command")
        .and_then(Value::as_str)
        .filter(|command| !command.is_empty())
        .map_or_else(
            || "does not declare its command".into(),
            |command| format!("runs `{}`", entry(command)),
        );
    let args = hook.get("args").and_then(Value::as_array);
    if let Some(args) = args {
        action.push_str(&format!(
            " with arguments `{}`",
            displayed_hook_arguments(args)
        ));
    }
    if let Some(shell) = hook.get("shell").and_then(Value::as_str) {
        if args.is_some() {
            action.push_str(&format!(" (configured shell `{}`)", entry(shell)));
        } else {
            action.push_str(&format!(" with shell `{}`", entry(shell)));
        }
    }
    action
}

fn displayed_hook_arguments(args: &[Value]) -> String {
    use crate::output::sanitize::text;

    let args = args
        .iter()
        .map(|arg| match arg {
            Value::String(value) => Value::String(text(value).into_owned()),
            value => value.clone(),
        })
        .collect();
    text(&Value::Array(args).to_string()).into_owned()
}

pub(crate) fn unknown_hook_type(handler: &str) -> bool {
    !matches!(
        handler,
        "command" | "http" | "prompt" | "agent" | "mcp_tool"
    )
}

fn unknown_hook_description(handler: &str, hook: &JsonObject) -> Option<String> {
    use crate::output::{sanitize, sync::review_field};

    if !unknown_hook_type(handler) {
        return None;
    }
    let handler = review_field(handler);
    Some(match hook_command(hook) {
        Some(command) => format!(
            "Unknown hook type `{handler}`. The definition lists command `{}`.",
            sanitize::text(command)
        ),
        None => format!("Unknown hook type `{handler}`. The definition has no command."),
    })
}

fn hook_command(hook: &JsonObject) -> Option<&str> {
    hook.get("command")
        .and_then(Value::as_str)
        .filter(|command| !command.is_empty())
}

fn header_helpers(definition: &JsonObject) -> impl Iterator<Item = &str> {
    ["headersHelper", "http_headers_helper"]
        .into_iter()
        .filter_map(|key| definition.get(key).and_then(Value::as_str))
}

/// A plugin tree with staged file removals and JSON edits applied in memory.
pub(super) struct View<'a> {
    /// Root of the source tree.
    pub(super) root: &'a Path,
    /// Files and directories masked from the source tree.
    pub(super) removed: BTreeSet<PathBuf>,
    /// Updated JSON objects, keyed by source-relative path.
    pub(super) json: BTreeMap<PathBuf, Value>,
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
        let discovered = self.executable()?;
        let mut parts = Parts {
            skills: self.component_names("skills", true)?,
            commands: self.component_names("commands", false)?,
            agents: self.component_names("agents", false)?,
            ..Parts::default()
        };
        for definition in &discovered.parts {
            if let Some(event) = unsupported_codex_hook_event(definition) {
                parts
                    .unsupported_codex_hook_events
                    .insert(definition.id.clone(), event.into());
            }
            let group = match definition.kind {
                PartKind::Hook => &mut parts.hooks,
                PartKind::Mcp => &mut parts.mcp,
                PartKind::Lsp => &mut parts.lsp,
                PartKind::Monitor => &mut parts.monitors,
                PartKind::Module => &mut parts.modules,
                PartKind::Setting => &mut parts.settings,
            };
            group.push(definition.into());
        }
        for group in [
            &mut parts.mcp,
            &mut parts.lsp,
            &mut parts.monitors,
            &mut parts.modules,
            &mut parts.settings,
        ] {
            group.sort_unstable();
        }
        Ok(parts)
    }

    pub(super) fn executable(&self) -> Result<ExecutableParts, PartsError> {
        let meta = self
            .root
            .symlink_metadata()
            .map_err(|error| PartsError::new(self.root, error))?;
        reject_link(self.root, &meta)?;
        let mut entries =
            entries_from_dir(self.root).map_err(|error| PartsError::new(self.root, error))?;
        entries.retain(|entry| {
            !Path::new(&entry.path)
                .ancestors()
                .any(|path| self.removed.contains(path))
        });
        for entry in &mut entries {
            if let Some(json) = self.json.get(Path::new(&entry.path)) {
                entry.bytes = super::build::json_bytes(Path::new(&entry.path), json)
                    .map_err(|error| PartsError::new(self.root.join(&entry.path), error))?;
            }
        }
        executable::executable_parts(&entries, &EntryFiles::new(&entries))
            .map_err(|error| PartsError::new(self.root, error))
    }

    /// Mask one event in the conventional, referenced and inline hook loaders.
    pub(super) fn exclude_hook_event(&mut self, event: &str) -> Result<bool, PartsError> {
        let remove_event = |hooks: &mut JsonObject| {
            let before = hooks.len();
            hooks.retain(|name, _| executable::snake_case(name) != event);
            before != hooks.len()
        };
        let mut matched = false;
        let mut paths = BTreeSet::from([DEFAULT_HOOKS.to_owned()]);
        for (path, mut manifest) in self.manifests()? {
            match manifest.get_mut("hooks") {
                Some(Value::String(relative)) => {
                    paths.insert(component_path(&self.root.join(&path), relative)?);
                }
                Some(Value::Object(events)) => {
                    let events = if let Some(wrapped) = events.get_mut("hooks") {
                        let Some(wrapped) = wrapped.as_object_mut() else {
                            continue;
                        };
                        wrapped
                    } else {
                        events
                    };
                    if remove_event(events) {
                        matched = true;
                        self.json.insert(path.into(), Value::Object(manifest));
                    }
                }
                _ => {}
            }
        }
        for requested in paths {
            if let Some((path, mut loader)) = self.resolved_json(&requested)?
                && let Some(Value::Object(events)) = loader.get_mut("hooks")
                && remove_event(events)
            {
                matched = true;
                self.json.insert(path.into(), Value::Object(loader));
            }
        }
        Ok(matched)
    }

    pub(super) fn executable_commands(&self) -> Result<Vec<ExecutableCommand>, PartsError> {
        Ok(self.executable()?.parts.iter().map(Into::into).collect())
    }

    /// Read manifests that are visible in the view.
    pub(super) fn manifests(&self) -> Result<ManifestFiles, PartsError> {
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
            if let Some(loader) = self.resolved_json(path)? {
                manifests.push(loader);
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

impl PluginFiles for View<'_> {
    fn json(&self, path: &str) -> Result<Option<JsonObject>, String> {
        self.read_json(path).map_err(|error| error.cause)
    }

    fn json_value(&self, path: &str) -> Result<Option<Value>, String> {
        self.read_json_value(path).map_err(|error| error.cause)
    }

    fn resolve_json(&self, path: &str) -> Result<Option<(String, JsonObject)>, String> {
        self.resolved_json(path).map_err(|error| error.cause)
    }
}

fn collect_hooks(
    view: &View<'_>,
    manifests: &ManifestFiles,
) -> Result<Vec<ExecutableCommand>, PartsError> {
    let definitions = executable::collect_hooks(view, manifests)
        .map_err(|error| discovery_error(view.root, error))?;
    let mut commands: Vec<ExecutableCommand> = Vec::new();
    let mut ids = BTreeMap::new();
    for hook in definitions {
        let command = hook
            .handler
            .get("command")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let handler = hook
            .handler
            .get("type")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if let Some(&index) = ids.get(&hook.id) {
            let previous: &ExecutableCommand = &commands[index];
            if previous.command == command && previous.handler == handler {
                continue;
            }
            return Err(PartsError::new(
                view.root.join(hook.path),
                format!("conflicting commands for hook ID {}", hook.id),
            ));
        }
        ids.insert(hook.id.clone(), commands.len());
        commands.push(ExecutableCommand {
            part: PartId {
                kind: ApprovalKind::Hook,
                source: PartSource::PluginHook,
                id: hook.id,
            },
            path: hook.path,
            event: Some(hook.event),
            handler,
            command,
            review_detail: None,
            hook_launch: Vec::new(),
            launch_warnings: Vec::new(),
            sandbox_launch: [Agent::Claude, Agent::Codex]
                .map(|agent| (agent, crate::sandbox::part::Launch::Unknown)),
            agent_address: None,
        });
    }
    Ok(commands)
}

fn discovery_error(root: &Path, error: ExecutableError) -> PartsError {
    match error {
        ExecutableError::Loader { path, cause } => PartsError::new(root.join(path), cause),
        error => PartsError::new(root, error),
    }
}

fn mcp_description(server: &JsonObject) -> String {
    let mut display = server
        .get("command")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| server.get("url").and_then(Value::as_str).map(display_url))
        .unwrap_or_else(|| "command or URL not declared".to_owned());
    if let Some(args) = server.get("args").and_then(Value::as_array) {
        for arg in args {
            display.push(' ');
            if let Some(arg) = arg
                .as_str()
                .filter(|text| !text.is_empty() && !text.chars().any(char::is_whitespace))
            {
                display.push_str(arg);
            } else {
                display.push_str(&arg.to_string());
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
    display
}

/// Validate and normalize a manifest-relative component path.
pub(super) fn component_path(manifest: &Path, relative: &str) -> Result<String, PartsError> {
    normalize_plugin_path(relative).map_err(|_| PartsError::new(manifest, format!("invalid component path {relative:?}; expected a relative file path inside the plugin")))
}

impl View<'_> {
    pub(super) fn file_path(&self, requested: &str) -> Result<Option<String>, PartsError> {
        if let Some(path) = self.loader_path(requested)?
            && self
                .metadata(Path::new(&path))?
                .is_some_and(|meta| meta.is_file())
        {
            return Ok(Some(path));
        }
        Ok(None)
    }

    /// Resolve a path using the actual spelling of each visible component.
    pub(super) fn loader_path(&self, requested: &str) -> Result<Option<String>, PartsError> {
        let mut relative = PathBuf::new();
        let mut segments = requested.split('/').peekable();
        while let Some(segment) = segments.next() {
            let folded = fold_package_path(segment);
            let parent = self.root.join(&relative);
            let children = match fs::read_dir(&parent) {
                Ok(children) => children,
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(PartsError::new(parent, error)),
            };
            let mut found = None;
            for child in children {
                let child = child.map_err(|error| PartsError::new(&parent, error))?;
                let name = child.file_name();
                let Some(name) = name.to_str() else { continue };
                if fold_package_path(name) != folded {
                    continue;
                }
                let path = relative.join(name);
                if self.removed.contains(&path) {
                    continue;
                }
                if found.replace(path).is_some() {
                    return Err(PartsError::new(
                        self.root.join(requested),
                        "multiple loader paths differ only by case or Unicode form",
                    ));
                }
            }
            let Some(path) = found else { return Ok(None) };
            relative = path;
            if segments.peek().is_some()
                && !self.metadata(&relative)?.is_some_and(|meta| meta.is_dir())
            {
                return Ok(None);
            }
        }
        Ok(Some(
            relative
                .iter()
                .map(|name| name.to_str().expect("resolved UTF-8"))
                .collect::<Vec<_>>()
                .join("/"),
        ))
    }

    fn resolved_json(&self, requested: &str) -> Result<Option<(String, JsonObject)>, PartsError> {
        let Some(path) = self.loader_path(requested)? else {
            return Ok(None);
        };
        Ok(self.read_json(&path)?.map(|json| (path, json)))
    }

    /// Read an edited or unchanged JSON component if it is visible.
    pub(super) fn read_json(&self, relative: &str) -> Result<Option<JsonObject>, PartsError> {
        self.read_json_value(relative)?
            .map(|value| match value {
                Value::Object(object) => Ok(object),
                _ => Err(PartsError::new(
                    self.root.join(relative),
                    "expected a JSON object",
                )),
            })
            .transpose()
    }

    pub(super) fn read_json_value(&self, relative: &str) -> Result<Option<Value>, PartsError> {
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
        executable::read_loader_json(&bytes)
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
    reject_symlink(path, is_link(meta))
}

pub(super) fn reject_symlink(path: &Path, symlink: bool) -> Result<(), PartsError> {
    if symlink {
        return Err(PartsError::new(path, SYMLINK_CAUSE));
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn hook_digest(entries: &[crate::checksum::Entry]) -> crate::checksum::Checksum {
    use crate::executable::{EntryFiles, PartKind, executable_parts};
    let executable = executable_parts(entries, &EntryFiles::new(entries)).unwrap();
    let hooks: Vec<_> = executable
        .parts
        .iter()
        .filter(|part| part.kind == PartKind::Hook)
        .collect();
    let [hook] = hooks.as_slice() else {
        panic!("expected one hook")
    };
    crate::checksum::Checksum::from_digest(hook.digest)
}

#[cfg(test)]
mod tests;
