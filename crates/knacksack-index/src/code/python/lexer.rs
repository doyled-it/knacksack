use super::{Budget, Reason};

#[derive(Debug)]
pub(super) enum Kind<'a> {
    Name(&'a str),
    Text(String),
    DynamicText,
    FormattedText(&'a str, bool),
    Mark(u8),
    Other,
}

#[derive(Debug)]
pub(super) struct Token<'a> {
    pub kind: Kind<'a>,
    pub line: usize,
    pub indent: usize,
    pub pair: Option<usize>,
}

pub(super) type Fault = (Reason, usize);

pub(super) fn lex<'a>(
    source: &'a str,
    line: usize,
    budget: &mut Budget,
) -> (Vec<Token<'a>>, Option<Fault>) {
    let bom = source.starts_with('\u{feff}');
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let mut rest = source;
    for offset in 0..2 {
        let end = rest.find(['\n', '\r']).unwrap_or(rest.len());
        let (header, trailing) = rest.split_at(end);
        rest = trailing
            .strip_prefix("\r\n")
            .or_else(|| trailing.strip_prefix(['\r', '\n']))
            .unwrap_or_default();
        if let Some(encoding) = encoding_cookie(header) {
            if !encoding_supported(encoding, bom, source) {
                return (Vec::new(), Some((Reason::FileNotRead, line + offset)));
            }
            break;
        }
        if !header
            .trim_start_matches([' ', '\t', '\x0c'])
            .starts_with('#')
            && !header.trim().is_empty()
        {
            break;
        }
    }
    let mut lexer = Lexer {
        source,
        at: 0,
        line,
        indent: 0,
        leading: true,
        brackets: Vec::new(),
        tokens: Vec::new(),
    };
    let fault = lexer.scan(budget).err();
    (lexer.tokens, fault)
}

fn encoding_cookie(line: &str) -> Option<&str> {
    let comment = line
        .trim_start_matches([' ', '\t', '\x0c'])
        .strip_prefix('#')?;
    comment.match_indices("coding").find_map(|(at, _)| {
        let name = comment[at + "coding".len()..]
            .strip_prefix([':', '='])?
            .trim_start_matches([' ', '\t']);
        let end = name
            .find(|ch: char| !ch.is_ascii_alphanumeric() && !"-_.".contains(ch))
            .unwrap_or(name.len());
        (end > 0).then_some(&name[..end])
    })
}

fn encoding_supported(encoding: &str, bom: bool, source: &str) -> bool {
    let encoding = encoding.to_ascii_lowercase().replace(['-', '.', '_'], "");
    match encoding.as_str() {
        "utf8" | "utf8sig" | "utf" | "u8" | "cp65001" | "utf8ucs2" | "utf8ucs4" => true,
        "ascii" | "usascii" | "646" | "ansix341968" | "ansix341986" | "cp367" | "csascii"
        | "ibm367" | "iso646us" | "iso646irv1991" | "isoir6" | "us" | "latin1" | "latin" | "l1"
        | "iso88591" | "iso885911987" | "8859" | "cp819" | "csisolatin1" | "ibm819" | "iso8859"
        | "isoir100" => !bom && source.is_ascii(),
        _ => false,
    }
}

struct Lexer<'a> {
    source: &'a str,
    at: usize,
    line: usize,
    indent: usize,
    leading: bool,
    brackets: Vec<(u8, usize)>,
    tokens: Vec<Token<'a>>,
}

impl<'a> Lexer<'a> {
    fn scan(&mut self, budget: &mut Budget) -> Result<(), Fault> {
        while let Some(byte) = self.byte(0) {
            let line = self.line;
            let indent = self.indent;
            let kind = match byte {
                b' ' | b'\t' | b'\x0c' => {
                    self.at += 1;
                    if self.leading {
                        self.indent = match byte {
                            b'\t' => (self.indent / 8 + 1) * 8,
                            b'\x0c' => 0,
                            b' ' => self.indent + 1,
                            _ => self.indent,
                        };
                    }
                    continue;
                }
                b'\n' | b'\r' => {
                    self.newline();
                    if !self.brackets.is_empty() {
                        continue;
                    }
                    Kind::Mark(b'\n')
                }
                b'#' => {
                    self.at += self.source[self.at..]
                        .find(['\n', '\r'])
                        .unwrap_or(self.source.len() - self.at);
                    continue;
                }
                b'\\' if matches!(self.byte(1), Some(b'\n' | b'\r')) => {
                    self.at += 1;
                    self.newline();
                    continue;
                }
                b'\'' | b'"' => self.string(byte, "")?,
                b if name_start(b) => self.name_or_string()?,
                b'=' | b'!' | b'<' | b'>' if self.byte(1) == Some(b'=') => {
                    self.at += 2;
                    Kind::Other
                }
                b if b == 0 || !b.is_ascii() => return Err((Reason::FileNotRead, line)),
                mark => {
                    self.at += 1;
                    Kind::Mark(mark)
                }
            };
            budget.spend(1).map_err(|_| (Reason::LimitReached, line))?;
            let index = self.tokens.len();
            let mut pair = None;
            match kind {
                Kind::Mark(open @ (b'(' | b'[' | b'{')) => self.brackets.push((open, index)),
                Kind::Mark(close @ (b')' | b']' | b'}')) => {
                    let Some((open, start)) = self.brackets.pop() else {
                        return Err((Reason::FileNotRead, line));
                    };
                    if !matches!((open, close), (b'(', b')') | (b'[', b']') | (b'{', b'}')) {
                        return Err((Reason::FileNotRead, line));
                    }
                    self.tokens[start].pair = Some(index);
                    pair = Some(start);
                }
                _ => {}
            }
            if !matches!(kind, Kind::Mark(b'\n')) {
                self.leading = false;
            }
            self.tokens.push(Token {
                kind,
                line,
                indent,
                pair,
            });
        }
        if let Some((_, index)) = self.brackets.first() {
            return Err((Reason::FileNotRead, self.tokens[*index].line));
        }
        Ok(())
    }

