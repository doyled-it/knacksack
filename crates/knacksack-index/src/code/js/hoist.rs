use super::{BTreeMap, BTreeSet, Binding, Budget, LimitReached, Reader, Syntax, Target};

type Bindings<'a> = BTreeMap<&'a str, Binding<'a>>;
pub(super) type ScopeBindings<'a> = BTreeMap<usize, Bindings<'a>>;

const MODULE: usize = usize::MAX;

impl<'a> Reader<'a, '_> {
    pub(super) fn collect_hoisted_bindings(&mut self) -> Result<(), (LimitReached, usize)> {
        let syntax = self.syntax;
        let mut scopes = ScopeBindings::new();
        let mut assignments = BTreeSet::new();
        let mut braces = Vec::new();
        let mut functions = Vec::new();
        let mut typed_bodies = BTreeSet::new();
        let mut commas = BTreeMap::new();
        let mut at = 0;
        while let Some(token) = syntax.0.get(at) {
            self.budget.spend(1).map_err(|limit| (limit, token.line))?;
            if braces.last() == Some(&at) {
                braces.pop();
            }
            if functions.last().is_some_and(|&(_, close)| close == at) {
                functions.pop();
            }
            if let Some(close) = syntax.close(at, "{") {
                braces.push(close);
                if typed_bodies.remove(&at) || syntax.function_body(at) {
                    functions.push((at, close));
                }
            }
            if syntax.is(at, ")") && syntax.is(at + 1, ":") && syntax.function_parameters_end(at) {
                let body = syntax
                    .function_body_start(at, self.budget)
                    .map_err(|limit| (limit, token.line))?;
                if syntax.is(body, "{") {
                    typed_bodies.insert(body);
                }
            }
            let scope = functions.last().map_or(MODULE, |&(body, _)| body);
            let module_level = braces.is_empty();
            let variable = if let Some((scope, constant)) = commas.remove(&at) {
                Some((scope, constant))
            } else if syntax.is(at, "var") {
                Some((scope, false))
            } else if module_level && (syntax.is(at, "let") || syntax.is(at, "const")) {
                Some((MODULE, syntax.is(at, "const")))
            } else {
                None
            };
            if let Some((scope, constant)) = variable {
                self.collecting_bindings = Some(Vec::new());
                let next = self
                    .variable(at + 1, constant)
                    .map_err(|limit| (limit, token.line))?;
                for (comma, constant) in std::mem::take(&mut self.declaration_commas) {
                    commas.insert(comma, (scope, constant));
                }
                for (name, binding) in self.collecting_bindings.take().into_iter().flatten() {
                    insert(scopes.entry(scope).or_default(), name, binding);
                }
                at = next.max(at + 1);
                continue;
            }
            if module_level
                && syntax.is(at, "import")
                && !syntax.is(at + 1, "(")
                && !syntax.is(at + 1, ".")
            {
                self.collecting_bindings = Some(Vec::new());
                let next = self
                    .static_import(at)
                    .map_err(|limit| (limit, token.line))?;
                for (name, binding) in self.collecting_bindings.take().into_iter().flatten() {
                    insert(scopes.entry(MODULE).or_default(), name, binding);
                }
                if next > at {
                    at = next;
                    continue;
                }
            }
            if syntax.is(at, "function")
                && (syntax.starts_statement(at)
                    || at
                        .checked_sub(1)
                        .is_some_and(|prev| syntax.is(prev, "export") || syntax.is(prev, "async")))
                && let Some(name) = syntax.word(at + 1 + usize::from(syntax.is(at + 1, "*")))
            {
                insert(
                    scopes.entry(scope).or_default(),
                    name,
                    Binding::Function(at),
                );
            }
            if syntax.starts_statement(at)
                && syntax.is(at + 1, "=")
                && let Some(name) = syntax.word(at)
            {
                assignments.insert((scope, name));
            }
            at += 1;
        }
        for (scope, name) in assignments {
            if let Some(binding) = scopes
                .get_mut(&scope)
                .and_then(|bindings| bindings.get_mut(name))
                && binding.callable()
            {
                *binding = Binding::Ambiguous;
            }
        }
        self.keep_direct_functions(&mut scopes)?;
        self.collect_process_defaults(&scopes, MODULE)
            .map_err(|limit| (limit, syntax.0.first().map_or(1, |token| token.line)))?;
        for bindings in scopes.values_mut() {
            // Keep literal propagation source ordered. This pass is only for
            // callable bindings, module namespaces and conflicting definitions.
            bindings.retain(|_, binding| binding.callable() || *binding == Binding::Ambiguous);
        }
        self.output = Default::default();
        self.handled_references.clear();
        self.hoisted = scopes;
        self.enter_hoisted_scope(MODULE)
            .map_err(|limit| (limit, syntax.0.first().map_or(1, |token| token.line)))
    }

    pub(super) fn enter_hoisted_scope(&mut self, scope: usize) -> Result<(), LimitReached> {
        for (name, binding) in self.hoisted.remove(&scope).into_iter().flatten() {
            self.bindings.put(name, binding, self.budget)?;
        }
        Ok(())
    }

    fn keep_direct_functions(
        &mut self,
        scopes: &mut ScopeBindings<'a>,
    ) -> Result<(), (LimitReached, usize)> {
        let mut direct: BTreeSet<_> = scopes
            .values()
            .flat_map(|bindings| bindings.iter())
            .filter_map(|(&name, binding)| matches!(binding, Binding::Function(_)).then_some(name))
            .collect();
        for (at, token) in self.syntax.0.iter().enumerate() {
            if direct.is_empty() {
                break;
            }
            self.budget.spend(1).map_err(|limit| (limit, token.line))?;
            // An ordinary declaration or call is followed by its argument list.
            // Any other appearance could rebind, shadow or pass the function.
            if let Some(name) = token.word()
                && !self.syntax.is(at + 1, "(")
            {
                direct.remove(name);
            }
        }
        for (&name, binding) in scopes.values_mut().flat_map(|bindings| bindings.iter_mut()) {
            if matches!(binding, Binding::Function(_)) && !direct.contains(name) {
                *binding = Binding::Target(Target::module("@function"));
            }
        }
        Ok(())
    }
}

