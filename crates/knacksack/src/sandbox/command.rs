//! Decode the original shell text and inspect simple commands for implicit grants.

use base64::{
    Engine,
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD},
};

pub(crate) const AGENT_TOKENS: [&str; 4] = [
    "CLAUDE_PLUGIN_ROOT",
    "CLAUDE_PLUGIN_DATA",
    "CLAUDE_PROJECT_DIR",
    "PLUGIN_ROOT",
];

pub(super) fn expand_agent_tokens(text: &str) -> String {
    let mut expanded = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((prefix, suffix)) = rest.split_once("${") {
        expanded.push_str(prefix);
        if let Some((name, tail)) = suffix.split_once('}')
            && AGENT_TOKENS.contains(&name)
            && let Ok(value) = std::env::var(name)
        {
            expanded.push_str(&value);
            rest = tail;
        } else {
            expanded.push_str("${");
            rest = suffix;
        }
    }
    expanded.push_str(rest);
    expanded
}

pub(super) fn decode_command(encoded: &str) -> Result<String, &'static str> {
    let bytes = [STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD]
        .iter()
        .find_map(|engine| engine.decode(encoded).ok())
        .ok_or("invalid command encoding")?;
    if bytes.contains(&0) {
        return Err("command contains a NUL byte");
    }
    String::from_utf8(bytes).map_err(|_| "command is not UTF-8")
}

#[cfg(any(target_os = "linux", target_os = "macos", all(test, unix)))]
use std::{
    io,
    path::{Path, PathBuf},
};
#[cfg(any(target_os = "linux", target_os = "macos", test))]
use std::iter::Peekable;

use std::str::Chars;

fn user_config_name(name: &str) -> bool {
    name.strip_prefix("user_config.").is_some_and(|key| {
        !key.is_empty()
            && key
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
    })
}

