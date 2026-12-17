use super::{BTreeMap, Budget, Finding, LimitReached, Reader, Syntax};

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct Target<'a> {
    pub module: &'a str,
    pub name: &'a str,
}

impl<'a> Target<'a> {
    pub(super) const fn new(module: &'a str, name: &'a str) -> Self {
        Self { module, name }
    }

    pub(super) fn module(module: &'a str) -> Self {
        Self::new(module.strip_prefix("node:").unwrap_or(module), "")
    }

    pub(super) fn is_env(self) -> bool {
        self == Self::new("@env", "")
    }

    fn member(self, name: &'a str) -> Self {
        match (self.module, self.name, name) {
            ("fs", "", "promises") => Self::module("fs/promises"),
            ("dns", "", "promises") => Self::module("dns/promises"),
            ("fs", "", "constants") => Self::module("fs.constants"),
            ("process" | "@bun", "", "env") | ("@import", "meta", "env") => Self::module("@env"),
            ("@deno", "", "env") => Self::module("@deno.env"),
            ("@import", "", "meta") => Self::new("@import", "meta"),
            ("@global", "", name) => global(name),
            (module, "", name) => Self::new(module, name),
            _ => Self::module("@unknown"),
        }
    }
}

fn global(name: &str) -> Target<'_> {
    match name {
        "Bun" => Target::module("@bun"),
        "Deno" => Target::module("@deno"),
        "Reflect" => Target::module("@reflect"),
        "globalThis" => Target::module("@global"),
        "import" => Target::module("@import"),
        "process" => Target::module("process"),
        _ => Target::new("", name),
    }
}

#[derive(Clone, Copy)]
pub(super) enum Binding<'a> {
    Target(Target<'a>),
    Literal(&'a str),
    Home,
    Other,
}

#[derive(Default)]
pub(super) struct Bindings<'a> {
    visible: BTreeMap<&'a str, Binding<'a>>,
    scopes: Vec<Vec<(&'a str, Option<Binding<'a>>)>>,
}

impl<'a> Bindings<'a> {
    pub(super) fn enter(&mut self) {
        self.scopes.push(Vec::new());
    }

    pub(super) fn leave(&mut self) {
        for (name, old) in self.scopes.pop().into_iter().flatten().rev() {
            if let Some(binding) = old {
                self.visible.insert(name, binding);
            } else {
                self.visible.remove(name);
            }
        }
    }

    fn put(
        &mut self,
        name: &'a str,
        binding: Binding<'a>,
        budget: &mut Budget,
    ) -> Result<(), LimitReached> {
        budget.spend(1)?;
        let previous = self.visible.insert(name, binding);
        if let Some(scope) = self.scopes.last_mut() {
            scope.push((name, previous));
        }
        Ok(())
    }
}

