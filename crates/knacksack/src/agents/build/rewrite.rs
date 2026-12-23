//! Rewrite only runnable, declared commands in the generated plugin tree.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use knacksack_index::{
    executable::{self, EntryFiles, ExecPart, JsonObject, PartKind},
    powers::PowerTable,
};

use super::*;
use crate::agents::{PartId, codex, types::codex_hook_event_supported};
use crate::sandbox::command::{AGENT_TOKENS, has_user_config, simple_argv};

pub(crate) struct SandboxRewrite<'a> {
    pub launcher: &'a Path,
    pub tables: &'a BTreeMap<PartId, PowerTable>,
    pub agent: Agent,
    pub codex_root: Option<&'a Path>,
}

const HEADER_HELPERS: [&str; 2] = ["headersHelper", "http_headers_helper"];

/// Identify the executable field emitted by this rewriter in an already parsed loader.
pub(crate) fn uses_launcher(command: &str, launcher: &Path) -> bool {
    launcher.to_str().is_some_and(|launcher| {
        command == launcher
            || command.starts_with(&shell_prefix(
                launcher,
                &["exec".into(), "--powers".into()],
                false,
            ))
    })
}

fn needs_encoded_user_config(part: &ExecPart) -> bool {
    part.definitions.iter().any(|(_, definition)| {
        let handler = if part.kind == PartKind::Hook {
            &definition["hook"]
        } else {
            definition
        };
        if part.kind == PartKind::Mcp
            && HEADER_HELPERS
                .iter()
                .any(|key| handler[key].as_str().is_some_and(has_user_config))
        {
            return true;
        }
        let shell_command = matches!(part.kind, PartKind::Monitor | PartKind::Setting)
            || (part.kind == PartKind::Hook && handler.get("args").is_none());
        shell_command
            && handler["command"].as_str().is_some_and(|command| {
                has_user_config(command)
                    && (handler["shell"].as_str() == Some("powershell")
                        || simple_argv(command, true).is_none())
            })
    })
}

pub(crate) fn unwrapped_reason(agent: Agent, part: &ExecPart) -> Option<UnwrappedReason> {
    (agent == Agent::Claude && needs_encoded_user_config(part))
        .then_some(UnwrappedReason::UserConfigInEncodedCommand)
}

pub(crate) fn eligible_part(agent: Agent, part: &ExecPart) -> bool {
    crate::sandbox::held(part.kind)
        && PartId::from(part).runs_on(agent)
        && part
            .definitions
            .iter()
            .any(|(_, definition)| match part.kind {
                PartKind::Hook => {
                    let hook = &definition["hook"];
                    hook["type"].as_str().is_none_or(|kind| kind == "command")
                        && hook["command"].as_str().is_some_and(|command| {
                            !command.is_empty()
                                && (agent == Agent::Claude
                                    || (definition["event"]
                                        .as_str()
                                        .is_some_and(codex_hook_event_supported)
                                        && codex::hook_command_supported(command)))
                        })
                }
                PartKind::Mcp => definition.as_object().is_some_and(|server| {
                    (stdio(server) && definition["command"].is_string())
                        || HEADER_HELPERS.iter().any(|key| definition[key].is_string())
                }),
                PartKind::Lsp | PartKind::Monitor | PartKind::Setting => {
                    definition["command"].is_string()
                }
                PartKind::Module => false,
            })
}

impl CommandRewrite for SandboxRewrite<'_> {
    fn rewrite(&self, dir: &Path, _: &Parts) -> Result<RewriteResult, BuildError> {
        if self.tables.is_empty() {
            return Ok(RewriteResult::default());
        }
        let entries = entries_from_dir(dir).map_err(|error| BuildError::io(dir, error))?;
        let (edits, result) = self.edits(dir, &entries)?;
        for (path, bytes) in edits {
            let path = dir.join(path);
            fs::write(&path, bytes).map_err(|error| BuildError::io(&path, error))?;
        }
        Ok(result)
    }

    fn rewrite_entries(&self, dir: &Path, entries: &mut [Entry]) -> Result<(), BuildError> {
        if !self.tables.is_empty() {
            let (mut edits, _) = self.edits(dir, entries)?;
            for entry in entries {
                if let Some(bytes) = edits.remove(&entry.path) {
                    entry.bytes = bytes;
                }
            }
        }
        Ok(())
    }
}

