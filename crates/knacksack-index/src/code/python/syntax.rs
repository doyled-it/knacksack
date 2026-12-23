use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

use super::{
    Budget, Edge, LimitReached,
    imports::known_import,
    lexer::{Kind, Token},
    shell::EdgeKind,
    shell::MAX_DEPTH,
    table,
};

pub(super) struct Tokens<'a>(pub Vec<Token<'a>>);

impl<'a> Tokens<'a> {
    pub fn name(&self, index: usize) -> Option<&'a str> {
        match self.0.get(index)?.kind {
            Kind::Name(name) => Some(name),
            _ => None,
        }
    }

    pub fn mark(&self, index: usize, mark: u8) -> bool {
        self.0
            .get(index)
            .is_some_and(|token| matches!(token.kind, Kind::Mark(found) if found == mark))
    }

    pub fn close(&self, index: usize) -> Option<usize> {
        self.0.get(index)?.pair.filter(|close| *close > index)
    }

    pub fn next(&self, index: usize) -> usize {
        self.close(index).unwrap_or(index) + 1
    }

    pub fn chain(&self, start: usize) -> usize {
        let mut end = start + 1;
        while self.mark(end, b'.') && self.name(end + 1).is_some() {
            end += 2;
        }
        end
    }

    pub fn dotted(&self, start: usize, end: usize) -> String {
        (start..end)
            .step_by(2)
            .filter_map(|at| self.name(at))
            .collect::<Vec<_>>()
            .join(".")
    }

    pub fn arguments(&self, open: usize) -> Arguments<'_, 'a> {
        Arguments {
            tokens: self,
            at: open + 1,
            end: self.close(open).unwrap_or(open),
        }
    }
}

pub(super) struct Arguments<'s, 'a> {
    tokens: &'s Tokens<'a>,
    at: usize,
    end: usize,
}

impl<'a> Iterator for Arguments<'_, 'a> {
    type Item = (Option<&'a str>, Range<usize>);

    fn next(&mut self) -> Option<Self::Item> {
        if self.at >= self.end {
            return None;
        }
        let start = self.at;
        let mut end = start;
        while end < self.end && !self.tokens.mark(end, b',') {
            end = self.tokens.next(end);
        }
        self.at = end + 1;
        let key = self
            .tokens
            .name(start)
            .filter(|_| self.tokens.mark(start + 1, b'='));
        Some((key, start + if key.is_some() { 2 } else { 0 }..end))
    }
}

struct Alias {
    at: usize,
    name: String,
    opaque: bool,
}

#[derive(Default)]
struct AliasHistory {
    entries: Vec<Alias>,
    conflicting: bool,
}

#[derive(Default)]
struct Locals<'a> {
    aliases: BTreeMap<&'a str, AliasHistory>,
    assignments: BTreeMap<&'a str, Option<Range<usize>>>,
    data_assignments: BTreeMap<&'a str, Option<usize>>,
    reference_names: BTreeSet<&'a str>,
    rebound: BTreeSet<&'a str>,
}

#[derive(Default)]
pub(super) struct Bindings<'a> {
    scopes: Vec<(usize, Locals<'a>)>,
    scope_at: BTreeMap<usize, usize>,
    assignment_values: BTreeMap<usize, &'a str>,
    imports: BTreeMap<usize, usize>,
    foreign_imports: BTreeSet<usize>,
    star_imports: BTreeSet<usize>,
    definitions: BTreeMap<usize, Definition<'a>>,
    module_coroutines: BTreeMap<&'a str, Option<usize>>,
}

pub(super) struct Definition<'a> {
    pub body: usize,
    pub names: BTreeSet<&'a str>,
}

