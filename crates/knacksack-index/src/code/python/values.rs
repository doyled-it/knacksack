use std::{borrow::Cow, ops::Range};

use super::{Kind, LimitReached, Reader};

const MAX_EXPRESSION_DEPTH: usize = 16;

pub(super) enum Value<'s> {
    Text(Cow<'s, str>, Option<usize>),
    Path(Option<Cow<'s, str>>),
    Transcript,
    List(usize),
    Unknown,
}

impl<'s> Value<'s> {
    pub(super) fn into_text(self) -> Option<Cow<'s, str>> {
        match self {
            Self::Text(text, _) | Self::Path(Some(text)) => Some(text),
            _ => None,
        }
    }
}

impl<'a, 's> Reader<'a, 's, '_> {
    pub(super) fn value(
        &mut self,
        range: Range<usize>,
        constants: bool,
        depth: usize,
    ) -> Result<Value<'s>, LimitReached> {
        if range.is_empty() || depth >= MAX_EXPRESSION_DEPTH {
            return Ok(Value::Unknown);
        }
        self.budget.spend(1)?;
        let mut parts = self.join_parts(range);
        let first = parts.next().expect("nonempty expression");
        let mut value = self.atom(first.1, constants, depth)?;
        for (operator, part) in parts {
            self.budget.spend(1)?;
            let right = self.atom(part, constants, depth)?;
            value = self.join(value, operator, right)?;
        }
        Ok(value)
    }

    fn join_parts(&self, range: Range<usize>) -> JoinParts<'s, 'a> {
        JoinParts {
            tokens: self.tokens,
            at: range.start,
            end: range.end,
            operator: 0,
        }
    }

    fn atom(
        &mut self,
        range: Range<usize>,
        constants: bool,
        depth: usize,
    ) -> Result<Value<'s>, LimitReached> {
        let at = range.start;
        if range.is_empty() {
            return Ok(Value::Unknown);
        }
        if range.len() == 1 {
            if let Kind::Text(text) = &self.tokens.0[at].kind {
                self.budget.spend(text.len())?;
                return Ok(Value::Text(Cow::Borrowed(text), Some(at)));
            }
            if let Some(name) = self.tokens.name(at) {
                self.budget.spend(1)?;
                if !self.is_parameter(name, at)
                    && let Some(rhs) = self.bindings.constant(name, at)
                {
                    let value = self.value(rhs, false, depth + 1)?;
                    if constants || matches!(value, Value::Path(_) | Value::Transcript) {
                        return Ok(value);
                    }
                }
            }
            return Ok(Value::Unknown);
        }
        let last = range.end - 1;
        if self.tokens.close(at) == Some(last) {
            if self.tokens.mark(at, b'(') {
                return self.value(at + 1..last, constants, depth + 1);
            }
            if self.tokens.mark(at, b'[') {
                return Ok(Value::List(at));
            }
        }
        if self.tokens.name(at).is_some() {
            let chain = self.tokens.chain(at);
            if chain < range.end {
                if self.transcript_field(at, chain, range.end)? {
                    return Ok(Value::Transcript);
                }
                return self.path_atom(range, chain, constants, depth);
            }
        }
        if range
            .clone()
            .all(|at| matches!(self.tokens.0[at].kind, Kind::Text(_)))
        {
            let mut text = String::new();
            for at in range {
                if let Kind::Text(part) = &self.tokens.0[at].kind {
                    self.budget.spend(part.len() + 1)?;
                    text.push_str(part);
                }
            }
            return Ok(Value::Text(Cow::Owned(text), None));
        }
        Ok(Value::Unknown)
    }

    fn transcript_field(
        &mut self,
        at: usize,
        chain: usize,
        end: usize,
    ) -> Result<bool, LimitReached> {
        let bracket = chain == at + 1 && self.tokens.mark(chain, b'[');
        let get = chain == at + 3
            && self.tokens.name(at + 2) == Some("get")
            && self.tokens.mark(chain, b'(');
        if !(bracket || get)
            || chain + 3 != end
            || self.tokens.close(chain) != Some(end - 1)
            || !matches!(&self.tokens.0[chain + 1].kind, Kind::Text(key) if key == "transcript_path")
        {
            return Ok(false);
        }
        let local = self.tokens.name(at).expect("field has a receiver");
        let Some(rhs) = self
            .bindings
            .constant(local, at)
            .filter(|_| !self.is_parameter(local, at))
        else {
            return Ok(false);
        };
        let open = self.tokens.chain(rhs.start);
        if !self.tokens.mark(open, b'(') || self.tokens.close(open) != Some(rhs.end - 1) {
            return Ok(false);
        }
        let Some(first) = self.tokens.name(rhs.start) else {
            return Ok(false);
        };
        if !self.bindings.imported_module(first, rhs.start)
            || self.bindings.conflicting(first, rhs.start)
            || self.is_parameter(first, rhs.start)
        {
            return Ok(false);
        }
        let parser = self.resolved_name(rhs.start, open, first)?;
        let Some(input) = self.argument(open, 0, "fp")? else {
            return Ok(false);
        };
        let Some(first) = self.tokens.name(input.start) else {
            return Ok(false);
        };
        if !self.bindings.imported_module(first, input.start)
            || self.bindings.conflicting(first, input.start)
            || self.is_parameter(first, input.start)
        {
            return Ok(false);
        }
        let member = self.tokens.chain(input.start);
        let source = self.resolved_name(input.start, member, first)?;
        Ok(match (parser.as_ref(), source.as_ref()) {
            ("json.load", "sys.stdin" | "sys.stdin.buffer") => member == input.end,
            ("json.loads", "sys.stdin.read" | "sys.stdin.buffer.read") => {
                self.tokens.mark(member, b'(')
                    && self.tokens.close(member) == Some(member + 1)
                    && member + 2 == input.end
            }
            _ => false,
        })
    }

    fn path_atom(
        &mut self,
        range: Range<usize>,
        chain: usize,
        constants: bool,
        depth: usize,
    ) -> Result<Value<'s>, LimitReached> {
        let at = range.start;
        let Some(first_close) = self.tokens.close(chain) else {
            return Ok(Value::Unknown);
        };
        let (chain, name) = if self.tokens.mark(first_close + 1, b'.')
            && first_close + 2 < range.end
            && let Some(module) = self.imported_modules.get(&first_close)
        {
            let end = self.tokens.chain(first_close + 2);
            let member = self.tokens.dotted(first_close + 2, end);
            self.budget.spend(module.len() + member.len())?;
            (end, Cow::Owned(format!("{module}.{member}")))
        } else {
            (
                chain,
                self.resolved_name(at, chain, self.tokens.name(at).unwrap_or_default())?,
            )
        };
        let Some(close) = self.tokens.close(chain) else {
            return Ok(Value::Unknown);
        };
        if close >= range.end {
            return Ok(Value::Unknown);
        }
        let arg = self.tokens.arguments(chain).next().map(|(_, range)| range);
        if self.tokens.mark(chain, b'[') && name == "os.environ" && close + 1 == range.end {
            return self.environment_path(chain + 1..close, constants, depth);
        }
        if !self.tokens.mark(chain, b'(') {
            return Ok(Value::Unknown);
        }
        let value = match name.as_ref() {
            "pathlib.Path.home" => Value::Path(Some(Cow::Borrowed("~"))),
            "pathlib.Path" => Value::Path(if arg.is_some() {
                self.join_paths(chain, None, constants, depth)?
            } else {
                Some(Cow::Borrowed("."))
            }),
            "os.path.expanduser" => {
                let value = if let Some(arg) = arg {
                    self.value(arg, constants, depth + 1)?.into_text()
                } else {
                    None
                };
                value.map_or(Value::Unknown, |text| Value::Text(text, None))
            }
            "os.getenv" | "os.environ.get" if close + 1 == range.end => {
                if let Some(arg) = arg {
                    return self.environment_path(arg, constants, depth);
                }
                Value::Unknown
            }
            "os.path.join" if close + 1 == range.end => {
                return Ok(self
                    .join_paths(chain, None, constants, depth)?
                    .map_or(Value::Unknown, |text| Value::Text(text, None)));
            }
            _ => Value::Unknown,
        };
        if close + 1 == range.end {
            return Ok(value);
        }
        if let Value::Path(path) = value
            && self.tokens.mark(close + 1, b'.')
            && self.tokens.mark(close + 3, b'(')
            && self.tokens.close(close + 3) == Some(range.end - 1)
        {
            match self.tokens.name(close + 2) {
                Some("expanduser") => return Ok(Value::Path(path)),
                Some("joinpath") if path.is_some() => {
                    return Ok(Value::Path(self.join_paths(
                        close + 3,
                        path,
                        constants,
                        depth,
                    )?));
                }
                Some("joinpath") => return Ok(Value::Path(None)),
                _ => {}
            }
        }
        Ok(Value::Unknown)
    }

    fn join_paths(
        &mut self,
        open: usize,
        mut base: Option<Cow<'s, str>>,
        constants: bool,
        depth: usize,
    ) -> Result<Option<Cow<'s, str>>, LimitReached> {
        for (keyword, part) in self.tokens.arguments(open) {
            if keyword.is_some() {
                return Ok(None);
            }
            let Some(part) = self.value(part, constants, depth + 1)?.into_text() else {
                return Ok(None);
            };
            base = Some(match base {
                Some(base) if !part.starts_with('/') && !base.is_empty() => {
                    let separator = if base.ends_with('/') { "" } else { "/" };
                    self.concat(base, separator, part)?
                }
                _ => part,
            });
        }
        Ok(base)
    }

    fn environment_path(
        &mut self,
        arg: Range<usize>,
        constants: bool,
        depth: usize,
    ) -> Result<Value<'s>, LimitReached> {
        let Value::Text(name, _) = self.value(arg, constants, depth + 1)? else {
            return Ok(Value::Unknown);
        };
        // Keep the path symbolic. Never inspect the reader's environment.
        let path = match name.as_ref() {
            "HOME" => "~",
            "CLAUDE_PLUGIN_DATA" => "$CLAUDE_PLUGIN_DATA",
            "CLAUDE_PLUGIN_ROOT" => "$CLAUDE_PLUGIN_ROOT",
            "PLUGIN_ROOT" => "$PLUGIN_ROOT",
            _ => return Ok(Value::Unknown),
        };
        Ok(Value::Text(Cow::Borrowed(path), None))
    }

    fn join(
        &mut self,
        left: Value<'s>,
        operator: u8,
        right: Value<'s>,
    ) -> Result<Value<'s>, LimitReached> {
        match (operator, left, right) {
            (b'/', Value::Path(left), right) => Ok(Value::Path(match (left, right.into_text()) {
                (Some(_), Some(right)) if right.starts_with('/') => Some(right),
                (Some(left), Some(right)) => Some(self.concat(left, "/", right)?),
                _ => None,
            })),
            (b'+', Value::Text(left, _), Value::Text(right, _))
                if left.as_ref() == "~" || left.starts_with("~/") || left.starts_with('$') =>
            {
                Ok(Value::Text(self.concat(left, "", right)?, None))
            }
            _ => Ok(Value::Unknown),
        }
    }

    fn concat(
        &mut self,
        mut left: Cow<'s, str>,
        separator: &str,
        right: Cow<'s, str>,
    ) -> Result<Cow<'s, str>, LimitReached> {
        if matches!(left, Cow::Borrowed(_)) {
            self.budget.spend(left.len())?;
        }
        self.budget.spend(separator.len() + right.len())?;
        let text = left.to_mut();
        text.push_str(separator);
        text.push_str(&right);
        Ok(left)
    }
}

struct JoinParts<'s, 'a> {
    tokens: &'s super::Tokens<'a>,
    at: usize,
    end: usize,
    operator: u8,
}

impl Iterator for JoinParts<'_, '_> {
    type Item = (u8, Range<usize>);

    fn next(&mut self) -> Option<Self::Item> {
        if self.at >= self.end {
            return None;
        }
        let start = self.at;
        let mut end = start;
        while end < self.end {
            if self.tokens.mark(end, b'+') || self.tokens.mark(end, b'/') {
                let operator = if self.tokens.mark(end, b'+') {
                    b'+'
                } else {
                    b'/'
                };
                self.at = end + 1;
                return Some((std::mem::replace(&mut self.operator, operator), start..end));
            }
            end = self.tokens.next(end);
        }
        self.at = end;
        Some((self.operator, start..end))
    }
}
