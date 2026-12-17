use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

use super::{
    Budget, CodeFindings, Edge, Finding, LimitReached, ReadOutput, Reason, launch::package_path,
    shell,
};

mod binding;
#[path = "tables/js.rs"]
mod calls;
mod lexer;
mod observe;

use binding::{Bindings, Target};
use lexer::{Kind, Token};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn megabyte_bundle_uses_a_linear_number_of_steps() {
        let row = "const cp = require('child_process'); const fs = require('fs'); const s = `outer${`inner${1 / 2}`}`;";
        let mut source = row.repeat(1024 * 1024 / row.len() + 1);
        source.push_str("fs.writeFileSync('last', 'complete');");
        let bytes = source.len();
        let mut budget = Budget::default();
        let got = read_js(&source, "bundle.mjs", 1, &mut budget);
        assert_eq!(got.findings.writes[0].name, "last");
        assert!(got.findings.unfollowed.is_empty());
        assert!(budget.spend(63 * bytes).is_ok());
        assert!(budget.spend(bytes).is_err());
    }
}

/// Read one JavaScript or TypeScript input with the shared step and input budget.
pub fn read_js(text: &str, file: &str, line: usize, budget: &mut Budget) -> ReadOutput {
    if budget.add_input(text.len()).is_err() {
        let mut output = ReadOutput::default();
        output.findings.uncertain(Reason::LimitReached, file, line);
        output.findings.finish();
        return output;
    }
    read_admitted_js(text, file, line, budget, 0)
}

pub(super) fn read_admitted_js(
    text: &str,
    file: &str,
    line: usize,
    budget: &mut Budget,
    depth: usize,
) -> ReadOutput {
    let (tokens, limit) = lexer::lex(text, line, budget);
    let mut reader = Reader {
        syntax: Syntax(&tokens),
        file,
        budget,
        depth,
        bindings: Bindings::default(),
        output: ReadOutput::default(),
        contacts: BTreeSet::new(),
        declaration_env: BTreeSet::new(),
        declaration_commas: BTreeMap::new(),
        parameter_types: BTreeMap::new(),
    };
    if let Err((_, line)) = reader.scan() {
        reader.uncertain(Reason::LimitReached, line);
    }
    if let Some(line) = limit {
        reader.uncertain(Reason::LimitReached, line);
    }
    reader.output.findings.finish();
    reader.output.edges.sort_unstable();
    reader.output.edges.dedup();
    reader.output.embedded.sort_unstable();
    reader.output.embedded.dedup();
    reader.output
}

fn engine(name: &str) -> bool {
    matches!(
        name.rsplit('/').next(),
        Some("node" | "nodejs" | "bun" | "deno")
    )
}

pub(super) fn js_file(path: &str, text: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ext)| {
        ["js", "mjs", "cjs", "ts", "mts", "cts"]
            .iter()
            .any(|name| ext.eq_ignore_ascii_case(name))
    }) || text
        .trim_start_matches('\u{feff}')
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("#!"))
        .is_some_and(|shebang| {
            let mut words = shebang.split_whitespace();
            words.next().is_some_and(|name| {
                engine(name)
                    || (name.rsplit('/').next() == Some("env")
                        && words
                            .find(|word| !word.starts_with('-'))
                            .is_some_and(engine))
            })
        })
}

pub(super) fn read_js_file(
    findings: &mut CodeFindings,
    budget: &mut Budget,
    file: &str,
    text: &str,
) {
    let mut read = read_admitted_js(text, file, 1, budget, 0).findings;
    if read
        .unfollowed
        .iter()
        .any(|item| item.reason == Reason::LimitReached)
    {
        read.files
            .skipped
            .push((file.into(), "JavaScript step limit reached".into()));
    } else {
        read.files.read.push(file.into());
    }
    findings.extend(read);
}

