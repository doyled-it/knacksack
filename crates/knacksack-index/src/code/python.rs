use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

use super::{
    Budget, Edge, Finding, LimitReached, ReadOutput, Reason, launch::url_host, shell,
    tables::sensitive_path,
};

mod files;
mod imports;
mod lexer;
mod methods;
mod syntax;
#[path = "tables/python.rs"]
mod table;
mod values;

pub(super) use imports::known_import;
use lexer::Kind;
use syntax::{Bindings, Definition, Tokens};
use table::Call;
use values::Value;

const UNKNOWN_HOST: &str = "(host given at run time)";
const UNKNOWN_PATH: &str = "(path built at run time)";
const UNKNOWN_PROGRAM: &str = "(a program chosen at run time)";
type NetworkText<'a> = (Cow<'a, str>, Option<usize>, bool);

pub fn read_python(text: &str, file: &str, line: usize, budget: &mut Budget) -> ReadOutput {
    if budget.add_input(text.len()).is_err() {
        let mut output = ReadOutput::default();
        output.findings.uncertain(Reason::LimitReached, file, line);
        output.findings.finish();
        return output;
    }
    read_admitted_python(text, file, line, budget, 0)
}

pub(super) fn is_python_file(path: &str, text: &str) -> bool {
    if path
        .rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("py"))
    {
        return true;
    }
    let Some(shebang) = text.lines().next().and_then(|line| line.strip_prefix("#!")) else {
        return false;
    };
    let mut words = shebang.split_whitespace();
    let Some(engine) = words.next().and_then(|word| word.rsplit('/').next()) else {
        return false;
    };
    let engine = if engine == "env" {
        words.find(|word| !word.starts_with('-') && !word.contains('='))
    } else {
        Some(engine)
    };
    engine.is_some_and(|name| name.starts_with("python"))
}

pub(super) fn read_admitted_python(
    text: &str,
    file: &str,
    line: usize,
    budget: &mut Budget,
    depth: usize,
) -> ReadOutput {
    let mut output = ReadOutput::default();
    if depth >= shell::MAX_DEPTH {
        output.findings.uncertain(Reason::LimitReached, file, line);
    } else {
        let (tokens, fault) = lexer::lex(text, line, budget);
        let tokens = Tokens(tokens);
        let mut bindings = Bindings::default();
        if let Some((reason, line)) = fault {
            output.findings.uncertain(reason, file, line);
        }
        if bindings
            .collect(&tokens, file, &mut output.edges, budget)
            .is_ok()
        {
            let mut reader = Reader {
                file,
                tokens: &tokens,
                bindings: &bindings,
                budget,
                depth,
                scope: Vec::new(),
                call_starts: Vec::new(),
                imported_modules: BTreeMap::new(),
                inspected_modules: BTreeSet::new(),
                contacted: BTreeSet::new(),
                unused_environment_aliases: BTreeSet::new(),
                output: &mut output,
            };
            if let Err(line) = reader.visit() {
                output.findings.uncertain(Reason::LimitReached, file, line);
            }
        } else {
            output.findings.uncertain(Reason::LimitReached, file, line);
        }
    }
    output.finish();
    output
}

struct Reader<'a, 's, 'b> {
    file: &'a str,
    tokens: &'s Tokens<'a>,
    bindings: &'s Bindings<'a>,
    budget: &'b mut Budget,
    depth: usize,
    scope: Vec<Scope<'s, 'a>>,
    call_starts: Vec<(usize, usize)>,
    imported_modules: BTreeMap<usize, String>,
    inspected_modules: BTreeSet<usize>,
    contacted: BTreeSet<usize>,
    unused_environment_aliases: BTreeSet<usize>,
    output: &'b mut ReadOutput,
}

struct Scope<'s, 'a> {
    definition: &'s Definition<'a>,
    indent: usize,
    line: usize,
    inline: bool,
}

