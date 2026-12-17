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

impl Launch<'_> {
    pub(super) fn starting_word(&self) -> Option<(&str, usize)> {
        match self {
            Self::Argv { program, .. } => Some((program, 1)),
            Self::Shell { command, .. } => starting_word(command),
            _ => None,
        }
    }

    pub(super) fn arguments(&self) -> impl Iterator<Item = &str> {
        let (first, args) = match self {
            Self::Argv { program, args } => (Some(*program), args.as_slice()),
            Self::Shell { command, .. } => (Some(*command), &[][..]),
            _ => (None, &[][..]),
        };
        first.into_iter().chain(args.iter().copied())
    }
}

pub(super) const ROOT_ENV: &[&str] = &["CLAUDE_PLUGIN_ROOT", "PLUGIN_ROOT", "CLAUDE_PLUGIN_DATA"];

pub(super) fn interpreter(word: &str) -> bool {
    let word = word.rsplit('/').next().unwrap_or(word);
    matches!(
        word,
        "sh" | "bash"
            | "dash"
            | "zsh"
            | "ksh"
            | "node"
            | "nodejs"
            | "bun"
            | "deno"
            | "ruby"
            | "perl"
            | "php"
            | "lua"
            | "pwsh"
            | "powershell"
    ) || word.strip_prefix("python").is_some_and(|suffix| {
        suffix
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'.')
    })
}

fn starting_word(mut command: &str) -> Option<(&str, usize)> {
    let mut line = 1;
    loop {
        let trimmed = command.trim_start();
        line += command[..command.len() - trimmed.len()]
            .bytes()
            .filter(|byte| *byte == b'\n')
            .count();
        if let Some(comment) = trimmed.strip_prefix('#') {
            command = comment.split_once('\n')?.1;
            line += 1;
            continue;
        }
        let word = if let Some(quote @ ('"' | '\'')) = trimmed.chars().next() {
            let (word, rest) = trimmed[1..].split_once(quote)?;
            if rest.starts_with(|ch: char| !word_boundary(ch)) || word.contains('\\') {
                return None;
            }
            word
        } else {
            trimmed.split(word_boundary).next()?
        };
        if word.is_empty() {
            return None;
        }
        if let Some((name, _)) = word.split_once('=')
            && name.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_')
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        {
            command = &trimmed[word.len()..];
            continue;
        }
        return Some((word, line));
    }
}

fn word_boundary(ch: char) -> bool {
    ch.is_ascii_whitespace() || matches!(ch, ';' | '|' | '&' | '(' | ')' | '<' | '>')
}

pub(super) fn repeats_word(command: &str, word: &str) -> bool {
    let boundary = |ch| word_boundary(ch) || matches!(ch, '\'' | '"');
    command
        .match_indices(word)
        .filter(|(start, _)| {
            let before = &command[..*start];
            let after = &command[*start + word.len()..];
            (before.is_empty() || before.ends_with(boundary))
                && (after.is_empty() || after.starts_with(boundary))
        })
        .nth(1)
        .is_some()
}

pub(super) fn root_mentions(text: &str, name: &str) -> (bool, bool) {
    let mut expansion = false;
    let mut other = false;
    for (offset, _) in text.match_indices(name) {
        let before = &text[..offset];
        let after = &text[offset + name.len()..];
        let identifier = |ch: char| ch == '_' || ch.is_ascii_alphanumeric();
        if before.ends_with(identifier) || after.starts_with(identifier) {
            continue;
        }
        let braced = before
            .strip_suffix('{')
            .is_some_and(|prefix| prefix.ends_with('$'));
        if before.ends_with('$') || (braced && after.starts_with('}')) {
            expansion = true;
        } else {
            other = true;
        }
    }
    (expansion, other)
}

pub(super) fn launches(part: &ExecPart) -> impl Iterator<Item = (&str, Launch<'_>, &Value)> {
    part.definitions
        .iter()
        .map(|(file, definition)| (file.as_str(), launch(part.kind, definition), definition))
}

fn launch(kind: PartKind, definition: &Value) -> Launch<'_> {
    let launch = match kind {
        PartKind::Hook => definition.get("hook").and_then(shell),
        PartKind::Setting | PartKind::Monitor => shell(definition),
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
pub const PRELOAD_ENV: &[&str] = &[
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
    "DYLD_FALLBACK_LIBRARY_PATH",
    "PATH",
    "HOME",
    "GIT_CONFIG_GLOBAL",
    "GIT_CONFIG_COUNT",
    "GIT_SSH",
    "GIT_PROXY_COMMAND",
    "GIT_SSH_COMMAND",
    "GIT_EXTERNAL_DIFF",
    "GIT_ASKPASS",
    "GIT_PAGER",
    "PAGER",
    "EDITOR",
    "VISUAL",
    "BUN_OPTIONS",
    "DENO_DIR",
    "XDG_CONFIG_HOME",
];

pub(super) fn launch_env(definition: &Value) -> impl Iterator<Item = (&str, Option<&str>)> {
    [
        definition.get("env"),
        definition.get("hook").and_then(|hook| hook.get("env")),
    ]
    .into_iter()
    .flatten()
    .filter_map(Value::as_object)
    .flat_map(|env| {
        env.iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
    })
}

pub(super) fn preload_variable(name: &str) -> bool {
    PRELOAD_ENV.contains(&name)
        || ["DYLD_", "GIT_", "XDG_"]
            .iter()
            .any(|prefix| name.starts_with(prefix))
        || name.ends_with("_OPTIONS")
        || name.ends_with("PATH")
}

pub(super) fn fixed_system_env(name: &str, value: &str) -> bool {
    match name {
        "PATH" => value
            .split(':')
            .all(|dir| matches!(dir, "/usr/bin" | "/bin" | "/usr/sbin" | "/sbin")),
        "GIT_CONFIG_COUNT" => value == "0",
        "GIT_CONFIG_GLOBAL" | "GIT_CONFIG_SYSTEM" | "BASH_ENV" | "ENV" | "PYTHONSTARTUP" => {
            matches!(value, "" | "/dev/null")
        }
        "LD_PRELOAD" | "LD_AUDIT" | "DYLD_INSERT_LIBRARIES" | "NODE_OPTIONS" => value.is_empty(),
        _ => false,
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum BinPath {
    #[default]
    Absent,
    Possible,
    First,
}

impl BinPath {
    pub(super) fn from_value(value: &str) -> Self {
        for (index, dir) in value.split(':').enumerate() {
            if package_root_path(dir).is_some_and(|dir| matches!(dir, "bin" | "bin/")) {
                return if index == 0 {
                    Self::First
                } else {
                    Self::Possible
                };
            }
            if matches!(dir, "bin" | "bin/" | "./bin" | "./bin/") {
                return Self::Possible;
            }
        }
        Self::Absent
    }

    pub(super) fn either(self, other: Self) -> Self {
        if self == other { self } else { Self::Possible }
    }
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
