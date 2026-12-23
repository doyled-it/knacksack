//! Discover executable plugin parts and hash each with the code it can run.

pub mod applicability;
mod discover;
pub(crate) mod frontmatter;
mod json;
mod links;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::checksum::{ChecksumError, Domain, Entry, EntryKind, checksum_bytes, fold_package_path};

pub use applicability::{PartSource, Runs, approval_parts, runs, runs_on_any};
use discover::Definition;
pub use discover::{
    DEFAULT_HOOKS, HookDefinition, MANIFESTS, MCP_FILES, ManifestFiles, McpDefinition,
    collect_hooks, collect_mcp, hook_events, hook_file_events, module_path, snake_case,
    valid_server_name,
};
pub use frontmatter::{markdown_frontmatter, markdown_hook_path};
pub use json::{canonical_json, read_json_strict, read_loader_json};

pub type JsonObject = Map<String, Value>;

/// Maximum size of an individual plugin loader.
pub const MAX_LOADER_BYTES: usize = 1024 * 1024;

/// Read a loader's JSON object by its package-relative path.
pub trait PluginFiles {
    fn json(&self, path: &str) -> Result<Option<JsonObject>, String>;

    /// Read a loader that can contain a top-level array.
    fn json_value(&self, path: &str) -> Result<Option<Value>, String> {
        self.json(path).map(|value| value.map(Value::Object))
    }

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
        self.json_value(path)?
            .map(|value| match value {
                Value::Object(object) => Ok(object),
                _ => Err("expected a JSON object".into()),
            })
            .transpose()
    }

    fn json_value(&self, path: &str) -> Result<Option<Value>, String> {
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
        read_loader_json(&entry.bytes)
            .map(Some)
            .map_err(|error| error.to_string())
    }
}

#[derive(
    Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, serde::Deserialize, serde::Serialize,
)]
#[serde(rename_all = "lowercase")]
pub enum PartKind {
    Hook,
    Mcp,
    Lsp,
    Monitor,
    Module,
    Setting,
}

impl From<PartKind> for crate::ApprovalKind {
    fn from(kind: PartKind) -> Self {
        match kind {
            PartKind::Hook => Self::Hook,
            PartKind::Mcp => Self::Mcp,
            PartKind::Lsp => Self::Lsp,
            PartKind::Monitor => Self::Monitor,
            PartKind::Module => Self::Module,
            PartKind::Setting => Self::Setting,
        }
    }
}

impl PartKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hook => "hook",
            Self::Mcp => "mcp",
            Self::Lsp => "lsp",
            Self::Monitor => "monitor",
            Self::Module => "module",
            Self::Setting => "setting",
        }
    }
}

#[derive(Debug)]
pub struct ExecPart {
    pub kind: PartKind,
    pub source: PartSource,
    pub id: String,
    pub digest: [u8; 32],
    /// Fingerprint of this definition and the loader remainders, before framing shared code.
    pub definition_digest: [u8; 32],
    pub definition_path: String,
    /// Every loader that defines the part, in path order.
    pub definition_paths: Vec<String>,
    /// Parsed source definitions in the same order as the digest input.
    pub definitions: Vec<(String, Value)>,
}

#[derive(Debug)]
pub struct ExecutableParts {
    pub parts: Vec<ExecPart>,
    pub shared: Vec<Entry>,
    /// Original, non-symlink loader files in path order.
    pub loaders: Vec<Entry>,
    pub code_digest: [u8; 32],
    remainder_paths: Vec<String>,
}

