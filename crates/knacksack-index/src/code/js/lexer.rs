use std::borrow::Cow;

use super::{Budget, LimitReached};

#[derive(Debug)]
pub(super) enum Kind<'a> {
    Word(&'a str),
    Literal(Cow<'a, str>),
    TemplateText(&'a str),
    Punct(&'a str),
    Opaque,
    Invalid,
}

#[derive(Debug)]
pub(super) struct Token<'a> {
    pub kind: Kind<'a>,
    pub line: usize,
    /// Matching delimiter for opening and closing tokens, or this token's index.
    pub mate: usize,
    pub template_start: bool,
}

impl<'a> Token<'a> {
    pub(super) fn is(&self, value: &str) -> bool {
        matches!(self.kind, Kind::Word(word) | Kind::Punct(word) if word == value)
    }

    pub(super) fn word(&self) -> Option<&'a str> {
        if let Kind::Word(word) = self.kind {
            Some(word)
        } else {
            None
        }
    }

    pub(super) fn literal(&self) -> Option<&str> {
        if let Kind::Literal(value) = &self.kind {
            Some(value)
        } else {
            None
        }
    }
}

struct Group {
    index: usize,
    close: u8,
    regex_after: bool,
    template: bool,
}

struct Lexer<'a> {
    source: &'a str,
    at: usize,
    line: usize,
    tokens: Vec<Token<'a>>,
    groups: Vec<Group>,
    regex: bool,
}

pub(super) fn lex<'a>(
    source: &'a str,
    line: usize,
    budget: &mut Budget,
) -> (Vec<Token<'a>>, Option<usize>) {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let mut lexer = Lexer {
        source,
        at: 0,
        line,
        tokens: Vec::new(),
        groups: Vec::new(),
        regex: true,
    };
    let limit = lexer.scan(budget).err().map(|_| lexer.line);
    // Any openings left over are incomplete, including at the step limit.
    for group in lexer.groups {
        lexer.tokens[group.index].kind = Kind::Invalid;
    }
    (lexer.tokens, limit)
}