#[derive(Clone, Copy)]
struct Syntax<'a>(&'a [Token<'a>]);

impl<'a> Syntax<'a> {
    fn is(self, at: usize, word: &str) -> bool {
        self.0.get(at).is_some_and(|token| token.is(word))
    }

    fn word(self, at: usize) -> Option<&'a str> {
        self.0.get(at)?.word()
    }

    fn literal(self, at: usize) -> Option<&'a str> {
        self.0.get(at)?.literal()
    }

    fn atom(self, at: usize) -> Option<&'a str> {
        self.word(at).or_else(|| self.literal(at))
    }

    fn close(self, at: usize, open: &str) -> Option<usize> {
        let token = self.0.get(at)?;
        (token.is(open) && token.mate > at).then_some(token.mate)
    }

    fn next(self, at: usize) -> usize {
        self.0[at].mate.max(at) + 1
    }

    fn range_arg(self, open: usize, end: usize) -> impl Iterator<Item = Range<usize>> {
        let mut start = open + 1;
        std::iter::from_fn(move || {
            if start >= end {
                return None;
            }
            let begin = start;
            while start < end && !self.is(start, ",") {
                start = self.next(start);
            }
            let argument = begin..start;
            start += 1;
            Some(argument)
        })
    }

    fn arg(self, open: usize, end: usize, index: usize) -> Range<usize> {
        self.range_arg(open, end).nth(index).unwrap_or(end..end)
    }

    fn property(self, object: Range<usize>, names: &[&str]) -> Option<Range<usize>> {
        let close = self
            .close(object.start, "{")
            .filter(|close| *close + 1 == object.end)?;
        self.range_arg(object.start, close).find_map(|field| {
            let name = self.atom(field.start)?;
            (names.contains(&name) && self.is(field.start + 1, ":"))
                .then_some(field.start + 2..field.end)
        })
    }

    fn module_call(self, at: usize) -> Option<(Range<usize>, usize)> {
        if !self.is(at, "require") && !self.is(at, "import") {
            return None;
        }
        let close = self.close(at + 1, "(")?;
        Some((self.arg(at + 1, close, 0), close + 1))
    }

    fn single_string(self, range: Range<usize>) -> Option<&'a str> {
        (range.len() == 1)
            .then(|| self.literal(range.start))
            .flatten()
    }

    fn member(self, at: usize) -> Option<(&'a str, usize)> {
        if self.is(at, ".") || self.is(at, "?.") {
            self.word(at + 1).map(|word| (word, at + 2))
        } else {
            let close = self.close(at, "[")?;
            self.single_string(at + 1..close)
                .map(|name| (name, close + 1))
        }
    }

    fn new_line(self, at: usize) -> bool {
        at > 0
            && self
                .0
                .get(at)
                .is_some_and(|token| token.line > self.0[at - 1].line)
    }

    /// Skip type arguments on a call. Look ahead only a bounded number of tokens
    /// so repeated comparisons never scan the same suffix of a file.
    fn call_open(self, at: usize) -> usize {
        if !self.is(at, "<") {
            return at + usize::from(self.is(at, "?."));
        }
        let mut depth = 0;
        let mut cursor = at;
        while cursor < self.0.len() && cursor - at < 128 {
            if self.is(cursor, "<") {
                depth += 1;
            } else if self.is(cursor, ">") {
                depth -= 1;
                if depth == 0 {
                    return cursor + 1;
                }
            } else if self.is(cursor, ";") || self.is(cursor, "=") {
                break;
            }
            cursor = self.next(cursor);
        }
        at
    }
}

struct Reader<'a, 'b> {
    syntax: Syntax<'a>,
    file: &'b str,
    budget: &'b mut Budget,
    depth: usize,
    bindings: Bindings<'a>,
    output: ReadOutput,
    contacts: BTreeSet<usize>,
    declaration_env: BTreeSet<usize>,
    declaration_commas: BTreeMap<usize, bool>,
    parameter_types: BTreeMap<usize, usize>,
}

