use std::{io, path::Path};

use serde_json::{Map, Value, json};

use crate::manifest::{Marketplace, Package};

use super::{GeneratedFile, ListedPlugin, plugin_fields, remote_source};

pub const PLUGIN_FILE: &str = ".claude-plugin/plugin.json";
pub const MARKETPLACE_FILE: &str = ".claude-plugin/marketplace.json";

pub fn plugin(root: &Path, package: &Package) -> io::Result<GeneratedFile> {
    GeneratedFile::merge(
        root.join(PLUGIN_FILE),
        &["name", "version", "description"],
        plugin_fields(package),
    )
}

pub fn marketplace(
    root: &Path,
    marketplace: &Marketplace,
    plugins: &[ListedPlugin<'_>],
) -> io::Result<GeneratedFile> {
    let plugins = plugins
        .iter()
        .map(|plugin| {
            let source = match plugin {
                ListedPlugin::Local { path, .. } => json!(format!("./{path}")),
                ListedPlugin::Remote(remote) => remote_source(remote)?,
            };
            let mut entry = Map::from_iter([
                ("name".into(), json!(plugin.name())),
                ("source".into(), source),
            ]);
            if let Some(description) = plugin.description() {
                entry.insert("description".into(), json!(description));
            }
            Ok(Value::Object(entry))
        })
        .collect::<io::Result<Vec<_>>>()?;
    let mut fields = Map::from_iter([
        ("name".into(), json!(marketplace.name)),
        ("owner".into(), json!({"name": marketplace.owner})),
        ("plugins".into(), json!(plugins)),
    ]);
    if let Some(description) = &marketplace.description {
        fields.insert("description".into(), json!(description));
    }
    GeneratedFile::merge(
        root.join(MARKETPLACE_FILE),
        &["name", "owner", "description", "plugins"],
        fields,
    )
}