impl<'a> Lexer<'a> {
    fn bytes(&self) -> &'a [u8] {
        self.source.as_bytes()
    }

    fn byte(&self) -> Option<u8> {
        self.bytes().get(self.at).copied()
    }

    fn bump(&mut self) -> Option<u8> {
        let byte = self.byte()?;
        self.line += usize::from(
            byte == b'\n' || (byte == b'\r' && self.bytes().get(self.at + 1) != Some(&b'\n')),
        );
        self.at += 1;
        Some(byte)
    }

    fn push(
        &mut self,
        kind: Kind<'a>,
        line: usize,
        budget: &mut Budget,
    ) -> Result<(), LimitReached> {
        budget.spend(1)?;
        self.tokens.push(Token {
            kind,
            line,
            mate: self.tokens.len(),
            template_start: false,
        });
        Ok(())
    }

    fn until_newline(&mut self) {
        while self
            .byte()
            .is_some_and(|byte| !matches!(byte, b'\r' | b'\n'))
        {
            self.at += 1;
        }
    }

    fn scan(&mut self, budget: &mut Budget) -> Result<(), LimitReached> {
        if self.source.starts_with("#!") {
            self.until_newline();
        }
        while let Some(byte) = self.byte() {
            let start = self.at;
            let line = self.line;
            let next = self.bytes().get(start + 1).copied();
            self.bump();
            let previous = self.tokens.last();
            let kind = match byte {
                b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c => continue,
                b'/' if next == Some(b'/') => {
                    self.until_newline();
                    continue;
                }
                b'/' if next == Some(b'*') => {
                    self.bump();
                    loop {
                        match self.bump() {
                            Some(b'*') if self.byte() == Some(b'/') => {
                                self.bump();
                                break;
                            }
                            Some(_) => {}
                            None => {
                                self.push(Kind::Invalid, line, budget)?;
                                break;
                            }
                        }
                    }
                    continue;
                }
                b'/' if self.regex => {
                    self.regex = false;
                    self.regex_literal()
                }
                b'\'' | b'"' => {
                    self.regex = false;
                    self.quoted(byte, self.at)
                }
                b'\x60' => {
                    self.template(true, line, budget)?;
                    continue;
                }
                b'(' | b'[' | b'{' => {
                    let close = match byte {
                        b'(' => b')',
                        b'[' => b']',
                        _ => b'}',
                    };
                    let regex_after = match byte {
                        b'(' => previous.is_some_and(|previous| {
                            previous.word().is_some_and(|word| {
                                matches!(word, "if" | "while" | "for" | "with" | "switch" | "catch")
                            })
                        }),
                        b'{' => previous.is_none_or(|previous| {
                            [")", "=>", ";", "else", "try", "finally", "{"]
                                .iter()
                                .any(|word| previous.is(word))
                        }),
                        _ => false,
                    };
                    self.groups.push(Group {
                        index: self.tokens.len(),
                        close,
                        regex_after,
                        template: false,
                    });
                    self.regex = true;
                    Kind::Punct(&self.source[start..self.at])
                }
                b')' | b']' | b'}' => {
                    self.regex = false;
                    if let Some(group) = self.groups.pop_if(|group| group.close == byte) {
                        self.tokens[group.index].mate = self.tokens.len();
                        self.push(Kind::Punct(&self.source[start..self.at]), line, budget)?;
                        self.tokens.last_mut().expect("closing token").mate = group.index;
                        self.regex = group.regex_after;
                        if group.template {
                            self.template(false, self.line, budget)?;
                        }
                        continue;
                    }
                    Kind::Invalid
                }
                b'0'..=b'9' => {
                    while self.byte().is_some_and(|byte| {
                        byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.')
                    }) {
                        self.at += 1;
                    }
                    self.regex = false;
                    Kind::Opaque
                }
                byte if word_byte(byte) => {
                    while self.byte().is_some_and(word_byte) {
                        self.at += 1;
                    }
                    let word = &self.source[start..self.at];
                    self.regex = matches!(
                        word,
                        "return"
                            | "throw"
                            | "case"
                            | "delete"
                            | "void"
                            | "typeof"
                            | "yield"
                            | "await"
                            | "new"
                            | "in"
                            | "of"
                            | "instanceof"
                            | "else"
                            | "do"
                    ) && !previous
                        .is_some_and(|token| token.is(".") || token.is("?."));
                    Kind::Word(word)
                }
                b'.' | b'?' | b'=' | b'+' | b'-' | b'!' | b'<' | b'>' | b'&' | b'|' | b'^'
                | b'*' | b'%' | b'~' | b':' | b';' | b',' | b'/' | b'#' => {
                    let rest = &self.source[start..];
                    let operator = [
                        "...", "===", "!==", "=>", "?.", "++", "--", "==", "!=", "<=", ">=", "&&",
                        "||", "??",
                    ]
                    .into_iter()
                    .find(|operator| rest.starts_with(operator));
                    if let Some(op) = operator {
                        self.at = start + op.len();
                    }
                    let op = &self.source[start..self.at];
                    self.regex = !matches!(op, "." | "?." | "++" | "--" | "#");
                    Kind::Punct(op)
                }
                _ => Kind::Invalid,
            };
            self.push(kind, line, budget)?;
        }
        Ok(())
    }

    fn quoted(&mut self, quote: u8, start: usize) -> Kind<'a> {
        while let Some(byte) = self.bump() {
            match byte {
                byte if byte == quote => {
                    return decoded(&self.source[start..self.at - 1])
                        .map_or(Kind::Invalid, Kind::Literal);
                }
                b'\\' => self.skip_escape(),
                b'\r' | b'\n' => break,
                _ => {}
            }
        }
        Kind::Invalid
    }

    fn skip_escape(&mut self) {
        if self.bump() == Some(b'\r') && self.byte() == Some(b'\n') {
            self.bump();
        }
    }

    fn template(
        &mut self,
        first: bool,
        line: usize,
        budget: &mut Budget,
    ) -> Result<(), LimitReached> {
        let start = self.at;
        while let Some(byte) = self.bump() {
            match byte {
                b'\x60' => {
                    let text = &self.source[start..self.at - 1];
                    let kind = if first {
                        decoded(text).map_or(Kind::Invalid, Kind::Literal)
                    } else {
                        Kind::TemplateText(text)
                    };
                    self.regex = false;
                    self.push(kind, line, budget)?;
                    self.tokens
                        .last_mut()
                        .expect("template token")
                        .template_start = first;
                    return Ok(());
                }
                b'\\' => self.skip_escape(),
                b'$' if self.byte() == Some(b'{') => {
                    let interpolation_line = self.line;
                    self.push(
                        Kind::TemplateText(&self.source[start..self.at - 1]),
                        line,
                        budget,
                    )?;
                    self.tokens
                        .last_mut()
                        .expect("template token")
                        .template_start = first;
                    self.bump();
                    self.groups.push(Group {
                        index: self.tokens.len(),
                        close: b'}',
                        regex_after: false,
                        template: true,
                    });
                    self.regex = true;
                    return self.push(Kind::Punct("${"), interpolation_line, budget);
                }
                _ => {}
            }
        }
        self.push(Kind::Invalid, line, budget)
    }

    fn regex_literal(&mut self) -> Kind<'a> {
        let mut class = false;
        while let Some(byte) = self.bump() {
            match byte {
                b'\n' | b'\r' => break,
                b'\\' if !matches!(self.byte(), Some(b'\r' | b'\n')) => self.skip_escape(),
                b'[' => class = true,
                b']' => class = false,
                b'/' if !class => {
                    while self.byte().is_some_and(word_byte) {
                        self.at += 1;
                    }
                    return Kind::Opaque;
                }
                _ => {}
            }
        }
        Kind::Invalid
    }
}

fn word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'$' | b'_' | 0x80..=0xff)
}

pub(super) fn decoded(raw: &str) -> Option<Cow<'_, str>> {
    if !raw.contains('\\') {
        return Some(Cow::Borrowed(raw));
    }
    let mut value = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            value.push(ch);
            continue;
        }
        let escaped = chars.next()?;
        let decoded = match escaped {
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            'b' => '\u{0008}',
            'f' => '\u{000c}',
            'v' => '\u{000b}',
            '0' if !chars.peek().is_some_and(char::is_ascii_digit) => '\0',
            '\n' => continue,
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                continue;
            }
            'u' if chars.peek() == Some(&'{') => {
                chars.next();
                let mut code = 0_u32;
                let mut count = 0;
                loop {
                    let digit = chars.next()?;
                    if digit == '}' {
                        break;
                    }
                    code = code.checked_mul(16)?.checked_add(digit.to_digit(16)?)?;
                    count += 1;
                }
                if count == 0 {
                    return None;
                }
                char::from_u32(code)?
            }
            'x' | 'u' => {
                let digits = if escaped == 'x' { 2 } else { 4 };
                let mut code = 0;
                for _ in 0..digits {
                    code = code * 16 + chars.next()?.to_digit(16)?;
                }
                char::from_u32(code)?
            }
            '0'..='9' => return None,
            other => other,
        };
        value.push(decoded);
    }
    Some(Cow::Owned(value))
}