impl<'a> Reader<'a, '_> {
    pub(super) fn lookup(&mut self, at: usize) -> Result<Option<Binding<'a>>, LimitReached> {
        if let Some(word) = self.syntax.word(at) {
            self.budget.spend(1)?;
            Ok(self.bindings.visible.get(word).copied())
        } else {
            Ok(None)
        }
    }

    pub(super) fn target(&mut self, at: usize) -> Result<(Target<'a>, usize), LimitReached> {
        let syntax = self.syntax;
        let unknown = Target::module("@unknown");
        let mut cursor = at + 1;
        let mut target = if let Some((args, next)) = syntax.module_call(at) {
            cursor = next;
            syntax.single_string(args).map_or(unknown, Target::module)
        } else if let Some(name) = syntax.word(at) {
            match self.lookup(at)? {
                Some(Binding::Target(target)) => target,
                Some(_) => unknown,
                None => global(name),
            }
        } else {
            cursor = syntax.next(at);
            unknown
        };
        // Resolved members are shallow. A bounded walk still leaves computed
        // access visible, without rescanning arbitrarily long member chains.
        for _ in 0..8 {
            if target.is_env() {
                break;
            }
            if syntax.is(cursor, "?.") && syntax.is(cursor + 1, "[") {
                cursor += 1;
            }
            let Some((name, next)) = syntax.member(cursor) else {
                break;
            };
            target = target.member(name);
            cursor = next;
        }
        Ok((target, cursor))
    }

    pub(super) fn declaration(&mut self, at: usize) -> Result<Option<usize>, LimitReached> {
        let syntax = self.syntax;
        let mut next = if syntax.is(at, "import")
            && !syntax.is(at + 1, "(")
            && !syntax.is(at + 1, ".")
        {
            self.static_import(at)?
        } else if ["const", "let", "var"]
            .iter()
            .any(|name| syntax.is(at, name))
        {
            self.variable(at + 1, syntax.is(at, "const"))?
        } else if let Some(constant) = self.declaration_commas.remove(&at) {
            self.variable(at + 1, constant)?
        } else if syntax.is(at, "interface") && syntax.word(at + 1).is_some() {
            if let Some(close) = syntax.interface_body(at + 2) {
                close + 1
            } else {
                at
            }
        } else if syntax.is(at, "type") && syntax.word(at + 1).is_some() {
            let equal = syntax.type_end(at + 2, syntax.0.len());
            if syntax.is(equal, "=") {
                syntax.type_end(equal + 1, syntax.0.len())
            } else {
                at
            }
        } else if at > 0
            && (syntax.is(at, "as") || syntax.is(at, "satisfies"))
            && (syntax.atom(at - 1).is_some() || syntax.is(at - 1, ")") || syntax.is(at - 1, "]"))
            && syntax.word(at + 1).is_some()
        {
            syntax.type_end(at + 1, syntax.0.len())
        } else {
            at
        };
        if next == at + 1 && syntax.is(at, "import") {
            next = at;
        }
        Ok((next > at).then_some(next))
    }

    fn variable(&mut self, pattern: usize, constant: bool) -> Result<usize, LimitReached> {
        let syntax = self.syntax;
        let after_pattern = if let Some(close) = syntax.close(pattern, "{") {
            close + 1
        } else if syntax.word(pattern).is_some() {
            pattern + 1
        } else {
            return Ok(pattern);
        };
        let equal = if syntax.is(after_pattern, ":") {
            syntax.type_end(after_pattern + 1, syntax.0.len())
        } else {
            after_pattern
        };
        if !syntax.is(equal, "=") || equal + 1 >= syntax.0.len() {
            return Ok(equal);
        }
        let start = equal + 1;
        let rhs = start + usize::from(syntax.is(start, "await"));
        if rhs >= syntax.0.len() {
            return Ok(start);
        }
        let (target, after) = self.target(rhs)?;
        if let Some(comma) = syntax.declaration_comma(start) {
            self.declaration_commas.insert(comma, constant);
        }
        let binding = if target.is_env() && syntax.ends_expression(after) {
            if constant || syntax.is(pattern, "{") {
                self.declaration_env.insert(rhs);
            }
            Binding::Target(target)
        } else if target.is_env()
            && syntax
                .member(after)
                .is_some_and(|(name, end)| name == "HOME" && syntax.ends_expression(end))
            || target == Target::new("os", "homedir")
                && syntax.close(after, "(") == Some(after + 1)
                && syntax.ends_expression(after + 2)
        {
            Binding::Home
        } else if let Some(text) = syntax
            .literal(rhs)
            .filter(|_| syntax.ends_expression(rhs + 1))
        {
            Binding::Literal(text)
        } else if syntax.is(rhs, "new") && syntax.is(rhs + 1, "XMLHttpRequest") {
            Binding::Target(Target::module("@xhr"))
        } else if syntax.ends_expression(after)
            && (syntax.module_call(rhs).is_some()
                || matches!(self.lookup(rhs)?, Some(Binding::Target(_))))
        {
            Binding::Target(target)
        } else {
            Binding::Other
        };

        if let Some(name) = syntax.word(pattern) {
            // Only track a constant value, but let mutable declarations shadow
            // earlier bindings with the same name.
            let binding = if constant { binding } else { Binding::Other };
            self.bindings.put(name, binding, self.budget)?;
        } else if let Some(close) = syntax.close(pattern, "{") {
            self.destructure(pattern, close, binding, syntax.0[rhs].line)?;
            return Ok(pattern);
        }
        Ok(start)
    }

    fn static_import(&mut self, at: usize) -> Result<usize, LimitReached> {
        let syntax = self.syntax;
        let line = syntax.0[at].line;
        let start = at + 1;
        if let Some(module) = syntax.literal(start) {
            self.record_import(module, line);
            return Ok(start + 1);
        }
        let type_only = syntax.is(start, "type") && !syntax.is(start + 1, "from");
        let mut cursor = start + usize::from(type_only);
        let default = syntax.word(cursor);
        if default.is_some() {
            cursor += 1;
            cursor += usize::from(syntax.is(cursor, ","));
        }
        let mut namespace = None;
        let mut named = None;
        if syntax.is(cursor, "*") && syntax.is(cursor + 1, "as") {
            namespace = syntax.word(cursor + 2);
            cursor += 3;
        } else if let Some(close) = syntax.close(cursor, "{") {
            named = Some((cursor, close));
            cursor = close + 1;
        }
        if !syntax.is(cursor, "from") {
            return Ok(at);
        }
        let Some(module) = syntax.literal(cursor + 1) else {
            return Ok(at);
        };
        if !type_only {
            self.record_import(module, line);
            let target = Target::module(module);
            for name in [default, namespace].into_iter().flatten() {
                self.bindings
                    .put(name, Binding::Target(target), self.budget)?;
            }
            if let Some((open, close)) = named {
                self.destructure(open, close, Binding::Target(target), line)?;
            }
        }
        Ok(cursor + 2)
    }

    fn record_import(&mut self, module: &str, line: usize) {
        if module.starts_with("./") || module.starts_with("../") {
            self.import_edge(module, line);
        } else if module.starts_with("data:") {
            self.uncertain(super::Reason::ComputedAccess, line);
        }
    }

    fn destructure(
        &mut self,
        open: usize,
        close: usize,
        binding: Binding<'a>,
        line: usize,
    ) -> Result<(), LimitReached> {
        let syntax = self.syntax;
        for property in syntax.range_arg(open, close) {
            let at = property.start;
            if syntax.is(at, "...") && matches!(binding, Binding::Target(target) if target.is_env())
            {
                self.whole_env(line);
            }
            // Also covers import {type T, name as alias}.
            let type_only =
                syntax.is(at, "type") && syntax.word(at + 1).is_some_and(|word| word != "as");
            if type_only {
                continue;
            }
            let Some(name) = syntax.atom(at) else {
                if syntax.is(at, "[")
                    && matches!(binding, Binding::Target(target) if target.is_env())
                {
                    self.uncertain(super::Reason::EnvNameAtRunTime, line);
                }
                continue;
            };
            let local = if syntax.is(at + 1, "as") || syntax.is(at + 1, ":") {
                syntax.word(at + 2)
            } else {
                syntax.word(at)
            };
            let member = match binding {
                Binding::Target(target) if target.is_env() => {
                    self.output
                        .findings
                        .env
                        .push(Finding::new(name, self.file, line));
                    Binding::Other
                }
                Binding::Target(target) => Binding::Target(target.member(name)),
                _ => Binding::Other,
            };
            if let Some(local) = local {
                self.bindings.put(local, member, self.budget)?;
            }
        }
        Ok(())
    }
}