impl ExecutableParts {
    /// Package-relative paths that contribute to the part's digest.
    pub fn reach(&self, part: &ExecPart) -> Vec<String> {
        let mut paths = part.definition_paths.clone();
        paths.extend(self.remainder_paths.iter().cloned());
        paths.extend(self.shared.iter().map(|entry| entry.path.clone()));
        paths.sort_unstable();
        paths.dedup();
        paths
    }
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
    loaded: BTreeMap<String, (Value, JsonObject)>,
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
        let folded = fold_package_path(requested);
        let Some(entries) = self.paths.get(&folded) else {
            if folded.match_indices('/').any(|(index, _)| {
                self.paths.get(&folded[..index]).is_some_and(|entries| {
                    entries.iter().any(|entry| entry.kind == EntryKind::Symlink)
                })
            }) {
                return Err(ExecutableError::loader(
                    requested,
                    "plugin loaders cannot be reached through symlinks",
                ));
            }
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
                .json_value(path)
                .map_err(|cause| ExecutableError::loader(path, cause))?
                .ok_or_else(|| ExecutableError::loader(path, "listed loader could not be read"))?;
            let remainder = json.as_object().cloned().unwrap_or_default();
            self.loaded.insert(path.clone(), (json, remainder));
        }
        let (value, remainder) = self.loaded.get_mut(path).expect("loader was inserted");
        if !matches!(role, discover::Loader::Monitors) && !value.is_object() {
            return Err(ExecutableError::loader(path, "expected a JSON object"));
        }
        match role {
            discover::Loader::Manifest => {
                for field in INERT_MANIFEST_FIELDS.into_iter().chain([
                    "hooks",
                    "mcpServers",
                    "lspServers",
                    "monitors",
                ]) {
                    remainder.remove(field);
                }
                if let Some(experimental) = remainder
                    .get_mut("experimental")
                    .and_then(Value::as_object_mut)
                    && experimental.remove("monitors").is_some()
                    && experimental.is_empty()
                {
                    remainder.remove("experimental");
                }
            }
            discover::Loader::Hooks => {
                remainder.remove("hooks");
                remainder.remove("modules");
            }
            discover::Loader::Mcp | discover::Loader::Lsp => {
                let field = if matches!(role, discover::Loader::Mcp) {
                    "mcpServers"
                } else {
                    "lspServers"
                };
                if value.get(field).is_some() {
                    remainder.remove(field);
                } else {
                    remainder.clear();
                }
            }
            discover::Loader::Monitors => {
                remainder.remove("monitors");
            }
            discover::Loader::Settings => {
                for key in discover::COMMAND_SETTINGS {
                    if value.get(key).is_some_and(discover::command_setting) {
                        remainder.remove(key);
                    }
                }
            }
        }
        Ok(Some((path.clone(), value.clone())))
    }

    fn check_modules(&self, modules: &[Definition]) -> Result<(), ExecutableError> {
        let mut tree = None;
        for module in modules {
            let entries = self.paths.get(&fold_package_path(&module.id));
            let entry = match entries.map(Vec::as_slice) {
                Some([entry]) => *entry,
                None => {
                    return Err(ExecutableError::loader(
                        &module.path,
                        format!("module file {:?} is missing", module.id),
                    ));
                }
                Some(_) => {
                    return Err(ExecutableError::loader(
                        &module.path,
                        format!("multiple entries match module file {:?}", module.id),
                    ));
                }
            };
            if entry.kind == EntryKind::Symlink {
                let tree = tree.get_or_insert_with(|| {
                    self.paths
                        .iter()
                        .filter_map(|(path, matches)| match matches.as_slice() {
                            [entry] => Some((path.clone(), *entry)),
                            _ => None,
                        })
                        .collect()
                });
                if !links::resolve(tree, entry).is_some_and(|path| tree.contains_key(&path)) {
                    return Err(ExecutableError::loader(
                        &module.path,
                        format!(
                            "module file {:?} must resolve to a file inside the plugin",
                            module.id
                        ),
                    ));
                }
            }
        }
        Ok(())
    }
}

#[derive(PartialEq)]
struct PartDefinitions {
    source: PartSource,
    id: String,
    candidates: Vec<(String, Value)>,
}

fn discover(loaders: &mut LoaderView<'_>) -> Result<Vec<PartDefinitions>, ExecutableError> {
    let mut manifests = Vec::new();
    for manifest in MANIFESTS {
        if let Some((path, Value::Object(object))) =
            loaders.load(manifest, discover::Loader::Manifest)?
        {
            manifests.push((path, object));
        }
    }
    frontmatter::check_inline_commands(&manifests)?;
    let bare_skill = manifests.is_empty()
        && loaders
            .paths
            .get("skill.md")
            .is_some_and(|entries| entries.iter().any(|entry| entry.kind != EntryKind::Symlink));
    let frontmatter = frontmatter::hooks(
        loaders.paths.values().flatten().copied(),
        &manifests,
        bare_skill,
    )?;
    let settings = discover::settings(|path, role| loaders.load(path, role))?;
    let (hooks, modules) = discover::hooks(&manifests, |path, role| loaders.load(path, role))?;
    loaders.check_modules(&modules)?;
    let mcp = discover::mcp(&manifests, |path, role| loaders.load(path, role))?;
    let lsp = discover::lsp(&manifests, |path, role| loaders.load(path, role))?;
    let monitors = discover::monitors(&manifests, |path, role| loaders.load(path, role))?;
    let mcp = mcp.into_iter().map(|server| Definition {
        source: PartSource::Mcp,
        id: server.id,
        path: server.path,
        value: Value::Object(server.server),
    });
    group_definitions(
        hooks
            .into_iter()
            .map(Definition::hook)
            .chain(frontmatter)
            .chain(mcp)
            .chain(lsp)
            .chain(monitors)
            .chain(modules)
            .chain(settings),
    )
}