impl SandboxRewrite<'_> {
    fn edits(
        &self,
        dir: &Path,
        entries: &[Entry],
    ) -> Result<(BTreeMap<String, Vec<u8>>, RewriteResult), BuildError> {
        let discovered = executable::executable_parts(entries, &EntryFiles::new(entries))
            .map_err(|error| BuildError::invalid(dir, error.to_string()))?;
        let mut loaders: BTreeMap<_, Vec<_>> = BTreeMap::new();
        let mut result = RewriteResult::default();
        for part in discovered
            .parts
            .iter()
            .filter(|part| eligible_part(self.agent, part))
        {
            let id = PartId::from(part);
            if let Some(table) = self.tables.get(&id) {
                if let Some(reason) = unwrapped_reason(self.agent, part) {
                    result.unwrapped.push(UnwrappedPart { part: id, reason });
                    continue;
                }
                for (path, definition) in &part.definitions {
                    loaders
                        .entry(path.as_str())
                        .or_default()
                        .push((part, definition, table));
                }
            }
        }
        let mut edits = BTreeMap::new();
        for entry in entries
            .iter()
            .filter(|entry| loaders.contains_key(entry.path.as_str()))
        {
            let path = dir.join(&entry.path);
            let invalid = |cause| BuildError::invalid(&path, cause);
            let markdown =
                executable::markdown_hook_path(&loaders[entry.path.as_str()][0].0.id).is_some();
            let mut frontmatter = None;
            let mut document = if markdown {
                let (range, document) = executable::markdown_frontmatter(&entry.bytes)
                    .map_err(invalid)?
                    .expect("discovered frontmatter");
                frontmatter = Some(range);
                document
            } else {
                executable::read_loader_json(&entry.bytes)
                    .map_err(|error| invalid(error.to_string()))?
            };
            let mut changed = false;
            for (part, definition, table) in &loaders[entry.path.as_str()] {
                let handlers = handlers(&mut document, &entry.path, part, definition);
                if handlers.is_empty() {
                    return Err(invalid(format!(
                        "cannot locate executable part {}",
                        part.id
                    )));
                }
                for handler in handlers {
                    for field in ["command", HEADER_HELPERS[0], HEADER_HELPERS[1]] {
                        let selected = if field == "command" {
                            part.kind != PartKind::Mcp || stdio(handler)
                        } else {
                            part.kind == PartKind::Mcp
                        };
                        if selected && handler.get(field).is_some_and(Value::is_string) {
                            self.wrap(handler, part, definition, field, table)
                                .map_err(invalid)?;
                            changed = true;
                        }
                    }
                }
            }
            if changed {
                let bytes = if let Some(range) = frontmatter {
                    markdown_bytes(&entry.bytes, range, &document)
                } else {
                    super::json_bytes(&path, &document)?
                };
                edits.insert(entry.path.clone(), bytes);
            }
        }
        Ok((edits, result))
    }

    fn wrap(
        &self,
        handler: &mut JsonObject,
        part: &ExecPart,
        definition: &Value,
        field: &str,
        table: &PowerTable,
    ) -> Result<(), String> {
        let command = handler[field].as_str().expect("command checked");
        let launcher = path_text(self.launcher)?;
        let encoded = URL_SAFE_NO_PAD.encode(serde_json::to_vec(table).expect("powers serialize"));
        let blocking = part.kind == PartKind::Hook
            && blocking(
                self.agent,
                definition["event"].as_str().expect("hook event"),
            );
        let mut argv = vec![
            "exec".into(),
            "--powers".into(),
            encoded,
            "--part".into(),
            part.id.clone(),
        ];
        if blocking {
            argv.push("--blocking".into());
        }
        if let Some(root) = self.codex_root {
            argv.extend(["--plugin-dir".into(), path_text(root)?.into()]);
        } else if matches!(part.kind, PartKind::Mcp | PartKind::Lsp) {
            argv.extend(["--plugin-dir".into(), "${CLAUDE_PLUGIN_ROOT}".into()]);
        }
        let original_args = handler.get("args");
        if part.kind == PartKind::Hook
            && self.agent == Agent::Claude
            && original_args.is_none()
            && handler.get("shell").and_then(Value::as_str) == Some("powershell")
        {
            // Match Claude Code's PowerShell placeholder handling. PowerShell
            // decodes UTF-16LE and expands the environment inside its own shell.
            let mut script = command.to_owned();
            for name in [
                "CLAUDE_PLUGIN_ROOT",
                "CLAUDE_PLUGIN_DATA",
                "CLAUDE_PROJECT_DIR",
            ] {
                script = script.replace(&format!("${{{name}}}"), &format!("${{env:{name}}}"));
            }
            let bytes: Vec<_> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
            argv.extend([
                "--".into(),
                "pwsh".into(),
                "-NoProfile".into(),
                "-NonInteractive".into(),
                "-EncodedCommand".into(),
                STANDARD.encode(bytes),
            ]);
            handler.insert("command".into(), json!(launcher));
            handler.insert("args".into(), json!(argv));
            return Ok(());
        }
        if field == "command"
            && (matches!(part.kind, PartKind::Mcp | PartKind::Lsp)
                || (part.kind == PartKind::Hook && original_args.is_some()))
        {
            let expand = |word: &str| -> Result<String, String> {
                let Some(root) = self.codex_root else {
                    return Ok(word.to_owned());
                };
                let root = path_text(root)?;
                Ok(word
                    .replace("${PLUGIN_ROOT}", root)
                    .replace("${CLAUDE_PLUGIN_ROOT}", root))
            };
            let prefix_len = argv.len();
            argv.extend(["--".into(), expand(command)?]);
            if let Some(args) = original_args {
                for argument in args.as_array().ok_or("command args must be an array")? {
                    argv.push(expand(
                        argument.as_str().ok_or("command args must be strings")?,
                    )?);
                }
            }
            if part.kind == PartKind::Hook && self.agent == Agent::Codex {
                // Codex's command handler has a shell command and no args field.
                let mut line = shell_prefix(launcher, &argv[..prefix_len], false);
                line.push_str(" --");
                for word in &argv[prefix_len + 1..] {
                    line.push(' ');
                    line.push_str(&quote(word));
                }
                handler.remove("args");
                handler.insert("command".into(), json!(line));
            } else {
                handler.insert("command".into(), json!(launcher));
                handler.insert("args".into(), json!(argv));
            }
            return Ok(());
        }

        let command = match self.codex_root {
            Some(root) => {
                // Codex substitutes into shell text. Refuse paths whose spelling could
                // introduce shell syntax when the agent's token is replaced.
                let root_text = path_text(root)?;
                if ["${PLUGIN_ROOT}", "${CLAUDE_PLUGIN_ROOT}"]
                    .iter()
                    .any(|token| command.contains(token))
                    && root_text.contains([
                        '\'', '"', '$', '`', '\\', '\n', '\r', ';', '&', '|', '<', '>', '(', ')',
                        '*', '?', '[', ']', '#', '~', '{', '}',
                    ])
                {
                    return Err("Codex plugin cache path contains shell syntax".into());
                }
                if part.kind == PartKind::Hook {
                    codex::expand_command(command, root).map_err(|error| error.to_string())?
                } else {
                    command
                        .replace("${PLUGIN_ROOT}", root_text)
                        .replace("${CLAUDE_PLUGIN_ROOT}", root_text)
                }
            }
            None => command.to_owned(),
        };
        let mut line = shell_prefix(
            launcher,
            &argv,
            self.codex_root.is_none() && part.kind == PartKind::Mcp,
        );
        if let Some(words) = (field == "command")
            .then(|| simple_argv(&command, self.agent == Agent::Claude))
            .flatten()
        {
            line.push_str(" --");
            for word in words {
                line.push(' ');
                line.push_str(&quote_word(&word));
            }
        } else {
            if self.agent == Agent::Claude
                && AGENT_TOKENS
                    .iter()
                    .any(|name| command.contains(&format!("${{{name}}}")))
            {
                // Shell text is encoded, so apply these textual substitutions
                // inside the launcher before the sandboxed shell parses it.
                line.push_str(" --expand-agent-tokens");
            }
            line.push_str(" --command-b64 ");
            line.push_str(&URL_SAFE_NO_PAD.encode(command));
        }
        handler.insert(field.into(), json!(line));
        Ok(())
    }
}

