//! Decode the original shell text and inspect simple commands for implicit grants.

use std::{
    io,
    iter::Peekable,
    path::{Path, PathBuf},
    str::Chars,
};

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Quote {
    None,
    Single,
    Double,
}

/// Split simple shell words without interpreting operators, globs or substitutions.
pub(super) fn tokenize(
    input: &str,
    lookup: &dyn Fn(&str) -> Option<String>,
) -> Option<Vec<String>> {
    if input.contains('\0') {
        return None;
    }
    let mut chars = input.chars().peekable();
    let mut quote = Quote::None;
    let mut result = Vec::new();
    let mut word = String::new();
    let mut started = false;
    while let Some(ch) = chars.next() {
        match (quote, ch) {
            (Quote::Single, '\'') | (Quote::Double, '"') => quote = Quote::None,
            (Quote::Single, _) => word.push(ch),
            (Quote::None, '\'') => {
                quote = Quote::Single;
                started = true;
            }
            (Quote::None, '"') => {
                quote = Quote::Double;
                started = true;
            }
            (_, '\\') => {
                let escaped = chars.next()?;
                if escaped == '\n' {
                    continue;
                }
                if quote == Quote::Double && !matches!(escaped, '\\' | '"' | '$' | '\u{60}') {
                    word.push('\\');
                }
                word.push(escaped);
                started = true;
            }
            (_, '$') => {
                let value = expand_variable(&mut chars, lookup)?;
                if quote == Quote::None && value.contains(['*', '?', '[']) {
                    return None;
                }
                for ch in value.chars() {
                    if quote == Quote::None && matches!(ch, ' ' | '\t' | '\n') {
                        finish_word(&mut word, &mut started, &mut result);
                    } else {
                        word.push(ch);
                        started = true;
                    }
                }
            }
            (_, '\u{60}') | (Quote::None, ';' | '&' | '|' | '<' | '>' | '(' | ')' | '\n') => {
                return None;
            }
            (Quote::None, '*' | '?' | '[') => return None,
            (Quote::None, '#' | '~') if !started => return None,
            (Quote::None, ' ' | '\t') => finish_word(&mut word, &mut started, &mut result),
            _ => {
                word.push(ch);
                started = true;
            }
        }
    }
    if quote != Quote::None {
        return None;
    }
    finish_word(&mut word, &mut started, &mut result);
    Some(result)
}

fn finish_word(word: &mut String, started: &mut bool, words: &mut Vec<String>) {
    if *started {
        words.push(std::mem::take(word));
        *started = false;
    }
}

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

fn name_start(ch: char) -> bool {
    ch == '_' || ch.is_ascii_alphabetic()
}

pub(super) fn first_program(
    input: &str,
    lookup: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    let program = tokenize(input, lookup)?.into_iter().next()?;
    let assignment = program.split_once('=').is_some_and(|(name, _)| {
        let mut chars = name.chars();
        chars.next().is_some_and(name_start)
            && chars.all(|ch| name_start(ch) || ch.is_ascii_digit())
    });
    (!program.is_empty() && !assignment).then_some(program)
}

/// Follow literal shebangs and the common single-program form of /usr/bin/env.
pub(super) fn shebang_chain(
    path: &Path,
    read_line: &dyn Fn(&Path) -> io::Result<Vec<u8>>,
    which: &dyn Fn(&str) -> Option<PathBuf>,
) -> Result<Vec<PathBuf>, String> {
    let mut current = path.to_owned();
    let mut chain = Vec::new();
    for _ in 0..4 {
        let line =
            read_line(&current).map_err(|error| format!("cannot read {current:?}: {error}"))?;
        let Some(shebang) = line.strip_prefix(b"#!") else {
            return Ok(chain);
        };
        let shebang =
            std::str::from_utf8(shebang).map_err(|_| format!("invalid shebang in {current:?}"))?;
        let mut words = shebang.split_ascii_whitespace();
        let interpreter = words
            .next()
            .filter(|name| Path::new(name).is_absolute())
            .ok_or_else(|| format!("invalid shebang in {current:?}"))?;
        let interpreter = PathBuf::from(interpreter);
        chain.push(interpreter.clone());
        current = interpreter;
        if current == Path::new("/usr/bin/env") {
            let name = words
                .next()
                .filter(|name| !name.starts_with('-') && !name.contains(['=', '/']))
                .filter(|_| words.next().is_none())
                .ok_or_else(|| format!("unsupported env shebang in {path:?}"))?;
            current =
                which(name).ok_or_else(|| format!("shebang interpreter {name:?} was not found"))?;
            chain.push(current.clone());
        }
    }
    Err(format!("shebang chain is too deep in {path:?}"))
}