fn group_definitions(
    definitions: impl IntoIterator<Item = Definition>,
) -> Result<Vec<PartDefinitions>, ExecutableError> {
    let mut positions = BTreeMap::new();
    let mut grouped = Vec::<PartDefinitions>::new();
    for Definition {
        source,
        id,
        path,
        value,
    } in definitions
    {
        let position = *positions
            .entry((source.kind(), id.clone()))
            .or_insert_with(|| {
                let position = grouped.len();
                grouped.push(PartDefinitions {
                    source,
                    id: id.clone(),
                    candidates: Vec::new(),
                });
                position
            });
        grouped[position].candidates.push((path, value));
    }
    for PartDefinitions {
        source,
        id,
        candidates,
    } in &mut grouped
    {
        candidates.sort_by(|a, b| a.0.cmp(&b.0));
        let (_, first) = &candidates[0];
        let kind = source.kind();
        for (path, other) in &candidates[1..] {
            match kind {
                PartKind::Hook
                    if hook_command(&first["hook"]) != hook_command(&other["hook"])
                        || hook_type(&first["hook"]) != hook_type(&other["hook"]) =>
                {
                    return Err(ExecutableError::DuplicatePart {
                        kind,
                        id: id.clone(),
                    });
                }
                PartKind::Lsp | PartKind::Monitor if first != other => {
                    return Err(ExecutableError::loader(
                        path,
                        format!(
                            "conflicting definitions for duplicate {} ID {id:?}",
                            kind.as_str()
                        ),
                    ));
                }
                _ => (),
            }
        }
        candidates.dedup();
    }
    Ok(grouped)
}