impl<'a> Bindings<'a> {
    pub fn collect(
        &mut self,
        tokens: &Tokens<'a>,
        file: &str,
        edges: &mut Vec<Edge>,
        budget: &mut Budget,
    ) -> Result<(), LimitReached> {
        let mut at = 0;
        let mut start = true;
        self.scopes.push((0, Locals::default()));
        let mut scope = 0;
        let mut functions = Vec::new();
        let mut pending: Option<(usize, usize)> = None;
        while at < tokens.0.len() {
            budget.spend(1)?;
            let token = &tokens.0[at];
            if let Some((body, header)) = pending
                && at == body
            {
                if functions.len() >= MAX_DEPTH {
                    return Err(LimitReached);
                }
                let child = self.scopes.len();
                self.scopes.push((scope, Locals::default()));
                functions.push((token.line, tokens.0[header].indent, !tokens.mark(at, b'\n')));
                scope = child;
                self.scope_at.insert(at, scope);
                pending = None;
                start = true;
            }
            if start && !tokens.mark(at, b'\n') {
                let previous = scope;
                while functions.last().is_some_and(|&(line, indent, inline)| {
                    token.line != line && (inline || token.indent <= indent)
                }) {
                    functions.pop();
                    scope = self.scopes[scope].0;
                }
                if scope != previous {
                    self.scope_at.insert(at, scope);
                }
            }
            if start || (at > 0 && tokens.mark(at - 1, b':')) {
                match tokens.name(at) {
                    Some("import" | "from") => {
                        let end = statement_end(tokens, at);
                        budget.spend(end - at)?;
                        self.imports.insert(at, end);
                        self.import(tokens, at..end, scope, file, edges, budget)?;
                        at = end;
                        continue;
                    }
                    Some("def") => {
                        if let Some(definition) = definition(tokens, at) {
                            if scope == 0
                                && let Some(name) = tokens.name(at + 1)
                            {
                                let asynchronous = at > 0 && tokens.name(at - 1) == Some("async");
                                self.module_coroutines
                                    .entry(name)
                                    .and_modify(|previous| *previous = None)
                                    .or_insert(asynchronous.then_some(at));
                            }
                            pending = Some((definition.body, at));
                            self.definitions.insert(at, definition);
                        }
                    }
                    _ => {}
                }
            }
            if let Some(name) = tokens.name(at)
                && !at
                    .checked_sub(1)
                    .is_some_and(|prev| tokens.mark(prev, b'.'))
            {
                self.assignment(tokens, at, name, start, scope);
            }
            if tokens.name(at) == Some("with") && tokens.name(at + 1).is_some() {
                let open = tokens.chain(at + 1);
                if tokens.mark(open, b'(')
                    && let Some(close) = tokens.close(open)
                    && tokens.name(close + 1) == Some("as")
                    && let Some(name) = tokens.name(close + 2)
                    && tokens.mark(close + 3, b':')
                {
                    self.scopes[scope].1.rebound.insert(name);
                    self.scopes[scope].1.data_assignments.insert(name, None);
                    self.scopes[scope]
                        .1
                        .assignments
                        .entry(name)
                        .and_modify(|value| *value = None)
                        .or_insert(Some(at + 1..close + 1));
                    at = close + 3;
                    continue;
                }
            }
            start = tokens.mark(at, b'\n')
                || tokens.mark(at, b';')
                || (start && tokens.name(at) == Some("async"));
            at += 1;
        }
        Ok(())
    }

    fn assignment(
        &mut self,
        tokens: &Tokens<'a>,
        at: usize,
        name: &'a str,
        start: bool,
        scope: usize,
    ) {
        let next = at + 1;
        let equals = if start && tokens.mark(next, b':') {
            annotation_end(tokens, next + 1)
        } else {
            next
        };
        let ordinary = start && tokens.mark(equals, b'=');
        let augmented = matches!(
            tokens.0.get(next).map(|token| &token.kind),
            Some(Kind::Mark(
                b'+' | b'-' | b'*' | b'/' | b'%' | b'|' | b'&' | b'^' | b'@'
            ))
        ) && tokens.mark(next + 1, b'=');
        let subscript = tokens.mark(next, b'[')
            && tokens
                .close(next)
                .is_some_and(|close| tokens.mark(close + 1, b'='));
        let mutation = tokens.mark(next, b'.')
            && tokens.mark(next + 2, b'(')
            && matches!(
                tokens.name(next + 1),
                Some(
                    "append"
                        | "extend"
                        | "insert"
                        | "remove"
                        | "pop"
                        | "clear"
                        | "sort"
                        | "reverse"
                )
            );
        let iteration = at.checked_sub(1).is_some_and(|prev| {
            matches!(tokens.name(prev), Some("for" | "as"))
                || (tokens.name(prev) == Some("del")
                    && !tokens.mark(next, b'.')
                    && !tokens.mark(next, b'['))
        });
        if ordinary || augmented || iteration {
            self.scopes[scope].1.rebound.insert(name);
        }
        if ordinary {
            let end = statement_end(tokens, equals + 1);
            let rhs = equals + 1;
            let chain = tokens.chain(rhs);
            let plain_data = tokens.mark(rhs, b'{') && tokens.close(rhs) == end.checked_sub(1)
                || self.json_load(tokens, rhs, chain, end);
            self.scopes[scope]
                .1
                .data_assignments
                .entry(name)
                .and_modify(|first| {
                    if !plain_data {
                        *first = None;
                    }
                })
                .or_insert(plain_data.then_some(at));
            if tokens.name(rhs).is_some()
                && (chain == end
                    || (tokens.mark(chain, b'(') && tokens.close(chain) == end.checked_sub(1)))
            {
                self.assignment_values.insert(rhs, name);
                self.scopes[scope].1.reference_names.insert(name);
            }
            self.scopes[scope]
                .1
                .assignments
                .entry(name)
                .and_modify(|value| *value = None)
                .or_insert(Some(equals + 1..end));
        } else if augmented || subscript || mutation || iteration {
            self.scopes[scope].1.assignments.insert(name, None);
            if augmented || iteration {
                self.scopes[scope].1.data_assignments.insert(name, None);
            }
        }
    }

