use std::{io, path::Path};

use serde_json::{Map, Value, json};

use crate::manifest::{Marketplace, Package};

use super::{
    GeneratedFile, ListedPlugin, catalog::merge_entries, generated::merge_fields, plugin_fields,
    remote_source,
};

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
            Ok(entry)
        })
        .collect::<io::Result<Vec<_>>>()?;
    GeneratedFile::edit(root.join(MARKETPLACE_FILE), |document| {
        let mut owner = match document.shift_remove("owner") {
            Some(Value::Object(owner)) => owner,
            _ => Map::new(),
        };
        merge_fields(
            &mut owner,
            Map::from_iter([("name".into(), json!(marketplace.owner))]),
        );
        let mut fields = Map::from_iter([
            ("name".into(), json!(marketplace.name)),
            ("owner".into(), Value::Object(owner)),
            (
                "plugins".into(),
                merge_entries(document.get("plugins"), plugins),
            ),
        ]);
        document.shift_remove("description");
        if let Some(description) = &marketplace.description {
            fields.insert("description".into(), json!(description));
        }
        merge_fields(document, fields);
    })
}
