//! Format-preserving edits to a manifest document.

use std::{borrow::Cow, fmt, ops::Range};

use semver::Version;
use toml_edit::{Array, Document, DocumentMut, InlineTable, Item, Key, Table, TableLike, Value};

use super::{DependencySpec, ManifestError, MarketplaceLocation};
use crate::{ExitCode, output::diagnostic::Diagnostic};

#[derive(Debug)]
pub enum EditError {
    Toml(ManifestError),
    MixedEndings,
    NotATable(&'static str),
    MissingPackage,
    MissingMarketplace,
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Toml(error) => error.fmt(f),
            Self::MixedEndings => f.write_str("the manifest mixes line endings"),
            Self::NotATable(section) => write!(f, "`{section}` is not a table"),
            Self::MissingPackage => f.write_str("the manifest has no `[package]` table"),
            Self::MissingMarketplace => f.write_str("the manifest has no `[marketplace]` table"),
        }
    }
}

impl std::error::Error for EditError {}

impl From<EditError> for Diagnostic {
    fn from(error: EditError) -> Self {
        let (cause, help) = match error {
            EditError::Toml(error) => return error.into(),
            EditError::MixedEndings => (
                error.to_string(),
                "convert the file to one line ending, then retry",
            ),
            EditError::NotATable(_) => (error.to_string(), "change the section to a TOML table"),
            EditError::MissingPackage => (
                error.to_string(),
                "add a `[package]` table with a name and version",
            ),
            EditError::MissingMarketplace => (
                error.to_string(),
                "add a `[marketplace]` table with a name and owner",
            ),
        };
        Self::new("cannot edit ks.toml", ExitCode::Failure)
            .cause(cause)
            .help(help)
    }
}

#[derive(Debug)]
pub struct ManifestDoc {
    document: DocumentMut,
    // The formatter may regroup dotted keys that were interleaved in the input.
    normalized: Option<String>,
    crlf: bool,
    bom: bool,
    final_newline: bool,
}

impl ManifestDoc {
    /// Insert a marketplace, preserving the document's existing sections and entries.
    pub fn add_marketplace(
        &mut self,
        alias: &str,
        location: &MarketplaceLocation,
    ) -> Result<(), EditError> {
        let mut document = self.document.clone();
        let root = document.as_table_mut();
        if !root.contains_key("marketplaces") {
            root.insert("marketplaces", Item::Table(Table::new()));
        }
        let marketplaces = section_mut(root, "marketplaces")?;
        if marketplaces.contains_key(alias) {
            return Ok(());
        }
        let value = match location {
            MarketplaceLocation::Git(url) => Value::from(url.as_str()),
            MarketplaceLocation::Url(value) | MarketplaceLocation::Path(value) => {
                let mut table = InlineTable::new();
                let key = if matches!(location, MarketplaceLocation::Url(_)) {
                    "url"
                } else {
                    "path"
                };
                table.insert(key, Value::from(value.as_str()));
                Value::InlineTable(table)
            }
        };
        let mut source = self.normalized_text().into_owned();
        let spanned = parse_document(&source)?;
        let current = spanned.as_table().get("marketplaces");
        let alias_key = Key::new(alias);
        match current.and_then(Item::as_table) {
            Some(table) if table.is_dotted() => {
                let mut spans = Vec::new();
                collect_value_spans(spanned.as_table(), Some("marketplaces"), &mut spans);
                if let Some(at) = spans.iter().map(|span| span.end).max() {
                    insert_after_line(
                        &mut source,
                        at,
                        &format!("marketplaces.{alias_key} = {value}"),
                        self.final_newline,
                    );
                    return self.commit_source(source);
                }
            }
            _ => {}
        }
        marketplaces.insert(alias, Item::Value(value));
        self.commit_edit(document)
    }

    /// Whether the file explicitly declares a project dependencies table.
    pub fn has_dependencies_table(&self) -> bool {
        self.document.as_table().contains_key("dependencies")
    }

