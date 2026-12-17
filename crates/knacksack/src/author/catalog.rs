use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::source::SourceId;

use super::generated::merge_fields;

pub(super) fn entries_by_name(plugins: Option<&Value>) -> BTreeMap<&str, &Map<String, Value>> {
    plugins
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| Some((entry.get("name")?.as_str()?, entry.as_object()?)))
        .collect()
}

pub(super) fn merge_entries(
    existing: Option<&Value>,
    generated: Vec<Map<String, Value>>,
    managed_local_fields: &[&str],
) -> Value {
    let existing = entries_by_name(existing);
    Value::Array(
        generated
            .into_iter()
            .map(|fields| {
                let name = fields["name"]
                    .as_str()
                    .expect("generated plugin has a name");
                let mut entry = existing
                    .get(name)
                    .map_or_else(Map::new, |entry| (*entry).clone());
                let location = source_location(&fields["source"]);
                if let Some(previous) = entry.get("source")
                    && source_location(previous) != location
                {
                    for key in ["version", "sha", "ref"] {
                        entry.shift_remove(key);
                    }
                }
                if location == Some(SourceLocation::Local) {
                    for key in managed_local_fields {
                        if !fields.contains_key(*key) {
                            entry.shift_remove(*key);
                        }
                    }
                }
                merge_fields(&mut entry, fields);
                Value::Object(entry)
            })
            .collect(),
    )
}

#[derive(PartialEq)]
enum SourceLocation {
    Local,
    Remote(SourceId),
}

fn source_location(source: &Value) -> Option<SourceLocation> {
    if source.is_string() || source["source"] == "local" {
        return Some(SourceLocation::Local);
    }
    let identity = match source["source"].as_str()? {
        "url" => SourceId::parse_git(source["url"].as_str()?, None),
        "git-subdir" => {
            SourceId::parse_git(source["url"].as_str()?, Some(source["path"].as_str()?))
        }
        "github" => SourceId::parse_git(
            &format!("https://github.com/{}", source["repo"].as_str()?),
            None,
        ),
        _ => return None,
    };
    identity.ok().map(SourceLocation::Remote)
}
