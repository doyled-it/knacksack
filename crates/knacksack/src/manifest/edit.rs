//! Format-preserving edits to a manifest document.

use std::fmt;

use semver::Version;
use toml_edit::{Array, DocumentMut, InlineTable, Item, Table, TableLike, Value};

use super::{DependencySpec, ManifestError};

#[derive(Debug)]
pub struct ManifestDoc {
    document: DocumentMut,
    crlf: bool,
    final_newline: bool,
}

impl ManifestDoc {
    /// Read TOML for editing. Use [`super::parse`] to check the manifest schema.
    pub fn parse(text: &str) -> Result<Self, ManifestError> {
        let document = text
            .parse::<DocumentMut>()
            .map_err(|error| ManifestError::toml(text, error.message(), error.span()))?;
        Ok(Self {
            document,
            crlf: text
                .find('\n')
                .is_some_and(|index| text[..index].ends_with('\r')),
            final_newline: text.is_empty() || text.ends_with('\n'),
        })
    }

    /// Insert or replace a dependency with the given specification.
    pub fn add_dependency(&mut self, name: &str, spec: &DependencySpec) {
        let root = self.document.as_table_mut();
        if !root.contains_key("dependencies") {
            root.insert("dependencies", Item::Table(Table::new()));
        }
        if let Some(dependencies) = section_mut(root, "dependencies") {
            if let Some(entry) = dependencies.get_mut(name) {
                *entry = Item::Value(dependency_value(spec, entry.as_value()));
            } else {
                dependencies.insert(name, Item::Value(dependency_value(spec, None)));
            }
        }
    }

    /// Remove one dependency, returning whether it existed.
    pub fn remove_dependency(&mut self, name: &str) -> bool {
        section_mut(self.document.as_table_mut(), "dependencies")
            .and_then(|dependencies| dependencies.remove(name))
            .is_some()
    }

    /// Set the version when a package table exists.
    pub fn set_package_version(&mut self, version: &Version) {
        if let Some(package) = section_mut(self.document.as_table_mut(), "package") {
            let version = version.to_string();
            if let Some(entry) = package.get_mut("version") {
                *entry = Item::Value(string_value(&version, entry.as_value()));
            } else {
                package.insert("version", Item::Value(Value::from(version)));
            }
        }
    }
}

impl fmt::Display for ManifestDoc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let rendered = self.document.to_string();
        let text = if self.final_newline {
            rendered.as_str()
        } else {
            rendered.strip_suffix('\n').unwrap_or(&rendered)
        };
        if self.crlf {
            f.write_str(&text.replace('\n', "\r\n"))
        } else {
            f.write_str(text)
        }
    }
}

fn section_mut<'a>(root: &'a mut Table, name: &str) -> Option<&'a mut dyn TableLike> {
    root.get_mut(name).and_then(Item::as_table_like_mut)
}

fn dependency_value(spec: &DependencySpec, previous: Option<&Value>) -> Value {
    let version = spec.version.as_ref().map(ToString::to_string);
    let strings = [
        ("version", version.as_deref()),
        ("git", spec.git.as_deref()),
        ("subdir", spec.subdir.as_deref()),
        ("marketplace", spec.marketplace.as_deref()),
        ("path", spec.path.as_deref()),
        ("rev", spec.rev.as_deref()),
        ("branch", spec.branch.as_deref()),
        ("tag", spec.tag.as_deref()),
    ];
    if let Some(version) = version.as_deref()
        && strings[1..].iter().all(|(_, value)| value.is_none())
        && spec.without.is_empty()
        && spec.agents.is_empty()
    {
        return string_value(version, previous);
    }
    let mut table = previous
        .and_then(Value::as_inline_table)
        .cloned()
        .unwrap_or_default();
    for (key, value) in strings {
        if let Some(value) = value {
            let value = string_value(value, table.get(key));
            put_inline(&mut table, key, value);
        } else {
            table.remove(key);
        }
    }
    put_list(
        &mut table,
        "without",
        spec.without.iter().map(String::as_str),
    );
    put_list(
        &mut table,
        "agents",
        spec.agents.iter().map(|agent| agent.as_str()),
    );
    with_decor(Value::InlineTable(table), previous)
}

fn put_inline(table: &mut InlineTable, key: &str, value: Value) {
    if let Some(entry) = table.get_mut(key) {
        *entry = value;
    } else {
        table.insert(key, value);
    }
}

fn put_list<'a>(
    table: &mut InlineTable,
    key: &str,
    entries: impl ExactSizeIterator<Item = &'a str>,
) {
    if entries.len() == 0 {
        table.remove(key);
    } else if let Some(array) = table.get_mut(key).and_then(Value::as_array_mut) {
        while array.len() > entries.len() {
            array.remove(array.len() - 1);
        }
        for (index, entry) in entries.enumerate() {
            if let Some(slot) = array.get_mut(index) {
                *slot = string_value(entry, Some(slot));
            } else {
                array.push(entry);
            }
        }
    } else {
        let old = table.get(key);
        let array: Array = entries.map(Value::from).collect();
        put_inline(table, key, with_decor(Value::Array(array), old));
    }
}

fn string_value(text: &str, previous: Option<&Value>) -> Value {
    let mut updated = Value::from(text);
    if let Some(Value::String(string)) = previous {
        if string.value() == text {
            return Value::String(string.clone());
        }
        let repr = string.display_repr();
        let quoted = if repr.starts_with("'''") {
            Some(format!("'''{text}'''"))
        } else if repr.starts_with('\'') {
            Some(format!("'{text}'"))
        } else if repr.starts_with("\"\"\"")
            && let Value::String(updated) = &updated
        {
            let updated = updated.display_repr();
            Some(format!("\"\"\"{}\"\"\"", &updated[1..updated.len() - 1]))
        } else {
            None
        };
        if let Some(quoted) = quoted.and_then(|quoted| quoted.parse::<Value>().ok())
            && quoted.as_str() == Some(text)
        {
            updated = quoted;
        }
    }
    with_decor(updated, previous)
}

fn with_decor(mut value: Value, previous: Option<&Value>) -> Value {
    if let Some(previous) = previous {
        *value.decor_mut() = previous.decor().clone();
    }
    value
}
