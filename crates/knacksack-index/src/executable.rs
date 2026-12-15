//! Discover plugin hooks and MCP servers and hash each part with the code it can run.

mod discover;
mod json;
mod links;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::checksum::{ChecksumError, Domain, Entry, EntryKind, checksum_bytes, fold_package_path};

pub use discover::{
    DEFAULT_HOOKS, HookDefinition, MANIFESTS, MCP_FILES, ManifestFiles, McpDefinition,
    collect_hooks, collect_mcp, hook_events, snake_case, valid_server_name,
};
pub use json::{canonical_json, read_json_strict, read_loader_json};

pub type JsonObject = Map<String, Value>;

/// Maximum size of an individual plugin JSON loader.
pub const MAX_LOADER_BYTES: usize = 1024 * 1024;

/// Read a loader's JSON object by its package-relative path.
pub trait PluginFiles {
    fn json(&self, path: &str) -> Result<Option<JsonObject>, String>;

    /// Read a loader by reference and return the path spelling used by the package.
    fn resolve_json(&self, path: &str) -> Result<Option<(String, JsonObject)>, String> {
        self.json(path)
            .map(|json| json.map(|json| (path.to_owned(), json)))
    }
}

/// Read loaders directly from the same immutable entries used for the digest.
pub struct EntryFiles<'a> {
    entries: BTreeMap<&'a str, &'a Entry>,
}

impl<'a> EntryFiles<'a> {
    pub fn new(entries: &'a [Entry]) -> Self {
        Self {
            entries: entries
                .iter()
                .map(|entry| (entry.path.as_str(), entry))
                .collect(),
        }
    }
}

impl PluginFiles for EntryFiles<'_> {
    fn json(&self, path: &str) -> Result<Option<JsonObject>, String> {
        let Some(entry) = self.entries.get(path) else {
            return Ok(None);
        };
        if entry.kind == EntryKind::Symlink {
            return Err("plugin loaders cannot be symlinks".into());
        }
        if entry.bytes.len() > MAX_LOADER_BYTES {
            return Err(format!(
                "JSON file exceeds the {MAX_LOADER_BYTES} byte limit"
            ));
        }
        let value = read_loader_json(&entry.bytes).map_err(|error| error.to_string())?;
        match value {
            Value::Object(object) => Ok(Some(object)),
            _ => Err("expected a JSON object".into()),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum PartKind {
    Hook,
    Mcp,
}

impl From<PartKind> for crate::ApprovalKind {
    fn from(kind: PartKind) -> Self {
        match kind {
            PartKind::Hook => Self::Hook,
            PartKind::Mcp => Self::Mcp,
        }
    }
}

impl PartKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hook => "hook",
            Self::Mcp => "mcp",
        }
    }
}

#[derive(Debug)]
pub struct ExecPart {
    pub kind: PartKind,
    pub id: String,
    pub digest: [u8; 32],
    /// Fingerprint of this definition and the loader remainders, before framing shared code.
    pub definition_digest: [u8; 32],
    pub definition_path: String,
}

#[derive(Debug)]
pub struct ExecutableParts {
    pub parts: Vec<ExecPart>,
    pub shared: Vec<Entry>,
    /// Original, non-symlink loader files in path order.
    pub loaders: Vec<Entry>,
    pub code_digest: [u8; 32],
}

#[derive(Debug)]
pub enum ExecutableError {
    Json(String),
    Loader { path: String, cause: String },
    Checksum(ChecksumError),
    DuplicatePart { kind: PartKind, id: String },
}

impl ExecutableError {
    fn loader(path: &str, cause: impl Into<String>) -> Self {
        Self::Loader {
            path: path.into(),
            cause: cause.into(),
        }
    }
}

impl fmt::Display for ExecutableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Json(cause) => f.write_str(cause),
            Self::Loader { path, cause } => write!(f, "cannot read loader {path:?}: {cause}"),
            Self::Checksum(error) => error.fmt(f),
            Self::DuplicatePart { kind, id } => write!(f, "duplicate {} ID {id:?}", kind.as_str()),
        }
    }
}