fn claude_placeholder(text: &str) -> Option<&str> {
    let suffix = text.strip_prefix("${")?;
    let len = suffix
        .bytes()
        .take_while(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
        .count();
    let name = &suffix[..len];
    (suffix.as_bytes().get(len) == Some(&b'}')
        && (AGENT_TOKENS.contains(&name) || user_config_name(name)))
    .then_some(name)
}

pub(crate) fn has_user_config(text: &str) -> bool {
    text.match_indices("${user_config.")
        .any(|(index, _)| claude_placeholder(&text[index..]).is_some())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Quote {
    None,
    Single,
    Double,
}

struct Word {
    value: String,
    started: bool,
    literal_prefix: bool,
    assignment: bool,
}

impl Default for Word {
    fn default() -> Self {
        Self {
            value: String::new(),
            started: false,
            literal_prefix: true,
            assignment: false,
        }
    }
}

impl Word {
    fn finish(&mut self, words: &mut Vec<Self>) {
        let word = std::mem::take(self);
        if word.started {
            words.push(word);
        }
    }
}

/// Split simple shell words without interpreting operators, globs or substitutions.
#[cfg(test)]
pub(super) fn tokenize(
    input: &str,
    lookup: &dyn Fn(&str) -> Option<String>,
) -> Option<Vec<String>> {
    Some(
        words(input, lookup, false, false)?
            .into_iter()
            .map(|word| word.value)
            .collect(),
    )
}

/// Parse a static shell command without executing any shell expansions.
/// Mark contiguous Claude placeholders so rendering can preserve their quote context.
pub(crate) fn simple_argv(input: &str, claude: bool) -> Option<Vec<String>> {
    let words = words(input, &|_| None, true, claude)?;
    if claude
        && words.iter().any(|word| {
            word.value.split('\0').step_by(2).any(|literal| {
                literal
                    .match_indices("${")
                    .any(|(index, _)| claude_placeholder(&literal[index..]).is_some())
            })
        })
    {
        // The shell would assemble this placeholder from quoted or escaped
        // pieces. Encoding keeps the original spelling for textual substitution.
        return None;
    }
    let program = &words.first()?.value;
    if words[0].assignment
        || program.is_empty()
        || matches!(
            program.as_str(),
            "!" | "{"
                | "}"
                | "."
                | ":"
                | "["
                | "alias"
                | "bg"
                | "break"
                | "case"
                | "cd"
                | "command"
                | "continue"
                | "do"
                | "done"
                | "echo"
                | "elif"
                | "else"
                | "esac"
                | "eval"
                | "exec"
                | "exit"
                | "export"
                | "false"
                | "fc"
                | "fg"
                | "fi"
                | "for"
                | "getopts"
                | "hash"
                | "if"
                | "jobs"
                | "kill"
                | "local"
                | "printf"
                | "pwd"
                | "read"
                | "readonly"
                | "return"
                | "set"
                | "shift"
                | "test"
                | "then"
                | "times"
                | "trap"
                | "true"
                | "type"
                | "ulimit"
                | "umask"
                | "unalias"
                | "unset"
                | "until"
                | "wait"
                | "while"
        )
    {
        return None;
    }
    Some(words.into_iter().map(|word| word.value).collect())
}

fn words(
    input: &str,
    lookup: &dyn Fn(&str) -> Option<String>,
    static_only: bool,
    claude: bool,
) -> Option<Vec<Word>> {
    if input.contains('\0') {
        return None;
    }
    let mut chars = input.chars();
    let mut quote = Quote::None;
    let mut result = Vec::new();
    let mut word = Word::default();
    while let Some(ch) = chars.next() {
        if claude && ch == '$' {
            let index = input.len() - chars.as_str().len() - 1;
            if let Some(name) = claude_placeholder(&input[index..]) {
                let escaped = input[..index]
                    .bytes()
                    .rev()
                    .take_while(|&byte| byte == b'\\')
                    .count()
                    % 2
                    != 0;
                if escaped || (quote == Quote::None && !user_config_name(name)) {
                    return None;
                }
                word.value.push('\0');
                word.value.push(match quote {
                    Quote::None => 'u',
                    Quote::Single => 's',
                    Quote::Double => 'd',
                });
                word.value.push_str(name);
                word.value.push('\0');
                word.started = true;
                word.literal_prefix = false;
                chars = input[index + name.len() + 3..].chars();
                continue;
            }
        }
        match (quote, ch) {
            (Quote::Single, '\'') | (Quote::Double, '"') => quote = Quote::None,
            (Quote::Single, _) => word.value.push(ch),
            (Quote::None, '\'') => {
                quote = Quote::Single;
                word.started = true;
                word.literal_prefix = false;
            }
            (Quote::None, '"') => {
                quote = Quote::Double;
                word.started = true;
                word.literal_prefix = false;
            }
            (_, '\\') => {
                let escaped = chars.next()?;
                if escaped == '\n' {
                    continue;
                }
                if quote == Quote::Double && !matches!(escaped, '\\' | '"' | '$' | '\u{60}') {
                    word.value.push('\\');
                }
                word.value.push(escaped);
                word.started = true;
                word.literal_prefix = false;
            }
            (_, '$') => {
                if static_only && quote == Quote::None {
                    return None;
                }
                let value = expand_variable(&mut chars, lookup, static_only)?;
                let split = quote == Quote::None && !word.assignment;
                if split && value.contains(['*', '?', '[']) {
                    return None;
                }
                word.literal_prefix = false;
                for ch in value.chars() {
                    if split && matches!(ch, ' ' | '\t' | '\n') {
                        word.finish(&mut result);
                        word.literal_prefix = false;
                    } else {
                        word.value.push(ch);
                        word.started = true;
                    }
                }
            }
            (_, '\u{60}') | (Quote::None, ';' | '&' | '|' | '<' | '>' | '(' | ')' | '\n') => {
                return None;
            }
            (Quote::None, '*' | '?' | '[') => return None,
            (Quote::None, '#' | '~') if !word.started => return None,
            (Quote::None, ' ' | '\t') => word.finish(&mut result),
            _ => {
                if quote == Quote::None
                    && ch == '='
                    && word.literal_prefix
                    && variable_name(&word.value)
                {
                    word.assignment = true;
                }
                word.value.push(ch);
                word.started = true;
            }
        }
    }
    if quote != Quote::None {
        return None;
    }
    word.finish(&mut result);
    Some(result)
}

fn variable_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(name_start) && chars.all(|ch| name_start(ch) || ch.is_ascii_digit())
}

fn expand_variable(
    chars: &mut Chars<'_>,
    lookup: &dyn Fn(&str) -> Option<String>,
    static_only: bool,
) -> Option<String> {
    let braced = chars.as_str().starts_with('{');
    if braced {
        chars.next();
    }
    let Some(first) = chars.clone().next().filter(|ch| name_start(*ch)) else {
        if braced
            || chars.clone().next().is_some_and(|ch| {
                ch.is_ascii_digit() || matches!(ch, '(' | '$' | '?' | '-' | '!' | '#' | '*' | '@')
            })
        {
            return None;
        }
        return Some("$".into());
    };
    chars.next();
    let mut name = String::from(first);
    while let Some(ch) = chars
        .clone()
        .next()
        .filter(|ch| name_start(*ch) || ch.is_ascii_digit())
    {
        name.push(ch);
        chars.next();
    }
    if braced && chars.next() != Some('}') {
        return None;
    }
    if static_only {
        return braced.then(|| lookup(&name)).flatten();
    }
    let value = lookup(&name).unwrap_or_default();
    (!value.contains('\0')).then_some(value)
}

fn name_start(ch: char) -> bool {
    ch == '_' || ch.is_ascii_alphabetic()
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
pub(super) fn first_program(
    input: &str,
    lookup: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    let mut path_overridden = false;
    for word in words(input, lookup, false, false)? {
        if word.assignment {
            path_overridden |= word.value.starts_with("PATH=");
        } else {
            return (!word.value.is_empty() && (!path_overridden || word.value.contains('/')))
                .then_some(word.value);
        }
    }
    None
}

/// Follow literal shebangs and the common single-program form of /usr/bin/env.
#[cfg(any(target_os = "linux", target_os = "macos", all(test, unix)))]
pub(super) fn shebang_chain(
    path: &Path,
    read_line: &dyn Fn(&Path) -> io::Result<Vec<u8>>,
    which: &dyn Fn(&str) -> Option<PathBuf>,
) -> Result<Vec<PathBuf>, String> {
    let mut current = path.to_owned();
    let mut chain = Vec::new();
    for _ in 0..4 {
        let line =
            read_line(&current).map_err(|error| format!("cannot read a shebang: {error}"))?;
        let Some(shebang) = line.strip_prefix(b"#!") else {
            return Ok(chain);
        };
        let shebang = std::str::from_utf8(shebang).map_err(|_| "invalid shebang")?;
        let mut words = shebang.split_ascii_whitespace();
        let interpreter = words
            .next()
            .filter(|name| Path::new(name).is_absolute())
            .ok_or("invalid shebang")?;
        let interpreter = PathBuf::from(interpreter);
        chain.push(interpreter.clone());
        current = interpreter;
        if current == Path::new("/usr/bin/env") {
            let name = words
                .next()
                .filter(|name| !name.starts_with('-') && !name.contains(['=', '/']))
                .filter(|_| words.next().is_none())
                .ok_or("unsupported env shebang")?;
            current =
                which(name).ok_or_else(|| format!("shebang interpreter {name:?} was not found"))?;
            chain.push(current.clone());
        }
    }
    Err("shebang chain is too deep".into())
}
