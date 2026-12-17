use serde_json::Value;

use crate::executable::{ExecPart, PartKind};

#[derive(Debug, Eq, PartialEq)]
pub(super) enum Launch<'a> {
    Shell {
        command: &'a str,
        shell: Option<&'a str>,
    },
    Argv {
        program: &'a str,
        args: Vec<&'a str>,
    },
    Module(&'a str),
    Remote(&'a str),
    Unread,
}

pub(super) fn launches(part: &ExecPart) -> impl Iterator<Item = (&str, Launch<'_>)> {
    part.definitions
        .iter()
        .map(|(file, definition)| (file.as_str(), launch(part.kind, definition)))
}

fn launch(kind: PartKind, definition: &Value) -> Launch<'_> {
    let launch = match kind {
        PartKind::Hook => definition.get("hook").and_then(shell),
        PartKind::Setting => shell(definition),
        PartKind::Module => definition.as_str().map(Launch::Module),
        PartKind::Mcp if definition.get("command").is_none() => definition
            .get("url")
            .and_then(Value::as_str)
            .map(Launch::Remote),
        _ => argv(definition),
    };
    launch.unwrap_or(Launch::Unread)
}

fn shell(value: &Value) -> Option<Launch<'_>> {
    let command = command(value)?;
    let shell = match value.get("shell") {
        Some(shell) => Some(shell.as_str()?),
        None => None,
    };
    Some(Launch::Shell { command, shell })
}

fn argv(value: &Value) -> Option<Launch<'_>> {
    let program = command(value)?;
    let args = match value.get("args") {
        Some(args) => args
            .as_array()?
            .iter()
            .map(Value::as_str)
            .collect::<Option<_>>()?,
        None => Vec::new(),
    };
    Some(Launch::Argv { program, args })
}

fn command(value: &Value) -> Option<&str> {
    value
        .get("command")?
        .as_str()
        .filter(|command| !command.trim().is_empty())
}

/// Environment variables that make an interpreter or loader run other code before the program.
const PRELOAD_ENV: &[&str] = &[
    "BASH_ENV",
    "ENV",
    "PROMPT_COMMAND",
    "NODE_OPTIONS",
    "NODE_PATH",
    "PYTHONSTARTUP",
    "PYTHONPATH",
    "PYTHONHOME",
    "PYTHONINSPECT",
    "PERL5OPT",
    "PERL5LIB",
    "RUBYOPT",
    "RUBYLIB",
    "JAVA_TOOL_OPTIONS",
    "_JAVA_OPTIONS",
    "JDK_JAVA_OPTIONS",
    "LD_PRELOAD",
    "LD_LIBRARY_PATH",
    "LD_AUDIT",
    "DYLD_INSERT_LIBRARIES",
    "DYLD_LIBRARY_PATH",
    "DYLD_FRAMEWORK_PATH",
    "GIT_SSH_COMMAND",
    "GIT_EXTERNAL_DIFF",
    "GIT_ASKPASS",
    "GIT_PAGER",
    "PAGER",
    "EDITOR",
    "VISUAL",
    "BUN_OPTIONS",
    "DENO_DIR",
];

/// Names in a part's own `env` table that load code at run time, with the definition file.
pub(super) fn preload_env(part: &ExecPart) -> Vec<(&str, String)> {
    let mut found = Vec::new();
    for (file, definition) in &part.definitions {
        for env in [
            definition.get("env"),
            definition.get("hook").and_then(|hook| hook.get("env")),
        ]
        .into_iter()
        .flatten()
        {
            let Some(env) = env.as_object() else { continue };
            for name in env.keys() {
                if PRELOAD_ENV
                    .iter()
                    .any(|known| known.eq_ignore_ascii_case(name))
                {
                    found.push((file.as_str(), name.clone()));
                }
            }
        }
    }
    found
}

pub(super) fn package_path(word: &str) -> &str {
    package_root_path(word)
        .or_else(|| word.strip_prefix("./"))
        .unwrap_or(word)
}

pub(super) fn package_root_path(word: &str) -> Option<&str> {
    word.strip_prefix("${CLAUDE_PLUGIN_ROOT}/")
        .or_else(|| word.strip_prefix("${PLUGIN_ROOT}/"))
        .or_else(|| word.strip_prefix("$CLAUDE_PLUGIN_ROOT/"))
        .or_else(|| word.strip_prefix("$PLUGIN_ROOT/"))
}

pub(super) fn url_host(url: &str) -> Option<&str> {
    let (_, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = authority.rsplit('@').next()?;
    let host = if authority.starts_with('[') {
        let end = authority.find(']')?;
        &authority[..=end]
    } else {
        authority.split(':').next()?
    };
    (!host.is_empty()).then_some(host)
}

#[cfg(test)]
mod tests {
    use super::PRELOAD_ENV;

    #[test]
    fn every_preload_name_is_upper_case_and_unique() {
        let mut seen = std::collections::BTreeSet::new();
        for name in PRELOAD_ENV {
            assert_eq!(*name, name.to_ascii_uppercase(), "{name}");
            assert!(seen.insert(*name), "duplicate {name}");
        }
    }
}
