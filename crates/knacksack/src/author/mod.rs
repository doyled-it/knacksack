//! Inspect authoring folders and prepare generated metadata files.

pub mod build;
mod catalog;
pub(crate) mod check;
pub mod claude;
pub mod codex;
mod detect;
mod generated;
pub(crate) mod local_dependencies;
pub(crate) mod package;
pub(crate) mod scaffold;
pub(crate) mod version;

pub use detect::{Components, Kind, Skill, detect, read_skill, scan_components};
pub use generated::{GeneratedFile, Generation};

use std::{
    fmt, fs, io,
    path::{Path, PathBuf},
};

use crate::{
    manifest::{MarketplaceRemote, Package},
    source::normalize_subdir,
};
use serde_json::{Map, Value, json};

const HOOKS: &str = "hooks/hooks.json";
const MCP: &str = ".mcp.json";

pub enum ListedPlugin<'a> {
    Local {
        package: &'a Package,
        /// Relative path normalized with forward slashes.
        path: &'a str,
    },
    Remote(&'a MarketplaceRemote),
}

impl ListedPlugin<'_> {
    fn name(&self) -> &str {
        match self {
            Self::Local { package, .. } => &package.name,
            Self::Remote(remote) => &remote.name,
        }
    }

    fn description(&self) -> Option<&str> {
        match self {
            Self::Local { package, .. } => package.description.as_deref(),
            Self::Remote(remote) => remote.description.as_deref(),
        }
    }
}

fn remote_source(remote: &MarketplaceRemote) -> io::Result<Value> {
    let mut source = json!({"source": "url", "url": remote.git});
    if let Some(subdir) = &remote.subdir {
        let path = normalize_subdir(subdir).map_err(|error| {
            invalid(
                Path::new("ks.toml"),
                format!("remote plugin `{}`: {error}", remote.name),
            )
        })?;
        source["source"] = json!("git-subdir");
        source["path"] = json!(path);
    }
    if let Some(tag) = &remote.tag {
        source["ref"] = json!(tag);
    }
    if let Some(rev) = &remote.rev {
        source["sha"] = json!(rev);
    }
    source.sort_all_objects();
    Ok(source)
}

fn plugin_fields(package: &Package) -> Map<String, Value> {
    let mut fields = Map::from_iter([
        ("name".into(), json!(package.name)),
        ("version".into(), json!(package.version.to_string())),
    ]);
    if let Some(description) = &package.description {
        fields.insert("description".into(), json!(description));
    }
    fields
}

fn optional<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

#[derive(Debug)]
struct FileError {
    path: PathBuf,
    reason: String,
}

impl fmt::Display for FileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path.display(), self.reason)
    }
}

impl std::error::Error for FileError {}

fn file_error(path: &Path, kind: io::ErrorKind, reason: impl fmt::Display) -> io::Error {
    io::Error::new(
        kind,
        FileError {
            path: path.to_owned(),
            reason: reason.to_string(),
        },
    )
}

fn invalid(path: &Path, reason: impl fmt::Display) -> io::Error {
    file_error(path, io::ErrorKind::InvalidData, reason)
}

fn relative_error(root: &Path, error: &io::Error) -> String {
    if let Some(file) = error
        .get_ref()
        .and_then(|error| error.downcast_ref::<FileError>())
    {
        let path = build::relative_path(root, &file.path);
        if path.is_empty() {
            return file.reason.clone();
        }
        return format!("{path}: {}", file.reason);
    }
    error.to_string()
}

fn json_object(path: &Path, bytes: &[u8]) -> io::Result<Map<String, Value>> {
    serde_json::from_slice(bytes).map_err(|error| invalid(path, error))
}

fn read_object(path: &Path) -> io::Result<Option<Map<String, Value>>> {
    optional(fs::read(path))
        .map_err(|error| file_error(path, error.kind(), error))?
        .map(|bytes| json_object(path, &bytes))
        .transpose()
}

fn mcp_servers<'a>(
    path: &Path,
    document: &'a Map<String, Value>,
) -> io::Result<&'a Map<String, Value>> {
    match document.get("mcpServers") {
        Some(servers) => servers
            .as_object()
            .ok_or_else(|| invalid(path, "expected an object at mcpServers")),
        None => Ok(document),
    }
}
