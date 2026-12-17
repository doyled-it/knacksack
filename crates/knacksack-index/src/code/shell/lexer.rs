use std::borrow::Cow;

use super::{LimitReached, MAX_DEPTH, Reason};

// Token and piece vectors grow geometrically. Keep the logical footprint within
// eight bytes per source byte, leaving room for their spare capacity.
const STORAGE_PER_BYTE: usize = 8;
const MIN_STORAGE: usize = 64 * 1024;

#[derive(Debug)]
pub(super) struct Word<'a> {
    pub raw: &'a str,
    pub pieces: Vec<Piece<'a>>,
    pub line: usize,
    unquoted_brace: bool,
}

impl<'a> Word<'a> {
    pub fn bare(&self) -> Option<&'a str> {
        match self.pieces.as_slice() {
            [Piece::Literal(text)] if text == self.raw => Some(self.raw),
            _ => None,
        }
    }

    pub fn command_braces(&self) -> Option<Result<(&'a str, &'a str, &'a str), ()>> {
        if !self.unquoted_brace || !(self.raw.contains(',') || self.raw.contains("..")) {
            return None;
        }
        Some(
            self.bare()
                .and_then(|raw| raw.split_once('{'))
                .and_then(|(prefix, rest)| {
                    let (choices, suffix) = rest.split_once('}')?;
                    (choices.contains(',')
                        && !choices.contains('{')
                        && !suffix.contains(['{', '}'])
                        && !prefix.contains('}'))
                    .then_some((prefix, choices, suffix))
                })
                .ok_or(()),
        )
    }
}

