//! Inspect authoring folders and prepare generated metadata files.

pub mod build;
pub(crate) mod check;
pub mod claude;
pub mod codex;
mod detect;
mod generated;
pub(crate) mod scaffold;

pub use detect::{Components, Kind, Skill, detect, read_skill, scan_components};
pub use generated::{GeneratedFile, Generation};

use std::{fs, io, path::Path};

use crate::manifest::Package;
use serde_json::{Map, Value, json};

const HOOKS: &str = "hooks/hooks.json";
const MCP: &str = ".mcp.json";

pub struct ListedPlugin<'a> {
    pub package: &'a Package,
    /// Relative path normalized with forward slashes.
    pub path: &'a str,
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

fn invalid(path: &Path, reason: impl std::fmt::Display) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("{}: {reason}", path.display()),
    )
}

fn json_object(path: &Path, bytes: &[u8]) -> io::Result<Map<String, Value>> {
    serde_json::from_slice(bytes).map_err(|error| invalid(path, error))
}

fn read_object(path: &Path) -> io::Result<Option<Map<String, Value>>> {
    optional(fs::read(path))?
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
