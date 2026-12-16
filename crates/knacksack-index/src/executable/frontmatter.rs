use std::str::Chars;

use serde_json::Value;
use yaml_rust2::{
    Yaml,
    parser::{Event, Parser},
    scanner::{Marker, TScalarStyle},
};

use super::{
    ExecutableError, JsonObject, MAX_LOADER_BYTES, PartSource,
    discover::{Definition, ManifestFiles, as_object, hook_events},
};
use crate::checksum::{Entry, EntryKind, fold_package_path};

const MAX_DEPTH: usize = 16;

pub(super) fn is_markdown(path: &str) -> bool {
    path.rsplit('/').next().is_some_and(|basename| {
        basename.rsplit_once('.').is_some_and(|(_, extension)| {
            extension.eq_ignore_ascii_case("md") || extension.eq_ignore_ascii_case("mdx")
        })
    })
}

pub(super) fn contains_ascii_case(bytes: &[u8], needle: &[u8]) -> bool {
    bytes
        .windows(needle.len())
        .any(|word| word.eq_ignore_ascii_case(needle))
}

pub(super) fn mentions_hooks(block: &[u8]) -> bool {
    block.contains(&b'\\') || contains_ascii_case(block, b"hooks")
}

pub(super) fn block(bytes: &[u8]) -> Option<&[u8]> {
    let mut rest = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    if !rest.starts_with(b"---") {
        return None;
    }
    take_markdown_line(&mut rest)?;
    let body = rest;
    loop {
        let offset = body.len() - rest.len();
        let Some(line) = take_markdown_line(&mut rest) else {
            return Some(body);
        };
        if std::str::from_utf8(line).is_ok_and(|text| text.trim().starts_with("---")) {
            return Some(&body[..offset]);
        }
    }
}

fn take_markdown_line<'a>(rest: &mut &'a [u8]) -> Option<&'a [u8]> {
    let bytes = *rest;
    if bytes.is_empty() {
        return None;
    }
    for (index, _) in bytes.iter().enumerate() {
        let line_break = match &bytes[index..] {
            [b'\r', b'\n', ..] | [0xc2, 0x85, ..] => 2,
            [b'\r' | b'\n' | 0x0b | 0x0c, ..] => 1,
            [0xe2, 0x80, 0xa8 | 0xa9, ..] => 3,
            _ => continue,
        };
        *rest = &bytes[index + line_break..];
        return Some(&bytes[..index]);
    }
    *rest = &[];
    Some(bytes)
}

pub(super) fn hooks<'a>(
    entries: impl IntoIterator<Item = &'a Entry>,
) -> Result<Vec<Definition>, ExecutableError> {
    let mut definitions = Vec::new();
    for entry in entries {
        let path = &entry.path;
        if entry.kind == EntryKind::Symlink || !is_markdown(path) {
            continue;
        }
        let Some(block) = block(&entry.bytes).filter(|block| mentions_hooks(block)) else {
            continue;
        };
        let document = parse(block).map_err(|reason| ExecutableError::loader(path, reason))?;
        let Some(events) = document.as_object().and_then(|object| {
            object
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case("hooks"))
                .map(|(_, value)| value)
        }) else {
            continue;
        };
        let source = source(path);
        definitions.extend(
            hook_events(path, as_object(path, "hooks", events)?)?
                .into_iter()
                .map(|hook| Definition::hook_with_source(hook, source)),
        );
    }
    Ok(definitions)
}

fn source(path: &str) -> PartSource {
    match fold_package_path(path)
        .split_once('/')
        .map(|(root, _)| root)
    {
        Some("agents") => PartSource::AgentFrontmatterHook,
        Some("commands") => PartSource::CommandFrontmatterHook,
        _ => PartSource::SkillFrontmatterHook,
    }
}

pub(super) fn check_inline_commands(manifests: &ManifestFiles) -> Result<(), ExecutableError> {
    for (path, manifest) in manifests {
        if let Some(commands) = manifest.get("commands").and_then(Value::as_object)
            && commands.values().any(|command| {
                command
                    .get("content")
                    .and_then(Value::as_str)
                    .and_then(|content| block(content.as_bytes()))
                    .is_some_and(mentions_hooks)
            })
        {
            return Err(ExecutableError::loader(
                path,
                "hooks in inline command content are not supported",
            ));
        }
    }
    Ok(())
}