impl<'a, 's> Reader<'a, 's, '_> {
    fn visit(&mut self) -> Result<(), usize> {
        let mut at = 0;
        let mut statement = true;
        while let Some(token) = self.tokens.0.get(at) {
            self.budget.spend(1).map_err(|_| token.line)?;
            if self.tokens.mark(at, b'\n') || self.tokens.mark(at, b';') {
                statement = true;
                at += 1;
                continue;
            }
            if statement {
                while self.scope.last().is_some_and(|scope| {
                    token.line != scope.line && (scope.inline || token.indent <= scope.indent)
                }) {
                    self.scope.pop();
                }
            }
            statement = false;
            if let Some(end) = self.bindings.import_end(at) {
                if self.bindings.foreign_import(at) {
                    self.uncertain(Reason::LoadsCodeAtRunTime, token.line);
                }
                if self.bindings.star_import(at) {
                    self.uncertain(Reason::ComputedAccess, token.line);
                }
                at = end;
                continue;
            }
            if let Some(definition) = self.bindings.definition(at) {
                if self.scope.len() >= shell::MAX_DEPTH {
                    return Err(token.line);
                }
                self.scope.push(Scope {
                    definition,
                    indent: token.indent,
                    line: token.line,
                    inline: !self.tokens.mark(definition.body, b'\n'),
                });
                at += 2;
                continue;
            }
            at = self.visit_token(at).map_err(|_| token.line)?;
        }
        for at in std::mem::take(&mut self.unused_environment_aliases) {
            self.uncertain(Reason::ReadsWholeEnvironment, self.tokens.0[at].line);
        }
        for (at, token) in self.tokens.0.iter().enumerate() {
            if let Kind::Text(text) = &token.kind
                && !self.contacted.contains(&at)
            {
                for url in shell::urls(text) {
                    self.output
                        .findings
                        .mentions
                        .push(Finding::new(url, self.file, token.line));
                }
            }
        }
        Ok(())
    }

    fn visit_token(&mut self, at: usize) -> Result<usize, LimitReached> {
        let line = self.tokens.0[at].line;
        let computed_text = match self.tokens.0[at].kind {
            Kind::DynamicText => true,
            Kind::FormattedText(raw, _) => !self.simple_interpolation(raw, at)?,
            _ => false,
        };
        if computed_text {
            self.uncertain(Reason::ComputedAccess, line);
        }
        if self.tokens.mark(at, b']') && self.is_call(at + 1) {
            self.uncertain(Reason::ComputedAccess, line);
        }
        if self.tokens.mark(at, b'.')
            && self.tokens.name(at + 1).is_some()
            && let Some(prev) = at.checked_sub(1)
            && (self.tokens.mark(prev, b')') || self.tokens.mark(prev, b']'))
        {
            let start = self
                .call_start(prev)
                .unwrap_or_else(|| self.tokens.0[prev].pair.unwrap_or(prev));
            if let Some(module) = self.imported_modules.get(&prev) {
                let end = self.tokens.chain(at + 1);
                let name = self.tokens.dotted(at + 1, end);
                self.budget.spend(module.len() + name.len())?;
                let qualified = format!("{module}.{name}");
                self.visit_name(start, end, &qualified, line)?;
                if self.is_call(end) {
                    self.remember_call(end, start);
                }
                return Ok(end);
            }
            let end = self.tokens.chain(at + 1);
            self.method_chain(start..at, at + 1, end, line)?;
            return Ok(end);
        }
        let Some(first) = self.tokens.name(at) else {
            return Ok(at + 1);
        };
        let end = self.tokens.chain(at);
        if at
            .checked_sub(1)
            .is_some_and(|prev| self.tokens.mark(prev, b'.'))
        {
            return Ok(end);
        }
        self.budget.spend(1)?;
        let name = self.resolved_name(at, end, first)?;
        let call = self.is_call(end);
        let data_get = call
            && end == at + 3
            && self.tokens.name(at + 2) == Some("get")
            && !self.is_parameter(first, at)
            && self.bindings.data_mapping(first, at)
            && self.argument(end, 0, "key")?.is_some_and(|key| {
                key.len() == 1 && matches!(self.tokens.0[key.start].kind, Kind::Text(_))
            });
        if data_get {
            self.remember_call(end, at);
            return Ok(end);
        }
        let binding_use = call || end > at + 1 || self.tokens.mark(end, b'[');
        // A dotted call through a parameter does not name an imported function.
        let handled = if self.is_parameter(first, at) {
            false
        } else if (binding_use
            && self.bindings.conflicting(first, at)
            && !self
                .bindings
                .explicit_module_rebind(first, at)
                .is_some_and(|end| self.imported_modules.contains_key(&end)))
            || (self.bindings.opaque_import(first, at) && !self.tokens.mark(end, b'='))
        {
            self.uncertain(Reason::ComputedAccess, line);
            true
        } else {
            self.visit_name(at, end, &name, line)?
        };
        if call {
            if !handled && end > at + 1 {
                self.method(at..end - 2, end - 1, end, line)?;
            }
            self.remember_call(end, at);
        }
        Ok(end)
    }

    fn is_call(&self, open: usize) -> bool {
        self.tokens.mark(open, b'(') && self.tokens.close(open).is_some()
    }

    fn resolved_name(
        &mut self,
        at: usize,
        end: usize,
        first: &str,
    ) -> Result<Cow<'s, str>, LimitReached> {
        if let Some(rhs) = self.bindings.reference(first, at) {
            if let Some(module) = self.imported_modules.get(&(rhs.end - 1)) {
                if end == at + 1 {
                    return Ok(Cow::Owned(module.clone()));
                }
                let suffix = self.tokens.dotted(at + 2, end);
                self.budget.spend(module.len() + suffix.len())?;
                return Ok(Cow::Owned(format!("{module}.{suffix}")));
            }
            let constructor = self.tokens.chain(rhs.start);
            if self.tokens.mark(constructor, b'(')
                && self.tokens.close(constructor) == rhs.end.checked_sub(1)
                && matches!(
                    self.bindings
                        .resolved(self.tokens, rhs.start, constructor, self.budget)?
                        .as_ref(),
                    "aiohttp.ClientSession"
                        | "urllib3.PoolManager"
                        | "urllib3.ProxyManager"
                        | "paramiko.SSHClient"
                )
            {
                return self.bindings.resolved(self.tokens, at, end, self.budget);
            }
            let name = self
                .bindings
                .resolved(self.tokens, rhs.start, rhs.end, self.budget)?;
            if is_environment(&name) {
                self.unused_environment_aliases.remove(&rhs.start);
            }
            if table::rule(&name).is_some()
                || table::exports(&name).next().is_some()
                || name.contains('.') && self.tokens.chain(rhs.start) == rhs.end
                || self.tokens.name(rhs.start).is_some_and(|name| {
                    rhs.len() == 1 && self.bindings.imported_module(name, rhs.start)
                })
            {
                if end == at + 1 {
                    return Ok(name);
                }
                let suffix = self.tokens.dotted(at + 2, end);
                self.budget.spend(name.len() + suffix.len())?;
                return Ok(Cow::Owned(format!("{name}.{suffix}")));
            }
        }
        self.bindings.resolved(self.tokens, at, end, self.budget)
    }

    fn visit_name(
        &mut self,
        at: usize,
        end: usize,
        name: &str,
        line: usize,
    ) -> Result<bool, LimitReached> {
        if nested_module(name) {
            self.uncertain(Reason::ComputedAccess, line);
            return Ok(true);
        }
        if at
            .checked_sub(1)
            .is_some_and(|prev| self.tokens.mark(prev, b'@'))
            && matches!(table::rule(name), Some(Call::Dynamic))
            && !self.tokens.mark(end, b'(')
        {
            self.uncertain(Reason::RunsCodeBuiltAtRunTime, line);
            return Ok(true);
        }
        if self.tokens.mark(end, b'(') {
            // The lexer already recorded FileNotRead for an unmatched opening bracket.
            return if self.is_call(end) {
                self.call(name, at, end, line)
            } else {
                Ok(false)
            };
        }
        if is_environment(name) {
            if self.tokens.mark(end, b'[') {
                if let Some(close) = self.tokens.close(end)
                    && !self.tokens.mark(close + 1, b'=')
                    && !at
                        .checked_sub(1)
                        .is_some_and(|prev| self.tokens.name(prev) == Some("del"))
                {
                    self.environment(Some(end + 1..close), line)?;
                }
            } else if let Some(op) = at.checked_sub(1)
                && self.tokens.name(op) == Some("in")
                && !op
                    .checked_sub(2)
                    .is_some_and(|prev| self.tokens.name(prev) == Some("for"))
            {
                let key = op.checked_sub(1).and_then(|key| {
                    if self.tokens.name(key) == Some("not") {
                        key.checked_sub(1)
                    } else {
                        Some(key)
                    }
                });
                self.environment(key.map(|key| key..key + 1), line)?;
            } else if self.bindings.assignment_value(at, end) {
                self.unused_environment_aliases.insert(at);
            } else {
                self.uncertain(Reason::ReadsWholeEnvironment, line);
            }
        } else if environment_member(name) {
            self.uncertain(Reason::ReadsWholeEnvironment, line);
        } else if table::foreign_module(name) {
            self.uncertain(Reason::LoadsCodeAtRunTime, line);
        } else if self.tokens.mark(end, b'[') && typing_subscript(name) {
            return Ok(false);
        } else if (self.tokens.mark(end, b'[')
            && (name == "sys.modules"
                || name.ends_with(".__dict__")
                || (end == at + 1
                    && self
                        .tokens
                        .name(at)
                        .is_some_and(|name| self.bindings.imported_module(name, at)))
                || table::exports(name).next().is_some()))
            || (!self.inspected_modules.contains(&at)
                && self.unfollowed_reference(at, end, name)?)
        {
            self.uncertain(Reason::ComputedAccess, line);
        }
        Ok(false)
    }

    fn unfollowed_reference(
        &mut self,
        at: usize,
        end: usize,
        name: &str,
    ) -> Result<bool, LimitReached> {
        if table::rule(name).is_none() {
            if table::has_callable_prefix(name) {
                return Ok(true);
            }
            if !table::effect_module(name) {
                return Ok(false);
            }
            if end == at + 1 && self.tokens.mark(end, b'=') {
                return Ok(false);
            }
            return Ok(!self.bindings.assignment_value(at, end)
                || self.bindings.resolved(self.tokens, at, end, self.budget)? != name);
        }
        if end == at + 1 && self.tokens.mark(end, b'=') {
            return Ok(false);
        }
        // Only the first assignment from a known name can produce a callable binding.
        Ok(!self.bindings.assignment_value(at, end)
            || self.bindings.resolved(self.tokens, at, end, self.budget)? != name)
    }

    fn remember_call(&mut self, open: usize, start: usize) {
        // Opens arrive in source order, but matching closes need not.
        self.call_starts.push((open, start));
    }

    fn call_start(&self, close: usize) -> Option<usize> {
        let open = self.tokens.0[close].pair?;
        let index = self
            .call_starts
            .binary_search_by_key(&open, |&(open, _)| open)
            .ok()?;
        Some(self.call_starts[index].1)
    }

    fn is_parameter(&self, name: &str, at: usize) -> bool {
        self.scope
            .iter()
            .rev()
            .any(|scope| scope.definition.body <= at && scope.definition.names.contains(name))
    }

    fn call(
        &mut self,
        name: &str,
        start: usize,
        open: usize,
        line: usize,
    ) -> Result<bool, LimitReached> {
        // These functions return namespaces whose contents the lexer cannot see.
        if matches!(name, "globals" | "locals" | "vars")
            && self
                .tokens
                .close(open)
                .is_some_and(|close| self.tokens.mark(close + 1, b'['))
        {
            self.uncertain(Reason::ComputedAccess, line);
        }
        self.budget.spend(1)?;
        let Some(rule) = table::rule(name) else {
            if table::foreign_module(name) {
                self.uncertain(Reason::LoadsCodeAtRunTime, line);
                return Ok(true);
            }
            if environment_member(name) {
                self.uncertain(Reason::ReadsWholeEnvironment, line);
                return Ok(true);
            }
            if table::has_callable_prefix(name) {
                self.uncertain(Reason::ComputedAccess, line);
                return Ok(true);
            }
            return Ok(false);
        };
        match rule {
            Call::Program | Call::Spawn | Call::Shell => self.process(name, rule, open, line)?,
            Call::Network => {
                self.network(name, open, line)?;
                if name == "urllib.request.urlretrieve" {
                    self.write_argument(open, 1, &["filename"], line)?;
                }
            }
            Call::Constructor => {}
            Call::Open => {
                let file = self.argument_any(open, 0, &["file", "filename", "name"])?;
                let line = self.argument_line(file.as_ref(), line);
                let operand = self.operand(file)?;
                let transcript = matches!(operand, Value::Transcript);
                let path = operand.into_text();
                self.open(path.as_deref(), transcript, open, 1, line)?;
            }
            Call::OpenDescriptor => self.open_descriptor(open, line)?,
            Call::Database => self.open_database(name, open, line)?,
            Call::Read | Call::Dotenv | Call::Netrc => {
                let path = self.argument_any(
                    open,
                    0,
                    &["path", "pathname", "top", "dotenv_path", "filename"],
                )?;
                if path.is_none() && matches!(rule, Call::Read) {
                    // The directory APIs default to the working directory.
                    return Ok(true);
                }
                let line = self.argument_line(path.as_ref(), line);
                let path = if path.is_none() && matches!(rule, Call::Netrc) {
                    Some(Cow::Borrowed("~/.netrc"))
                } else {
                    self.operand(path)?.into_text()
                };
                self.read(path.as_deref(), line);
            }
            Call::Keyring => self.sensitive_read("system keyring", line),
            Call::BrowserProfile => self.sensitive_read("browser profile", line),
            Call::Write => self.write_argument(open, 0, &["path", "filename"], line)?,
            Call::CompileFile => self.write_argument(open, 1, &["cfile"], line)?,
            Call::CompileTree => self.write(None, line),
            Call::ArgParser => {
                if let Some(value) = self.argument(open, 7, "fromfile_prefix_chars")?
                    && !(value.len() == 1 && self.tokens.name(value.start) == Some("None"))
                {
                    self.uncertain(Reason::ComputedAccess, line);
                }
            }
            Call::MakeArchive => self.make_archive(open, line)?,
            Call::UnpackArchive => {
                let archive = self.argument(open, 0, "filename")?;
                let source_line = self.argument_line(archive.as_ref(), line);
                let path = self.operand(archive)?.into_text();
                self.read(path.as_deref(), source_line);
                self.write_argument(open, 1, &["extract_dir"], line)?;
            }
            Call::ExtractArchive => {
                let index = usize::from(name.ends_with(".extract"));
                self.write_argument(open, index, &["path"], line)?;
            }
            Call::SqlStatement => self.sql_statement(open, line)?,
            Call::Pager => self.uncertain(Reason::RunsThroughAWrapper, line),
            Call::LoggingConfig => {
                if let Some(filename) = self.argument(open, usize::MAX, "filename")? {
                    let line = self.argument_line(Some(&filename), line);
                    let path = self.operand(Some(filename))?.into_text();
                    self.write(path.as_deref(), line);
                }
            }
            Call::FileInput => self.file_input(open, line)?,
            Call::Link => self.write_argument(open, 1, &["dst"], line)?,
            Call::Move | Call::Copy => {
                if matches!(rule, Call::Move) {
                    self.write_argument(open, 0, &["src"], line)?;
                } else if let Some(source) = self.argument_any(open, 0, &["src", "fsrc"])? {
                    let line = self.argument_line(Some(&source), line);
                    let path = self.operand(Some(source))?.into_text();
                    self.read(path.as_deref(), line);
                }
                self.write_argument(open, 1, &["dst", "fdst", "target"], line)?;
            }
            Call::Temp | Call::TempIfKept => {
                let context = name == "tempfile.TemporaryDirectory"
                    && start
                        .checked_sub(1)
                        .is_some_and(|prev| self.tokens.name(prev) == Some("with"));
                if matches!(rule, Call::Temp)
                    || context
                    || self.keyword_is(open, "delete", "False")?
                {
                    self.write_argument(open, usize::MAX, &["dir"], line)?;
                }
            }
            Call::Env => {
                if name != "os.putenv" {
                    let key = self.argument(open, 0, "key")?;
                    self.environment(key, line)?;
                }
            }
            Call::Dynamic => self.uncertain(Reason::RunsCodeBuiltAtRunTime, line),
            Call::Load => self.uncertain(Reason::LoadsCodeAtRunTime, line),
            Call::Computed => self.uncertain(Reason::ComputedAccess, line),
            Call::Coroutine => {
                let mut arguments = self.tokens.arguments(open);
                let local_call = arguments.next().is_some_and(|(keyword, range)| {
                    keyword.is_none()
                        && self
                            .tokens
                            .name(range.start)
                            .is_some_and(|name| self.bindings.local_coroutine(name, range.start))
                        && self.tokens.mark(range.start + 1, b'(')
                        && self.tokens.close(range.start + 1) == range.end.checked_sub(1)
                });
                if !local_call || arguments.next().is_some() {
                    self.uncertain(Reason::ComputedAccess, line);
                }
            }
            Call::YamlLoad => {
                let loader = self.argument(open, 1, "Loader")?;
                let safe = if let Some(loader) = loader
                    && let Some(first) = self.tokens.name(loader.start)
                    && self.tokens.chain(loader.start) == loader.end
                {
                    matches!(
                        self.resolved_name(loader.start, loader.end, first)?
                            .as_ref(),
                        "yaml.SafeLoader" | "yaml.CSafeLoader"
                    )
                } else {
                    false
                };
                if !safe {
                    self.uncertain(Reason::LoadsCodeAtRunTime, line);
                }
            }
            Call::ProgramModule => {
                let program = name.strip_prefix("sh.").unwrap_or(UNKNOWN_PROGRAM);
                self.output
                    .findings
                    .programs
                    .push(Finding::new(program, self.file, line));
                self.uncertain(Reason::ComputedAccess, line);
            }
            Call::Import => {
                self.import_call(name, start, open, line)?;
            }
            Call::Access => {
                let attribute = self.argument(open, 1, "name")?;
                let attribute = self.operand(attribute)?.into_text();
                let target = self.argument(open, 0, "object")?;
                let target = if let Some(range) = target
                    && let Some(first) = self.tokens.name(range.start)
                    && self.tokens.chain(range.start) == range.end
                {
                    self.inspected_modules.insert(range.start);
                    self.resolved_name(range.start, range.end, first)?
                        .into_owned()
                } else {
                    String::new()
                };
                if let Some(attribute) = attribute.as_deref()
                    && matches!(target.as_str(), "os" | "posix" | "nt")
                    && static_os_probe(name, attribute)
                {
                    return Ok(true);
                }
                if matches!(target.as_str(), "os" | "posix" | "nt")
                    && matches!(attribute.as_deref(), Some("environ" | "environb"))
                {
                    self.uncertain(Reason::ReadsWholeEnvironment, line);
                } else if attribute.is_none()
                    || (table::effect_module(&target)
                        && start.checked_sub(1).is_some_and(|previous| {
                            !self.tokens.mark(previous, b'\n') && !self.tokens.mark(previous, b';')
                        }))
                    || self
                        .tokens
                        .close(open)
                        .is_some_and(|close| self.is_call(close + 1))
                {
                    self.uncertain(Reason::ComputedAccess, line);
                }
            }
            Call::ReadPath | Call::PathOpen | Call::WritePath | Call::MovePath => return Ok(false),
        }
        Ok(true)
    }

    fn import_call(
        &mut self,
        name: &str,
        start: usize,
        open: usize,
        line: usize,
    ) -> Result<(), LimitReached> {
        let name_argument = self.argument(open, 0, "name")?;
        let importlib = name == "importlib.import_module";
        let Value::Text(module, _) = self.operand(name_argument)? else {
            self.uncertain(
                if importlib {
                    Reason::ComputedAccess
                } else {
                    Reason::LoadsCodeAtRunTime
                },
                line,
            );
            return Ok(());
        };
        if !module.split('.').all(module_identifier)
            || (!importlib
                && self
                    .argument(open, 4, "level")?
                    .is_some_and(|range| range.len() != 1 || !self.tokens.mark(range.start, b'0')))
        {
            self.uncertain(Reason::LoadsCodeAtRunTime, line);
            return Ok(());
        }
        self.output
            .edges
            .push(syntax::import_edge(&module, 0, self.file, line, false));
        let fromlist = if importlib {
            None
        } else {
            self.argument(open, 3, "fromlist")?
        };
        if let Some(range) = &fromlist
            && (self.tokens.mark(range.start, b'[') || self.tokens.mark(range.start, b'('))
            && self.tokens.close(range.start) == range.end.checked_sub(1)
        {
            for (_, member) in self.tokens.arguments(range.start) {
                if let Value::Text(member, _) = self.operand(Some(member))?
                    && member.split('.').all(module_identifier)
                {
                    self.budget.spend(module.len() + member.len())?;
                    self.output.edges.push(syntax::import_member_edge(
                        &module, &member, self.file, line,
                    ));
                }
            }
        }
        let mut result = module;
        if !importlib && let Some((root, _)) = result.split_once('.') {
            match fromlist {
                None => result = Cow::Owned(root.into()),
                Some(range)
                    if self.tokens.name(range.start) == Some("None") && range.len() == 1 =>
                {
                    result = Cow::Owned(root.into())
                }
                Some(range)
                    if self.tokens.close(range.start) == range.end.checked_sub(1)
                        && (self.tokens.mark(range.start, b'[')
                            || self.tokens.mark(range.start, b'(')) =>
                {
                    if range.len() == 2 {
                        result = Cow::Owned(root.into());
                    }
                }
                Some(_) => self.uncertain(Reason::ComputedAccess, line),
            }
        }
        let close = self.tokens.close(open).expect("matched call");
        if self.tokens.mark(close + 1, b'[')
            || (!self.tokens.mark(close + 1, b'.')
                && !self.bindings.assignment_value(start, close + 1)
                && table::effect_module(&result))
        {
            self.uncertain(Reason::ComputedAccess, line);
        }
        self.imported_modules.insert(close, result.into_owned());
        Ok(())
    }

    fn argument(
        &mut self,
        open: usize,
        position: usize,
        keyword: &str,
    ) -> Result<Option<Range<usize>>, LimitReached> {
        self.argument_any(open, position, &[keyword])
    }

    fn argument_any(
        &mut self,
        open: usize,
        position: usize,
        keywords: &[&str],
    ) -> Result<Option<Range<usize>>, LimitReached> {
        let mut positional = 0;
        for (key, range) in self.tokens.arguments(open) {
            self.budget.spend(1 + range.len().min(1))?;
            if key.is_some_and(|key| keywords.contains(&key))
                || (key.is_none() && positional == position)
            {
                return Ok(Some(range));
            }
            positional += usize::from(key.is_none());
        }
        Ok(None)
    }

    fn keyword_is(&mut self, open: usize, key: &str, name: &str) -> Result<bool, LimitReached> {
        Ok(self
            .argument(open, usize::MAX, key)?
            .is_some_and(|range| range.len() == 1 && self.tokens.name(range.start) == Some(name)))
    }

    fn operand(&mut self, range: Option<Range<usize>>) -> Result<Value<'s>, LimitReached> {
        range.map_or(Ok(Value::Unknown), |range| self.value(range, true, 0))
    }

    fn argument_line(&self, argument: Option<&Range<usize>>, fallback: usize) -> usize {
        argument
            .filter(|range| !range.is_empty())
            .map_or(fallback, |range| self.tokens.0[range.start].line)
    }

    fn process(
        &mut self,
        name: &str,
        rule: Call,
        open: usize,
        line: usize,
    ) -> Result<(), LimitReached> {
        let position = usize::from(matches!(rule, Call::Spawn));
        let shell = matches!(rule, Call::Shell) || self.keyword_is(open, "shell", "True")?;
        let argument =
            self.argument_any(open, position, &["args", "command", "cmd", "file", "path"])?;
        let command = self.operand(argument)?;
        let nested = match command {
            Value::Text(command, source) if !command.is_empty() => {
                let inferred_shell = shell || command.contains(char::is_whitespace);
                if inferred_shell {
                    if let Some(source) = source {
                        self.contacted.insert(source);
                    }
                    self.download(command.split_whitespace(), line);
                    shell::read_python_process(
                        shell::PythonProcess::Command(&command),
                        self.file,
                        line,
                        self.budget,
                        self.depth + 1,
                    )
                } else {
                    let mut argv = vec![command];
                    self.process_arguments(name, open, position, &mut argv, line)?;
                    self.argv(&argv, line)
                }
            }
            Value::List(open) => {
                let Some(argv) = self.literal_argv(open)? else {
                    self.unknown_command(line);
                    return Ok(());
                };
                if shell {
                    self.download(argv[0].split_whitespace(), line);
                    shell::read_python_process(
                        shell::PythonProcess::Command(&argv[0]),
                        self.file,
                        line,
                        self.budget,
                        self.depth + 1,
                    )
                } else {
                    self.argv(&argv, line)
                }
            }
            _ => {
                self.unknown_command(line);
                return Ok(());
            }
        };
        self.output.findings.extend(nested.findings);
        self.output.edges.extend(nested.edges);
        self.output.embedded.extend(nested.embedded);
        Ok(())
    }

    fn literal_argv(&mut self, open: usize) -> Result<Option<Vec<Cow<'s, str>>>, LimitReached> {
        let mut argv = Vec::new();
        let mut sources = Vec::new();
        for (key, range) in self.tokens.arguments(open) {
            self.budget.spend(1)?;
            if key.is_some() {
                return Ok(None);
            }
            let Value::Text(item, source) = self.value(range, false, 0)? else {
                return Ok(None);
            };
            if let Some(source) = source {
                sources.push(source);
            }
            argv.push(item);
        }
        if argv.first().is_none_or(|word| word.is_empty()) {
            return Ok(None);
        }
        self.contacted.extend(sources);
        Ok(Some(argv))
    }

    fn process_arguments(
        &mut self,
        name: &str,
        open: usize,
        position: usize,
        argv: &mut Vec<Cow<'s, str>>,
        line: usize,
    ) -> Result<(), LimitReached> {
        let vector = ["os.execv", "os.spawnv", "os.posix_spawn"]
            .iter()
            .any(|prefix| name.starts_with(prefix));
        if vector {
            let args = self.argument(open, position + 1, "argv")?;
            if let Value::List(list) = self.operand(args)?
                && let Some(args) = self.literal_argv(list)?
            {
                argv.extend(args.into_iter().skip(1));
            } else if self.argument(open, position + 1, "argv")?.is_some() {
                self.uncertain(Reason::CommandBuiltAtRunTime, line);
            }
        } else if name == "asyncio.create_subprocess_exec"
            || name.starts_with("os.execl")
            || name.starts_with("os.spawnl")
        {
            let skip = position
                + if name == "asyncio.create_subprocess_exec" {
                    1
                } else {
                    2
                };
            let mut args = self
                .tokens
                .arguments(open)
                .skip(skip)
                .take_while(|(key, _)| key.is_none())
                .peekable();
            while let Some((_, range)) = args.next() {
                if name.ends_with('e') && args.peek().is_none() {
                    break;
                }
                if let Value::Text(arg, _) = self.value(range, true, 0)? {
                    argv.push(arg);
                } else {
                    self.uncertain(Reason::CommandBuiltAtRunTime, line);
                    break;
                }
            }
        }
        Ok(())
    }

    fn argv(&mut self, argv: &[Cow<'_, str>], line: usize) -> ReadOutput {
        self.download(argv.iter().map(Cow::as_ref), line);
        shell::read_python_process(
            shell::PythonProcess::Argv(argv),
            self.file,
            line,
            self.budget,
            self.depth + 1,
        )
    }

    fn download<'t>(&mut self, mut words: impl Iterator<Item = &'t str>, line: usize) {
        if words
            .next()
            .is_some_and(|word| word.rsplit('/').next() == Some("uv"))
            && words.next() == Some("run")
            && words.any(|word| word == "--with" || word.starts_with("--with="))
        {
            self.uncertain(Reason::DownloadsAndRuns, line);
            self.output
                .findings
                .hosts
                .push(Finding::new(UNKNOWN_HOST, self.file, line));
        }
    }

    fn unknown_command(&mut self, line: usize) {
        self.output
            .findings
            .programs
            .push(Finding::new(UNKNOWN_PROGRAM, self.file, line));
        self.uncertain(Reason::CommandBuiltAtRunTime, line);
    }

    fn network(&mut self, name: &str, open: usize, line: usize) -> Result<(), LimitReached> {
        if matches!(
            name,
            "aiohttp.ClientSession"
                | "urllib3.PoolManager"
                | "paramiko.SSHClient"
                | "urllib.request.Request"
        ) {
            return Ok(());
        }
        let position = usize::from(
            name.starts_with("loop.")
                || matches!(
                    name,
                    "requests.request"
                        | "httpx.request"
                        | "aiohttp.request"
                        | "urllib3.request"
                        | "@urllib3.request"
                        | "@aiohttp.request"
                ),
        );
        let mut range = self.argument_any(
            open,
            position,
            &["url", "uri", "host", "hostname", "address", "fullurl"],
        )?;
        if matches!(
            name,
            "socket.create_connection"
                | "socket.create_server"
                | "@socket.connect"
                | "@socket.connect_ex"
        ) && let Some(address) = &range
            && self.tokens.mark(address.start, b'(')
            && self.tokens.close(address.start) == address.end.checked_sub(1)
        {
            range = self
                .tokens
                .arguments(address.start)
                .next()
                .map(|(_, host)| host);
        }
        let line = self.argument_line(range.as_ref(), line);
        let mut host = None;
        if let Some(mut range) = range {
            if matches!(name, "urllib.request.urlopen" | "@opener.open")
                && let Some(url) = self.request_url(range.clone())?
            {
                range = url;
            }
            if let Some((text, source, complete)) = self.network_text(range, 0)? {
                let authority_ends = text
                    .split_once("://")
                    .is_some_and(|(_, rest)| rest.contains(['/', '\\', '?', '#']));
                if complete || authority_ends {
                    host = url_host(&text)
                        .or_else(|| {
                            (complete
                                && is_host_argument(name)
                                && !text.is_empty()
                                && text.bytes().all(|byte| {
                                    byte.is_ascii_alphanumeric() || b".-:_[]".contains(&byte)
                                }))
                            .then_some(text.as_ref())
                        })
                        .map(str::to_owned);
                }
                if host.is_some() {
                    self.contacted.extend(source);
                }
            }
        }
        self.output.findings.hosts.push(Finding::new(
            host.as_deref().unwrap_or(UNKNOWN_HOST),
            self.file,
            line,
        ));
        Ok(())
    }

    fn request_url(&mut self, input: Range<usize>) -> Result<Option<Range<usize>>, LimitReached> {
        let range = if input.len() == 1
            && let Some(name) = self.tokens.name(input.start)
            && !self.is_parameter(name, input.start)
        {
            self.bindings.constant(name, input.start).unwrap_or(input)
        } else {
            input
        };
        if let Some(first) = self.tokens.name(range.start) {
            let open = self.tokens.chain(range.start);
            if self.is_call(open)
                && self.tokens.close(open) == range.end.checked_sub(1)
                && self.resolved_name(range.start, open, first)? == "urllib.request.Request"
            {
                return self.argument(open, 0, "url");
            }
        }
        Ok(None)
    }

    fn network_text(
        &mut self,
        range: Range<usize>,
        depth: usize,
    ) -> Result<Option<NetworkText<'s>>, LimitReached> {
        if range.is_empty() || depth == 4 {
            return Ok(None);
        }
        if let Value::Text(text, source) = self.value(range.clone(), true, 0)? {
            return Ok(Some((text, source, true)));
        }
        let at = range.start;
        if range.len() == 1 {
            if let Kind::FormattedText(raw, literal) = self.tokens.0[at].kind {
                return Ok(self
                    .formatted_url(raw, literal, at)?
                    .map(|text| (Cow::Owned(text), Some(at), false)));
            }
            if let Some(name) = self.tokens.name(at)
                && !self.is_parameter(name, at)
                && let Some(rhs) = self.bindings.constant(name, at)
            {
                return self.network_text(rhs, depth + 1);
            }
        } else if self.tokens.mark(at + 1, b'+') {
            return Ok(self
                .network_text(at..at + 1, depth + 1)?
                .map(|(text, source, _)| (text, source, false)));
        }
        Ok(None)
    }

    fn formatted_url(
        &mut self,
        raw: &str,
        literal: bool,
        at: usize,
    ) -> Result<Option<String>, LimitReached> {
        self.budget.spend(raw.len())?;
        let (prefix, field) = raw.split_once('{').unwrap_or((raw, ""));
        let Some(mut text) = (if literal {
            Some(prefix.to_owned())
        } else {
            lexer::decode(prefix, false)
        }) else {
            return Ok(None);
        };
        if let Some((name, suffix)) = field.split_once('}')
            && module_identifier(name)
            && !self.is_parameter(name, at)
            && let Some(rhs) = self.bindings.constant(name, at)
            && let Value::Text(segment, _) = self.value(rhs, false, 0)?
        {
            text.push_str(&segment);
            let suffix = suffix.split('{').next().unwrap_or_default();
            if literal {
                text.push_str(suffix);
            } else if let Some(suffix) = lexer::decode(suffix, false) {
                text.push_str(&suffix);
            }
        }
        Ok(Some(text))
    }

    fn environment(
        &mut self,
        range: Option<Range<usize>>,
        line: usize,
    ) -> Result<(), LimitReached> {
        if let Value::Text(name, _) = self.operand(range)? {
            self.output
                .findings
                .read_environment(name.as_ref(), self.file, line);
        } else {
            self.uncertain(Reason::EnvNameAtRunTime, line);
        }
        Ok(())
    }

    fn uncertain(&mut self, reason: Reason, line: usize) {
        self.output.findings.uncertain(reason, self.file, line);
    }

    fn simple_interpolation(&mut self, mut raw: &str, at: usize) -> Result<bool, LimitReached> {
        self.budget.spend(raw.len().max(1))?;
        while let Some(brace) = raw.find(['{', '}']) {
            raw = &raw[brace..];
            if raw.starts_with("{{") || raw.starts_with("}}") {
                raw = &raw[2..];
                continue;
            }
            let Some((field, tail)) = raw.strip_prefix('{').and_then(|raw| raw.split_once('}'))
            else {
                return Ok(false);
            };
            let field = field.trim();
            let name = ["!r", "!s", "!a"]
                .iter()
                .find_map(|suffix| field.strip_suffix(suffix))
                .unwrap_or(field)
                .trim();
            if !module_identifier(name)
                || matches!(name, "env" | "environ" | "environment")
                || self.bindings.imported_spelling(name, at).is_some()
                || self.bindings.reference(name, at).is_some_and(|rhs| {
                    self.tokens.name(rhs.start).is_some() && self.tokens.chain(rhs.start) == rhs.end
                })
            {
                return Ok(false);
            }
            raw = tail;
        }
        Ok(true)
    }
}