impl std::error::Error for ExecutableError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Checksum(error) => Some(error),
            _ => None,
        }
    }
}

const INERT_MANIFEST_FIELDS: [&str; 13] = [
    "name",
    "version",
    "description",
    "author",
    "homepage",
    "repository",
    "license",
    "keywords",
    "interface",
    "skills",
    "commands",
    "agents",
    "dependencies",
];

struct LoaderView<'a> {
    paths: BTreeMap<String, Vec<&'a Entry>>,
    files: &'a dyn PluginFiles,
    loaded: BTreeMap<String, (JsonObject, JsonObject)>,
}

impl<'a> LoaderView<'a> {
    fn new(entries: &'a [Entry], files: &'a dyn PluginFiles) -> Self {
        let mut paths = BTreeMap::<_, Vec<_>>::new();
        for entry in entries {
            paths
                .entry(fold_package_path(&entry.path))
                .or_default()
                .push(entry);
        }
        Self {
            paths,
            files,
            loaded: BTreeMap::new(),
        }
    }

    fn load(&mut self, requested: &str, role: discover::Loader) -> discover::LoadResult {
        let Some(entries) = self.paths.get(&fold_package_path(requested)) else {
            return Ok(None);
        };
        let [entry] = entries.as_slice() else {
            return Err(ExecutableError::loader(
                requested,
                "multiple loader paths differ only by case or Unicode form, or repeat",
            ));
        };
        let path = &entry.path;
        if entry.kind == EntryKind::Symlink {
            return Err(ExecutableError::loader(
                path,
                "plugin loaders cannot be symlinks",
            ));
        }
        if !self.loaded.contains_key(path) {
            let json = self
                .files
                .json(path)
                .map_err(|cause| ExecutableError::loader(path, cause))?
                .ok_or_else(|| ExecutableError::loader(path, "listed loader could not be read"))?;
            self.loaded.insert(path.clone(), (json.clone(), json));
        }
        let (object, remainder) = self.loaded.get_mut(path).expect("loader was inserted");
        match role {
            discover::Loader::Manifest => {
                for field in INERT_MANIFEST_FIELDS
                    .into_iter()
                    .chain(["hooks", "mcpServers"])
                {
                    remainder.remove(field);
                }
                if let Some(wrapper) = object.get("hooks").and_then(Value::as_object)
                    && wrapper.contains_key("hooks")
                    && wrapper.len() > 1
                {
                    let mut siblings = wrapper.clone();
                    siblings.remove("hooks");
                    remainder.insert("hooks".into(), Value::Object(siblings));
                }
            }
            discover::Loader::Hooks => {
                remainder.remove("hooks");
            }
            discover::Loader::Mcp if object.contains_key("mcpServers") => {
                remainder.remove("mcpServers");
            }
            discover::Loader::Mcp => remainder.clear(),
        }
        Ok(Some((path.clone(), object.clone())))
    }
}

type Definitions = (Vec<HookDefinition>, Vec<McpDefinition>);

fn discover(loaders: &mut LoaderView<'_>) -> Result<Definitions, ExecutableError> {
    let mut manifests = Vec::new();
    for manifest in MANIFESTS {
        if let Some(value) = loaders.load(manifest, discover::Loader::Manifest)? {
            manifests.push(value);
        }
    }
    let hooks = discover::hooks(&manifests, |path, role| loaders.load(path, role))?;
    let mcp = discover::mcp(&manifests, |path, role| loaders.load(path, role))?;
    Ok((hooks, mcp))
}

