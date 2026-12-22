//! Decode the original shell text and inspect simple commands for implicit grants.

use base64::{
    Engine,
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD},
};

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
use std::{iter::Peekable, str::Chars};

#[cfg(any(target_os = "linux", target_os = "macos", test))]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Quote {
    None,
    Single,
    Double,
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
struct Word {
    value: String,
    started: bool,
    literal_prefix: bool,
    assignment: bool,
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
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

#[cfg(any(target_os = "linux", target_os = "macos", test))]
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
        words(input, lookup)?
            .into_iter()
            .map(|word| word.value)
            .collect(),
    )
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn words(input: &str, lookup: &dyn Fn(&str) -> Option<String>) -> Option<Vec<Word>> {
    if input.contains('\0') {
        return None;
    }
    let mut chars = input.chars().peekable();
    let mut quote = Quote::None;
    let mut result = Vec::new();
    let mut word = Word::default();
    while let Some(ch) = chars.next() {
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
                let value = expand_variable(&mut chars, lookup)?;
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

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn variable_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(name_start) && chars.all(|ch| name_start(ch) || ch.is_ascii_digit())
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn expand_variable(
    chars: &mut Peekable<Chars<'_>>,
    lookup: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    let braced = chars.next_if_eq(&'{').is_some();
    let Some(first) = chars.next_if(|ch| name_start(*ch)) else {
        if braced
            || chars.peek().is_some_and(|ch| {
                ch.is_ascii_digit() || matches!(ch, '(' | '$' | '?' | '-' | '!' | '#' | '*' | '@')
            })
        {
            return None;
        }
        return Some("$".into());
    };
    let mut name = String::from(first);
    while let Some(ch) = chars.next_if(|ch| name_start(*ch) || ch.is_ascii_digit()) {
        name.push(ch);
    }
    if braced {
        chars.next_if_eq(&'}')?;
    }
    let value = lookup(&name).unwrap_or_default();
    (!value.contains('\0')).then_some(value)
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn name_start(ch: char) -> bool {
    ch == '_' || ch.is_ascii_alphabetic()
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
pub(super) fn first_program(
    input: &str,
    lookup: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    let mut path_overridden = false;
    for word in words(input, lookup)? {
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
