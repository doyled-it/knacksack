use std::{borrow::Cow, collections::BTreeSet, ops::Range};

use super::{
    Budget, CodeFindings, Edge, Finding, LimitReached, ReadOutput, Reason, launch::url_host, shell,
    tables::sensitive_path,
};

mod lexer;
mod syntax;
#[path = "tables/python.rs"]
mod table;
mod values;

use lexer::Kind;
use syntax::{Bindings, Definition, Tokens};
use table::{CALLS, Call};
use values::Value;

const UNKNOWN_HOST: &str = "(host given at run time)";
const UNKNOWN_PATH: &str = "(path built at run time)";
const UNKNOWN_PROGRAM: &str = "(a program chosen at run time)";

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

pub(super) fn read_package_file(
    findings: &mut CodeFindings,
    budget: &mut Budget,
    path: &str,
    content: &str,
) {
    let read = read_admitted_python(content, path, 1, budget, 0).findings;
    if read
        .unfollowed
        .iter()
        .any(|item| item.reason == Reason::LimitReached)
    {
        findings.skip(path, "Python input or step limit reached");
    } else if read
        .unfollowed
        .iter()
        .any(|item| item.reason == Reason::FileNotRead)
    {
        findings.skip(path, "Python contains unread code");
    } else {
        findings.files.read.push(path.into());
    }
    findings.extend(read);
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
                contacted: BTreeSet::new(),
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
    contacted: BTreeSet<usize>,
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
        if matches!(self.tokens.0[at].kind, Kind::DynamicText) {
            self.uncertain(Reason::ComputedAccess, line);
        }
        if self.tokens.mark(at, b'.')
            && self.tokens.name(at + 1).is_some()
            && self.tokens.mark(at + 2, b'(')
            && self.tokens.close(at + 2).is_some()
            && let Some(prev) = at.checked_sub(1)
            && self.tokens.mark(prev, b')')
        {
            let start = self
                .call_start(prev)
                .unwrap_or_else(|| self.tokens.0[prev].pair.unwrap_or(prev));
            self.method(start..at, at + 1, at + 2, line)?;
            self.remember_call(at + 2, start);
            return Ok(at + 2);
        }
        let Some(first) = self.tokens.name(at) else {
            return Ok(at + 1);
        };
        let end = self.tokens.chain(at);
        let name = self.bindings.resolved(self.tokens, at, end, self.budget)?;
        if self.tokens.mark(end, b'(') && self.tokens.close(end).is_some() {
            // A dotted call through a parameter does not name an imported function.
            if !self.is_parameter(first, at) && self.call(&name, end, line)? {
                self.remember_call(end, at);
            } else if end == at + 3 {
                self.method(at..at + 1, at + 2, end, line)?;
                self.remember_call(end, at);
            } else {
                self.remember_call(end, at);
            }
        } else if name == "os.environ" {
            if self.tokens.mark(end, b'[') {
                if let Some(close) = self.tokens.close(end) {
                    self.environment(Some(end + 1..close), line)?;
                }
            } else {
                self.uncertain(Reason::ReadsWholeEnvironment, line);
            }
        } else if name.starts_with("os.environ.") {
            self.uncertain(Reason::ReadsWholeEnvironment, line);
        }
        Ok(end)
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

    fn method(
        &mut self,
        receiver: Range<usize>,
        method: usize,
        open: usize,
        line: usize,
    ) -> Result<(), LimitReached> {
        let name = self.tokens.name(method).unwrap_or_default();
        if name == "get"
            && receiver.len() == 1
            && let Some(local @ ("environ" | "env" | "environment")) =
                self.tokens.name(receiver.start)
        {
            if self.is_parameter(local, receiver.start) {
                self.uncertain(Reason::EnvironmentPassedIn, line);
            } else {
                let key = self.argument(open, 0, "key")?;
                self.environment(key, line)?;
            }
        }
        self.budget.spend(1)?;
        let Some(rule) = CALLS
            .iter()
            .find_map(|(key, rule)| (key.strip_prefix("@path.") == Some(name)).then_some(*rule))
        else {
            return Ok(());
        };
        let Value::Path(path) = self.value(receiver, true, 0)? else {
            return Ok(());
        };
        match rule {
            Call::PathOpen => self.open(path.as_deref(), open, 0, line)?,
            Call::ReadPath => self.read(path.as_deref(), line),
            Call::WritePath => self.write(path.as_deref(), line),
            Call::MovePath => {
                self.write(path.as_deref(), line);
                self.write_argument(open, 0, &["target"], line)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn call(&mut self, name: &str, open: usize, line: usize) -> Result<bool, LimitReached> {
        // globals()[key] is access through a dynamic namespace, even with a literal key.
        if name == "globals"
            && self
                .tokens
                .close(open)
                .is_some_and(|close| self.tokens.mark(close + 1, b'['))
        {
            self.uncertain(Reason::ComputedAccess, line);
        }
        self.budget.spend(1)?;
        let Some(rule) = CALLS.iter().find_map(|(key, rule)| {
            (name == *key
                || key
                    .strip_suffix('*')
                    .is_some_and(|prefix| name.starts_with(prefix)))
            .then_some(*rule)
        }) else {
            if name.starts_with("os.environ.") {
                self.uncertain(Reason::ReadsWholeEnvironment, line);
                return Ok(true);
            }
            return Ok(false);
        };
        match rule {
            Call::Program | Call::Spawn | Call::Shell => self.process(name, rule, open, line)?,
            Call::Network => self.network(name, open, line)?,
            Call::Open => {
                let file = self.argument(open, 0, "file")?;
                let path = self.operand(file)?.into_text();
                self.open(path.as_deref(), open, 1, line)?;
            }
            Call::Write => self.write_argument(open, 0, &["path"], line)?,
            Call::Move | Call::Copy => {
                if matches!(rule, Call::Move) {
                    self.write_argument(open, 0, &["src"], line)?;
                } else if let Some(source) = self.argument_any(open, 0, &["src", "fsrc"])? {
                    let path = self.operand(Some(source))?.into_text();
                    self.read(path.as_deref(), line);
                }
                self.write_argument(open, 1, &["dst", "fdst", "target"], line)?;
            }
            Call::Temp | Call::TempIfKept => {
                if matches!(rule, Call::Temp) || self.keyword_is(open, "delete", "False")? {
                    self.write_argument(open, usize::MAX, &["dir"], line)?;
                }
            }
            Call::Env => {
                let key = self.argument(open, 0, "key")?;
                self.environment(key, line)?;
            }
            Call::Dynamic => self.uncertain(Reason::RunsCodeBuiltAtRunTime, line),
            Call::Import => {
                let name_argument = self.argument(open, 0, "name")?;
                if !matches!(self.operand(name_argument)?, Value::Text(..)) {
                    let reason = if name == "importlib.import_module" {
                        Reason::ComputedAccess
                    } else {
                        Reason::LoadsCodeAtRunTime
                    };
                    self.uncertain(reason, line);
                }
            }
            Call::Access => {
                let attribute = self.argument(open, 1, "name")?;
                if !matches!(self.operand(attribute)?, Value::Text(..)) {
                    self.uncertain(Reason::ComputedAccess, line);
                }
            }
            Call::ReadPath | Call::PathOpen | Call::WritePath | Call::MovePath => return Ok(false),
        }
        Ok(true)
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
        let position = usize::from(matches!(
            name,
            "requests.request" | "httpx.request" | "aiohttp.request" | "urllib3.request"
        ));
        let range = self.argument_any(
            open,
            position,
            &["url", "uri", "host", "address", "fullurl"],
        )?;
        let operand = self.operand(range)?;
        let host = match &operand {
            Value::Text(url, source) if url_host(url).is_some() => {
                if let Some(source) = source {
                    self.contacted.insert(*source);
                }
                url_host(url).unwrap_or(UNKNOWN_HOST)
            }
            _ => UNKNOWN_HOST,
        };
        self.output
            .findings
            .hosts
            .push(Finding::new(host, self.file, line));
        Ok(())
    }

    fn environment(
        &mut self,
        range: Option<Range<usize>>,
        line: usize,
    ) -> Result<(), LimitReached> {
        if let Value::Text(name, _) = self.operand(range)? {
            self.output
                .findings
                .env
                .push(Finding::new(name.as_ref(), self.file, line));
        } else {
            self.uncertain(Reason::EnvNameAtRunTime, line);
        }
        Ok(())
    }

    fn open(
        &mut self,
        path: Option<&str>,
        open: usize,
        mode_pos: usize,
        line: usize,
    ) -> Result<(), LimitReached> {
        let mode = self.argument(open, mode_pos, "mode")?;
        if let Some(mode) = mode {
            match self.value(mode, true, 0)? {
                Value::Text(mode, _) if mode.contains(['w', 'a', 'x', '+']) => {
                    self.write(path, line);
                    if mode.contains('+') {
                        self.read(path, line);
                    }
                }
                Value::Text(..) => self.read(path, line),
                _ => self.uncertain(Reason::ComputedAccess, line),
            }
        } else {
            self.read(path, line);
        }
        Ok(())
    }

    fn write_argument(
        &mut self,
        open: usize,
        index: usize,
        names: &[&str],
        line: usize,
    ) -> Result<(), LimitReached> {
        let argument = self.argument_any(open, index, names)?;
        if let Some(range) = &argument
            && self.tokens.name(range.start).is_some()
            && self.tokens.chain(range.start) == range.end
            && matches!(
                self.bindings
                    .resolved(self.tokens, range.start, range.end, self.budget)?
                    .as_ref(),
                "sys.stdout" | "sys.stderr" | "sys.stdout.buffer" | "sys.stderr.buffer"
            )
        {
            return Ok(());
        }
        let path = self.operand(argument)?.into_text();
        self.write(path.as_deref(), line);
        Ok(())
    }

    fn write(&mut self, path: Option<&str>, line: usize) {
        self.output.findings.writes.push(Finding::new(
            path.unwrap_or(UNKNOWN_PATH),
            self.file,
            line,
        ));
    }

    fn read(&mut self, path: Option<&str>, line: usize) {
        if let Some(path) = path {
            if sensitive_path(path) {
                self.output
                    .findings
                    .reads
                    .push(Finding::new(path, self.file, line));
            }
        } else {
            self.uncertain(Reason::ComputedAccess, line);
        }
    }

    fn uncertain(&mut self, reason: Reason, line: usize) {
        self.output.findings.uncertain(reason, self.file, line);
    }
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