/// Compute each part's digest over its definition, loader remainders and shared code.
pub fn executable_parts(
    entries: &[Entry],
    files: &dyn PluginFiles,
) -> Result<ExecutableParts, ExecutableError> {
    let mut loaders = LoaderView::new(entries, files);
    let definitions = discover(&mut loaders)?;
    let (shared, code_digest) = shared_code(entries, &loaders, &definitions, false)?;
    let mut loader_entries: Vec<_> = entries
        .iter()
        .filter(|entry| loaders.loaded.contains_key(&entry.path))
        .cloned()
        .collect();
    loader_entries.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    let (hooks, mcp) = definitions;
    let mut remainders = Vec::new();
    for (path, (_, remainder)) in loaders.loaded {
        if !remainder.is_empty() {
            frame(&mut remainders, path.as_bytes());
            frame(&mut remainders, &canonical_json(&Value::Object(remainder))?);
        }
    }

    let hooks = hooks.into_iter().map(|hook| {
        let definition = hook.definition();
        (PartKind::Hook, hook.id, hook.path, definition)
    });
    let mcp = mcp.into_iter().map(|server| {
        (
            PartKind::Mcp,
            server.id,
            server.path,
            Value::Object(server.server),
        )
    });
    let mut positions = BTreeMap::new();
    let mut grouped = Vec::<(_, _, Vec<_>)>::new();
    for (kind, id, path, definition) in hooks.chain(mcp) {
        let position = *positions.entry((kind, id.clone())).or_insert_with(|| {
            let position = grouped.len();
            grouped.push((kind, id.clone(), Vec::new()));
            position
        });
        grouped[position].2.push((path, definition));
    }

    let mut parts = Vec::new();
    for (kind, id, mut definitions) in grouped {
        definitions.sort_by(|a, b| a.0.cmp(&b.0));
        if kind == PartKind::Hook && definitions.len() > 1 {
            let handler = &definitions[0].1["hook"];
            if definitions.iter().skip(1).any(|(_, definition)| {
                let other = &definition["hook"];
                hook_command(handler) != hook_command(other)
                    || hook_type(handler) != hook_type(other)
            }) {
                return Err(ExecutableError::DuplicatePart { kind, id });
            }
        }
        definitions.dedup();
        let definition_path = definitions[0].0.clone();
        let definition = serde_json::to_value(definitions).expect("JSON definitions serialize");
        let mut hasher = Sha256::new_with_prefix(b"knacksack-part-v1\0");
        let definition = canonical_json(&definition)?;
        for field in [
            kind.as_str().as_bytes(),
            id.as_bytes(),
            definition.as_slice(),
        ] {
            frame(&mut hasher, field);
        }
        hasher.update(&remainders);
        let definition_digest = hasher.clone().finalize().into();
        frame(&mut hasher, &code_digest);
        parts.push(ExecPart {
            kind,
            id,
            digest: hasher.finalize().into(),
            definition_digest,
            definition_path,
        });
    }
    Ok(ExecutableParts {
        parts,
        shared,
        loaders: loader_entries,
        code_digest,
    })
}

