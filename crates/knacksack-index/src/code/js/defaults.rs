use super::{BTreeMap, Binding, LimitReached, Reader, Syntax, hoist::ScopeBindings};

struct Function<'a> {
    name_at: usize,
    body: usize,
    end: usize,
    parameters: Vec<Parameter<'a>>,
    parameter_names: BTreeMap<&'a str, usize>,
    can_forward: bool,
}

#[derive(Clone, Copy)]
struct Parameter<'a> {
    name: Option<&'a str>,
    at: usize,
    default: Option<usize>,
    usable: bool,
}

#[derive(Default)]
struct Input {
    forwarded: Vec<usize>,
    unknown: bool,
}

impl<'a> Reader<'a, '_> {
    pub(super) fn collect_process_defaults(
        &mut self,
        scopes: &ScopeBindings<'a>,
        module: usize,
    ) -> Result<(), LimitReached> {
        let syntax = self.syntax;
        let mut functions = BTreeMap::new();
        for (&name, binding) in scopes.get(&module).into_iter().flatten() {
            if let Binding::Function(at) = binding
                && let Some(function) = Function::read(syntax, *at, self.budget)?
            {
                functions.insert(name, function);
            }
        }
        if !functions.values().any(|function| {
            function
                .parameters
                .iter()
                .any(|param| param.default.is_some())
        }) {
            return Ok(());
        }

        let bodies: BTreeMap<_, _> = functions
            .values()
            .map(|function| (function.body, function))
            .collect();
        let mut incoming = BTreeMap::<usize, Input>::new();
        for (at, token) in syntax.0.iter().enumerate() {
            self.budget.spend(1)?;
            let Some(callee) = token.word().and_then(|word| functions.get(word)) else {
                continue;
            };
            if at == callee.name_at {
                continue;
            }
            let caller = bodies
                .range(..at)
                .next_back()
                .map(|(_, caller)| *caller)
                .filter(|caller| caller.can_forward && at < caller.end);
            let Some(close) = syntax.close(at + 1, "(") else {
                continue;
            };
            let mut args = syntax.range_arg(at + 1, close);
            let mut spread = false;
            for param in &callee.parameters {
                self.budget.spend(1)?;
                let arg = args.next();
                let input = incoming.entry(param.at).or_default();
                spread |= arg.as_ref().is_some_and(|arg| syntax.is(arg.start, "..."));
                if spread {
                    input.unknown = true;
                } else if let Some(arg) = arg {
                    let source = (arg.len() == 1).then(|| syntax.word(arg.start)).flatten();
                    let forwarded = caller.zip(source).and_then(|(caller, source)| {
                        let &index = caller.parameter_names.get(source)?;
                        let candidate = &caller.parameters[index];
                        candidate.usable.then_some(candidate)
                    });
                    if let Some(forwarded) = forwarded {
                        input.forwarded.push(forwarded.at);
                    } else {
                        input.unknown = true;
                    }
                } else if param.default.is_none() {
                    input.unknown = true;
                }
            }
        }

        let parameters = functions
            .values()
            .flat_map(|function| function.parameters.iter())
            .map(|param| (param.at, *param))
            .collect::<BTreeMap<_, _>>();
        let mut memo = BTreeMap::new();
        for &at in parameters.keys() {
            default_source(
                syntax,
                at,
                &parameters,
                &incoming,
                &mut memo,
                self.budget,
                0,
            )?;
        }
        self.process_defaults = memo
            .into_iter()
            .filter_map(|(at, source)| Some((at, source?)))
            .collect();
        Ok(())
    }
}

