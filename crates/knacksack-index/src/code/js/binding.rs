use super::{
    BTreeMap, Budget, EdgeKind, LimitReached, Reader, Syntax,
    calls::{self, Action},
    modules::{self, Module},
};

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
        Self::new(
            calls::canonical_module(module.strip_prefix("node:").unwrap_or(module)),
            "",
        )
    }

    pub(super) fn is_env(self) -> bool {
        self == Self::new("@env", "")
    }

    pub(super) fn action(self) -> Option<Action> {
        calls::action(self.module, self.name)
    }

    pub(super) fn is_global_object(self) -> bool {
        self == Self::module("@global")
    }

    pub(super) fn computed_receiver(self) -> bool {
        (self.name.is_empty() && !matches!(self.module, "" | "@unknown" | "@import" | "@reflect"))
            || self.module == "@computed"
    }

    pub(super) fn has_global_member(self) -> bool {
        !self.module.is_empty() && matches!(self.name, "fetch" | "eval" | "Function" | "process")
    }

    pub(super) fn is_effectful_namespace(self) -> bool {
        self.name.is_empty()
            && !self.module.is_empty()
            && (!self.module.starts_with('@') || self.module.contains('/'))
            && calls::has_module(self.module)
    }

    pub(super) fn has_unresolved_members(self) -> bool {
        super::local_import(self.module)
            || self.module.starts_with(['/', '\\'])
            || matches!(self.module, "@bun" | "@deno" | "@deno.env")
    }

    pub(super) fn member(self, name: &'a str) -> Self {
        match (self.module, self.name, name) {
            ("fs", "", "promises") => Self::module("fs/promises"),
            ("dns", "", "promises") => Self::module("dns/promises"),
            ("fs", "", "constants") => Self::module("fs.constants"),
            ("process" | "@bun", "", "env") | ("@import", "meta", "env") => Self::module("@env"),
            ("@deno", "", "env") => Self::module("@deno.env"),
            ("@import", "", "meta") => Self::new("@import", "meta"),
            ("@import", "meta", "require") => Self::new("@import", "require"),
            ("@function", "", "constructor") => Self::new("", "Function"),
            ("process", "", "mainModule") => Self::module("@process.mainModule"),
            ("process", "", "report") => Self::module("@process.report"),
            ("@process.mainModule", "", "constructor") => {
                Self::module("@process.mainModule.constructor")
            }
            ("@module", "", "constructor") => Self::module("module"),
            ("module", "Module", "_load") => Self::new("module", "_load"),
            ("playwright", "", "chromium" | "firefox" | "webkit") => self,
            (
                "@client",
                "",
                "messages" | "responses" | "chat" | "completions" | "embeddings" | "files"
                | "models" | "rest" | "repos" | "issues" | "pulls" | "users",
            ) => self,
            (module, "", "default") if calls::action(module, "").is_some() => self,
            ("@global", "", name) => global(name),
            ("" | "@unknown" | "@computed", _, "fetch" | "eval" | "Function" | "process") => {
                Self::new("@computed", name)
            }
            ("@computed", _, name) => Self::new("@computed", name),
            (_, member, _) if !member.is_empty() && self.has_unresolved_members() => {
                Self::new("@computed", name)
            }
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
        "Object" => Target::module("@object"),
        "globalThis" | "global" | "window" | "self" => Target::module("@global"),
        "module" => Target::module("@module"),
        "import" => Target::module("@import"),
        "process" => Target::module("process"),
        _ => Target::new("", name),
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Binding<'a> {
    Target(Target<'a>),
    Function(usize),
    EnvironmentAlias(usize),
    Literal(&'a str),
    ObjectUrl(usize),
    UrlHost(usize),
    Path(usize),
    FallbackPath(usize),
    Home,
    StdinJson,
    Transcript,
    Other,
    Ambiguous,
}

impl Binding<'_> {
    pub(super) fn callable(self) -> bool {
        matches!(self, Self::Target(_) | Self::Function(_))
    }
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

    pub(super) fn put(
        &mut self,
        name: &'a str,
        binding: Binding<'a>,
        budget: &mut Budget,
    ) -> Result<(), LimitReached> {
        budget.spend(1)?;
        if self.visible.get(name) == Some(&Binding::Ambiguous) {
            return Ok(());
        }
        let previous = self.visible.insert(name, binding);
        if let Some(scope) = self.scopes.last_mut() {
            scope.push((name, previous));
        }
        Ok(())
    }
}

impl<'a> Reader<'a, '_> {
    fn bind(&mut self, name: &'a str, binding: Binding<'a>) -> Result<(), LimitReached> {
        if let Some(candidates) = &mut self.collecting_bindings {
            candidates.push((name, binding));
            Ok(())
        } else {
            self.bindings.put(name, binding, self.budget)
        }
    }

    pub(super) fn lookup(&mut self, at: usize) -> Result<Option<Binding<'a>>, LimitReached> {
        if let Some(word) = self.syntax.word(at) {
            self.budget.spend(1)?;
            Ok(self.bindings.visible.get(word).copied())
        } else {
            Ok(None)
        }
    }

    pub(super) fn target(&mut self, at: usize) -> Result<(Target<'a>, usize), LimitReached> {
        let (target, after, _) = self.reference(at, 0)?;
        Ok((target, after))
    }

    pub(super) fn reference(
        &mut self,
        at: usize,
        depth: usize,
    ) -> Result<(Target<'a>, usize, usize), LimitReached> {
        let syntax = self.syntax;
        let unknown = Target::module("@unknown");
        if at >= syntax.0.len() || depth == 8 {
            return Ok((unknown, at, at));
        }
        let mut cursor = at + 1;
        let mut origin = at;
        let mut target = if let Some(close) = syntax.close(at, "(") {
            cursor = close + 1;
            let (target, inner) = self.grouped_target(at + 1, close, depth + 1)?;
            origin = inner;
            target
        } else if syntax.is(at, "<") && syntax.call_open(at) > at {
            return self.reference(syntax.call_open(at), depth + 1);
        } else if syntax.is(at, "new") {
            let (target, after, inner) = self.reference(at + 1, depth + 1)?;
            // A constructed socket can already include its .connect member.
            if matches!(target.module, "@socket" | "@client" | "@git") {
                return Ok((target, after, inner));
            }
            unknown
        } else if let Some(name) = syntax.word(at) {
            match self.lookup(at)? {
                Some(Binding::Target(target)) => target,
                Some(Binding::EnvironmentAlias(source)) => {
                    self.unused_environment_aliases.remove(&source);
                    Target::module("@env")
                }
                Some(Binding::Function(_)) => Target::module("@function"),
                Some(Binding::Ambiguous) => Target::module("@computed"),
                Some(_) => unknown,
                None => global(name),
            }
        } else {
            cursor = syntax.next(at);
            unknown
        };
        // Follow only shallow member and loader chains. Nested expressions
        // are still inspected by the main scan.
        for _ in 0..8 {
            if target.is_env() {
                break;
            }
            if syntax.is(cursor, "!") && !syntax.new_line(cursor) {
                cursor += 1;
                continue;
            }
            let open = syntax.call_open(cursor);
            if let Some(end) = syntax.close(open, "(") {
                self.budget.spend(1)?;
                match target.action() {
                    Some(Action::Load) => {
                        let dynamic = target == Target::module("@import");
                        self.load(syntax.arg(open, end, 0), syntax.0[at].line, &mut target);
                        if dynamic
                            && target.is_effectful_namespace()
                            && let Some(("then", after)) = syntax.member(end + 1)
                        {
                            return Ok((Target::new("@import.then", target.module), after, origin));
                        }
                    }
                    Some(Action::BuiltinLoad) => {
                        let name = syntax.single_string(syntax.arg(open, end, 0));
                        target = match name {
                            Some(name) if modules::builtin(name).is_some() => {
                                self.record_import(name, syntax.0[at].line);
                                Target::module(name)
                            }
                            _ => {
                                self.uncertain(
                                    super::Reason::LoadsCodeAtRunTime,
                                    syntax.0[at].line,
                                );
                                unknown
                            }
                        };
                    }
                    Some(Action::RequireFactory) => target = Target::new("", "require"),
                    Some(Action::SocketObject) => target = Target::module("@socket"),
                    Some(Action::OpenHandle) => {
                        if self.collecting_bindings.is_none() {
                            self.open_file(
                                syntax.arg(open, end, 0),
                                syntax.arg(open, end, 1),
                                syntax.0[at].line,
                            )?;
                        }
                        target = Target::module("@filehandle");
                    }
                    Some(Action::GitClient) => target = Target::module("@git"),
                    Some(Action::NetworkClient) => target = Target::module("@client"),
                    None if !target.name.is_empty() && modules::opaque_calls(target.module) => {
                        target = Target::new("@computed", target.name);
                        break;
                    }
                    _ => break,
                }
                cursor = end + 1;
                continue;
            }
            if syntax.is(cursor, "?.") && syntax.is(cursor + 1, "[") {
                cursor += 1;
            }
            if target.computed_receiver() && syntax.is(cursor, "[") {
                break;
            }
            let Some((name, next)) = syntax.member(cursor) else {
                break;
            };
            if matches!(name, "call" | "apply" | "bind") && target.action().is_some() {
                break;
            }
            let member = target.member(name);
            if member.module == "@unknown" && !target.name.is_empty() {
                self.budget.spend(1)?;
                target = if target.action().is_some() {
                    Target::new("@computed", name)
                } else {
                    member
                };
            } else {
                target = member;
            }
            cursor = next;
        }
        Ok((target, cursor, origin))
    }

    fn grouped_target(
        &mut self,
        start: usize,
        close: usize,
        depth: usize,
    ) -> Result<(Target<'a>, usize), LimitReached> {
        let syntax = self.syntax;
        let mut last = start;
        let mut cursor = start;
        while cursor < close {
            self.budget.spend(1)?;
            if syntax.is(cursor, ",") {
                last = cursor + 1;
            }
            cursor = syntax.next(cursor);
        }
        let last = last + usize::from(syntax.is(last, "await"));
        if last < close {
            let (target, after, origin) = self.reference(last, depth)?;
            if after == close || syntax.is(after, "as") || syntax.is(after, "satisfies") {
                return Ok((target, origin));
            }
            if target.action().is_none()
                && syntax.close(syntax.call_open(after), "(") == close.checked_sub(1)
                && syntax.close(syntax.call_open(close + 1), "(").is_some()
            {
                return Ok((Target::module("@computed"), origin));
            }
            if syntax.function_expression(last) {
                return Ok((Target::module("@function"), last));
            }
        }
        Ok((Target::module("@unknown"), start))
    }

    fn load(&mut self, args: std::ops::Range<usize>, line: usize, target: &mut Target<'a>) {
        if let Some(module) = self.syntax.single_string(args) {
            self.record_import(module, line);
            *target = Target::module(module);
        } else {
            self.uncertain(super::Reason::LoadsCodeAtRunTime, line);
            *target = Target::module("@unknown");
        }
    }

    fn object_url_property(&mut self, start: usize) -> Result<Option<usize>, LimitReached> {
        let syntax = self.syntax;
        let Some(close) = syntax
            .close(start, "{")
            .filter(|close| syntax.ends_expression(close + 1))
        else {
            return Ok(None);
        };
        self.budget.spend(close - start)?;
        let mut url = None;
        for field in syntax.range_arg(start, close) {
            let Some(name) = syntax
                .atom(field.start)
                .filter(|_| syntax.is(field.start + 1, ":"))
            else {
                return Ok(None);
            };
            if name == "url" {
                if url.is_some() || syntax.single_string(field.start + 2..field.end).is_none() {
                    return Ok(None);
                }
                url = Some(field.start + 2);
            }
        }
        Ok(url)
    }

    pub(super) fn forget_target(&mut self, name: &'a str) -> Result<(), LimitReached> {
        let replacement = match self.bindings.visible.get(name) {
            Some(Binding::EnvironmentAlias(_)) => Binding::Ambiguous,
            Some(Binding::Target(target)) if target.is_env() => Binding::Ambiguous,
            Some(Binding::ObjectUrl(_)) => Binding::Other,
            Some(binding) if binding.callable() => Binding::Other,
            _ => return Ok(()),
        };
        self.bindings.put(name, replacement, self.budget)
    }

    pub(super) fn assignment(&mut self, at: usize, name: &'a str) -> Result<(), LimitReached> {
        let syntax = self.syntax;
        let start = at + 2;
        if !syntax.starts_statement(at) {
            return self.forget_target(name);
        }
        let (target, after, origin) = self.reference(start, 0)?;
        if target.is_effectful_namespace() && syntax.ends_expression(after) {
            self.handled_references.insert(origin);
            self.handled_references.insert(start);
            self.bindings
                .put(name, Binding::Target(target), self.budget)
        } else {
            self.forget_target(name)
        }
    }

    pub(super) fn declaration(&mut self, at: usize) -> Result<Option<usize>, LimitReached> {
        let syntax = self.syntax;
        let mut next = if syntax.is(at, "export") {
            self.reexport(at)
        } else if syntax.is(at, "import") && !syntax.is(at + 1, "(") && !syntax.is(at + 1, ".") {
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

    pub(super) fn variable(
        &mut self,
        pattern: usize,
        constant: bool,
    ) -> Result<usize, LimitReached> {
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
        let (target, after, origin) = self.reference(rhs, 0)?;
        let initializer_end = syntax.declaration_end(start);
        if syntax.is(initializer_end, ",") {
            self.declaration_commas.insert(initializer_end, constant);
        }
        let binding = if target.is_env() && syntax.ends_expression(after) {
            if syntax.is(pattern, "{") {
                self.handled_references.insert(origin);
                Binding::Target(target)
            } else if self.collecting_bindings.is_none() {
                self.handled_references.insert(origin);
                self.unused_environment_aliases.insert(origin);
                Binding::EnvironmentAlias(origin)
            } else {
                Binding::Other
            }
        } else if target.is_env()
            && syntax
                .member(after)
                .is_some_and(|(name, end)| name == "HOME" && syntax.ends_expression(end))
            || target == Target::new("os", "homedir")
                && syntax.close(after, "(") == Some(after + 1)
                && syntax.ends_expression(after + 2)
        {
            Binding::Home
        } else if constant
            && self
                .stdin_json_end(rhs)?
                .is_some_and(|end| syntax.ends_expression(end))
        {
            Binding::StdinJson
        } else if constant
            && self
                .transcript_path_end(rhs)?
                .is_some_and(|end| syntax.ends_expression(end))
        {
            Binding::Transcript
        } else if let Some(text) = syntax
            .literal(rhs)
            .filter(|_| syntax.ends_expression(rhs + 1))
        {
            Binding::Literal(text)
        } else if constant && let Some(url) = self.object_url_property(rhs)? {
            Binding::ObjectUrl(url)
        } else if constant
            && self.collecting_bindings.is_none()
            && target == Target::new("path", "join")
            && let Some(end) = syntax.close(after, "(")
            && syntax.ends_expression(end + 1)
            && let Some(path) = self.path(rhs..end + 1, 0)?
        {
            self.constant_paths.insert(rhs, path.into_owned());
            Binding::Path(rhs)
        } else if constant
            && self.collecting_bindings.is_none()
            && let Some(end) = self.fallback_path_end(rhs, target, after)?
            && let Some(path) = self.resolve_path(rhs..end, 0, true)?
        {
            self.constant_paths.insert(rhs, path.into_owned());
            Binding::FallbackPath(rhs)
        } else if constant
            && self.collecting_bindings.is_none()
            && let Some(end) = syntax.url_initializer_end(rhs, initializer_end)
            && let Some(host) = self.literal_url_host(rhs..end)?
        {
            self.constant_urls.insert(rhs, host);
            Binding::UrlHost(rhs)
        } else if syntax.is(rhs, "new") && syntax.is(rhs + 1, "XMLHttpRequest") {
            Binding::Target(Target::module("@xhr"))
        } else if syntax.function_expression(rhs) {
            Binding::Target(Target::module("@function"))
        } else if syntax.ends_expression(after)
            && target.module != "@unknown"
            && (target.name.is_empty() && !target.module.is_empty()
                || target.action().is_some()
                || target.has_unresolved_members())
        {
            if target.is_effectful_namespace()
                || (target.action().is_some()
                    && syntax.close(syntax.call_open(after), "(").is_none())
            {
                self.handled_references.insert(origin);
                self.handled_references.insert(rhs);
            }
            Binding::Target(target)
        } else {
            Binding::Other
        };

        if let Some(name) = syntax.word(pattern) {
            // Keep straightforward callable aliases until they are reassigned.
            // Only propagate literal values from constant declarations.
            let binding = if constant
                || matches!(binding, Binding::Target(_) | Binding::EnvironmentAlias(_))
            {
                binding
            } else {
                Binding::Other
            };
            self.bind(name, binding)?;
        } else if let Some(close) = syntax.close(pattern, "{") {
            self.destructure(pattern, close, binding, syntax.0[rhs].line)?;
            return Ok(pattern);
        }
        Ok(start)
    }

    pub(super) fn static_import(&mut self, at: usize) -> Result<usize, LimitReached> {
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
                self.bind(name, Binding::Target(target))?;
            }
            if let Some((open, close)) = named {
                self.destructure(open, close, Binding::Target(target), line)?;
            }
        }
        Ok(cursor + 2)
    }

    fn reexport(&mut self, at: usize) -> usize {
        let syntax = self.syntax;
        let start = at + 1 + usize::from(syntax.is(at + 1, "type"));
        let from = if syntax.is(start, "*") {
            start + if syntax.is(start + 1, "as") { 3 } else { 1 }
        } else if let Some(close) = syntax.close(start, "{") {
            close + 1
        } else {
            return at;
        };
        if syntax.is(from, "from")
            && let Some(module) = syntax.literal(from + 1)
        {
            if start == at + 1 {
                self.record_import(module, syntax.0[at].line);
            }
            return from + 2;
        }
        at
    }

    pub(super) fn record_import(&mut self, module: &str, line: usize) {
        if self.collecting_bindings.is_some() {
            return;
        }
        if super::local_import(module) || module.starts_with(['/', '\\']) {
            self.import_edge(module, line);
        } else if module.starts_with("data:") {
            self.uncertain(super::Reason::ComputedAccess, line);
        } else if module.starts_with("https://") || module.starts_with("http://") {
            self.uncertain(super::Reason::DownloadsAndRuns, line);
        } else if let Some(class) = modules::builtin(module) {
            if class == Module::Unknown {
                self.uncertain(super::Reason::UnknownPackage, line);
            }
        } else {
            if module == "dotenv/config" {
                self.read_default_env(line);
            }
            self.edge(
                module,
                line,
                EdgeKind::JavaScriptPackage {
                    known: modules::classify(module) != Module::Unknown,
                },
            );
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
                at + 2
            } else {
                at
            };
            let member = match binding {
                Binding::Target(target) if target.is_env() => {
                    self.output.findings.read_environment(name, self.file, line);
                    Binding::Other
                }
                Binding::Target(target) => Binding::Target(target.member(name)),
                _ => Binding::Other,
            };
            if let Some(name) = syntax.word(local) {
                self.handled_references.insert(local);
                self.bind(name, member)?;
            }
        }
        Ok(())
    }
}

