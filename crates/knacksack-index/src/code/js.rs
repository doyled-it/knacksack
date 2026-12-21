use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

use super::{
    Budget, Edge, Finding, LimitReached, ReadOutput, Reason, launch::package_root_path, shell,
    shell::EdgeKind,
};

mod binding;
#[path = "tables/js.rs"]
mod calls;
mod defaults;
mod environment;
mod hoist;
mod lexer;
mod modules;
mod observe;

use binding::{Binding, Bindings, Target};
use calls::Action;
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
    let mut output = read_admitted_js(text, file, line, budget, 0);
    // A one-file read has no package contents against which to resolve names.
    output.edges.retain(|edge| {
        if let EdgeKind::JavaScriptPackage { known } = edge.kind {
            if !known {
                output
                    .findings
                    .uncertain(Reason::UnknownPackage, &edge.file, edge.line);
            }
            return false;
        }
        true
    });
    output.findings.finish();
    output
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
        declaration_commas: BTreeMap::new(),
        parameter_types: BTreeMap::new(),
        handled_references: BTreeSet::new(),
        unused_environment_aliases: BTreeSet::new(),
        constant_paths: BTreeMap::new(),
        constant_urls: BTreeMap::new(),
        used_mutable_objects: BTreeSet::new(),
        function_parameters: BTreeMap::new(),
        process_defaults: BTreeMap::new(),
        callback_parameters: BTreeMap::new(),
        callback_ends: BTreeMap::new(),
        hoisted: BTreeMap::new(),
        collecting_bindings: None,
        cwd: None,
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

fn local_import(path: &str) -> bool {
    path.starts_with("./") || path.starts_with("../") || package_root_path(path).is_some()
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

struct CallbackScope<'a> {
    end: usize,
    parameters: Vec<(&'a str, Binding<'a>)>,
}

struct Reader<'a, 'b> {
    syntax: Syntax<'a>,
    file: &'b str,
    budget: &'b mut Budget,
    depth: usize,
    bindings: Bindings<'a>,
    output: ReadOutput,
    contacts: BTreeSet<usize>,
    declaration_commas: BTreeMap<usize, bool>,
    parameter_types: BTreeMap<usize, usize>,
    handled_references: BTreeSet<usize>,
    unused_environment_aliases: BTreeSet<usize>,
    constant_paths: BTreeMap<usize, String>,
    constant_urls: BTreeMap<usize, (String, usize)>,
    used_mutable_objects: BTreeSet<usize>,
    function_parameters: BTreeMap<usize, Vec<(&'a str, Binding<'a>)>>,
    process_defaults: BTreeMap<usize, usize>,
    callback_parameters: BTreeMap<usize, CallbackScope<'a>>,
    callback_ends: BTreeMap<usize, usize>,
    hoisted: hoist::ScopeBindings<'a>,
    collecting_bindings: Option<Vec<(&'a str, Binding<'a>)>>,
    cwd: Option<String>,
}