impl<'a> Reader<'a, '_> {
    fn scan(&mut self) -> Result<(), (LimitReached, usize)> {
        let mut at = 0;
        while let Some(token) = self.syntax.0.get(at) {
            at = self.inspect(at).map_err(|limit| (limit, token.line))?;
        }
        for (at, token) in self.syntax.0.iter().enumerate() {
            if self.contacts.contains(&at) {
                continue;
            }
            let text = match &token.kind {
                Kind::Literal(text) => text.as_ref(),
                Kind::TemplateText(text) => text,
                _ => continue,
            };
            for url in shell::urls(text) {
                self.output
                    .findings
                    .mentions
                    .push(Finding::new(url, self.file, token.line));
            }
        }
        Ok(())
    }

    fn inspect(&mut self, at: usize) -> Result<usize, LimitReached> {
        let syntax = self.syntax;
        let token = &syntax.0[at];
        if matches!(token.kind, Kind::Invalid) {
            self.uncertain(Reason::ComputedAccess, token.line);
        }
        if token.is("{") {
            self.bindings.enter();
        } else if token.is("}") && !syntax.is(token.mate, "${") {
            self.bindings.leave();
        }
        if self.declaration_env.contains(&at) {
            return Ok(at + 1);
        }
        if let Some(end) = self.parameter_types.remove(&at) {
            return Ok(end);
        }
        if token.is("function") {
            self.function_signature(at);
        }
        if syntax.is(at, "constructor")
            && syntax
                .member(at + 1)
                .is_some_and(|(name, _)| name == "constructor")
        {
            self.uncertain(Reason::ComputedAccess, token.line);
        }
        if at > 0
            && (syntax.is(at - 1, ")") || syntax.is(at - 1, "]"))
            && let Some(close) = syntax.close(at, "[")
            && syntax.single_string(at + 1..close).is_none()
            && syntax.is(syntax.call_open(close + 1), "(")
        {
            self.uncertain(Reason::ComputedAccess, token.line);
        }
        if at > 0
            && (syntax.is(at - 1, ".") || syntax.is(at - 1, "?.") || syntax.is(at - 1, "function"))
        {
            return Ok(at + 1);
        }
        if let Some(next) = self.declaration(at)? {
            return Ok(next);
        }
        if let Some((arg, _)) = syntax.module_call(at) {
            match syntax.single_string(arg) {
                Some(name) if name.starts_with("data:") => {
                    self.uncertain(Reason::ComputedAccess, token.line)
                }
                Some(name) if name.starts_with("./") || name.starts_with("../") => {
                    self.import_edge(name, token.line)
                }
                Some(_) => {}
                None => self.uncertain(Reason::LoadsCodeAtRunTime, token.line),
            }
        }
        // Process each expression from its receiver. Calls in argument or bracket
        // expressions remain in the token stream and are visited independently.
        if syntax.word(at).is_some() || token.is("[") {
            self.expression(at, token.line)?;
        }
        Ok(at + 1)
    }

    fn expression(&mut self, at: usize, line: usize) -> Result<(), LimitReached> {
        let syntax = self.syntax;
        let (target, after) = self.target(at)?;
        if target.is_env() {
            self.environment(after, line);
            return Ok(());
        }
        let bracket = after + usize::from(syntax.is(after, "?."));
        if let Some(close) = syntax.close(bracket, "[")
            && (syntax.is(close + 1, "(")
                || syntax.is(close + 1, "?.")
                || syntax.is(at, "globalThis"))
        {
            self.uncertain(Reason::ComputedAccess, line);
        }
        let open = syntax.call_open(after);
        if let Some(end) = syntax.close(open, "(") {
            self.budget.spend(1)?;
            if let Some(action) = calls::action(target.module, target.name) {
                self.call(action, open, end, line)?;
            } else if target == Target::new("@reflect", "get") {
                let name = syntax.arg(open, end, 1);
                if syntax.single_string(name).is_none() {
                    self.uncertain(Reason::ComputedAccess, line);
                }
            }
        }
        Ok(())
    }

    fn environment(&mut self, at: usize, line: usize) {
        let syntax = self.syntax;
        let at = at + usize::from(syntax.is(at, "?.") && syntax.is(at + 1, "["));
        if let Some((name, _)) = syntax.member(at) {
            self.output
                .findings
                .env
                .push(Finding::new(name, self.file, line));
        } else if syntax.is(at, "[") {
            self.uncertain(Reason::EnvNameAtRunTime, line);
        } else {
            self.whole_env(line);
        }
    }

    fn function_signature(&mut self, at: usize) {
        let syntax = self.syntax;
        let name = at + 1 + usize::from(syntax.is(at + 1, "*"));
        let open = syntax.call_open(name + usize::from(syntax.word(name).is_some()));
        let Some(close) = syntax.close(open, "(") else {
            return;
        };
        for param in syntax.range_arg(open, close) {
            let colon = syntax.next(param.start);
            let colon = colon + usize::from(syntax.is(colon, "?"));
            if syntax.is(colon, ":") && colon + 1 < param.end {
                self.parameter_types
                    .insert(colon, syntax.type_end(colon + 1, param.end));
            }
        }
        if syntax.is(close + 1, ":") {
            // The return type ends at the function body. Its first brace can
            // itself be an object type.
            let start = close + 2;
            let mut end = start;
            while end < syntax.0.len()
                && !syntax.is(end, ";")
                && (!syntax.is(end, "{") || end == start)
                && (!syntax.new_line(end) || end == start)
            {
                end = syntax.next(end);
            }
            self.parameter_types.insert(close + 1, end);
        }
    }

    fn whole_env(&mut self, line: usize) {
        self.output
            .findings
            .env
            .push(Finding::new("(whole environment)", self.file, line));
        self.uncertain(Reason::ReadsWholeEnvironment, line);
    }

    fn uncertain(&mut self, reason: Reason, line: usize) {
        self.output.findings.uncertain(reason, self.file, line);
    }

    fn import_edge(&mut self, name: &str, line: usize) {
        let (folder, _) = self.file.rsplit_once('/').unwrap_or(("", self.file));
        let mut path: Vec<_> = folder.split('/').filter(|part| !part.is_empty()).collect();
        for segment in name.split('/') {
            match segment {
                "" | "." => {}
                ".." if path.pop().is_none() => {
                    self.uncertain(Reason::FileNotRead, line);
                    return;
                }
                ".." => {}
                segment => path.push(segment),
            }
        }
        self.edge(&path.join("/"), line);
    }

    fn edge(&mut self, path: &str, line: usize) {
        let path = package_path(path);
        if path.is_empty()
            || path.starts_with('/')
            || path.contains(['\\', ':', '\0'])
            || path.split('/').any(|segment| segment == "..")
        {
            self.uncertain(Reason::FileNotRead, line);
        } else {
            self.output.edges.push(Edge {
                path: path.into(),
                file: self.file.into(),
                line,
            });
        }
    }
}