fn parse(bytes: &[u8]) -> Result<Value, String> {
    if bytes.len() > MAX_LOADER_BYTES {
        return Err(format!(
            "frontmatter exceeds the {MAX_LOADER_BYTES} byte limit"
        ));
    }
    let text = std::str::from_utf8(bytes).map_err(|error| error.to_string())?;
    if text.contains('\u{feff}') {
        return Err("byte order mark inside frontmatter is not supported".into());
    }
    if text.contains(['\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}']) {
        return Err("ambiguous line break in frontmatter".into());
    }
    let mut reader = Reader(Parser::new_from_str(text));
    reader.expect(Event::StreamStart)?;
    let (start, _) = reader.next()?;
    if start == Event::StreamEnd {
        return Ok(Value::Null);
    }
    if start != Event::DocumentStart {
        return Err("expected a YAML document".into());
    }
    let (event, mark) = reader.next()?;
    let value = reader.node(event, mark, 0, false)?;
    reader.expect(Event::DocumentEnd)?;
    if reader.next()?.0 != Event::StreamEnd {
        return Err("more than one YAML document in frontmatter".into());
    }
    Ok(value)
}

struct Reader<'a>(Parser<Chars<'a>>);

impl Reader<'_> {
    fn next(&mut self) -> Result<(Event, Marker), String> {
        self.0
            .next_token()
            .map_err(|error| format!("invalid frontmatter YAML: {error}"))
    }

    fn expect(&mut self, expected: Event) -> Result<(), String> {
        let (event, mark) = self.next()?;
        if event == expected {
            Ok(())
        } else {
            Err(at(mark, "unexpected YAML event"))
        }
    }

    fn node(
        &mut self,
        event: Event,
        mark: Marker,
        depth: usize,
        under_hooks: bool,
    ) -> Result<Value, String> {
        match &event {
            Event::Scalar(_, _, anchor, tag)
            | Event::MappingStart(anchor, tag)
            | Event::SequenceStart(anchor, tag) => {
                if *anchor != 0 {
                    return Err(at(mark, "YAML anchors are not supported"));
                }
                if tag.is_some() {
                    return Err(at(mark, "YAML tags are not supported"));
                }
            }
            _ => return Err(at(mark, "expected a YAML value")),
        }
        match event {
            Event::Scalar(text, style, _, _) => scalar(text, style, under_hooks, mark),
            Event::MappingStart(..) | Event::SequenceStart(..) if depth == MAX_DEPTH => {
                Err(at(mark, "frontmatter nesting exceeds 16 levels"))
            }
            Event::MappingStart(..) => self.mapping(depth, under_hooks),
            Event::SequenceStart(..) => {
                let mut values = Vec::new();
                loop {
                    let (item, mark) = self.next()?;
                    if item == Event::SequenceEnd {
                        return Ok(Value::Array(values));
                    }
                    values.push(self.node(item, mark, depth + 1, under_hooks)?);
                }
            }
            _ => unreachable!("only YAML values pass the property checks"),
        }
    }

    fn mapping(&mut self, depth: usize, under_hooks: bool) -> Result<Value, String> {
        let mut entries = JsonObject::new();
        let mut seen_hooks = false;
        loop {
            let (key, mark) = self.next()?;
            if key == Event::MappingEnd {
                return Ok(Value::Object(entries));
            }
            let key = self.node(key, mark, depth + 1, under_hooks)?;
            let key = match key {
                Value::String(text) => text,
                Value::Object(_) | Value::Array(_) => {
                    return Err(at(mark, "YAML mapping keys must be scalars"));
                }
                value => value.to_string(),
            };
            if key == "<<" {
                return Err(at(mark, "YAML merge keys are not supported"));
            }
            let hooks_key = depth == 0 && key.eq_ignore_ascii_case("hooks");
            if entries.contains_key(&key) || (hooks_key && seen_hooks) {
                return Err(at(mark, &format!("duplicate YAML key {key:?}")));
            }
            seen_hooks |= hooks_key;
            let (value, mark) = self.next()?;
            let value = self.node(value, mark, depth + 1, under_hooks || hooks_key)?;
            entries.insert(key, value);
        }
    }
}