fn shell_prefix(launcher: &str, argv: &[String], claude_root: bool) -> String {
    let mut line = quote(launcher);
    let mut quote_next = false;
    for argument in argv {
        line.push(' ');
        if quote_next {
            if claude_root && argument == "${CLAUDE_PLUGIN_ROOT}" {
                line.push_str(r#""${CLAUDE_PLUGIN_ROOT}""#);
            } else {
                line.push_str(&quote(argument));
            }
            quote_next = false;
        } else {
            line.push_str(argument);
            quote_next = matches!(argument.as_str(), "--part" | "--plugin-dir");
        }
    }
    line
}

fn path_text(path: &Path) -> Result<&str, String> {
    path.to_str()
        .ok_or_else(|| format!("path {} is not UTF-8", path.display()))
}

fn stdio(server: &JsonObject) -> bool {
    server.get("url").is_none_or(Value::is_null)
        && server
            .get("type")
            .and_then(Value::as_str)
            .is_none_or(|kind| kind == "stdio")
}

fn handlers<'a>(
    document: &'a mut Value,
    path: &str,
    part: &ExecPart,
    definition: &Value,
) -> Vec<&'a mut JsonObject> {
    match part.kind {
        PartKind::Mcp | PartKind::Lsp => {
            let key = if part.kind == PartKind::Mcp {
                "mcpServers"
            } else {
                "lspServers"
            };
            let servers = if document.get(key).is_some() {
                &mut document[key]
            } else {
                document
            };
            match servers {
                Value::Array(lists) => lists
                    .iter_mut()
                    .filter_map(|map| map.get_mut(&part.id))
                    .filter_map(Value::as_object_mut)
                    .collect(),
                map => map
                    .get_mut(&part.id)
                    .and_then(Value::as_object_mut)
                    .into_iter()
                    .collect(),
            }
        }
        PartKind::Monitor => {
            if document.is_array() {
                return monitor_handlers(document, definition).collect();
            }
            document
                .as_object_mut()
                .into_iter()
                .flatten()
                .filter_map(|(key, value)| match key.as_str() {
                    "monitors" => Some(value),
                    "experimental" => value.get_mut("monitors"),
                    _ => None,
                })
                .flat_map(|list| monitor_handlers(list, definition))
                .collect()
        }
        PartKind::Setting => document
            .get_mut(&part.id)
            .and_then(Value::as_object_mut)
            .into_iter()
            .collect(),
        PartKind::Module => Vec::new(),
        PartKind::Hook => hook_handler(document, path, part, definition)
            .into_iter()
            .collect(),
    }
}