fn insert<'a>(bindings: &mut Bindings<'a>, name: &'a str, binding: Binding<'a>) {
    use std::collections::btree_map::Entry;
    match bindings.entry(name) {
        Entry::Vacant(entry) => {
            entry.insert(binding);
        }
        Entry::Occupied(mut entry) if *entry.get() != binding => {
            if binding.callable() || entry.get().callable() {
                entry.insert(Binding::Ambiguous);
            }
        }
        Entry::Occupied(_) => {}
    }
}

impl Syntax<'_> {
    fn function_body(self, brace: usize) -> bool {
        let Some(previous) = brace.checked_sub(1) else {
            return false;
        };
        if self.is(previous, "=>") {
            return true;
        }
        if !self.is(previous, ")") {
            return false;
        }
        self.function_parameters_end(previous)
    }

    fn function_parameters_end(self, close: usize) -> bool {
        let open = self.0[close].mate;
        open.checked_sub(1).is_some_and(|head| {
            !["if", "for", "while", "switch", "with", "catch", "await"]
                .iter()
                .any(|word| self.is(head, word))
        })
    }

    pub(super) fn function_body_start(
        self,
        close: usize,
        budget: &mut Budget,
    ) -> Result<usize, LimitReached> {
        if !self.is(close + 1, ":") {
            return Ok(close + 1);
        }
        // The first brace of a TypeScript return type may itself be an object type.
        let start = close + 2;
        let mut end = start;
        while end < self.0.len()
            && !self.is(end, ";")
            && (!self.is(end, "{") || end == start)
            && (!self.new_line(end) || end == start)
        {
            budget.spend(1)?;
            end = self.next(end);
        }
        Ok(end)
    }
}