    /// Read TOML for editing. Use [`super::parse`] to check the manifest schema.
    pub fn parse(text: &str) -> Result<Self, EditError> {
        let bom = text.starts_with('\u{feff}');
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut endings = text
            .match_indices('\n')
            .map(|(index, _)| text[..index].ends_with('\r'));
        let crlf = endings.next().unwrap_or(false);
        if endings.any(|ending| ending != crlf) {
            return Err(EditError::MixedEndings);
        }
        let final_newline = text.is_empty() || text.ends_with('\n');
        let normalized = if crlf {
            Cow::Owned(text.replace("\r\n", "\n"))
        } else {
            Cow::Borrowed(text)
        };
        Ok(Self {
            document: parse_document(&normalized)?.into_mut(),
            normalized: Some(normalized.into_owned()),
            crlf,
            bom,
            final_newline,
        })
    }

    /// Insert or replace a dependency if the resulting manifest is valid.
    pub fn add_dependency(&mut self, name: &str, spec: &DependencySpec) -> Result<(), EditError> {
        let mut document = self.document.clone();
        let root = document.as_table_mut();
        if !root.contains_key("dependencies") {
            root.insert("dependencies", Item::Table(Table::new()));
        }
        if let Some(table) = root.get_mut("dependencies").and_then(Item::as_table_mut)
            && table.is_implicit()
            && !table.is_dotted()
            && !table.contains_key(name)
        {
            // Materializing an implicit parent creates a new section after existing headers.
            table.set_position(isize::MAX);
            table.set_implicit(false);
        }
        let dependencies = section_mut(root, "dependencies")?;
        if let Some((mut key, entry)) = dependencies.get_key_value_mut(name) {
            if let Some(table) = entry.as_table_mut() {
                update_dependency(table, spec);
            } else {
                let mut value = dependency_value(spec, entry.as_value());
                if entry.as_inline_table().is_none() || value.as_inline_table().is_none() {
                    key.leaf_decor_mut().set_suffix(" ");
                    value.decor_mut().set_prefix(" ");
                }
                *entry = Item::Value(value);
            }
        } else {
            dependencies.insert(name, Item::Value(dependency_value(spec, None)));
        }
        self.commit_edit(document)
    }

    /// Remove one dependency, keeping standalone comments above it.
    /// Returns whether the dependency existed.
    pub fn remove_dependency(&mut self, name: &str) -> Result<bool, EditError> {
        let root = self.document.as_table_mut();
        let Some(dependencies) = root.get_mut("dependencies") else {
            return Ok(false);
        };
        if let Some(inline) = dependencies.as_inline_table_mut() {
            let removed = inline.remove(name).is_some();
            if removed {
                self.normalized = None;
            }
            return Ok(removed);
        }
        let table = dependencies
            .as_table()
            .ok_or(EditError::NotATable("dependencies"))?;
        if !table.contains_key(name) {
            return Ok(false);
        }

        // Use source spans to leave trivia in its original physical position,
        // including when the removed entry is last in its section.
        let mut text = self.normalized_text().into_owned();
        let document = parse_document(&text)?;
        let table = document
            .as_table()
            .get("dependencies")
            .and_then(Item::as_table)
            .expect("rendered dependencies are a standard or dotted table");
        let mut spans = Vec::new();
        if let Some(entry) = table.get(name) {
            collect_item_spans(entry, &mut spans);
            collect_value_spans(table, Some(name), &mut spans);
        }
        spans.sort_unstable_by_key(|span| span.start);
        for span in spans.into_iter().rev() {
            let start = text[..span.start].rfind('\n').map_or(0, |index| index + 1);
            let end = text[span.end..]
                .find('\n')
                .map_or(text.len(), |index| span.end + index + 1);
            text.replace_range(start..end, "");
        }
        if !self.final_newline && text.ends_with('\n') {
            text.pop();
        }
        self.document = parse_document(&text)?.into_mut();
        self.normalized = Some(text);
        Ok(true)
    }

    /// Set the version in the package table if the resulting manifest is valid.
    pub fn set_package_version(&mut self, version: &Version) -> Result<(), EditError> {
        let mut document = self.document.clone();
        let root = document.as_table_mut();
        if !root.contains_key("package") {
            return Err(EditError::MissingPackage);
        }
        put_string(
            section_mut(root, "package")?,
            "version",
            &version.to_string(),
        );
        self.commit_edit(document)
    }

