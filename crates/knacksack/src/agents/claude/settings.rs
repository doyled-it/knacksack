use std::{collections::BTreeMap, ops::Range, path::Path};

use jsonc_parser::{
    ParseOptions,
    cst::{CstObject, CstRootNode},
};
use serde_json::Value;

use crate::agents::{
    AdapterError,
    marker::{ExternalEntry, ExternalKind},
};

pub(super) const MARKETPLACES: &str = "extraKnownMarketplaces";
pub(super) const PLUGINS: &str = "enabledPlugins";

pub(super) fn invalid(file: &Path, message: impl std::fmt::Display) -> AdapterError {
    AdapterError::Unparsable {
        file: file.into(),
        message: format!("Claude Code settings require a strict JSON object: {message}"),
    }
}

fn foreign(file: &Path, section: &str, key: &str) -> AdapterError {
    AdapterError::Foreign {
        file: file.into(),
        entry: format!("{section}.{key}"),
    }
}

struct Property {
    name: String,
    whole: Range<usize>,
    value: Range<usize>,
}

struct ObjectText<'a> {
    text: &'a str,
    properties: Vec<Property>,
}

impl<'a> ObjectText<'a> {
    fn parse(file: &Path, text: &'a str, object: &CstObject) -> Result<Self, AdapterError> {
        let mut properties = Vec::new();
        let mut offset = 0;
        for child in object.children() {
            let end = offset + child.to_string().len();
            if let Some(property) = child.as_object_prop() {
                let name = property
                    .decoded_name()
                    .ok_or_else(|| invalid(file, "invalid property name"))?;
                if properties.iter().any(|field: &Property| field.name == name) {
                    return Err(invalid(file, format_args!("duplicate key {name:?}")));
                }
                let value = property
                    .value()
                    .ok_or_else(|| invalid(file, format_args!("missing value for {name:?}")))?;
                let start = offset
                    + property.children()[..value.child_index()]
                        .iter()
                        .map(|node| node.to_string().len())
                        .sum::<usize>();
                properties.push(Property {
                    name,
                    whole: offset..end,
                    value: start..start + value.to_string().len(),
                });
            }
            offset = end;
        }
        if offset != text.len() {
            return Err(invalid(file, "settings spans do not match the source text"));
        }
        Ok(Self { text, properties })
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.properties
            .iter()
            .find(|field| field.name == key)
            .map(|field| &self.text[field.value.clone()])
    }

    // The CST's append operation makes single-line objects multiline. Splice
    // the CST property spans so install and uninstall also round-trip compact JSON.
    fn write(&self, mut changes: BTreeMap<String, Option<String>>) -> String {
        let prefix_end = self.properties.first().map_or(1, |field| field.whole.start);
        let mut result = self.text[..prefix_end].to_owned();
        let mut previous_end = None;
        let mut has_property = false;
        for field in &self.properties {
            let change = changes.remove(&field.name);
            if change != Some(None) {
                if has_property {
                    result.push_str(&self.text[previous_end.unwrap()..field.whole.start]);
                }
                result.push_str(&self.text[field.whole.start..field.value.start]);
                result.push_str(
                    change
                        .as_ref()
                        .and_then(Option::as_deref)
                        .unwrap_or(&self.text[field.value.clone()]),
                );
                result.push_str(&self.text[field.value.end..field.whole.end]);
                has_property = true;
            }
            previous_end = Some(field.whole.end);
        }
        let prefix = &self.text[1..prefix_end];
        let separator = match prefix.rfind('\n') {
            Some(newline) => {
                let line_ending_start = newline - usize::from(prefix[..newline].ends_with('\r'));
                &prefix[line_ending_start..]
            }
            None => " ",
        };
        for (key, value) in changes {
            if let Some(value) = value {
                if has_property {
                    result.push(',');
                    result.push_str(separator);
                }
                result.push_str(&serde_json::to_string(&key).expect("JSON property name"));
                result.push_str(": ");
                result.push_str(&value);
                has_property = true;
            }
        }
        result.push_str(&self.text[previous_end.unwrap_or(1)..]);
        result
    }
}