fn hook_command(handler: &Value) -> &str {
    handler
        .get("command")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

fn hook_type(handler: &Value) -> Option<&str> {
    handler.get("type").and_then(Value::as_str)
}

fn shared_code(
    entries: &[Entry],
    loaders: &LoaderView<'_>,
    definitions: &Definitions,
    include_loaders: bool,
) -> Result<(Vec<Entry>, [u8; 32]), ExecutableError> {
    let paths = SharedPaths::new(entries, loaders, definitions);
    let mut shared = Vec::new();
    for entry in entries {
        if let Some(bytes) = shared_bytes(entry, loaders.loaded.contains_key(&entry.path), &paths) {
            shared.push(Entry {
                path: entry.path.clone(),
                kind: entry.kind,
                bytes: bytes.into(),
            });
        } else if include_loaders && let Some((object, _)) = loaders.loaded.get(&entry.path) {
            let definition = if is_manifest(&entry.path) {
                manifest_code(object)
            } else {
                object.clone()
            };
            if !definition.is_empty() {
                shared.push(Entry {
                    path: entry.path.clone(),
                    kind: entry.kind,
                    bytes: canonical_json(&Value::Object(definition))?,
                });
            }
        }
    }
    shared.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    let digest = checksum_bytes(Domain::Exec, &shared).map_err(ExecutableError::Checksum)?;
    Ok((shared, digest))
}

fn is_manifest(path: &str) -> bool {
    MANIFESTS.contains(&fold_package_path(path).as_str())
}

fn manifest_code(object: &JsonObject) -> JsonObject {
    let mut fields = object.clone();
    for field in INERT_MANIFEST_FIELDS {
        fields.remove(field);
    }
    fields
}

/// Whether every changed path in a package update is inert, ignoring inert
/// manifest fields. This compares the listings without computing any digests.
#[doc(hidden)]
pub fn is_inert_update(before: &[Entry], after: &[Entry]) -> Result<bool, ExecutableError> {
    let before_files = EntryFiles::new(before);
    let after_files = EntryFiles::new(after);
    let mut before_loaders = LoaderView::new(before, &before_files);
    let mut after_loaders = LoaderView::new(after, &after_files);
    let before_definitions = discover(&mut before_loaders)?;
    let after_definitions = discover(&mut after_loaders)?;
    let before_paths = SharedPaths::new(before, &before_loaders, &before_definitions);
    let after_paths = SharedPaths::new(after, &after_loaders, &after_definitions);
    let paths: BTreeSet<_> = before_files
        .entries
        .keys()
        .chain(after_files.entries.keys())
        .copied()
        .collect();
    for path in paths {
        let old = before_files.entries.get(path).copied();
        let new = after_files.entries.get(path).copied();
        if old == new {
            continue;
        }

        let before_loader = before_loaders.loaded.get(path);
        let after_loader = after_loaders.loaded.get(path);
        if is_manifest(path)
            && [old, new]
                .into_iter()
                .flatten()
                .all(|entry| entry.kind == EntryKind::File)
            && !before_paths.requires_full_bytes(path)
            && !after_paths.requires_full_bytes(path)
        {
            let old =
                before_loader.map_or_else(JsonObject::new, |(object, _)| manifest_code(object));
            let new =
                after_loader.map_or_else(JsonObject::new, |(object, _)| manifest_code(object));
            if old == new {
                continue;
            }
            return Ok(false);
        }
        if before_loader.is_some()
            || after_loader.is_some()
            || old.is_some_and(|entry| shared_bytes(entry, false, &before_paths).is_some())
            || new.is_some_and(|entry| shared_bytes(entry, false, &after_paths).is_some())
        {
            return Ok(false);
        }
    }
    Ok(true)
}

struct SharedPaths<'a> {
    linked: BTreeSet<&'a str>,
    strings: BTreeSet<String>,
}

impl<'a> SharedPaths<'a> {
    fn new(entries: &'a [Entry], loaders: &LoaderView<'_>, definitions: &Definitions) -> Self {
        let (hooks, servers) = definitions;
        let mut strings = BTreeSet::new();
        for hook in hooks {
            strings.insert(fold_package_path(&hook.event));
            for value in hook.group.values().chain(hook.handler.values()) {
                collect_strings(value, &mut strings);
            }
        }
        for value in servers
            .iter()
            .flat_map(|server| server.server.values())
            .chain(
                loaders
                    .loaded
                    .values()
                    .flat_map(|(_, remainder)| remainder.values()),
            )
        {
            collect_strings(value, &mut strings);
        }
        Self {
            linked: links::linked_paths(entries),
            strings,
        }
    }

    fn requires_full_bytes(&self, path: &str) -> bool {
        if self.linked.contains(path) {
            return true;
        }
        if self.strings.is_empty() {
            return false;
        }
        let path = fold_package_path(path);
        let basename = path.rsplit('/').next().expect("path has a basename");
        self.strings
            .iter()
            .any(|value| value.contains(&path) || value.contains(basename))
    }
}

