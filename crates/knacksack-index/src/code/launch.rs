use serde_json::Value;

use crate::executable::{ExecPart, PartKind, PartSource};

use super::{
    shell,
    tables::{OPAQUE_INTERPRETERS, SHELL_INTERPRETERS},
};

#[derive(Debug, Eq, PartialEq)]
pub(super) enum Launch<'a> {
    Shell {
        command: &'a str,
        shell: Option<&'a str>,
        header_helper: bool,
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
    shell::interpreter(word).is_some()
        || OPAQUE_INTERPRETERS.contains(&word)
        || matches!(word, "bun" | "deno")
}

pub(super) fn shell_name(word: &str) -> bool {
    SHELL_INTERPRETERS.contains(&word.rsplit('/').next().unwrap_or(word))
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
    part.definitions.iter().flat_map(|(file, definition)| {
        let launches = if let Some(hook) = definition.get("hook")
            && part.kind == PartKind::Hook
            && hook.get("args").is_some()
        {
            [
                Some(argv(hook).unwrap_or(Launch::Unread)),
                // Codex plugin hooks use the shell command without Claude's argv.
                (part.source == PartSource::PluginHook)
                    .then(|| shell(hook).unwrap_or(Launch::Unread)),
            ]
        } else {
            [Some(launch(part.kind, definition)), None]
        };
        launches
            .into_iter()
            .flatten()
            .map(move |launch| (file.as_str(), launch, definition))
    })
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
    Some(Launch::Shell {
        command,
        shell,
        header_helper: false,
    })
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

macro_rules! preload_rules {
    (
        names: [$($name:literal),+ $(,)?],
        prefixes: [$($prefix:literal => $example:literal),+ $(,)?],
        suffixes: [$($suffix:literal => $ending_example:literal),+ $(,)?],
        contains: $pattern:literal => $pattern_example:literal $(,)?
    ) => {
        /// Exact loader names and representative names from each loader family.
        pub const PRELOAD_ENV: &[&str] = &[
            $($name,)+ $($example,)+ $($ending_example,)+ $pattern_example,
        ];

        fn matches_preload_rule(name: &str) -> bool {
            matches!(name, $($name)|+)
                || [$($prefix),+].iter().any(|prefix| name.starts_with(prefix))
                || [$($suffix),+].iter().any(|suffix| name.ends_with(suffix))
                || name.contains($pattern)
        }
    };
}

preload_rules! {
    names: [
        "BASH_ENV", "ENV", "SHELLOPTS", "BASHOPTS", "PS4", "PROMPT_COMMAND", "ZDOTDIR",
        "PATH", "HOME", "PAGER", "EDITOR", "VISUAL", "DENO_DIR",
    ],
    prefixes: [
        "BASH_FUNC_" => "BASH_FUNC_LS",
        "PYTHON" => "PYTHONUSERBASE",
        "NODE_" => "NODE_REPL_EXTERNAL_MODULE",
        "RUBY" => "RUBYOPT",
        "PERL" => "PERL5OPT",
        "PHP" => "PHPRC",
        "JAVA_" => "JAVA_HOME",
        "_JAVA_" => "_JAVA_HOME",
        "JDK_" => "JDK_HOME",
        "LD_" => "LD_AUDIT",
        "DYLD_" => "DYLD_INSERT_LIBRARIES",
        "GIT_" => "GIT_SSH",
        "XDG_" => "XDG_CONFIG_HOME",
        "SSL" => "SSL_CERT_FILE",
        "OPENSSL_" => "OPENSSL_CONF",
        "MALLOC_" => "MALLOC_CHECK_",
    ],
    suffixes: ["_OPTIONS" => "BUN_OPTIONS", "PATH" => "EXAMPLEPATH"],
    contains: "%%" => "EXPORTED_FUNCTION%%",
}

pub(super) enum EnvironmentEffect {
    None,
    Load,
    Write,
    LoadAndWrite,
    Proxy,
}

pub(super) fn environment_effect(name: &str) -> EnvironmentEffect {
    match name {
        "NODE_ENV" => EnvironmentEffect::None,
        "HTTP_PROXY" | "HTTPS_PROXY" | "ALL_PROXY" => EnvironmentEffect::Proxy,
        "SSLKEYLOGFILE"
        | "NODE_V8_COVERAGE"
        | "PYTHONPYCACHEPREFIX"
        | "NODE_COMPILE_CACHE"
        | "LD_DEBUG_OUTPUT"
        | "COVERAGE_FILE"
        | "COVERAGE_PROCESS_START" => EnvironmentEffect::Write,
        "MALLOC_CONF" => EnvironmentEffect::LoadAndWrite,
        _ if matches_preload_rule(name) => EnvironmentEffect::Load,
        _ => EnvironmentEffect::None,
    }
}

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
    matches!(
        environment_effect(name),
        EnvironmentEffect::Load | EnvironmentEffect::Write | EnvironmentEffect::LoadAndWrite
    )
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

/// The textual authority of a URL. WHATWG special schemes accept backslashes
/// as separators, including before the authority.
fn url_authority(url: &str) -> Option<&str> {
    let (scheme, rest) = url.trim_ascii().split_once(':')?;
    if ["http", "https", "ftp", "ws", "wss"]
        .iter()
        .any(|name| scheme.eq_ignore_ascii_case(name))
    {
        rest.trim_start_matches(['/', '\\'])
            .split(['/', '\\', '?', '#'])
            .next()
    } else {
        rest.strip_prefix("//")?.split(['/', '?', '#']).next()
    }
}

fn host_and_port(authority: &str) -> Option<(&str, &str)> {
    let authority = authority.rsplit('@').next()?;
    let (host, port) = if authority.starts_with('[') {
        authority.split_at(authority.find(']')? + 1)
    } else if let Some(colon) = authority.find(':') {
        authority.split_at(colon)
    } else {
        (authority, "")
    };
    (!host.is_empty()).then_some((host, port))
}

pub(super) fn url_host(url: &str) -> Option<&str> {
    host_and_port(url_authority(url)?).map(|(host, _)| host)
}

/// Keep an unresolved host's original spelling as evidence. Avoid treating
/// raw percent escapes, interpolation or an unvalidated authority as a host.
pub(super) fn remote_host(url: &str) -> Option<(&str, bool)> {
    let authority = url_authority(url)?;
    let (host, port) = host_and_port(authority)?;
    let valid_host = if let Some(ip) = host.strip_prefix('[').and_then(|ip| ip.strip_suffix(']')) {
        ip.parse::<std::net::Ipv6Addr>().is_ok()
    } else {
        host.bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
    };
    let valid_port = port.is_empty()
        || port.strip_prefix(':').is_some_and(|port| {
            port.is_empty()
                || (port.bytes().all(|byte| byte.is_ascii_digit()) && port.parse::<u16>().is_ok())
        });
    let literal = valid_host
        && valid_port
        && !authority.contains("${")
        && !authority.bytes().any(|byte| byte.is_ascii_control());
    Some((host, literal))
}

const HEADER_HELPERS: &[&str] = &["headersHelper", "http_headers_helper"];

pub(super) fn header_helpers(definition: &Value) -> impl Iterator<Item = &str> {
    HEADER_HELPERS
        .iter()
        .filter_map(|key| definition.get(key).and_then(Value::as_str))
}

pub(super) fn remote_environment(definition: &Value) -> impl Iterator<Item = (&str, bool)> {
    let url = definition
        .get("url")
        .and_then(Value::as_str)
        .map(|url| (url, false));
    let bearer = definition
        .get("bearer_token_env_var")
        .and_then(Value::as_str)
        .map(|name| (name, true));
    url.into_iter().chain(bearer).chain(
        ["headers", "http_headers", "env_http_headers"]
            .into_iter()
            .flat_map(|key| {
                definition
                    .get(key)
                    .and_then(Value::as_object)
                    .into_iter()
                    .flat_map(|headers| headers.values().filter_map(Value::as_str))
                    .map(move |value| (value, key == "env_http_headers"))
            }),
    )
}

pub(super) fn remote_env_names(text: &str, explicit_name: bool) -> impl Iterator<Item = &str> {
    fn identifier(name: &str) -> bool {
        name.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_')
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    }

    (explicit_name && identifier(text))
        .then_some(text)
        .into_iter()
        .chain(text.split("${").skip(1).filter_map(|rest| {
            let (name, _) = rest.split_once('}')?;
            identifier(name).then_some(name)
        }))
}

pub(super) fn launch_cwd(definition: &Value) -> Option<&Value> {
    definition
        .get("cwd")
        .or_else(|| definition.get("hook").and_then(|hook| hook.get("cwd")))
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