fn monitor_handlers<'a>(
    list: &'a mut Value,
    definition: &Value,
) -> impl Iterator<Item = &'a mut JsonObject> {
    list.as_array_mut()
        .into_iter()
        .flatten()
        .filter(|monitor| **monitor == *definition)
        .filter_map(Value::as_object_mut)
}

fn hook_handler<'a>(
    document: &'a mut Value,
    path: &str,
    part: &ExecPart,
    definition: &Value,
) -> Option<&'a mut JsonObject> {
    let mut indices = part.id.rsplit(':');
    let hook: usize = indices.next()?.parse().ok()?;
    let group: usize = indices.next()?.parse().ok()?;
    let key = document
        .as_object()?
        .keys()
        .find(|key| key.eq_ignore_ascii_case("hooks"))?
        .clone();
    let mut events = document.get_mut(&key)?;
    if parts::MANIFESTS.contains(&fold_package_path(path).as_str()) && events.get("hooks").is_some()
    {
        events = events.get_mut("hooks")?;
    }
    events
        .get_mut(definition["event"].as_str()?)?
        .get_mut(group)?
        .get_mut("hooks")?
        .get_mut(hook)?
        .as_object_mut()
}

fn markdown_bytes(original: &[u8], range: std::ops::Range<usize>, document: &Value) -> Vec<u8> {
    let mut bytes = original[..range.start].to_vec();
    for (key, value) in document.as_object().expect("frontmatter includes hooks") {
        let key = if !key.is_empty()
            && key
                .bytes()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'_' | b'-'))
        {
            key.clone()
        } else {
            yaml_escapes(&serde_json::to_string(key).expect("key serializes"))
        };
        let value = yaml_escapes(&value.to_string());
        bytes.extend_from_slice(format!("{key}: {value}\n").as_bytes());
    }
    bytes.extend_from_slice(&original[range.end..]);
    bytes
}