    pub(crate) fn append_marketplace_plugin(&mut self, path: &str) -> Result<(), EditError> {
        let marketplace = self
            .document
            .get("marketplace")
            .ok_or(EditError::MissingMarketplace)?;
        let table = marketplace
            .as_table_like()
            .ok_or(EditError::NotATable("marketplace"))?;
        let mut text = self.normalized_text().into_owned();
        let parsed = parse_document(&text)?;
        if let Some(array) = parsed["marketplace"].get("plugin").and_then(Item::as_array) {
            let span = array.span().expect("parsed array has a span");
            let end = span.end - 1;
            let mut entry = InlineTable::new();
            entry.insert("path", Value::from(path));
            let last = array.iter().last().and_then(Value::span);
            let trailing_comma = array.trailing_comma();
            let closing_line = text[..end].rfind('\n').map_or(0, |index| index + 1);
            if closing_line > span.start && text[closing_line..end].trim().is_empty() {
                let indent = last
                    .as_ref()
                    .map(|last| {
                        let start = text[..last.start].rfind('\n').map_or(0, |index| index + 1);
                        &text[start..last.start]
                    })
                    .filter(|prefix| prefix.trim().is_empty())
                    .map_or_else(|| format!("{}  ", &text[closing_line..end]), str::to_owned);
                text.insert_str(closing_line, &format!("{indent}{entry},\n"));
                if let Some(last) = last
                    && !trailing_comma
                {
                    text.insert(last.end, ',');
                }
            } else if let Some(last) = last
                && !trailing_comma
            {
                text.insert_str(last.end, &format!(", {entry}"));
            } else {
                text.insert_str(end, &entry.to_string());
            }
        } else if let Some(inline) = parsed["marketplace"].as_inline_table() {
            let end = inline.span().expect("parsed inline table has a span").end - 1;
            let mut entry = InlineTable::new();
            entry.insert("path", Value::from(path));
            let insert_at = text[..end].trim_end().len();
            text.insert_str(insert_at, &format!(", plugin = [{entry}]"));
        } else {
            debug_assert!(table.get("plugin").is_none_or(Item::is_array_of_tables));
            if !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(&format!(
                "\n[[marketplace.plugin]]\npath = {}",
                Value::from(path)
            ));
            if self.final_newline {
                text.push('\n');
            }
        }
        super::parse(&text).map_err(EditError::Toml)?;
        self.document = parse_document(&text)?.into_mut();
        self.normalized = Some(text);
        Ok(())
    }

    fn commit_edit(&mut self, document: DocumentMut) -> Result<(), EditError> {
        let edited = Self {
            document,
            normalized: None,
            ..*self
        };
        super::parse(&edited.normalized_text()).map_err(EditError::Toml)?;
        *self = edited;
        Ok(())
    }

    fn commit_source(&mut self, source: String) -> Result<(), EditError> {
        super::parse(&source).map_err(EditError::Toml)?;
        self.document = parse_document(&source)?.into_mut();
        self.normalized = Some(source);
        Ok(())
    }

    fn normalized_text(&self) -> Cow<'_, str> {
        if let Some(text) = &self.normalized {
            return Cow::Borrowed(text);
        }
        let mut text = self.document.to_string();
        if !self.final_newline && text.ends_with('\n') {
            text.pop();
        }
        Cow::Owned(text)
    }
}

fn insert_after_line(text: &mut String, offset: usize, entry: &str, final_newline: bool) {
    if let Some(newline) = text[offset..].find('\n') {
        text.insert_str(offset + newline + 1, &format!("{entry}\n"));
    } else {
        text.push('\n');
        text.push_str(entry);
        if final_newline {
            text.push('\n');
        }
    }
}

fn parse_document(text: &str) -> Result<Document<&str>, EditError> {
    Document::parse(text)
        .map_err(|error| EditError::Toml(ManifestError::toml(text, error.message(), error.span())))
}

fn collect_item_spans(item: &Item, spans: &mut Vec<Range<usize>>) {
    if let Some(table) = item.as_table() {
        collect_table_spans(table, spans);
    } else if let Some(tables) = item.as_array_of_tables() {
        for table in tables.iter() {
            collect_table_spans(table, spans);
        }
    }
}