    fn byte(&self, offset: usize) -> Option<u8> {
        self.source.as_bytes().get(self.at + offset).copied()
    }

    fn newline(&mut self) {
        self.at += if self.byte(0) == Some(b'\r') && self.byte(1) == Some(b'\n') {
            2
        } else {
            1
        };
        self.line = self.line.saturating_add(1);
        self.indent = 0;
        self.leading = true;
    }

    fn name_or_string(&mut self) -> Result<Kind<'a>, Fault> {
        let start = self.at;
        self.at += 1;
        while self
            .byte(0)
            .is_some_and(|byte| name_start(byte) || byte.is_ascii_digit())
        {
            self.at += 1;
        }
        let name = &self.source[start..self.at];
        if let Some(quote @ (b'\'' | b'"')) = self.byte(0)
            && name.len() <= 2
        {
            let prefix = name.to_ascii_lowercase();
            if matches!(
                prefix.as_str(),
                "r" | "b" | "f" | "t" | "u" | "rb" | "br" | "rf" | "fr" | "rt" | "tr"
            ) {
                return self.string(quote, &prefix);
            }
        }
        Ok(Kind::Name(name))
    }

    fn string(&mut self, quote: u8, prefix: &str) -> Result<Kind<'a>, Fault> {
        let start_line = self.line;
        let triple = self.byte(1) == Some(quote) && self.byte(2) == Some(quote);
        let width = if triple { 3 } else { 1 };
        self.at += width;
        let start = self.at;
        loop {
            match self.byte(0) {
                Some(byte)
                    if byte == quote
                        && (!triple
                            || (self.byte(1) == Some(quote) && self.byte(2) == Some(quote))) =>
                {
                    let raw = &self.source[start..self.at];
                    self.at += width;
                    if prefix.contains(['f', 't']) && raw.contains(['{', '}']) {
                        return Ok(Kind::FormattedText(raw, prefix.contains('r')));
                    }
                    return Ok(if prefix.contains('r') {
                        Kind::Text(raw.into())
                    } else {
                        decode(raw, prefix.contains('b')).map_or(Kind::DynamicText, Kind::Text)
                    });
                }
                Some(b'\\') => {
                    self.at += 1;
                    match self.byte(0) {
                        Some(b'\n' | b'\r') => self.newline(),
                        Some(_) => self.at += 1,
                        None => break,
                    }
                }
                Some(b'\n' | b'\r') if triple => self.newline(),
                Some(b'\n' | b'\r' | 0) | None => break,
                Some(_) => self.at += 1,
            }
        }
        Err((Reason::FileNotRead, start_line))
    }
}

fn name_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

pub(super) fn decode(raw: &str, bytes: bool) -> Option<String> {
    let mut result = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            result.push(ch);
            continue;
        }
        let Some(escape) = chars.next() else {
            result.push('\\');
            break;
        };
        match escape {
            '\n' => {}
            '\r' if chars.peek() == Some(&'\n') => {
                chars.next();
            }
            '\r' => {}
            'N' if !bytes && chars.peek() == Some(&'{') => return None,
            '\\' | '\'' | '"' => result.push(escape),
            'a' => result.push('\x07'),
            'b' => result.push('\x08'),
            'f' => result.push('\x0c'),
            'n' => result.push('\n'),
            'r' => result.push('\r'),
            't' => result.push('\t'),
            'v' => result.push('\x0b'),
            '0'..='7' => {
                let mut value = escape.to_digit(8).unwrap_or(0);
                for _ in 0..2 {
                    let Some(next) = chars.peek().and_then(|digit| digit.to_digit(8)) else {
                        break;
                    };
                    chars.next();
                    value = value * 8 + next;
                }
                result.push(char::from_u32(value).unwrap_or(char::REPLACEMENT_CHARACTER));
            }
            'x' | 'u' | 'U' if escape == 'x' || !bytes => {
                let width = match escape {
                    'x' => 2,
                    'u' => 4,
                    _ => 8,
                };
                let mut preview = chars.clone();
                let value = (0..width).try_fold(0_u32, |value, _| {
                    Some(value * 16 + preview.next()?.to_digit(16)?)
                });
                if let Some(decoded) = value.and_then(char::from_u32) {
                    result.push(decoded);
                    chars = preview;
                } else {
                    result.push('\\');
                    result.push(escape);
                }
            }
            _ => {
                result.push('\\');
                result.push(escape);
            }
        }
    }
    Some(result)
}