fn collect_strings(value: &Value, strings: &mut BTreeSet<String>) {
    match value {
        Value::String(text) => {
            strings.insert(fold_package_path(text));
        }
        Value::Array(items) => {
            for item in items {
                collect_strings(item, strings);
            }
        }
        Value::Object(fields) => {
            for item in fields.values() {
                collect_strings(item, strings);
            }
        }
        _ => {}
    }
}

fn shared_bytes<'a>(entry: &'a Entry, loader: bool, paths: &SharedPaths<'_>) -> Option<&'a [u8]> {
    if entry.kind != EntryKind::File {
        return Some(&entry.bytes);
    }
    let path = entry.path.to_ascii_lowercase();
    let basename = path.rsplit('/').next().expect("path has a basename");
    let extension = basename.rsplit_once('.').map_or("", |(_, suffix)| suffix);
    let markdown = matches!(extension, "md" | "mdx");
    let inert_candidate = loader
        || markdown
        || matches!(
            extension,
            "rst" | "adoc" | "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "ico" | "pdf"
        )
        || matches!(basename, ".gitignore" | ".gitattributes" | ".editorconfig")
        || matches!(
            path.as_str(),
            "ks.toml" | ".claude-plugin/marketplace.json" | ".agents/plugins/marketplace.json"
        )
        || document_basename(basename);
    if !inert_candidate || paths.requires_full_bytes(&entry.path) {
        return Some(&entry.bytes);
    }
    if markdown && !loader {
        return markdown_hooks(&entry.bytes);
    }
    None
}

fn document_basename(name: &str) -> bool {
    let stem = match name.rsplit_once('.') {
        Some((stem, "md" | "mdx" | "txt" | "rst" | "adoc")) => stem,
        _ => name,
    };
    [
        "license",
        "copying",
        "notice",
        "authors",
        "changelog",
        "readme",
    ]
    .iter()
    .any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|suffix| {
            suffix.is_empty()
                || (suffix.starts_with(['-', '_'])
                    && suffix
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte)))
        })
    })
}

fn markdown_hooks(bytes: &[u8]) -> Option<&[u8]> {
    let mut rest = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let opening = take_markdown_line(&mut rest)?;
    if std::str::from_utf8(opening).ok()?.trim() != "---" {
        return None;
    }
    let body = rest;
    let block = loop {
        let offset = body.len() - rest.len();
        let Some(line) = take_markdown_line(&mut rest) else {
            break body;
        };
        if std::str::from_utf8(line).is_ok_and(|text| text.trim().starts_with("---")) {
            break &body[..offset];
        }
    };
    let has_executable_content = block.contains(&b'\\')
        || [b"hooks".as_slice(), b"mcpservers"].iter().any(|needle| {
            block
                .windows(needle.len())
                .any(|word| word.eq_ignore_ascii_case(needle))
        });
    has_executable_content.then_some(block)
}

fn take_markdown_line<'a>(rest: &mut &'a [u8]) -> Option<&'a [u8]> {
    let bytes = *rest;
    if bytes.is_empty() {
        return None;
    }
    for (index, _) in bytes.iter().enumerate() {
        let line_break = match &bytes[index..] {
            [b'\r', b'\n', ..] | [0xc2, 0x85, ..] => 2,
            [b'\r' | b'\n' | 0x0b | 0x0c, ..] => 1,
            [0xe2, 0x80, 0xa8 | 0xa9, ..] => 3,
            _ => continue,
        };
        *rest = &bytes[index + line_break..];
        return Some(&bytes[..index]);
    }
    *rest = &[];
    Some(bytes)
}

fn frame(output: &mut impl std::io::Write, field: &[u8]) {
    output
        .write_all(&(field.len() as u64).to_be_bytes())
        .expect("digest input is in memory");
    output.write_all(field).expect("digest input is in memory");
}