    fn json_load(&self, tokens: &Tokens<'_>, start: usize, open: usize, end: usize) -> bool {
        if !tokens.mark(open, b'(') || tokens.close(open) != end.checked_sub(1) {
            return false;
        }
        let Some(name) = tokens.name(start) else {
            return false;
        };
        let Some(alias) = self
            .imported_name(name, start)
            .filter(|_| !self.conflicting(name, start))
        else {
            return false;
        };
        let loader = match alias.name.as_str() {
            "json" => open == start + 3 && matches!(tokens.name(start + 2), Some("load" | "loads")),
            "json.load" | "json.loads" => open == start + 1,
            _ => false,
        };
        if !loader {
            return false;
        }
        let mut args = tokens.arguments(open);
        matches!(args.next(), Some((None, _))) && args.next().is_none()
    }

    pub fn data_mapping(&self, name: &str, at: usize) -> bool {
        self.imported_name(name, at).is_none()
            && self.locals(name, self.scope(at)).is_some_and(|local| {
                local
                    .data_assignments
                    .get(name)
                    .is_some_and(|first| first.is_some_and(|first| first < at))
            })
    }

    pub fn imported_spelling(&self, name: &str, at: usize) -> Option<&str> {
        self.imported_name(name, at)
            .map(|alias| alias.name.as_str())
    }

    pub fn constant(&self, name: &str, at: usize) -> Option<Range<usize>> {
        self.locals(name, self.scope(at))?
            .assignments
            .get(name)?
            .as_ref()
            .filter(|range| range.end <= at)
            .cloned()
    }

    pub fn import_end(&self, at: usize) -> Option<usize> {
        self.imports.get(&at).copied()
    }

    pub fn star_import(&self, at: usize) -> bool {
        self.star_imports.contains(&at)
    }

    pub fn foreign_import(&self, at: usize) -> bool {
        self.foreign_imports.contains(&at)
    }

    pub fn imported_module(&self, name: &str, at: usize) -> bool {
        self.imported_name(name, at)
            .is_some_and(|alias| !alias.opaque)
    }

    pub fn opaque_import(&self, name: &str, at: usize) -> bool {
        self.imported_name(name, at)
            .is_some_and(|alias| alias.opaque)
    }

    pub fn conflicting(&self, name: &str, at: usize) -> bool {
        let scope = self.scope(at);
        let Some(locals) = self.locals(name, scope) else {
            return false;
        };
        let aliases = locals.aliases.get(name);
        let assigned = locals.assignments.get(name);
        aliases.is_some_and(|history| {
            (scope != 0 && history.conflicting) || locals.rebound.contains(name)
        }) || matches!(assigned, Some(None)) && locals.reference_names.contains(name)
    }

    pub fn explicit_module_rebind(&self, name: &str, at: usize) -> Option<usize> {
        // A straight-line module reassignment is visible at this call site.
        // A function body may run while any of its outer bindings are active.
        if self.scope(at) == 0 {
            return self.reference(name, at).map(|rhs| rhs.end - 1);
        }
        None
    }