fn collect_table_spans(table: &Table, spans: &mut Vec<Range<usize>>) {
    if !table.is_dotted() {
        if !table.is_implicit()
            && let Some(span) = table.span()
        {
            spans.push(span);
        }
        collect_value_spans(table, None, spans);
    }
    for (_, child) in table.iter() {
        collect_item_spans(child, spans);
    }
}

fn collect_value_spans(table: &Table, name: Option<&str>, spans: &mut Vec<Range<usize>>) {
    for (keys, value) in table.get_values() {
        if name.is_none_or(|name| keys[0].get() == name)
            && let (Some(key), Some(value)) = (keys[0].span(), value.span())
        {
            spans.push(key.start..value.end);
        }
    }
}

impl fmt::Display for ManifestDoc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.bom {
            f.write_str("\u{feff}")?;
        }
        let text = self.normalized_text();
        if self.crlf {
            f.write_str(&text.replace('\n', "\r\n"))
        } else {
            f.write_str(&text)
        }
    }
}

fn section_mut<'a>(
    root: &'a mut Table,
    name: &'static str,
) -> Result<&'a mut dyn TableLike, EditError> {
    root.get_mut(name)
        .and_then(Item::as_table_like_mut)
        .ok_or(EditError::NotATable(name))
}

fn dependency_value(spec: &DependencySpec, previous: Option<&Value>) -> Value {
    let previous_table = previous.and_then(Value::as_inline_table);
    let mut table = previous_table.cloned().unwrap_or_default();
    update_dependency(&mut table, spec);
    if let (1, Some(version)) = (table.len(), spec.version.as_ref())
        && table.contains_key("version")
    {
        return string_value(&version.to_string(), previous);
    }
    if let Some((key, value)) = previous_table.and_then(|table| table.iter().last())
        && table.iter().last().is_some_and(|(last, _)| last != key)
        && let Some(former_last) = table.get_mut(key)
    {
        // Move the whitespace before the closing brace past the appended fields.
        former_last.decor_mut().set_suffix("");
        if let Some(suffix) = value.decor().suffix()
            && let Some((_, last)) = table.iter_mut().last()
        {
            last.decor_mut().set_suffix(suffix.clone());
        }
    }
    with_decor(Value::InlineTable(table), previous)
}

fn update_dependency(table: &mut dyn TableLike, spec: &DependencySpec) {
    let version = spec.version.as_ref().map(ToString::to_string);
    for (key, value) in [
        ("version", version.as_deref()),
        ("git", spec.git.as_deref()),
        ("subdir", spec.subdir.as_deref()),
        ("marketplace", spec.marketplace.as_deref()),
        ("registry", spec.registry.as_deref()),
        ("path", spec.path.as_deref()),
        ("rev", spec.rev.as_deref()),
        ("branch", spec.branch.as_deref()),
        ("tag", spec.tag.as_deref()),
    ] {
        if let Some(value) = value {
            put_string(table, key, value);
        } else {
            table.remove(key);
        }
    }
    put_list(table, "without", spec.without.iter().map(String::as_str));
    put_list(
        table,
        "agents",
        spec.agents.iter().map(|agent| agent.as_str()),
    );
}

fn put_string(table: &mut dyn TableLike, key: &str, text: &str) {
    let value = string_value(text, table.get(key).and_then(Item::as_value));
    if let Some(entry) = table.get_mut(key) {
        *entry = Item::Value(value);
    } else {
        table.insert(key, Item::Value(value));
    }
}

fn put_list<'a>(
    table: &mut dyn TableLike,
    key: &str,
    entries: impl ExactSizeIterator<Item = &'a str>,
) {
    if entries.len() == 0 {
        table.remove(key);
    } else if let Some(array) = table.get_mut(key).and_then(Item::as_array_mut) {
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
        let old = table.get(key).and_then(Item::as_value);
        let array: Array = entries.map(Value::from).collect();
        let value = with_decor(Value::Array(array), old);
        if let Some(entry) = table.get_mut(key) {
            *entry = Item::Value(value);
        } else {
            table.insert(key, Item::Value(value));
        }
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