impl Syntax<'_> {
    fn interface_body(self, mut at: usize) -> Option<usize> {
        let mut angles = 0;
        while at < self.0.len() {
            if angles == 0 && self.is(at, "{") {
                return self.close(at, "{");
            }
            if self.is(at, ";") || self.starts_declaration(at) {
                break;
            }
            if self.is(at, "<") {
                angles += 1;
            } else if self.is(at, ">") && angles > 0 {
                angles -= 1;
            }
            at = self.next(at);
        }
        None
    }

    fn starts_declaration(self, at: usize) -> bool {
        ["const", "let", "var", "type", "interface"]
            .iter()
            .any(|name| self.is(at, name))
            && self.word(at + 1).is_some()
            && (at == 0 || !self.is(at - 1, "as"))
    }

    fn declaration_comma(self, mut at: usize) -> Option<usize> {
        let start = at;
        while at < self.0.len() {
            if self.is(at, ",") {
                return Some(at);
            }
            if [";", ")", "}", "]"].iter().any(|word| self.is(at, word))
                || self.starts_declaration(at)
                || (at > start && self.new_line(at) && self.ends_expression(at))
            {
                break;
            }
            at = self.next(at);
        }
        None
    }

    fn ends_expression(self, at: usize) -> bool {
        if at >= self.0.len()
            || [",", ";", ")", "}", "]", "as", "satisfies"]
                .iter()
                .any(|word| self.is(at, word))
        {
            return true;
        }
        self.new_line(at)
            && !["(", "[", ".", "?.", "+", "-", "*", "/", "?", ":"]
                .iter()
                .any(|word| self.is(at, word))
    }

    pub(super) fn type_end(self, mut at: usize, limit: usize) -> usize {
        let mut angles = 0;
        let start = at;
        while at < limit {
            if angles == 0
                && (["=", ";", ",", ")", "}", "+", "-", "*", "/", "=>"]
                    .iter()
                    .any(|word| self.is(at, word))
                    || (at > start && self.starts_declaration(at))
                    || (at > start
                        && self.new_line(at)
                        && !["|", "&", "[", "?", ":", "<"]
                            .iter()
                            .any(|word| self.is(at, word))))
            {
                break;
            }
            if self.is(at, "<") {
                angles += 1;
            } else if self.is(at, ">") && angles > 0 {
                angles -= 1;
            }
            at = self.next(at).min(limit);
        }
        at
    }
}