impl Syntax<'_> {
    fn function_expression(self, at: usize) -> bool {
        if self.is(at + 1, "=>") {
            return true;
        }
        let head = at + usize::from(self.is(at, "async"));
        self.is(head, "function")
            || self.is(head + 1, "=>")
            || self
                .close(head, "(")
                .is_some_and(|end| self.is(end + 1, "=>"))
    }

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

    fn declaration_end(self, mut at: usize) -> usize {
        let start = at;
        while at < self.0.len() {
            if self.is(at, ",") {
                break;
            }
            if [";", ")", "}", "]"].iter().any(|word| self.is(at, word))
                || self.starts_declaration(at)
                || (at > start && self.new_line(at) && self.ends_expression(at))
            {
                break;
            }
            at = self.next(at);
        }
        at
    }

    fn url_initializer_end(self, start: usize, initializer_end: usize) -> Option<usize> {
        let mut at = start;
        if self.0.get(at)?.template_start && self.is(at + 1, "\u{24}{") {
            while let Some(close) = self.close(at + 1, "\u{24}{") {
                at = close + 1;
            }
            at += 1;
        } else if self.is(at, "new") && self.is(at + 1, "URL") {
            at = self.close(at + 2, "(")? + 1;
        } else if self.literal(at).is_some() && self.is(at + 1, "+") && initializer_end > at + 2 {
            at = initializer_end;
        } else {
            return None;
        }
        self.ends_expression(at).then_some(at)
    }

    pub(super) fn starts_statement(self, at: usize) -> bool {
        at == 0
            || [";", "{", "}"].iter().any(|token| self.is(at - 1, token))
            || (self.new_line(at)
                && (self.atom(at - 1).is_some()
                    || [")", "]"].iter().any(|token| self.is(at - 1, token))))
    }

    pub(super) fn ends_expression(self, at: usize) -> bool {
        if at >= self.0.len()
            || [",", ";", ")", "}", "]", "as", "satisfies"]
                .iter()
                .any(|word| self.is(at, word))
        {
            return true;
        }
        self.new_line(at)
            && ![
                "(", "[", ".", "?.", "+", "-", "*", "/", "?", ":", "&&", "||", "??",
            ]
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