fn parse(file: &Path, text: &str) -> Result<CstRootNode, AdapterError> {
    serde_json::from_str::<Value>(text).map_err(|error| invalid(file, error))?;
    CstRootNode::parse(text, &ParseOptions::default()).map_err(|error| invalid(file, error))
}

fn as_value(file: &Path, text: &str) -> Result<Value, AdapterError> {
    serde_json::from_str(text).map_err(|error| invalid(file, error))
}

/// Prepare settings bytes and ownership records for this file. Editing is pure.
pub(super) fn edit(
    file: &Path,
    original: &str,
    owned: &[ExternalEntry],
    committed: &[ExternalEntry],
    target: &[ExternalEntry],
) -> Result<(String, Vec<ExternalEntry>, Vec<String>), AdapterError> {
    let root = parse(file, original)?;
    let object = root
        .object_value()
        .ok_or_else(|| invalid(file, "top-level value must be an object"))?;
    let body = original.trim_matches([' ', '\t', '\r', '\n']);
    let leading = original.len() - original.trim_start_matches([' ', '\t', '\r', '\n']).len();
    let document = ObjectText::parse(file, body, &object)?;
    let mut top_changes = BTreeMap::new();
    let mut next_owned = target.to_vec();
    let mut overrides = Vec::new();
    for section in [MARKETPLACES, PLUGINS] {
        let old: Vec<_> = owned
            .iter()
            .filter(|entry| entry.path[0] == section)
            .collect();
        let new: Vec<_> = target
            .iter()
            .filter(|entry| entry.path[0] == section)
            .collect();
        if old.is_empty() && new.is_empty() {
            continue;
        }
        let prior = document.get(section);
        let empty = parse(file, "{}")?;
        let table = match prior {
            Some(_) => object
                .object_value(section)
                .ok_or_else(|| invalid(file, format_args!("{section} must be an object")))?,
            None => empty.object_value().expect("empty object"),
        };
        let table = ObjectText::parse(file, prior.unwrap_or("{}"), &table)?;
        let mut changes = BTreeMap::new();
        for entry in old.iter().chain(&new).filter(|entry| entry.path.len() == 2) {
            let key = &entry.path[1];
            if changes.contains_key(key) {
                continue;
            }
            let original_value = table.get(key);
            let actual = original_value
                .map(|value| as_value(file, value))
                .transpose()?;
            let was_owned = committed
                .iter()
                .any(|record| record.file == file && record.path == entry.path);
            let mut keep_override = false;
            if let Some(actual) = &actual {
                let mut matched = false;
                for entry in old.iter().filter(|entry| entry.path.get(1) == Some(key)) {
                    matched |= *actual == as_value(file, &entry.value)?;
                }
                if !matched {
                    if !was_owned {
                        return Err(foreign(file, section, key));
                    }
                    if section != PLUGINS || !actual.is_boolean() {
                        return Err(AdapterError::OwnedValueChanged {
                            file: file.into(),
                            entry: format!("{section}.{key}"),
                        });
                    }
                    keep_override = true;
                }
            }
            let replacement = new
                .iter()
                .find(|entry| entry.path[1] == *key)
                .map(|entry| {
                    if keep_override || actual.as_ref() == Some(&as_value(file, &entry.value)?) {
                        Ok(original_value
                            .expect("parsed value has original text")
                            .to_owned())
                    } else {
                        Ok(entry.value.clone())
                    }
                })
                .transpose()?;
            if keep_override && replacement.is_some() {
                overrides.push(key.clone());
            }
            changes.insert(key.clone(), replacement);
        }

        let table_was_created = old.iter().any(|entry| entry.path.len() == 1);
        let updated = table.write(changes);
        if new.is_empty() && table_was_created && as_value(file, &updated)? == serde_json::json!({})
        {
            top_changes.insert(section.into(), None);
        } else if prior.is_some() || !new.is_empty() {
            top_changes.insert(section.into(), Some(updated));
            if !new.is_empty() && (table_was_created || prior.is_none()) {
                // Record creation of the empty container separately from its managed leaves.
                next_owned.push(ExternalEntry {
                    file: file.into(),
                    kind: ExternalKind::JsonKey,
                    path: vec![section.into()],
                    value: "{}".into(),
                });
            }
        }
    }
    let rewritten = document.write(top_changes);
    let mut result = String::with_capacity(original.len() + rewritten.len());
    result.push_str(&original[..leading]);
    result.push_str(&rewritten);
    result.push_str(&original[leading + body.len()..]);
    as_value(file, &result)?;
    Ok((result, next_owned, overrides))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::marker::ExternalKind;
    use std::path::Path;

    #[test]
    fn inconsistent_settings_spans_return_an_error() {
        let path = Path::new("settings.json");
        let parsed = parse(path, "{}").unwrap();
        assert!(ObjectText::parse(path, "{ }", &parsed.object_value().unwrap()).is_err());
    }

    fn entry(path: &Path, section: &str, key: &str, value: &str) -> ExternalEntry {
        ExternalEntry {
            file: path.into(),
            kind: ExternalKind::JsonKey,
            path: vec![section.into(), key.into()],
            value: value.into(),
        }
    }

    #[test]
    fn preserves_foreign_text_and_restores_exact_bytes() {
        let path = Path::new("settings.json");
        let original = "{\r\n  \"enabledPlugins\": { \"foreign@other\": false },\r\n  \"env\": {\"TEST\": \"yes\"}\r\n}\r\n";
        let target = [
            entry(path, "enabledPlugins", "demo@ks-global", "true"),
            entry(
                path,
                "extraKnownMarketplaces",
                "ks-global",
                r#"{"source":{"source":"directory","path":"<marketplace>"}}"#,
            ),
        ];
        let (installed, owned, _) = edit(path, original, &[], &[], &target).unwrap();
        assert_eq!(
            installed,
            concat!(
                "{\r\n",
                "  \"enabledPlugins\": { \"foreign@other\": false, \"demo@ks-global\": true },\r\n",
                "  \"env\": {\"TEST\": \"yes\"},\r\n",
                "  \"extraKnownMarketplaces\": {\"ks-global\": {\"source\":{\"source\":\"directory\",\"path\":\"<marketplace>\"}}}\r\n",
                "}\r\n",
            ),
        );
        let (removed, owned, _) = edit(path, &installed, &owned, &owned, &[]).unwrap();
        assert_eq!(removed.as_bytes(), original.as_bytes());
        assert!(owned.is_empty());
    }

    #[test]
    fn rejects_duplicate_owned_paths_and_non_strict_json() {
        let path = Path::new("settings.json");
        let target = [entry(path, "enabledPlugins", "demo@ks-global", "true")];
        for original in [
            "{ // comment\n}",
            r#"{"env": {},}"#,
            r#"{"enabledPlugins": {}, "enabledPlugins": {}}"#,
            r#"{"enabledPlugins":{"demo@ks-global":true,"demo@ks-global":false}}"#,
        ] {
            assert!(matches!(
                edit(path, original, &[], &[], &target),
                Err(AdapterError::Unparsable { file, message })
                    if file == path && message.contains("strict JSON")
            ));
        }
    }

    #[test]
    fn refuses_an_unowned_key_even_when_the_value_matches() {
        let path = Path::new("settings.json");
        let target = [entry(path, "enabledPlugins", "demo@ks-global", "true")];
        assert_eq!(
            edit(
                path,
                r#"{"enabledPlugins":{"demo@ks-global":true}}"#,
                &[],
                &[],
                &target
            ),
            Err(AdapterError::Foreign {
                file: path.into(),
                entry: "enabledPlugins.demo@ks-global".into(),
            }),
        );
    }
}