#[derive(Debug)]
pub(super) enum Piece<'a> {
    Literal(Cow<'a, str>),
    Variable {
        name: &'a str,
        raw: &'a str,
        quoted: bool,
    },
    Unknown(Reason),
    Glob(char),
    Substitution(Vec<Token<'a>>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Op {
    Newline,
    Separator,
    Conditional,
    Background,
    Pipe,
    CaseEnd,
    Open,
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RedirectKind {
    Read,
    Write,
    ReadWrite,
    Here,
    HereTabs,
    HereString,
    Descriptor,
    OutputDescriptor,
}

#[derive(Debug)]
pub(super) struct HereDoc {
    pub text: String,
    pub line: usize,
    pub expand: bool,
}

#[derive(Debug)]
pub(super) struct Redirect<'a> {
    pub kind: RedirectKind,
    pub target: Word<'a>,
    pub body: Option<HereDoc>,
}

#[derive(Debug)]
pub(super) enum Token<'a> {
    Word(Word<'a>),
    Redirect(Redirect<'a>),
    Arithmetic(Vec<Token<'a>>, usize),
    Op(Op),
}

#[derive(Clone, Copy, Debug)]
pub(super) struct LexError {
    pub reason: Reason,
    pub line: usize,
}

type LexResult<T> = Result<T, LexError>;

pub(super) struct Lexer<'a, 'b> {
    rest: &'a str,
    line: usize,
    budget: &'b mut super::Budget,
    storage_left: usize,
}

fn name_prefix(text: &str) -> &str {
    if !text.starts_with(|ch: char| ch == '_' || ch.is_ascii_alphabetic()) {
        return "";
    }
    text.split(|ch: char| ch != '_' && !ch.is_ascii_alphanumeric())
        .next()
        .unwrap_or("")
}

pub(super) fn identifier(text: &str) -> bool {
    !text.is_empty() && name_prefix(text) == text
}

impl<'a, 'b> Lexer<'a, 'b> {
    pub fn new(text: &'a str, line: usize, budget: &'b mut super::Budget) -> Self {
        Self {
            rest: text,
            line,
            budget,
            storage_left: text.len().saturating_mul(STORAGE_PER_BYTE).max(MIN_STORAGE),
        }
    }

    fn error(&self, reason: Reason) -> LexError {
        LexError {
            reason,
            line: self.line,
        }
    }

    fn spend(&mut self) -> LexResult<()> {
        self.budget
            .spend(1)
            .map_err(|LimitReached| self.error(Reason::LimitReached))
    }

    fn retain(&mut self, bytes: usize) -> LexResult<()> {
        self.storage_left = self
            .storage_left
            .checked_sub(bytes)
            .ok_or_else(|| self.error(Reason::LimitReached))?;
        Ok(())
    }

    fn push_piece(&mut self, pieces: &mut Vec<Piece<'a>>, piece: Piece<'a>) -> LexResult<()> {
        self.retain(size_of::<Piece<'a>>())?;
        pieces.push(piece);
        Ok(())
    }

    fn take(&mut self, prefix: &str) -> bool {
        if let Some(rest) = self.rest.strip_prefix(prefix) {
            self.rest = rest;
            true
        } else {
            false
        }
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.rest.chars().next()?;
        self.rest = &self.rest[ch.len_utf8()..];
        self.line += usize::from(ch == '\n');
        Some(ch)
    }

    pub fn tokens(&mut self, depth: usize, end: Option<char>) -> LexResult<Vec<Token<'a>>> {
        self.tokens_in(depth, end, false)
    }

    fn tokens_in(
        &mut self,
        depth: usize,
        end: Option<char>,
        arithmetic: bool,
    ) -> LexResult<Vec<Token<'a>>> {
        if depth >= MAX_DEPTH {
            return Err(self.error(Reason::LimitReached));
        }
        let mut tokens = Vec::new();
        let mut pending = Vec::new();
        let mut parens = 0usize;
        let mut cases = 0usize;
        while let Some(ch) = self.rest.chars().next() {
            if end == Some(ch) && (ch != ')' || (parens == 0 && cases == 0)) {
                self.bump();
                return Ok(tokens);
            }
            if self.take("\\\n") {
                self.line += 1;
                continue;
            }
            if matches!(ch, ' ' | '\t' | '\r') {
                self.bump();
                continue;
            }
            if ch == '#' {
                self.rest = self
                    .rest
                    .split_once('\n')
                    .map_or("", |(line, _)| &self.rest[line.len()..]);
                continue;
            }
            self.spend()?;
            self.retain(size_of::<Token<'a>>())?;
            if ch == '\n' {
                self.bump();
                tokens.push(Token::Op(Op::Newline));
                for index in pending.drain(..) {
                    let Token::Redirect(redirect) = &mut tokens[index] else {
                        unreachable!()
                    };
                    redirect.body = Some(self.heredoc(redirect)?);
                }
            } else if !arithmetic && self.take("((") {
                let line = self.line;
                let expression = self.tokens_in(depth + 1, Some(')'), true)?;
                if !self.take(")") {
                    return Err(self.error(Reason::FileNotRead));
                }
                tokens.push(Token::Arithmetic(expression, line));
            } else if arithmetic && matches!(ch, '<' | '>') {
                self.bump();
            } else if let Some(op) = self.operator() {
                match op {
                    Op::Open => parens += 1,
                    Op::Close => parens = parens.saturating_sub(1),
                    _ => {}
                }
                tokens.push(Token::Op(op));
            } else if !arithmetic && let Some(redirect) = self.redirect(depth)? {
                if matches!(redirect.kind, RedirectKind::Here | RedirectKind::HereTabs) {
                    self.retain(size_of::<usize>())?;
                    pending.push(tokens.len());
                }
                tokens.push(Token::Redirect(redirect));
            } else {
                let word = self.word(depth, end == Some('`'))?;
                match word.bare() {
                    Some("case") => cases += 1,
                    Some("esac") => cases = cases.saturating_sub(1),
                    _ => {}
                }
                tokens.push(Token::Word(word));
            }
        }
        if end.is_some() || !pending.is_empty() {
            return Err(self.error(Reason::FileNotRead));
        }
        Ok(tokens)
    }

    fn operator(&mut self) -> Option<Op> {
        if self.rest.starts_with("&>") {
            return None;
        }
        [
            (";;&", Op::CaseEnd),
            (";;", Op::CaseEnd),
            (";&", Op::CaseEnd),
            ("&&", Op::Conditional),
            ("||", Op::Conditional),
            ("|&", Op::Pipe),
            (";", Op::Separator),
            ("&", Op::Background),
            ("|", Op::Pipe),
            ("(", Op::Open),
            (")", Op::Close),
        ]
        .into_iter()
        .find_map(|(text, op)| self.take(text).then_some(op))
    }

    fn redirect(&mut self, depth: usize) -> LexResult<Option<Redirect<'a>>> {
        let after_fd = self.rest.trim_start_matches(|ch: char| ch.is_ascii_digit());
        if after_fd.starts_with("<(") || after_fd.starts_with(">(") {
            return Ok(None);
        }
        if !after_fd.starts_with(['<', '>']) && !self.rest.starts_with("&>") {
            return Ok(None);
        }
        let had_fd = after_fd.len() != self.rest.len();
        self.rest = after_fd;
        let kind = [
            ("<<<", RedirectKind::HereString),
            ("<<-", RedirectKind::HereTabs),
            ("<<", RedirectKind::Here),
            ("<&", RedirectKind::Descriptor),
            (
                ">&",
                if had_fd {
                    RedirectKind::Descriptor
                } else {
                    RedirectKind::OutputDescriptor
                },
            ),
            ("&>>", RedirectKind::Write),
            ("&>", RedirectKind::Write),
            (">>", RedirectKind::Write),
            (">|", RedirectKind::Write),
            ("<>", RedirectKind::ReadWrite),
            (">", RedirectKind::Write),
            ("<", RedirectKind::Read),
        ]
        .into_iter()
        .find_map(|(text, kind)| self.take(text).then_some(kind))
        .expect("redirect prefix");
        self.rest = self.rest.trim_start_matches([' ', '\t']);
        let target = self.word(depth, false)?;
        Ok(Some(Redirect {
            kind,
            target,
            body: None,
        }))
    }

    fn heredoc(&mut self, redirect: &Redirect<'a>) -> LexResult<HereDoc> {
        let mut delimiter = String::new();
        for piece in &redirect.target.pieces {
            match piece {
                Piece::Literal(text) => delimiter.push_str(text),
                Piece::Variable { raw, .. } => delimiter.push_str(raw),
                _ => return Err(self.error(Reason::FileNotRead)),
            }
        }
        let mut doc = HereDoc {
            text: String::new(),
            line: self.line,
            expand: delimiter == redirect.target.raw,
        };
        while !self.rest.is_empty() {
            self.spend()?;
            let (line, rest) = self.rest.split_once('\n').unwrap_or((self.rest, ""));
            let newline = line.len() < self.rest.len();
            self.rest = rest;
            self.line += usize::from(newline);
            let line = if redirect.kind == RedirectKind::HereTabs {
                line.trim_start_matches('\t')
            } else {
                line
            };
            if line == delimiter {
                return Ok(doc);
            }
            self.retain(line.len() + usize::from(newline))?;
            doc.text.push_str(line);
            if newline {
                doc.text.push('\n');
            }
        }
        Err(self.error(Reason::FileNotRead))
    }

    fn word(&mut self, depth: usize, stop_backtick: bool) -> LexResult<Word<'a>> {
        let start = self.rest;
        let line = self.line;
        let plain = start
            .split(|ch| {
                matches!(
                    ch,
                    ' ' | '\t'
                        | '\r'
                        | '\n'
                        | ';'
                        | '|'
                        | '&'
                        | '('
                        | ')'
                        | '<'
                        | '>'
                        | '\\'
                        | '\''
                        | '"'
                        | '$'
                        | '`'
                        | '*'
                        | '?'
                        | '['
                )
            })
            .next()
            .unwrap_or("");
        if !plain.is_empty()
            && start[plain.len()..].starts_with(|ch| {
                matches!(ch, ' ' | '\t' | '\r' | '\n' | ';' | '|' | '&' | '(' | ')')
                    || (stop_backtick && ch == '`')
                    || (matches!(ch, '<' | '>') && !start[plain.len() + 1..].starts_with('('))
            })
            || (!plain.is_empty() && plain.len() == start.len())
        {
            self.retain(size_of::<Piece<'a>>())?;
            self.rest = &start[plain.len()..];
            return Ok(Word {
                raw: plain,
                pieces: vec![Piece::Literal(Cow::Borrowed(plain))],
                line,
                unquoted_brace: plain.contains(['{', '}']),
            });
        }
        let mut pieces = Vec::new();
        let mut literal = String::new();
        let mut quote = None;
        let mut unquoted_brace = false;
        let mut class_open = false;
        while let Some(ch) = self.rest.chars().next() {
            let process_substitution =
                quote.is_none() && (self.rest.starts_with("<(") || self.rest.starts_with(">("));
            if quote.is_none()
                && !process_substitution
                && (matches!(
                    ch,
                    ' ' | '\t' | '\r' | '\n' | ';' | '|' | '&' | '(' | ')' | '<' | '>'
                ) || (stop_backtick && ch == '`'))
            {
                break;
            }
            if quote == Some(ch) {
                self.bump();
                quote = None;
            } else if quote.is_none() && self.take("$'") {
                self.spend()?;
                if let Some(decoded) = self.ansi_quoted() {
                    literal.push_str(&decoded);
                } else {
                    self.flush_literal(&mut pieces, &mut literal)?;
                    self.push_piece(&mut pieces, Piece::Unknown(Reason::CommandBuiltAtRunTime))?;
                }
            } else if quote.is_none() && matches!(ch, '\'' | '"') {
                self.bump();
                quote = Some(ch);
            } else if ch == '\\' && quote != Some('\'') {
                self.bump();
                if quote == Some('"') && !self.rest.starts_with(['$', '`', '"', '\\', '\n']) {
                    literal.push('\\');
                } else if let Some(escaped) = self.bump()
                    && escaped != '\n'
                {
                    literal.push(escaped);
                }
            } else if quote != Some('\'') && (matches!(ch, '$' | '`') || process_substitution) {
                self.flush_literal(&mut pieces, &mut literal)?;
                self.expansion(depth, quote.is_some(), &mut pieces)?;
            } else if quote.is_none() && (matches!(ch, '*' | '?') || ch == ']' && class_open) {
                self.flush_literal(&mut pieces, &mut literal)?;
                self.push_piece(&mut pieces, Piece::Glob(ch))?;
                self.spend()?;
                self.bump();
            } else {
                unquoted_brace |= quote.is_none() && matches!(ch, '{' | '}');
                class_open |= quote.is_none() && ch == '[' && !literal.ends_with('[');
                literal.push(ch);
                self.bump();
            }
        }
        if quote.is_some() || start.len() == self.rest.len() {
            return Err(self.error(Reason::FileNotRead));
        }
        self.flush_literal(&mut pieces, &mut literal)?;
        Ok(Word {
            raw: &start[..start.len() - self.rest.len()],
            pieces,
            line,
            unquoted_brace,
        })
    }

    fn ansi_quoted(&mut self) -> Option<String> {
        let mut bytes = Vec::new();
        let mut valid = true;
        while let Some(ch) = self.bump() {
            match ch {
                '\'' => return valid.then(|| String::from_utf8(bytes).ok()).flatten(),
                '\\' => valid &= self.ansi_escape(&mut bytes).is_some(),
                ch => bytes.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes()),
            }
        }
        None
    }

    fn ansi_escape(&mut self, bytes: &mut Vec<u8>) -> Option<()> {
        let ch = self.bump()?;
        let byte = match ch {
            'a' => 7,
            'b' => 8,
            'e' | 'E' => 27,
            'f' => 12,
            'n' => b'\n',
            'r' => b'\r',
            't' => b'\t',
            'v' => 11,
            '\\' | '\'' | '"' | '?' => ch as u8,
            'x' => self.ansi_digits(16, 2)?.try_into().ok()?,
            '0'..='7' => {
                let len = self.rest.len();
                let remaining = self.ansi_digits(8, 2).unwrap_or_default();
                let digits = len - self.rest.len();
                (ch.to_digit(8)? * 8u32.pow(digits as u32) + remaining)
                    .try_into()
                    .ok()?
            }
            'u' | 'U' => {
                let width = if ch == 'u' { 4 } else { 8 };
                let code = char::from_u32(self.ansi_digits(16, width)?)?;
                if code == '\0' {
                    return None;
                }
                bytes.extend_from_slice(code.encode_utf8(&mut [0; 4]).as_bytes());
                return Some(());
            }
            'c' => {
                let control = self.bump()?;
                if !control.is_ascii() {
                    return None;
                }
                if control == '?' {
                    127
                } else {
                    control as u8 & 31
                }
            }
            '\n' => return Some(()),
            _ => return None,
        };
        if byte == 0 {
            return None;
        }
        bytes.push(byte);
        Some(())
    }

    fn ansi_digits(&mut self, radix: u32, width: usize) -> Option<u32> {
        let mut number = None;
        for _ in 0..width {
            let Some(value) = self.rest.chars().next().and_then(|ch| ch.to_digit(radix)) else {
                break;
            };
            self.bump();
            number = Some(number.unwrap_or(0) * radix + value);
        }
        number
    }

    pub fn template(&mut self, depth: usize) -> LexResult<Word<'a>> {
        let raw = self.rest;
        let line = self.line;
        let mut pieces = Vec::new();
        while let Some(ch) = self.rest.chars().next() {
            match ch {
                '$' | '`' => self.expansion(depth, true, &mut pieces)?,
                '\\' => {
                    self.bump();
                    if self.rest.starts_with(['$', '`', '\\', '\n']) {
                        self.bump();
                    }
                }
                _ => {
                    self.bump();
                }
            }
        }
        Ok(Word {
            raw,
            pieces,
            line,
            unquoted_brace: false,
        })
    }

    fn flush_literal(
        &mut self,
        pieces: &mut Vec<Piece<'a>>,
        literal: &mut String,
    ) -> LexResult<()> {
        if !literal.is_empty() {
            self.retain(literal.capacity())?;
            self.push_piece(pieces, Piece::Literal(Cow::Owned(std::mem::take(literal))))?;
        }
        Ok(())
    }

    fn expansion(
        &mut self,
        depth: usize,
        quoted: bool,
        pieces: &mut Vec<Piece<'a>>,
    ) -> LexResult<()> {
        self.spend()?;
        let start = self.rest;
        if self.take("$((") {
            self.push_piece(pieces, Piece::Unknown(Reason::ComputedAccess))?;
            let nested = self.tokens(depth + 1, Some(')'))?;
            self.push_piece(pieces, Piece::Substitution(nested))?;
            if !self.take(")") {
                return Err(self.error(Reason::FileNotRead));
            }
        } else if self.take("$(") || self.take("<(") || self.take(">(") {
            let nested = self.tokens(depth + 1, Some(')'))?;
            self.push_piece(pieces, Piece::Substitution(nested))?;
        } else if self.take("`") {
            let nested = self.tokens(depth + 1, Some('`'))?;
            self.push_piece(pieces, Piece::Substitution(nested))?;
        } else if self.take("${") {
            let (param, _) = self
                .rest
                .split_once('}')
                .ok_or_else(|| self.error(Reason::FileNotRead))?;
            let name = name_prefix(param);
            let raw = &start[..param.len() + 3];
            if !name.is_empty() {
                self.push_piece(pieces, Piece::Variable { name, raw, quoted })?;
            }
            if param != name && !(name == "BASH_SOURCE" && param == "BASH_SOURCE[0]") {
                let reason = if param.starts_with('!') {
                    Reason::EnvNameAtRunTime
                } else {
                    Reason::ComputedAccess
                };
                self.push_piece(pieces, Piece::Unknown(reason))?;
            }
            self.rest = &self.rest[param.len() + 1..];
            self.line += param.bytes().filter(|byte| *byte == b'\n').count();
        } else {
            self.bump();
            let name = name_prefix(self.rest);
            if name.is_empty() {
                if self
                    .rest
                    .starts_with(|ch: char| ch.is_ascii_digit() || "@*#?$!-".contains(ch))
                {
                    self.bump();
                    self.push_piece(pieces, Piece::Unknown(Reason::CommandBuiltAtRunTime))?;
                } else {
                    self.push_piece(pieces, Piece::Literal("$".into()))?;
                }
            } else {
                self.rest = &self.rest[name.len()..];
                self.push_piece(
                    pieces,
                    Piece::Variable {
                        name,
                        raw: &start[..name.len() + 1],
                        quoted,
                    },
                )?;
            }
        }
        Ok(())
    }
}