impl<'a> Function<'a> {
    fn read(
        syntax: Syntax<'a>,
        start: usize,
        budget: &mut super::Budget,
    ) -> Result<Option<Self>, LimitReached> {
        let name_at = start + 1 + usize::from(syntax.is(start + 1, "*"));
        let open = name_at + 1;
        let Some(close) = syntax.close(open, "(") else {
            return Ok(None);
        };
        let body = syntax.function_body_start(close, budget)?;
        let Some(end) = syntax.close(body, "{") else {
            return Ok(None);
        };
        let mut parameters = Vec::new();
        for param in syntax.range_arg(open, close) {
            budget.spend(param.len().max(1))?;
            let at = param.start;
            let colon = at + 1 + usize::from(syntax.is(at + 1, "?"));
            let equal = if syntax.is(colon, ":") {
                syntax.type_end(colon + 1, param.end)
            } else {
                colon
            };
            let name = syntax.word(at);
            let default = (syntax.is(equal, "=")
                && equal + 2 == param.end
                && syntax.word(equal + 1).is_some())
            .then_some(equal + 1);
            parameters.push(Parameter {
                name,
                default,
                at,
                usable: name.is_some(),
            });
        }
        let mut parameter_names = BTreeMap::new();
        for index in 0..parameters.len() {
            if let Some(name) = parameters[index].name
                && let Some(previous) = parameter_names.insert(name, index)
            {
                parameters[index].usable = false;
                parameters[previous].usable = false;
            }
        }
        let simple_signature = parameters.iter().all(|param| param.name.is_some());
        for param in &mut parameters {
            if !simple_signature
                || param
                    .default
                    .and_then(|at| syntax.word(at))
                    .is_some_and(|name| parameter_names.contains_key(name))
            {
                param.usable = false;
            }
        }
        let mut can_forward = true;
        for at in body + 1..end {
            budget.spend(1)?;
            if ["function", "=>", "class", "eval", "with", "arguments"]
                .iter()
                .any(|word| syntax.is(at, word))
            {
                can_forward = false;
            }
            if let Some(word) = syntax.word(at)
                && let Some(&index) = parameter_names.get(word)
                && syntax.mutates_parameter(at)
            {
                parameters[index].usable = false;
            }
        }
        Ok(Some(Self {
            name_at,
            body,
            end,
            parameters,
            parameter_names,
            can_forward,
        }))
    }
}

impl Syntax<'_> {
    fn mutates_parameter(self, at: usize) -> bool {
        ["const", "let", "var", "++", "--"]
            .iter()
            .any(|word| self.is(at - 1, word))
            || ["=", "++", "--"].iter().any(|word| self.is(at + 1, word))
            || (self.is(at + 2, "=")
                && ["+", "-", "*", "/", "%", "&", "|", "^", "&&", "||", "??"]
                    .iter()
                    .any(|word| self.is(at + 1, word)))
            || (self.is(at + 3, "=")
                && ["*", "<", ">"]
                    .iter()
                    .any(|word| self.is(at + 1, word) && self.is(at + 2, word)))
            || (self.is(at + 4, "=") && (at + 1..at + 4).all(|index| self.is(index, ">")))
    }
}

fn default_source(
    syntax: Syntax<'_>,
    at: usize,
    parameters: &BTreeMap<usize, Parameter<'_>>,
    incoming: &BTreeMap<usize, Input>,
    memo: &mut BTreeMap<usize, Option<usize>>,
    budget: &mut super::Budget,
    depth: usize,
) -> Result<Option<usize>, LimitReached> {
    budget.spend(1)?;
    if let Some(&result) = memo.get(&at) {
        return Ok(result);
    }
    let param = parameters[&at];
    if !param.usable || depth == 8 {
        return Ok(None);
    }
    // Reserve the slot before descending. A recursive dependency cannot
    // establish the value of an omitted argument.
    memo.insert(at, None);
    let mut source = param.default;
    if let Some(input) = incoming.get(&at) {
        if input.unknown {
            return Ok(None);
        }
        for &forwarded in &input.forwarded {
            let Some(candidate) = default_source(
                syntax,
                forwarded,
                parameters,
                incoming,
                memo,
                budget,
                depth + 1,
            )?
            else {
                return Ok(None);
            };
            if source.is_some_and(|source| syntax.word(source) != syntax.word(candidate)) {
                return Ok(None);
            }
            source = Some(candidate);
        }
    }
    memo.insert(at, source);
    Ok(source)
}