fn scalar(
    text: String,
    style: TScalarStyle,
    under_hooks: bool,
    mark: Marker,
) -> Result<Value, String> {
    if style != TScalarStyle::Plain {
        return Ok(Value::String(text));
    }
    match Yaml::from_str(&text) {
        Yaml::Null => Ok(Value::Null),
        Yaml::Boolean(value) => Ok(Value::Bool(value)),
        Yaml::Integer(value) => Ok(Value::from(value)),
        Yaml::Real(_) if under_hooks => Err(at(mark, "floats are not supported under hooks")),
        // Metadata values are discarded, but equivalent scalar keys must
        // compare equal even when their YAML number spellings differ.
        Yaml::Real(_) => {
            let normalized = match text.parse::<f64>() {
                Ok(0.0) => "0".into(),
                Ok(number) => number.to_string(),
                Err(_) => text.trim_start_matches('+').to_ascii_lowercase(),
            };
            Ok(Value::String(normalized))
        }
        Yaml::String(_) if matches!(text.as_str(), "Null" | "NULL") => Ok(Value::Null),
        _ => Ok(Value::String(text)),
    }
}

fn at(mark: Marker, reason: &str) -> String {
    format!(
        "{reason} at frontmatter line {}, column {}",
        mark.line(),
        mark.col() + 1
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_the_original_block_bytes() {
        for closer in ["---x", "----", "  ---", "--- "] {
            let text = format!("\u{feff}---yaml\r\nhooks: {{}}\r\n...\r\n{closer}\r\nbody");
            assert_eq!(
                block(text.as_bytes()),
                Some(b"hooks: {}\r\n...\r\n".as_slice())
            );
        }
        assert_eq!(block(b"---\nhooks: {}"), Some(b"hooks: {}".as_slice()));
        assert_eq!(block(b" ---\nhooks: {}"), None);
    }

    #[test]
    fn rejects_ambiguous_line_breaks_inside_the_block() {
        for separator in ['\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}'] {
            let text = format!("---\nhooks: {{}}{separator}---\nbody");
            let block = block(text.as_bytes()).unwrap();
            assert_eq!(
                parse(block).unwrap_err(),
                "ambiguous line break in frontmatter"
            );
        }
    }

    #[test]
    fn rejects_an_alias_bomb_before_expanding_it() {
        let mut text = String::from("hooks: {}\na0: &a0 [x]\n");
        for level in 1..30 {
            let aliases = (0..8)
                .map(|_| format!("*a{}", level - 1))
                .collect::<Vec<_>>()
                .join(", ");
            text.push_str(&format!("a{level}: &a{level} [{aliases}]\n"));
        }
        assert!(parse(text.as_bytes()).unwrap_err().contains("anchors"));
    }

    #[test]
    fn rejects_an_alias_without_an_anchor() {
        let error = parse(b"hooks: *x\n").unwrap_err();
        assert!(error.starts_with("invalid frontmatter YAML:"), "{error}");
        assert!(error.contains("unknown anchor"), "{error}");
    }

    #[test]
    fn reads_core_schema_scalars_in_hook_definitions() {
        let document = parse(
            b"hooks: {Stop: [{hooks: [{async: yes, timeout: 0755, yes: first, true: second}]}]}\n",
        )
        .unwrap();
        assert_eq!(
            document["hooks"]["Stop"][0]["hooks"][0],
            serde_json::json!({"async": "yes", "timeout": 755, "yes": "first", "true": "second"})
        );
    }

    #[test]
    fn documents_tab_separators_in_flow_mappings() {
        let error = parse(b"hooks: {Stop: [{hooks: [{command:\tc}]}]}\n").unwrap_err();
        assert!(
            error.contains("':' must be followed by a valid YAML whitespace"),
            "{error}"
        );
        assert!(parse(b"hooks: {Stop:\t[]}\n").is_ok());
    }

    #[test]
    fn bounds_nesting_before_reading_children() {
        let block = |levels| {
            format!(
                "hooks: {{}}\nmetadata: {}0{}",
                "[".repeat(levels),
                "]".repeat(levels)
            )
        };
        assert!(parse(block(MAX_DEPTH - 1).as_bytes()).is_ok());
        assert!(
            parse(block(MAX_DEPTH).as_bytes())
                .unwrap_err()
                .contains("nesting")
        );
        assert!(parse(block(4096).as_bytes()).is_err());
    }

    #[test]
    fn classifies_hooks_by_the_folded_root_directory() {
        for (path, expected) in [
            ("skills/check/SKILL.md", PartSource::SkillFrontmatterHook),
            ("commandſ/check.md", PartSource::CommandFrontmatterHook),
            ("Agentſ/check.md", PartSource::AgentFrontmatterHook),
            ("nested/agents/check.md", PartSource::SkillFrontmatterHook),
            ("agents.md", PartSource::SkillFrontmatterHook),
        ] {
            assert_eq!(source(path), expected, "{path}");
        }
    }
}
