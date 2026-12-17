use super::{LimitReached, MAX_DEPTH, Reason};

#[derive(Debug)]
pub(super) struct Word<'a> {
    pub raw: &'a str,
    pub pieces: Vec<Piece<'a>>,
    pub line: usize,
}

impl<'a> Word<'a> {
    pub fn bare(&self) -> Option<&'a str> {
        match self.pieces.as_slice() {
            [Piece::Literal(text)] if text == self.raw => Some(self.raw),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub(super) enum Piece<'a> {
    Literal(String),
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
            if ch == '\n' {
                self.bump();
                tokens.push(Token::Op(Op::Newline));
                for index in pending.drain(..) {
                    let Token::Redirect(redirect) = &mut tokens[index] else {
                        unreachable!()
                    };
                    redirect.body = Some(self.heredoc(redirect)?);
                }
            } else if let Some(op) = self.operator() {
                match op {
                    Op::Open => parens += 1,
                    Op::Close => parens = parens.saturating_sub(1),
                    _ => {}
                }
                tokens.push(Token::Op(op));
            } else if let Some(redirect) = self.redirect(depth)? {
                if matches!(redirect.kind, RedirectKind::Here | RedirectKind::HereTabs) {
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
            ("&&", Op::Separator),
            ("||", Op::Separator),
            ("|&", Op::Pipe),
            (";", Op::Separator),
            ("&", Op::Separator),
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
        self.rest = after_fd;
        let kind = [
            ("<<<", RedirectKind::HereString),
            ("<<-", RedirectKind::HereTabs),
            ("<<", RedirectKind::Here),
            ("<&", RedirectKind::Descriptor),
            (">&", RedirectKind::Descriptor),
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
        let mut pieces = Vec::new();
        let mut literal = String::new();
        let mut quote = None;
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
                Self::flush_literal(&mut pieces, &mut literal);
                self.expansion(depth, quote.is_some(), &mut pieces)?;
            } else if quote.is_none() && matches!(ch, '*' | '?') {
                Self::flush_literal(&mut pieces, &mut literal);
                pieces.push(Piece::Glob(ch));
                self.spend()?;
                self.bump();
            } else {
                literal.push(ch);
                self.bump();
            }
        }
        if quote.is_some() || start.len() == self.rest.len() {
            return Err(self.error(Reason::FileNotRead));
        }
        Self::flush_literal(&mut pieces, &mut literal);
        Ok(Word {
            raw: &start[..start.len() - self.rest.len()],
            pieces,
            line,
        })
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
        Ok(Word { raw, pieces, line })
    }

    fn flush_literal(pieces: &mut Vec<Piece<'a>>, literal: &mut String) {
        if !literal.is_empty() {
            pieces.push(Piece::Literal(std::mem::take(literal)));
        }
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
            pieces.push(Piece::Unknown(Reason::ComputedAccess));
            let nested = self.tokens(depth + 1, Some(')'))?;
            pieces.push(Piece::Substitution(nested));
            if !self.take(")") {
                return Err(self.error(Reason::FileNotRead));
            }
        } else if self.take("$(") || self.take("<(") || self.take(">(") {
            pieces.push(Piece::Substitution(self.tokens(depth + 1, Some(')'))?));
        } else if self.take("`") {
            pieces.push(Piece::Substitution(self.tokens(depth + 1, Some('`'))?));
        } else if self.take("${") {
            let (param, _) = self
                .rest
                .split_once('}')
                .ok_or_else(|| self.error(Reason::FileNotRead))?;
            let name = name_prefix(param);
            let raw = &start[..param.len() + 3];
            if !name.is_empty() {
                pieces.push(Piece::Variable { name, raw, quoted });
            }
            if param != name && !(name == "BASH_SOURCE" && param == "BASH_SOURCE[0]") {
                let reason = if param.starts_with('!') {
                    Reason::EnvNameAtRunTime
                } else {
                    Reason::ComputedAccess
                };
                pieces.push(Piece::Unknown(reason));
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
                    pieces.push(Piece::Unknown(Reason::CommandBuiltAtRunTime));
                } else {
                    pieces.push(Piece::Literal("$".into()));
                }
            } else {
                self.rest = &self.rest[name.len()..];
                pieces.push(Piece::Variable {
                    name,
                    raw: &start[..name.len() + 1],
                    quoted,
                });
            }
        }
        Ok(())
    }
}