fn yaml_escapes(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        if matches!(ch, '\u{7f}'..='\u{9f}' | '\u{2028}' | '\u{2029}') {
            write!(escaped, "\\u{:04x}", ch as u32).expect("writing to a String");
        } else {
            escaped.push(ch);
        }
    }
    escaped
}

fn escape_single(text: &str) -> String {
    text.replace('\'', "'\\''").replace("${", "$''{")
}

fn quote(text: &str) -> String {
    format!("'{}'", escape_single(text))
}

fn quote_word(word: &str) -> String {
    if !word.contains('\0') {
        return quote(word);
    }
    let mut rendered = String::new();
    let mut single = false;
    for (index, piece) in word
        .split('\0')
        .enumerate()
        .filter(|(_, piece)| !piece.is_empty())
    {
        let literal = index % 2 == 0;
        let single_piece = literal || piece.starts_with('s');
        if single_piece != single {
            rendered.push('\'');
            single = single_piece;
        }
        if literal {
            rendered.push_str(&escape_single(piece));
            continue;
        }
        let (context, name) = piece.split_at(1);
        if context == "d" {
            rendered.push('"');
        }
        write!(rendered, "${{{name}}}").expect("writing to a String");
        if context == "d" {
            rendered.push('"');
        }
    }
    if single {
        rendered.push('\'');
    }
    rendered
}

fn blocking(agent: Agent, event: &str) -> bool {
    // See https://code.claude.com/docs/en/hooks#exit-code-2-behavior-per-event
    // and the event handlers in codex-rs/hooks/src/events in Codex 0.170.0.
    // Exit 2 asks the agent to keep working on stop, idle, and task-completed
    // events. Use the ordinary launch-error status there to avoid retry loops.
    match agent {
        Agent::Claude => matches!(
            executable::snake_case(event).as_str(),
            "pre_tool_use"
                | "user_prompt_submit"
                | "user_prompt_expansion"
                | "pre_skill_shell_command"
                | "task_created"
                | "config_change"
                | "post_tool_batch"
                | "pre_compact"
                | "pre_model_switch"
                | "elicitation"
                | "elicitation_result"
                | "worktree_create"
                | "worktree_remove"
        ),
        Agent::Codex => matches!(
            event,
            "PreToolUse" | "PermissionRequest" | "PostToolUse" | "UserPromptSubmit"
        ),
    }
}