    pub fn reference(&self, name: &str, at: usize) -> Option<Range<usize>> {
        let scope = self.scope(at);
        let rhs = self.locals(name, scope)?.assignments.get(name)?.as_ref()?;
        if (scope != 0 || rhs.end <= at)
            && self.assignment_values.contains_key(&rhs.start)
            && self
                .imported_name(name, at)
                .is_none_or(|alias| alias.at < rhs.start)
        {
            return Some(rhs.clone());
        }
        None
    }

    pub fn assignment_value(&self, start: usize, end: usize) -> bool {
        self.assignment_values
            .get(&start)
            .and_then(|name| self.scopes[self.scope(start)].1.assignments.get(name))
            .is_some_and(|range| range.as_ref() == Some(&(start..end)))
    }

    pub fn definition(&self, at: usize) -> Option<&Definition<'a>> {
        self.definitions.get(&at)
    }

    pub(super) fn local_coroutine(&self, name: &str, at: usize) -> bool {
        let module = &self.scopes[0].1;
        self.scope(at) == 0
            && self
                .module_coroutines
                .get(name)
                .is_some_and(|definition| definition.is_some_and(|definition| definition < at))
            && !module.aliases.contains_key(name)
            && !module.assignments.contains_key(name)
            && !module.rebound.contains(name)
    }

    pub fn resolved<'s>(
        &'s self,
        tokens: &Tokens<'a>,
        start: usize,
        end: usize,
        budget: &mut Budget,
    ) -> Result<Cow<'s, str>, LimitReached>
    where
        'a: 's,
    {
        budget.spend(1)?;
        let first = tokens.name(start).unwrap_or_default();
        let prefix = self
            .imported_name(first, start)
            .map_or(first, |alias| alias.name.as_str());
        if end == start + 1 {
            return Ok(Cow::Borrowed(prefix));
        }
        budget.spend(prefix.len())?;
        let mut result = prefix.to_owned();
        for at in (start + 2..end).step_by(2) {
            let name = tokens.name(at).unwrap_or_default();
            budget.spend(name.len() + 1)?;
            result.push('.');
            result.push_str(name);
        }
        Ok(Cow::Owned(result))
    }

    fn scope(&self, at: usize) -> usize {
        self.scope_at
            .range(..=at)
            .next_back()
            .map_or(0, |(_, &scope)| scope)
    }

    fn locals(&self, name: &str, mut scope: usize) -> Option<&Locals<'a>> {
        loop {
            let (parent, local) = &self.scopes[scope];
            if local.aliases.contains_key(name) || local.assignments.contains_key(name) {
                return Some(local);
            }
            if scope == 0 {
                return None;
            }
            scope = *parent;
        }
    }

    fn imported_name(&self, local: &str, at: usize) -> Option<&Alias> {
        let scope = self.scope(at);
        let history = &self.locals(local, scope)?.aliases.get(local)?.entries;
        if scope != 0 {
            return history.first();
        }
        let before = history.partition_point(|entry| entry.at < at);
        history.get(before.checked_sub(1)?)
    }

    fn add_alias(&mut self, scope: usize, local: &'a str, alias: Alias) {
        let history = self.scopes[scope].1.aliases.entry(local).or_default();
        history.conflicting |= history
            .entries
            .first()
            .is_some_and(|entry| entry.name != alias.name || entry.opaque != alias.opaque);
        history.entries.push(alias);
    }

    fn import(
        &mut self,
        tokens: &Tokens<'a>,
        range: Range<usize>,
        scope: usize,
        file: &str,
        edges: &mut Vec<Edge>,
        budget: &mut Budget,
    ) -> Result<(), LimitReached> {
        let Range { start, end } = range;
        let mut at = start + 1;
        let mut module = String::new();
        let mut relative = 0;
        if tokens.name(start) == Some("from") {
            while tokens.mark(at, b'.') {
                relative += 1;
                at += 1;
            }
            if tokens.name(at) != Some("import") && tokens.name(at).is_some() {
                let end = tokens.chain(at);
                module = tokens.dotted(at, end);
                at = end;
            }
            if tokens.name(at) != Some("import") {
                return Ok(());
            }
            at += 1;
            if !module.is_empty() {
                budget.spend(module.len() + relative)?;
                edges.push(import_edge(
                    &module,
                    relative,
                    file,
                    tokens.0[start].line,
                    relative > 0,
                ));
            }
        }
        if tokens.mark(at, b'(') {
            at += 1;
        }
        if relative == 0 && table::foreign_module(&module) {
            self.foreign_imports.insert(start);
        }
        if tokens.mark(at, b'*') {
            budget.spend(1)?;
            self.star_imports.insert(start);
            if relative == 0 {
                for (member, resolved) in table::exports(&module) {
                    if member != "*" && !member.contains('.') {
                        self.add_alias(
                            scope,
                            member,
                            Alias {
                                at: start,
                                name: resolved.into(),
                                opaque: false,
                            },
                        );
                    }
                }
            }
        }
        while at < end {
            let Some(first) = tokens.name(at) else { break };
            let name_end = tokens.chain(at);
            let name = tokens.dotted(at, name_end);
            at = name_end;
            let alias = if tokens.name(at) == Some("as") {
                at += 2;
                tokens.name(at - 1)
            } else {
                None
            };
            if relative > 0 {
                budget.spend(module.len() + name.len() + relative)?;
                if module.is_empty() {
                    edges.push(import_edge(
                        &name,
                        relative,
                        file,
                        tokens.0[start].line,
                        true,
                    ));
                } else {
                    edges.push(import_edge(
                        &format!("{module}.{name}"),
                        relative,
                        file,
                        tokens.0[start].line,
                        false,
                    ));
                }
            } else {
                if module.is_empty() {
                    budget.spend(name.len())?;
                    edges.push(import_edge(&name, 0, file, tokens.0[start].line, false));
                    if table::foreign_module(&name) {
                        self.foreign_imports.insert(start);
                    }
                } else {
                    budget.spend(module.len() + name.len())?;
                    edges.push(import_member_edge(
                        &module,
                        &name,
                        file,
                        tokens.0[start].line,
                    ));
                }
            }
            let opaque = relative > 0
                || !known_import(&if module.is_empty() {
                    name.replace('.', "/")
                } else {
                    module.replace('.', "/")
                });
            let resolved = if relative > 0 {
                first.into()
            } else if !module.is_empty() {
                budget.spend(module.len() + name.len())?;
                format!("{module}.{name}")
            } else if alias.is_some() {
                name
            } else {
                first.into()
            };
            self.add_alias(
                scope,
                alias.unwrap_or(first),
                Alias {
                    at: start,
                    name: resolved,
                    opaque,
                },
            );
            if !tokens.mark(at, b',') {
                break;
            }
            at += 1;
        }
        Ok(())
    }
}

