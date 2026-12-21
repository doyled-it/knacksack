use std::collections::BTreeMap;

use serde_json::Value;

use crate::executable::{ExecPart, PartKind, PartSource};

use super::{
    ReadOutput, shell,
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
    pub(super) fn deno_task(&self) -> Option<&str> {
        let task = match self {
            Self::Argv {
                program: "deno",
                args,
            } => {
                let ["task", task] = args.as_slice() else {
                    return None;
                };
                *task
            }
            Self::Shell { command, .. } => {
                let mut words = command.split_ascii_whitespace();
                if words.next()? != "deno" || words.next()? != "task" {
                    return None;
                }
                let task = words.next()?;
                if words.next().is_some() {
                    return None;
                }
                task
            }
            _ => return None,
        };
        (!task.is_empty()
            && !task.starts_with('-')
            && task
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_-:".contains(&byte)))
        .then_some(task)
    }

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

    pub(super) fn definition_line(&self, source: Option<&SourceLines>) -> usize {
        source
            .and_then(|site| site.field("command"))
            .map_or(1, |site| site.evidence_line(self.arguments().next()))
    }

    pub(super) fn place_evidence(&self, source: &SourceLines, output: &mut ReadOutput) {
        let command_line = self.definition_line(Some(source));
        let mut lines = BTreeMap::new();
        if let Self::Argv { program, args } = self
            && let Some(locations) = source.field("args")
        {
            for (index, &arg) in args.iter().enumerate() {
                if let Some(site) = locations.item(index) {
                    let line = site.evidence_line(Some(arg));
                    for name in [arg, package_path(arg)]
                        .into_iter()
                        .chain(url_host(arg))
                        .chain(argument_variables(arg))
                    {
                        lines
                            .entry(name)
                            .and_modify(|existing| {
                                if *existing != Some(line) {
                                    *existing = None;
                                }
                            })
                            .or_insert(Some(line));
                    }
                }
            }
            lines.insert(program, Some(command_line));
        }
        let arg_line = |name: &str| lines.get(name).copied().flatten().unwrap_or(command_line);
        for item in output
            .findings
            .hosts
            .iter_mut()
            .chain(&mut output.findings.programs)
            .chain(&mut output.findings.writes)
            .chain(&mut output.findings.env)
            .chain(&mut output.findings.reads)
            .chain(&mut output.findings.mentions)
            .chain(&mut output.findings.files.launch)
        {
            item.line = arg_line(&item.name);
        }
        for item in &mut output.findings.unfollowed {
            item.line = command_line;
        }
        for observation in &mut output.shell.observations {
            observation.fact.line = arg_line(&observation.fact.name);
        }
    }
}

fn argument_variables(text: &str) -> impl Iterator<Item = &str> {
    text.split('$').skip(1).filter_map(|tail| {
        let tail = tail.strip_prefix('{').unwrap_or(tail);
        let end = tail
            .find(|ch: char| ch != '_' && !ch.is_ascii_alphanumeric())
            .unwrap_or(tail.len());
        (end != 0).then_some(&tail[..end])
    })
}

pub(super) const ROOT_ENV: &[&str] = &["CLAUDE_PLUGIN_ROOT", "PLUGIN_ROOT", "CLAUDE_PLUGIN_DATA"];

pub(super) fn interpreter(word: &str) -> bool {
    let word = word.rsplit('/').next().unwrap_or(word);
    shell::interpreter(word).is_some() || OPAQUE_INTERPRETERS.contains(&word) || word == "bun"
}

pub(super) fn deno_operand(args: &[shell::Value]) -> Option<&shell::Value> {
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg.is("--") {
            return args.next();
        }
        if !arg.starts_with('-') || arg.is("-") {
            return Some(arg);
        }
        if arg.is_one_of(&["--config", "--import-map", "--lock"]) {
            args.next()?;
        } else if !arg.has_prefix(&[
            "--allow-",
            "--unstable",
            "--config=",
            "--import-map=",
            "--lock=",
            "--reload=",
            "--watch=",
        ]) && !arg.is_one_of(&[
            "-A",
            "-q",
            "--no-check",
            "--cached-only",
            "--reload",
            "--watch",
            "--no-lock",
        ]) {
            return None;
        }
    }
    None
}

pub(super) fn deno_remote(arg: &shell::Value) -> bool {
    arg.has_prefix(&["https://", "http://", "jsr:", "npm:"])
}

