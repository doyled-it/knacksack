//! Rewrite only runnable, declared commands in the generated plugin tree.

use std::collections::BTreeMap;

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
use crate::sandbox::command::simple_argv;

pub(crate) struct SandboxRewrite<'a> {
    pub launcher: &'a Path,
    pub tables: &'a BTreeMap<PartId, PowerTable>,
    pub agent: Agent,
    pub codex_root: Option<&'a Path>,
}

pub(crate) fn eligible_part(agent: Agent, part: &ExecPart) -> bool {
    PartId::from(part).runs_on(agent)
        && part.definitions.iter().any(|(_, definition)| {
            match part.kind {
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
                // HTTP hooks, prompt hooks and non-stdio servers run in the agent.
                PartKind::Mcp => {
                    definition["url"].is_null()
                        && definition["type"]
                            .as_str()
                            .is_none_or(|kind| kind == "stdio")
                        && definition["command"].is_string()
                }
                _ => false,
            }
        })
}

impl CommandRewrite for SandboxRewrite<'_> {
    fn rewrite(&self, dir: &Path, _: &Parts) -> Result<(), BuildError> {
        if self.tables.is_empty() {
            return Ok(());
        }
        let entries = entries_from_dir(dir).map_err(|error| BuildError::io(dir, error))?;
        for (path, bytes) in self.edits(dir, &entries)? {
            let path = dir.join(path);
            fs::write(&path, bytes).map_err(|error| BuildError::io(&path, error))?;
        }
        Ok(())
    }

    fn rewrite_entries(&self, dir: &Path, entries: &mut [Entry]) -> Result<(), BuildError> {
        if !self.tables.is_empty() {
            let mut edits = self.edits(dir, entries)?;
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
    ) -> Result<BTreeMap<String, Vec<u8>>, BuildError> {
        let discovered = executable::executable_parts(entries, &EntryFiles::new(entries))
            .map_err(|error| BuildError::invalid(dir, error.to_string()))?;
        let mut loaders: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for part in discovered
            .parts
            .iter()
            .filter(|part| eligible_part(self.agent, part))
        {
            if let Some(table) = self.tables.get(&PartId::from(part)) {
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
                serde_json::from_slice(&entry.bytes).map_err(|error| invalid(error.to_string()))?
            };
            let mut changed = false;
            for (part, definition, table) in &loaders[entry.path.as_str()] {
                let Some(handler) = handler(&mut document, &entry.path, part, definition) else {
                    return Err(invalid(format!(
                        "cannot locate executable part {}",
                        part.id
                    )));
                };
                if handler.get("command").is_some_and(Value::is_string)
                    && (part.kind == PartKind::Hook || stdio(handler))
                {
                    self.wrap(handler, part, definition, table)
                        .map_err(invalid)?;
                    changed = true;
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
        Ok(edits)
    }

    fn wrap(
        &self,
        handler: &mut JsonObject,
        part: &ExecPart,
        definition: &Value,
        table: &PowerTable,
    ) -> Result<(), String> {
        let command = handler["command"].as_str().expect("command checked");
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
        } else if part.kind == PartKind::Mcp {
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
        if part.kind == PartKind::Mcp || original_args.is_some() {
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
                let mut line = shell_prefix(launcher, &argv[..prefix_len]);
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
                if command.contains("${")
                    && root_text.contains([
                        '\'', '"', '$', '`', '\\', '\n', '\r', ';', '&', '|', '<', '>', '(', ')',
                        '*', '?', '[', ']', '#', '~', '{', '}',
                    ])
                {
                    return Err("Codex plugin cache path contains shell syntax".into());
                }
                codex::expand_command(command, root).map_err(|error| error.to_string())?
            }
            None => command.to_owned(),
        };
        let placeholder = |name: &str| {
            (self.agent == Agent::Claude
                && matches!(
                    name,
                    "CLAUDE_PLUGIN_ROOT"
                        | "CLAUDE_PLUGIN_DATA"
                        | "CLAUDE_PROJECT_DIR"
                        | "PLUGIN_ROOT"
                ))
            .then(|| format!("\0{name}\0"))
        };
        let mut line = shell_prefix(launcher, &argv);
        if let Some(words) = simple_argv(&command, &placeholder) {
            line.push_str(" --");
            for word in words {
                line.push(' ');
                line.push_str(&quote_word(&word));
            }
        } else {
            line.push_str(" --command-b64 ");
            line.push_str(&URL_SAFE_NO_PAD.encode(command));
        }
        handler.insert("command".into(), json!(line));
        Ok(())
    }
}

fn shell_prefix(launcher: &str, argv: &[String]) -> String {
    let mut line = quote(launcher);
    let mut quote_next = false;
    for argument in argv {
        line.push(' ');
        if quote_next {
            line.push_str(&quote(argument));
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

fn handler<'a>(
    document: &'a mut Value,
    path: &str,
    part: &ExecPart,
    definition: &Value,
) -> Option<&'a mut JsonObject> {
    if part.kind == PartKind::Mcp {
        let servers = if document.get("mcpServers").is_some() {
            &mut document["mcpServers"]
        } else {
            document
        };
        return servers.get_mut(&part.id)?.as_object_mut();
    }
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
            serde_json::to_string(key).expect("key serializes")
        };
        let value = value
            .to_string()
            .replace('\u{85}', "\\u0085")
            .replace('\u{2028}', "\\u2028")
            .replace('\u{2029}', "\\u2029");
        bytes.extend_from_slice(format!("{key}: {value}\n").as_bytes());
    }
    bytes.extend_from_slice(&original[range.end..]);
    bytes
}

fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''").replace("${", "$''{"))
}

fn quote_word(word: &str) -> String {
    if !word.contains('\0') {
        return quote(word);
    }
    let mut rendered = String::new();
    for (index, piece) in word
        .split('\0')
        .enumerate()
        .filter(|(_, piece)| !piece.is_empty())
    {
        if index % 2 == 0 {
            rendered.push_str(&quote(piece));
        } else {
            rendered.push_str(&format!("\"${{{piece}}}\""));
        }
    }
    rendered
}

fn blocking(agent: Agent, event: &str) -> bool {
    // See https://code.claude.com/docs/en/hooks#exit-code-2-behavior-per-event
    // and the event handlers in codex-rs/hooks/src/events in Codex 0.170.0.
    // PostToolUse replaces the tool result and Stop/SubagentStop continue the turn.
    match agent {
        Agent::Claude => matches!(
            executable::snake_case(event).as_str(),
            "pre_tool_use"
                | "user_prompt_submit"
                | "user_prompt_expansion"
                | "pre_skill_shell_command"
                | "stop"
                | "subagent_stop"
                | "teammate_idle"
                | "task_created"
                | "task_completed"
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
            "PreToolUse"
                | "PermissionRequest"
                | "PostToolUse"
                | "UserPromptSubmit"
                | "Stop"
                | "SubagentStop"
        ),
    }
}