fn typing_subscript(name: &str) -> bool {
    name.strip_prefix("typing.").is_some_and(|name| {
        matches!(
            name,
            "Annotated"
                | "Callable"
                | "ClassVar"
                | "Dict"
                | "Final"
                | "FrozenSet"
                | "Iterable"
                | "Iterator"
                | "List"
                | "Literal"
                | "Mapping"
                | "Optional"
                | "Sequence"
                | "Set"
                | "Tuple"
                | "Type"
                | "Union"
        )
    })
}

fn static_os_probe(call: &str, attribute: &str) -> bool {
    attribute.strip_prefix("O_").is_some_and(|flag| {
        !flag.is_empty()
            && flag
                .bytes()
                .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
    }) || (call == "hasattr" && matches!(attribute, "fchmod" | "getgid" | "getuid" | "geteuid"))
}

fn nested_module(name: &str) -> bool {
    let Some((root, tail)) = name.split_once('.') else {
        return false;
    };
    imports::stdlib_module(root)
        && tail.split('.').any(|segment| {
            matches!(
                segment,
                "os" | "sys"
                    | "subprocess"
                    | "codecs"
                    | "builtins"
                    | "_os"
                    | "_sys"
                    | "io"
                    | "importlib"
            )
        })
}

fn environment_member(name: &str) -> bool {
    [
        "os.environ.",
        "os.environb.",
        "posix.environ.",
        "nt.environ.",
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix))
}