pub(super) fn trivial_deno_task(manifest: &Value, name: &str) -> Option<String> {
    let command = manifest.get("tasks")?.get(name)?.as_str()?;
    let mut words = command.split_ascii_whitespace();
    if words.next()? != "deno" || !matches!(words.next()?, "run" | "test") {
        return None;
    }
    let script = words.next()?;
    (words.next().is_none()
        && script.starts_with("./")
        && script
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.-/".contains(&byte))
        && super::js::js_file(script, ""))
    .then(|| script.to_owned())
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

pub(super) fn expands_variable(text: &str, name: &str) -> bool {
    text.match_indices(name).any(|(offset, _)| {
        let before = &text[..offset];
        let after = &text[offset + name.len()..];
        let identifier = |ch: char| ch == '_' || ch.is_ascii_alphanumeric();
        if before.ends_with(identifier) || after.starts_with(identifier) {
            return false;
        }
        let braced = before
            .strip_suffix('{')
            .is_some_and(|prefix| prefix.ends_with('$'));
        before.ends_with('$') || (braced && after.starts_with('}'))
    })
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

/// Source coordinates for an already validated JSON loader.
pub(super) struct SourceLines {
    line: usize,
    key_line: usize,
    children: SourceChildren,
}

enum SourceChildren {
    Object(BTreeMap<String, SourceLines>),
    Array(Vec<SourceLines>),
    Scalar,
}

impl SourceLines {
    pub(super) fn parse(bytes: &[u8]) -> Option<Self> {
        let mut scanner = SourceScanner {
            bytes: bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes),
            at: 0,
            line: 1,
        };
        scanner.value(1, 0)
    }

    pub(super) fn definition(&self, part: &ExecPart, definition: &Value) -> Option<&Self> {
        match part.kind {
            PartKind::Hook => {
                let event = definition.get("event")?.as_str()?;
                let mut id = part.id.rsplit(':');
                let handler = id.next()?.parse().ok()?;
                let group = id.next()?.parse().ok()?;
                let hooks = self.field("hooks")?;
                let events = hooks.field("hooks").unwrap_or(hooks);
                events
                    .field(event)?
                    .item(group)?
                    .field("hooks")?
                    .item(handler)
            }
            PartKind::Mcp => self.field("mcpServers").unwrap_or(self).field(&part.id),
            _ => None,
        }
    }

    pub(super) fn field(&self, key: &str) -> Option<&Self> {
        match &self.children {
            SourceChildren::Object(fields) => fields.get(key),
            _ => None,
        }
    }

    pub(super) fn item(&self, index: usize) -> Option<&Self> {
        match &self.children {
            SourceChildren::Array(items) => items.get(index),
            _ => None,
        }
    }

    pub(super) fn evidence_line(&self, decoded: Option<&str>) -> usize {
        if decoded.is_some_and(|text| text.contains(['\r', '\n'])) {
            self.key_line
        } else {
            self.line
        }
    }
}

struct SourceScanner<'a> {
    bytes: &'a [u8],
    at: usize,
    line: usize,
}

impl<'a> SourceScanner<'a> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn skip_space(&mut self) {
        while let Some(byte @ (b' ' | b'\t' | b'\n' | b'\r')) = self.peek() {
            self.line += usize::from(
                byte == b'\n' || (byte == b'\r' && self.bytes.get(self.at + 1) != Some(&b'\n')),
            );
            self.at += 1;
        }
    }

    fn take(&mut self, byte: u8) -> bool {
        if self.peek() != Some(byte) {
            return false;
        }
        self.at += 1;
        true
    }

    fn string(&mut self) -> Option<&'a [u8]> {
        let start = self.at;
        self.take(b'"').then_some(())?;
        loop {
            let byte = self.peek()?;
            self.at += 1;
            match byte {
                b'\\' => self.at += 1,
                b'"' => return self.bytes.get(start..self.at),
                _ => {}
            }
        }
    }

    fn value(&mut self, key_line: usize, depth: usize) -> Option<SourceLines> {
        if depth >= 128 {
            return None;
        }
        self.skip_space();
        let line = self.line;
        let children = match self.peek()? {
            b'{' => {
                self.at += 1;
                self.skip_space();
                let mut fields = BTreeMap::new();
                if !self.take(b'}') {
                    loop {
                        self.skip_space();
                        let line = self.line;
                        let key = serde_json::from_slice::<String>(self.string()?).ok()?;
                        self.skip_space();
                        self.take(b':').then_some(())?;
                        fields.insert(key, self.value(line, depth + 1)?);
                        self.skip_space();
                        if self.take(b'}') {
                            break;
                        }
                        self.take(b',').then_some(())?;
                    }
                }
                SourceChildren::Object(fields)
            }
            b'[' => {
                self.at += 1;
                self.skip_space();
                let mut items = Vec::new();
                if !self.take(b']') {
                    loop {
                        items.push(self.value(key_line, depth + 1)?);
                        self.skip_space();
                        if self.take(b']') {
                            break;
                        }
                        self.take(b',').then_some(())?;
                    }
                }
                SourceChildren::Array(items)
            }
            b'"' => {
                self.string()?;
                SourceChildren::Scalar
            }
            _ => {
                let start = self.at;
                while self
                    .peek()
                    .is_some_and(|byte| !byte.is_ascii_whitespace() && !b",]}".contains(&byte))
                {
                    self.at += 1;
                }
                (self.at > start).then_some(())?;
                SourceChildren::Scalar
            }
        };
        Some(SourceLines {
            line,
            key_line,
            children,
        })
    }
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