fn statement_end(tokens: &Tokens<'_>, mut at: usize) -> usize {
    while at < tokens.0.len() && !tokens.mark(at, b'\n') && !tokens.mark(at, b';') {
        at = tokens.next(at);
    }
    at
}

fn annotation_end(tokens: &Tokens<'_>, mut at: usize) -> usize {
    while at < tokens.0.len() && !b"=;\n".iter().any(|mark| tokens.mark(at, *mark)) {
        at = tokens.next(at);
    }
    at
}

fn definition<'a>(tokens: &Tokens<'a>, at: usize) -> Option<Definition<'a>> {
    let open = at + 2;
    if !tokens.mark(open, b'(') {
        return None;
    }
    let mut colon = tokens.close(open)? + 1;
    while colon < tokens.0.len() && !tokens.mark(colon, b':') && !tokens.mark(colon, b'\n') {
        colon = tokens.next(colon);
    }
    if !tokens.mark(colon, b':') {
        return None;
    }
    let names = tokens
        .arguments(open)
        .filter_map(|(key, range)| {
            key.or_else(|| {
                let mut start = range.start;
                while start < range.end && tokens.mark(start, b'*') {
                    start += 1;
                }
                tokens.name(start).filter(|_| start < range.end)
            })
        })
        .collect();
    Some(Definition {
        body: colon + 1,
        names,
    })
}

pub(super) fn import_edge(
    module: &str,
    levels: usize,
    file: &str,
    line: usize,
    required: bool,
) -> Edge {
    let prefix = match levels {
        0 => String::new(),
        1 => "./".into(),
        _ => "../".repeat(levels - 1),
    };
    Edge {
        path: prefix + &module.replace('.', "/"),
        file: file.into(),
        line,
        kind: EdgeKind::PythonImport { required },
    }
}

pub(super) fn import_member_edge(module: &str, member: &str, file: &str, line: usize) -> Edge {
    Edge {
        path: format!("{module}.{member}").replace('.', "/"),
        file: file.into(),
        line,
        kind: EdgeKind::PythonImportMember,
    }
}