/// Compute each part's digest over its definition, loader remainders and shared code.
pub fn executable_parts(
    entries: &[Entry],
    files: &dyn PluginFiles,
) -> Result<ExecutableParts, ExecutableError> {
    let mut loaders = LoaderView::new(entries, files);
    let definitions = discover(&mut loaders)?;
    let (shared, code_digest) = shared_code(entries, &loaders, &definitions)?;
    let mut loader_entries: Vec<_> = entries
        .iter()
        .filter(|entry| loaders.loaded.contains_key(&entry.path))
        .cloned()
        .collect();
    loader_entries.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    let mut remainders = Vec::new();
    let mut remainder_paths = Vec::new();
    for (path, (_, remainder)) in loaders.loaded {
        if !remainder.is_empty() {
            frame(&mut remainders, path.as_bytes());
            frame(&mut remainders, &canonical_json(&Value::Object(remainder))?);
            remainder_paths.push(path);
        }
    }

    let mut parts = Vec::new();
    for PartDefinitions {
        source,
        id,
        candidates,
    } in definitions
    {
        let kind = source.kind();
        let mut definition_paths: Vec<_> =
            candidates.iter().map(|(path, _)| path.clone()).collect();
        definition_paths.dedup();
        let definition_path = definition_paths[0].clone();
        let definition = serde_json::to_value(&candidates).expect("JSON definitions serialize");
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
            source,
            id,
            digest: hasher.finalize().into(),
            definition_digest,
            definition_path,
            definition_paths,
            definitions: candidates,
        });
    }
    Ok(ExecutableParts {
        parts,
        shared,
        loaders: loader_entries,
        code_digest,
        remainder_paths,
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
    definitions: &[PartDefinitions],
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
    if before_definitions != after_definitions {
        return Ok(false);
    }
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
            let old = before_loader
                .and_then(|(value, _)| value.as_object())
                .map_or_else(JsonObject::new, manifest_code);
            let new = after_loader
                .and_then(|(value, _)| value.as_object())
                .map_or_else(JsonObject::new, manifest_code);
            if old == new {
                continue;
            }
            return Ok(false);
        }
        if before_loader.is_some() || after_loader.is_some() {
            return Ok(false);
        }
        let old = old.and_then(|entry| {
            shared_bytes(entry, false, &before_paths).map(|bytes| (entry.kind, bytes))
        });
        let new = new.and_then(|entry| {
            shared_bytes(entry, false, &after_paths).map(|bytes| (entry.kind, bytes))
        });
        if old != new {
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
    fn new(
        entries: &'a [Entry],
        loaders: &LoaderView<'_>,
        definitions: &[PartDefinitions],
    ) -> Self {
        let mut strings = BTreeSet::new();
        for value in definitions
            .iter()
            .flat_map(|part| part.candidates.iter().map(|(_, value)| value))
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
    let markdown = frontmatter::is_markdown(basename);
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
        return frontmatter::block(&entry.bytes).filter(|block| {
            frontmatter::mentions_hooks(block)
                || frontmatter::contains_ascii_case(block, b"mcpservers")
        });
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

fn frame(output: &mut impl std::io::Write, field: &[u8]) {
    output
        .write_all(&(field.len() as u64).to_be_bytes())
        .expect("digest input is in memory");
    output.write_all(field).expect("digest input is in memory");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, text: &str) -> Entry {
        Entry {
            path: path.into(),
            kind: EntryKind::File,
            bytes: text.as_bytes().into(),
        }
    }

    #[test]
    fn reach_includes_the_definition_and_shared_script() {
        let entries = [
            file("hooks/hooks.json", r#"{"hooks":{"Stop":[{"hooks":[{}]}]}}"#),
            file("script.sh", "exit 0"),
            file("README.md", "docs"),
        ];
        let result = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
        let hook = &result.parts[0];
        assert_eq!(hook.source, PartSource::PluginHook);
        assert_eq!(hook.definition_paths, ["hooks/hooks.json"]);
        assert_eq!(result.reach(hook), ["hooks/hooks.json", "script.sh"]);
    }

    #[test]
    fn reach_includes_loaders_with_hashed_remainders() {
        let entries = [
            file(".mcp.json", r#"{"mcpServers":{},"extra":true}"#),
            file(".lsp.json", "{}"),
            file("hooks/hooks.json", r#"{"hooks":{"Stop":[{"hooks":[{}]}]}}"#),
        ];
        let result = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
        let hook = &result.parts[0];
        assert_eq!(result.reach(hook), [".mcp.json", "hooks/hooks.json"]);

        let mut after = entries;
        after[0] = file(".mcp.json", r#"{"mcpServers":{},"extra":false}"#);
        let changed = executable_parts(&after, &EntryFiles::new(&after)).unwrap();
        assert_ne!(hook.digest, changed.parts[0].digest);
    }

    #[test]
    fn rejects_hooks_in_root_plugin_settings() {
        for json in [
            r#"{"hooks":{"Stop":[{"hooks":[{}]}]}}"#,
            r#"{"hooks":null}"#,
        ] {
            let entries = [file("settings.json", json)];
            let error = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap_err();
            assert!(matches!(error, ExecutableError::Loader { path, cause }
                if path == "settings.json" && cause == "hooks in plugin settings.json are not supported"));
        }
    }

    #[test]
    fn rejects_modules_in_inline_hooks_with_a_file_hint() {
        for json in [
            r#"{"hooks":{"modules":["a.js"]}}"#,
            r#"{"hooks":{"hooks":{"modules":["a.js"]}}}"#,
            r#"{"hooks":{"hooks":{},"modules":["a.js"]}}"#,
        ] {
            let entries = [file(".claude-plugin/plugin.json", json)];
            let error = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap_err();
            assert!(matches!(error, ExecutableError::Loader { path, cause }
                if path == ".claude-plugin/plugin.json"
                && cause == "modules in an inline hooks object are not supported; list them in hooks/hooks.json"));
        }
    }

    #[test]
    fn json_parts_have_their_own_remainders_and_reach() {
        let entries = [
            file(
                ".claude-plugin/plugin.json",
                r#"{"lspServers":["./lsp.json",{"local":{}}],"experimental":{"monitors":[{"name":"inline","command":"sh NOTICE"}],"themes":{"dark":{}}}}"#,
            ),
            file(".lsp.json", r#"{"server":{"args":["README.md"]}}"#),
            file(
                "lsp.json",
                r#"{"lspServers":{"server":{"args":["README.md"]}}}"#,
            ),
            file(
                "monitors/monitors.json",
                r#"[{"name":"watch","command":"watch"}]"#,
            ),
            file("hooks/hooks.json", r#"{"modules":["../src/mod.js"]}"#),
            file("src/mod.js", "export {};"),
            file(
                "settings.json",
                r#"{"statusLine":{"command":"show"},"subagentStatusLine":{"type":"command"}}"#,
            ),
            file("README.md", "read"),
            file("NOTICE", "read"),
        ];
        let result = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
        let find = |kind, id| {
            result
                .parts
                .iter()
                .find(|part| part.kind == kind && part.id == id)
                .unwrap()
        };
        let server = find(PartKind::Lsp, "server");
        assert_eq!(server.source, PartSource::Lsp);
        assert_eq!(server.definition_paths, [".lsp.json", "lsp.json"]);
        assert_eq!(
            result.reach(server),
            [
                ".claude-plugin/plugin.json",
                ".lsp.json",
                "NOTICE",
                "README.md",
                "lsp.json",
                "settings.json",
                "src/mod.js"
            ]
        );
        assert_eq!(find(PartKind::Lsp, "local").source, PartSource::Lsp);
        assert_eq!(
            find(PartKind::Monitor, "inline").source,
            PartSource::Monitor
        );
        assert_eq!(find(PartKind::Monitor, "watch").source, PartSource::Monitor);
        assert_eq!(
            find(PartKind::Module, "src/mod.js").source,
            PartSource::Module
        );
        assert_eq!(
            find(PartKind::Setting, "statusLine").source,
            PartSource::Setting
        );
        assert_eq!(result.parts.len(), 6);
        let mut after = entries.clone();
        after[7].bytes.push(b'!');
        assert!(!is_inert_update(&entries, &after).unwrap());
    }

    #[test]
    fn strict_json_is_used_for_monitor_arrays() {
        for (invalid, message) in [
            (
                r#"[{"name":"watch","name":"duplicate","command":"watch"}]"#,
                "duplicate",
            ),
            (
                r#"[{"name":"watch","command":"watch","interval":1.5}]"#,
                "signed 64-bit JSON integer",
            ),
        ] {
            let entries = [file("monitors/monitors.json", invalid)];
            let error = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap_err();
            assert!(error.to_string().contains(message), "{error}");
        }
        let entries = [file(
            "monitors/monitors.json",
            "\u{feff}[{\"name\":\"watch\",\"command\":\"watch\"}]",
        )];
        let result = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
        assert_eq!(result.parts[0].id, "watch");
    }

    #[test]
    fn module_paths_use_the_hooks_file_directory() {
        for (loader, entry, resolved) in [
            ("hooks/hooks.json", "./live/m.js", "hooks/live/m.js"),
            ("config/extra.json", "./live/m.js", "config/live/m.js"),
            ("hooks/hooks.json", "../live/m.js", "live/m.js"),
        ] {
            let decoy = if resolved == "live/m.js" {
                "hooks/live/m.js"
            } else {
                "live/m.js"
            };
            let mut entries = vec![
                file(
                    ".claude-plugin/plugin.json",
                    &format!(r#"{{"hooks":"./{loader}"}}"#),
                ),
                file(loader, &format!(r#"{{"modules":["{entry}"]}}"#)),
                file(decoy, "export const location = 'decoy';"),
            ];
            let error = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains(&format!("module file {resolved:?} is missing")),
                "{error}"
            );

            entries.push(file(resolved, "export const location = 'loaded';"));
            let result = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
            let [part] = result.parts.as_slice() else {
                panic!("expected one module, got {:?}", result.parts);
            };
            assert_eq!((part.kind, part.id.as_str()), (PartKind::Module, resolved));
            assert_eq!(part.definition_paths, [loader]);
            assert!(result.reach(part).iter().any(|path| path == resolved));
            entries.last_mut().unwrap().bytes.push(b'\n');
            let changed = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
            assert_ne!(part.digest, changed.parts[0].digest);
        }
    }

    #[test]
    fn module_paths_refuse_unverified_forms() {
        let loader = "hooks/hooks.json";
        for (entry, rule) in [
            ("$root/m.js", "Module paths cannot contain '$', '~', or '%'"),
            ("dir/~/m.js", "Module paths cannot contain '$', '~', or '%'"),
            ("m%2ejs", "Module paths cannot contain '$', '~', or '%'"),
            ("m.js/", "Module paths cannot end with '/'"),
            (
                "a/../m.js",
                "Parent segments ('..') must precede all named segments",
            ),
        ] {
            let error = module_path(loader, entry).unwrap_err();
            assert_eq!(
                error.to_string(),
                format!("cannot read loader {loader:?}: invalid module path {entry:?}. {rule}")
            );
        }
    }

    #[test]
    fn module_paths_cannot_escape_the_package() {
        for (loader, entry) in [
            ("hooks/hooks.json", "../../live/m.js"),
            ("extra.json", "../m.js"),
            ("a/b/c/extra.json", "../../../../m.js"),
        ] {
            let entries = [
                file(
                    ".claude-plugin/plugin.json",
                    &format!(r#"{{"hooks":"./{loader}"}}"#),
                ),
                file(loader, &format!(r#"{{"modules":["{entry}"]}}"#)),
                file("m.js", ""),
                file("live/m.js", ""),
            ];
            let error = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap_err();
            assert_eq!(
                error.to_string(),
                format!(
                    "cannot read loader {loader:?}: invalid module path {entry:?}. Expected a path relative to the hooks file that stays inside the plugin"
                )
            );
        }
    }

    #[test]
    fn module_links_must_resolve_to_files_inside_the_package() {
        let loader = file("hooks/hooks.json", r#"{"modules":["../code/alias.js"]}"#);
        let mut link = file("code/alias.js", "../../outside.js");
        link.kind = EntryKind::Symlink;
        let outside = [loader.clone(), link.clone()];
        let error = executable_parts(&outside, &EntryFiles::new(&outside)).unwrap_err();
        assert!(error.to_string().contains("module file"), "{error}");

        link.bytes = b"../script.md".to_vec();
        let inside = [loader, link, file("script.md", "export {};")];
        let result = executable_parts(&inside, &EntryFiles::new(&inside)).unwrap();
        assert_eq!(
            result.reach(&result.parts[0]),
            ["code/alias.js", "hooks/hooks.json", "script.md"]
        );
    }

    #[test]
    fn new_kinds_use_lowercase_names() {
        for (kind, name) in [
            (PartKind::Lsp, "lsp"),
            (PartKind::Monitor, "monitor"),
            (PartKind::Module, "module"),
            (PartKind::Setting, "setting"),
        ] {
            let json = format!("\"{name}\"");
            let approval = crate::ApprovalKind::from(kind);
            assert_eq!(kind.as_str(), name);
            assert_eq!(approval.as_str(), name);
            assert_eq!(serde_json::from_str::<PartKind>(&json).unwrap(), kind);
            assert_eq!(
                serde_json::from_str::<crate::ApprovalKind>(&json).unwrap(),
                approval
            );
        }
    }

    #[test]
    fn applicability_covers_every_part_source() {
        use crate::Agent::{Claude, Codex};
        use PartSource::*;
        use Runs::{No, Yes};

        let codex_ignored = No("Codex does not load this");
        for (source, claude, codex) in [
            (PluginHook, Yes, Yes),
            (SkillFrontmatterHook, Yes, codex_ignored),
            (CommandFrontmatterHook, Yes, codex_ignored),
            (
                AgentFrontmatterHook,
                No("Claude Code ignores hooks in plugin agents"),
                codex_ignored,
            ),
            (Mcp, Yes, Yes),
            (Lsp, Yes, codex_ignored),
            (Monitor, Yes, codex_ignored),
            (Module, Yes, codex_ignored),
            (Setting, Yes, codex_ignored),
        ] {
            assert_eq!(runs(Claude, source), claude, "{source:?}");
            assert_eq!(runs(Codex, source), codex, "{source:?}");
            assert_eq!(runs_on_any(source), [claude, codex].contains(&Yes));
        }
    }
}