impl<'a> Reader<'a, '_> {
    fn scan(&mut self) -> Result<(), (LimitReached, usize)> {
        self.collect_hoisted_bindings()?;
        let mut at = 0;
        while let Some(token) = self.syntax.0.get(at) {
            at = self.inspect(at).map_err(|limit| (limit, token.line))?;
        }
        for at in std::mem::take(&mut self.unused_environment_aliases) {
            self.whole_env(self.syntax.0[at].line);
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
        for _ in 0..self.callback_ends.remove(&at).unwrap_or(0) {
            self.bindings.leave();
        }
        if let Some(CallbackScope { end, parameters }) = self.callback_parameters.remove(&at) {
            self.bindings.enter();
            *self.callback_ends.entry(end).or_default() += 1;
            for (name, binding) in parameters {
                self.bindings.put(name, binding, self.budget)?;
            }
        }
        if matches!(token.kind, Kind::Invalid) {
            self.uncertain(Reason::ComputedAccess, token.line);
        }
        if token.is("{") {
            self.bindings.enter();
            self.enter_hoisted_scope(at)?;
            for (name, binding) in self.function_parameters.remove(&at).into_iter().flatten() {
                self.bindings.put(name, binding, self.budget)?;
            }
        } else if token.is("}") && !syntax.is(token.mate, "${") {
            self.bindings.leave();
        }
        if let Some(end) = self.parameter_types.remove(&at) {
            return Ok(end);
        }
        if token.is("function") {
            self.function_signature(at)?;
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
        if let Some(Binding::ObjectUrl(source)) = self.lookup(at)?
            && (at
                .checked_sub(1)
                .is_some_and(|prev| syntax.is(prev, "delete"))
                || !syntax
                    .member(at + 1)
                    .is_some_and(|(_, end)| syntax.ends_expression(end)))
        {
            self.used_mutable_objects.insert(source);
        }
        if !self.handled_references.contains(&at)
            && let Some(name) = syntax.word(at).filter(|_| syntax.is(at + 1, "="))
        {
            self.assignment(at, name)?;
        }
        if token.is("with") && syntax.is(at + 1, "(") {
            self.uncertain(Reason::ComputedAccess, token.line);
        }
        // Process each expression from its receiver. Calls in argument or bracket
        // expressions remain in the token stream and are visited independently.
        let handled = self.handled_references.remove(&at);
        if !handled
            && ((syntax.word(at).is_some() && !token.is("new"))
                || token.is("[")
                || self.group_receiver(at))
        {
            self.expression(at, token.line)?;
        }
        Ok(at + 1)
    }

    fn expression(&mut self, at: usize, line: usize) -> Result<(), LimitReached> {
        let syntax = self.syntax;
        let (target, after, origin) = self.reference(at, 0)?;
        if target.module == "@import.then" {
            let open = syntax.call_open(after);
            if let Some(end) = syntax.close(open, "(")
                && self.import_callback(syntax.arg(open, end, 0), target.name)
            {
                if origin != at {
                    self.handled_references.insert(origin);
                }
            } else {
                self.uncertain(Reason::ComputedAccess, line);
            }
            return Ok(());
        }
        if origin != at && target.module == "@socket" {
            self.handled_references.insert(origin);
        }
        if target.is_env() {
            self.environment(at, after, line);
            if origin != at {
                self.handled_references.insert(origin);
            }
            return Ok(());
        }
        let bracket = after + usize::from(syntax.is(after, "?."));
        if let Some(close) = syntax.close(bracket, "[")
            && (target.computed_receiver()
                || syntax.is(close + 1, "(")
                || syntax.is(close + 1, "?.")
                || syntax.is(at, "globalThis"))
        {
            self.uncertain(Reason::ComputedAccess, line);
        }
        self.budget.spend(1)?;
        let action = target.action();
        if matches!(action, Some(Action::TaggedShell))
            && syntax
                .0
                .get(after)
                .is_some_and(|token| token.template_start)
        {
            if origin != at {
                self.handled_references.insert(origin);
            }
            return self.tagged_shell(after);
        }

        if let Some((method @ ("call" | "apply"), next)) = syntax.member(after)
            && let Some(action) = action
            && let Some(end) = syntax.close(syntax.call_open(next), "(")
        {
            if origin != at {
                self.handled_references.insert(origin);
            }
            let open = syntax.call_open(next);
            if method == "apply" {
                return self.apply(action, syntax.arg(open, end, 1), line);
            }
            return self.call(action, syntax.arg(open, end, 0).end, end, line);
        }
        let open = syntax.call_open(after);
        if let Some(end) = syntax.close(open, "(") {
            if after == at + 1
                && origin == at
                && let Some(Binding::Function(function)) = self.lookup(at)?
            {
                self.environment_call(function, open, end)?;
            }
            if let Some(action) = action {
                if origin != at {
                    self.handled_references.insert(origin);
                }
                self.call(action, open, end, line)?;
            } else if matches!(
                (target.module, target.name),
                ("@reflect", "get")
                    | (
                        "@object",
                        "getOwnPropertyDescriptor" | "getOwnPropertyDescriptors"
                    )
            ) {
                let receiver = syntax.arg(open, end, 0);
                let name = syntax.arg(open, end, 1);
                if syntax.single_string(name).is_none()
                    || (!receiver.is_empty() && self.target(receiver.start)?.0.computed_receiver())
                {
                    self.uncertain(Reason::ComputedAccess, line);
                }
            } else if target == Target::new("@reflect", "apply") {
                let callee = syntax.arg(open, end, 0);
                if !callee.is_empty() {
                    let (target, after, origin) = self.reference(callee.start, 0)?;
                    if let Some(action) = target.action().filter(|_| after == callee.end) {
                        self.handled_references.insert(origin);
                        return self.apply(action, syntax.arg(open, end, 2), line);
                    }
                }
                self.uncertain(Reason::ComputedAccess, line);
            } else if target.has_unresolved_members()
                || syntax.close(syntax.call_open(end + 1), "(").is_some()
            {
                self.uncertain(Reason::ComputedAccess, line);
            }
        }
        if target.module == "@computed"
            || (action.is_none() && target.has_global_member())
            || (action.is_some() && syntax.close(open, "(").is_none() && !syntax.is(after, ":"))
            || (target.is_effectful_namespace()
                && action.is_none()
                && !((syntax.starts_statement(at)
                    || (at > 0 && syntax.is(at - 1, "new") && syntax.starts_statement(at - 1)))
                    && syntax.ends_expression(after)))
        {
            self.uncertain(Reason::ComputedAccess, line);
        }
        Ok(())
    }

    fn apply(
        &mut self,
        action: Action,
        args: Range<usize>,
        line: usize,
    ) -> Result<(), LimitReached> {
        if let Some(end) = self
            .syntax
            .close(args.start, "[")
            .filter(|end| end + 1 == args.end)
        {
            self.call(action, args.start, end, line)?;
        } else {
            self.uncertain(Reason::ComputedAccess, line);
        }
        Ok(())
    }

    fn import_callback(&mut self, callback: Range<usize>, module: &'a str) -> bool {
        let syntax = self.syntax;
        let start = callback.start + usize::from(syntax.is(callback.start, "async"));
        let (param, arrow) = syntax
            .close(start, "(")
            .map_or((start..start + 1, start + 1), |close| {
                (start + 1..close, close + 1)
            });
        let body = arrow + 1;
        if !syntax.is(arrow, "=>") || body >= callback.end {
            return false;
        }
        let namespace = Target::module(module);
        let mut parameters = Vec::new();
        if let Some(close) = syntax
            .close(param.start, "{")
            .filter(|end| *end + 1 == param.end)
        {
            for field in syntax.range_arg(param.start, close) {
                let Some(name) = syntax.atom(field.start) else {
                    return false;
                };
                let local = field.start
                    + if syntax.is(field.start + 1, ":") {
                        2
                    } else {
                        0
                    };
                let Some(binding) = syntax.word(local).filter(|_| local + 1 == field.end) else {
                    return false;
                };
                self.handled_references.insert(local);
                let target = if name == "default" {
                    namespace
                } else {
                    namespace.member(name)
                };
                parameters.push((binding, Binding::Target(target)));
            }
        } else if let Some(name) = syntax.word(param.start).filter(|_| param.len() == 1) {
            self.handled_references.insert(param.start);
            parameters.push((name, Binding::Target(namespace)));
        } else {
            return false;
        }
        if syntax.is(body, "{") {
            self.function_parameters.insert(body, parameters);
        } else {
            self.callback_parameters.insert(
                body,
                CallbackScope {
                    end: callback.end,
                    parameters,
                },
            );
        }
        true
    }

    fn group_receiver(&self, at: usize) -> bool {
        let syntax = self.syntax;
        let Some(close) = syntax.close(at, "(") else {
            return false;
        };
        if ![".", "?.", "(", "[", "!", "<"]
            .iter()
            .any(|suffix| syntax.is(close + 1, suffix))
        {
            return false;
        }
        at == 0
            || matches!(
                syntax.word(at - 1),
                Some("new" | "await" | "return" | "yield" | "throw")
            )
            || (syntax.atom(at - 1).is_none() && !syntax.is(at - 1, ")") && !syntax.is(at - 1, "]"))
    }

    fn environment(&mut self, start: usize, at: usize, line: usize) {
        let syntax = self.syntax;
        let at = at + usize::from(syntax.is(at, "?.") && syntax.is(at + 1, "["));
        let member = syntax.member(at);
        if let Some(end) = member
            .map(|(_, end)| end)
            .or_else(|| syntax.close(at, "[").map(|close| close + 1))
        {
            if syntax.is(end, "=")
                || (start > 0
                    && syntax.is(start - 1, "delete")
                    && (syntax.ends_expression(end) || syntax.is(end, ":")))
            {
                return;
            }
            if syntax.is(syntax.call_open(end), "(") {
                self.uncertain(Reason::ComputedAccess, line);
            }
        }
        if let Some((name, _)) = member {
            self.output.findings.read_environment(name, self.file, line);
        } else if syntax.is(at, "[") {
            self.uncertain(Reason::EnvNameAtRunTime, line);
        } else {
            self.whole_env(line);
        }
    }

    fn function_signature(&mut self, at: usize) -> Result<(), LimitReached> {
        let syntax = self.syntax;
        let name = at + 1 + usize::from(syntax.is(at + 1, "*"));
        let open = syntax.call_open(name + usize::from(syntax.word(name).is_some()));
        let Some(close) = syntax.close(open, "(") else {
            return Ok(());
        };
        for param in syntax.range_arg(open, close) {
            let colon = syntax.next(param.start);
            let colon = colon + usize::from(syntax.is(colon, "?"));
            if syntax.is(colon, ":") && colon + 1 < param.end {
                self.parameter_types
                    .insert(colon, syntax.type_end(colon + 1, param.end));
            }
        }
        let body = syntax.function_body_start(close, self.budget)?;
        if syntax.is(close + 1, ":") {
            self.parameter_types.insert(close + 1, body);
        }
        let Some(body_end) = syntax.close(body, "{") else {
            return Ok(());
        };
        let mut call = body_end + 1;
        if syntax.is(call, ")") {
            call += 1;
        }
        let immediate = syntax.word(name).is_none()
            || (at > 0
                && ["(", "!", "void", "+", "-", "~", "="]
                    .iter()
                    .any(|word| syntax.is(at - 1, word)));
        let args = syntax
            .close(call, "(")
            .filter(|_| immediate)
            .filter(|&end| {
                !syntax
                    .range_arg(call, end)
                    .any(|arg| syntax.is(arg.start, "..."))
            })
            .map(|end| syntax.range_arg(call, end));
        let mut args = args.into_iter().flatten();
        let mut parameters = Vec::new();
        for param in syntax.range_arg(open, close) {
            let argument = args.next();
            if let Some(name) = syntax.word(param.start) {
                let mut binding = Binding::Other;
                if let Some(argument) = argument {
                    let (target, end) = self.target(argument.start)?;
                    if end == argument.end && (target.is_global_object() || target.is_env()) {
                        binding = Binding::Target(target);
                    }
                    if end == argument.end
                        && target.is_env()
                        && body_end - body <= 128
                        && self.environment_names(name, body + 1..body_end)?.is_some()
                    {
                        self.environment_argument(argument)?;
                    }
                }
                let colon = param.start + 1 + usize::from(syntax.is(param.start + 1, "?"));
                let equal = self.parameter_types.get(&colon).copied().unwrap_or(colon);
                if syntax.is(equal, "=")
                    && let Some(target) = self.environment_argument(equal + 1..param.end)?
                {
                    binding = Binding::Target(target);
                }
                if let Some(&source) = self.process_defaults.get(&param.start)
                    && let Some(Binding::Target(target)) = self.lookup(source)?
                    && matches!(target.action(), Some(Action::Process))
                {
                    binding = Binding::Target(target);
                    if syntax.is(equal, "=") && syntax.word(equal + 1) == syntax.word(source) {
                        self.handled_references.insert(equal + 1);
                    }
                }
                self.handled_references.insert(param.start);
                parameters.push((name, binding));
            }
        }
        if !parameters.is_empty() {
            self.function_parameters.insert(body, parameters);
        }
        Ok(())
    }

    fn environment_argument(
        &mut self,
        argument: Range<usize>,
    ) -> Result<Option<Target<'a>>, LimitReached> {
        let (target, end, origin) = self.reference(argument.start, 0)?;
        if end == argument.end && target.is_env() {
            self.handled_references.insert(argument.start);
            self.handled_references.insert(origin);
            Ok(Some(target))
        } else {
            Ok(None)
        }
    }

    fn whole_env(&mut self, line: usize) {
        self.output
            .findings
            .read_environment("(whole environment)", self.file, line);
        self.uncertain(Reason::ReadsWholeEnvironment, line);
    }

    fn uncertain(&mut self, reason: Reason, line: usize) {
        self.output.findings.uncertain(reason, self.file, line);
    }

    fn import_edge(&mut self, name: &str, line: usize) {
        self.edge(name, line, EdgeKind::JavaScriptImport);
    }

    fn edge(&mut self, name: &str, line: usize, kind: EdgeKind) {
        self.output.edges.push(Edge {
            path: name.into(),
            file: self.file.into(),
            line,
            kind,
        });
    }
}
