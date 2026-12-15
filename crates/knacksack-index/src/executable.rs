//! Discover plugin hooks and MCP servers and hash each part with the code it can run.

mod discover;
mod json;
mod links;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::checksum::{Checksum, ChecksumError, Domain, Entry, EntryKind, checksum_bytes};

pub use discover::{
    DEFAULT_HOOKS, HookDefinition, MANIFESTS, MCP_FILES, ManifestFiles, McpDefinition,
    collect_hooks, collect_mcp, hook_events, valid_server_name,
};
pub use json::{canonical_json, read_json_strict, read_loader_json};

pub type JsonObject = Map<String, Value>;

/// Maximum size of an individual plugin JSON loader.
pub const MAX_LOADER_BYTES: usize = 1024 * 1024;

/// Read a loader's JSON object by its package-relative path.
pub trait PluginFiles {
    fn json(&self, path: &str) -> Result<Option<JsonObject>, String>;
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
    pub definition_path: String,
}

#[derive(Debug)]
pub struct ExecutableParts {
    pub parts: Vec<ExecPart>,
    pub shared: Vec<Entry>,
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
                .entry(entry.path.to_lowercase())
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
        let Some(entries) = self.paths.get(&requested.to_lowercase()) else {
            return Ok(None);
        };
        let [entry] = entries.as_slice() else {
            return Err(ExecutableError::loader(
                requested,
                "multiple loader paths differ only in case or repeat",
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

fn discover(
    loaders: &mut LoaderView<'_>,
) -> Result<(Vec<HookDefinition>, Vec<McpDefinition>), ExecutableError> {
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
    let (hooks, mcp) = discover(&mut loaders)?;
    let (shared, code_digest) = shared_code(entries, &loaders, false)?;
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
        let definition = if definitions.len() == 1 {
            definitions.pop().expect("a part has a definition").1
        } else {
            serde_json::to_value(definitions).expect("JSON definitions serialize")
        };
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
        frame(&mut hasher, &code_digest);
        parts.push(ExecPart {
            kind,
            id,
            digest: hasher.finalize().into(),
            definition_path,
        });
    }
    Ok(ExecutableParts {
        parts,
        shared,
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

/// Temporary package-wide input for the provisional registry policy.
///
/// Include canonical loader definitions so package-wide comparisons still detect edits.
/// Registry validation switches to executable_parts when records start to carry
/// individual part digests.
#[doc(hidden)]
pub fn package_code(entries: &[Entry]) -> Result<(Vec<Entry>, Checksum), ExecutableError> {
    let files = EntryFiles::new(entries);
    let mut loaders = LoaderView::new(entries, &files);
    let _ = discover(&mut loaders);
    let (shared, digest) = shared_code(entries, &loaders, true)?;
    Ok((shared, Checksum::from_digest(digest)))
}

/// Temporary digest for client callers that still compare one digest per package.
#[doc(hidden)]
pub fn package_code_digest(entries: &[Entry]) -> Result<Checksum, ExecutableError> {
    let files = EntryFiles::new(entries);
    let mut loaders = LoaderView::new(entries, &files);
    discover(&mut loaders)?;
    let (_, digest) = shared_code(entries, &loaders, true)?;
    Ok(Checksum::from_digest(digest))
}

fn shared_code(
    entries: &[Entry],
    loaders: &LoaderView<'_>,
    include_loaders: bool,
) -> Result<(Vec<Entry>, [u8; 32]), ExecutableError> {
    let linked = links::linked_paths(entries);
    let mut shared = Vec::new();
    for entry in entries {
        if let Some(bytes) = shared_bytes(entry, loaders.loaded.contains_key(&entry.path), &linked)
        {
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
    MANIFESTS
        .iter()
        .any(|manifest| path.eq_ignore_ascii_case(manifest))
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
    discover(&mut before_loaders)?;
    discover(&mut after_loaders)?;
    let before_links = links::linked_paths(before);
    let after_links = links::linked_paths(after);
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
            && !before_links.contains(path)
            && !after_links.contains(path)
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
            || old.is_some_and(|entry| shared_bytes(entry, false, &before_links).is_some())
            || new.is_some_and(|entry| shared_bytes(entry, false, &after_links).is_some())
        {
            return Ok(false);
        }
    }
    Ok(true)
}

fn shared_bytes<'a>(entry: &'a Entry, loader: bool, linked: &BTreeSet<&str>) -> Option<&'a [u8]> {
    if entry.kind != EntryKind::File || linked.contains(entry.path.as_str()) {
        return Some(&entry.bytes);
    }
    if loader {
        return None;
    }
    let path = entry.path.to_ascii_lowercase();
    let basename = path.rsplit('/').next().expect("path has a basename");
    let extension = basename.rsplit_once('.').map_or("", |(_, suffix)| suffix);
    if matches!(extension, "md" | "mdx") {
        return markdown_hooks(&entry.bytes);
    }
    if matches!(
        extension,
        "rst" | "adoc" | "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "ico" | "pdf"
    ) || matches!(basename, ".gitignore" | ".gitattributes" | ".editorconfig")
        || matches!(
            path.as_str(),
            "ks.toml" | ".claude-plugin/marketplace.json" | ".agents/plugins/marketplace.json"
        )
        || document_basename(basename)
    {
        return None;
    }
    Some(&entry.bytes)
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
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let mut lines = bytes.split_inclusive(|byte| *byte == b'\n');
    let opening = lines.next()?;
    if opening.trim_ascii_end() != b"---" {
        return None;
    }
    let mut end = opening.len();
    for line in lines {
        if line.trim_ascii() == b"---" {
            let block = &bytes[opening.len()..end];
            return block
                .windows(b"hooks".len())
                .any(|word| word.eq_ignore_ascii_case(b"hooks"))
                .then_some(block);
        }
        end += line.len();
    }
    None
}

fn frame(output: &mut impl std::io::Write, field: &[u8]) {
    output
        .write_all(&(field.len() as u64).to_be_bytes())
        .expect("digest input is in memory");
    output.write_all(field).expect("digest input is in memory");
}