fn is_environment(name: &str) -> bool {
    matches!(
        name,
        "os.environ" | "os.environb" | "posix.environ" | "nt.environ"
    )
}

fn module_identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn is_host_argument(name: &str) -> bool {
    matches!(
        name,
        "asyncio.open_connection"
            | "asyncio.start_server"
            | "loop.create_connection"
            | "loop.create_server"
            | "socket.gethostbyname"
            | "socket.gethostbyname_ex"
            | "socket.gethostbyaddr"
            | "socket.getaddrinfo"
            | "imaplib.IMAP4"
            | "imaplib.IMAP4_SSL"
            | "poplib.POP3"
            | "poplib.POP3_SSL"
            | "nntplib.NNTP"
            | "nntplib.NNTP_SSL"
            | "http.client.HTTPConnection"
            | "http.client.HTTPSConnection"
            | "socket.create_connection"
            | "socket.create_server"
            | "@socket.connect"
            | "@socket.connect_ex"
            | "smtplib.SMTP"
            | "smtplib.SMTP_SSL"
            | "smtplib.LMTP"
            | "ftplib.FTP"
            | "ftplib.FTP_TLS"
            | "@paramiko.connect"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_megabyte_of_nested_calls_imports_and_dotted_names_uses_linear_steps() {
        const MIB: usize = 1024 * 1024;
        let unit = "import urllib.request as req\nreq.urlopen('https://fixture.example/path')\n";
        let mut source = unit.repeat(MIB / unit.len());
        source.push_str(&format!(
            "ignore({}None{})\n",
            "(".repeat(2_048),
            ")".repeat(2_048)
        ));
        source.push_str(&format!("reject{}()\n", ".namespace".repeat(2_048)));
        let mut budget = Budget::default();
        let got = read_python(&source, "large.py", 1, &mut budget);
        assert!(source.len() >= MIB);
        assert_eq!(got.findings.hosts.len(), MIB / unit.len());
        assert!(got.findings.unfollowed.is_empty());

        // The public budget can be drained without a clock or test-only counters.
        let available = source.len() * 64;
        let mut remaining = 0;
        let mut chunk = available.next_power_of_two();
        while chunk != 0 {
            if budget.spend(chunk).is_ok() {
                remaining += chunk;
            }
            chunk /= 2;
        }
        let used = available - remaining;
        assert!(used >= MIB / unit.len() * 16, "{used} steps");
        assert!(used < source.len() * 4, "{used} steps");
    }
}
