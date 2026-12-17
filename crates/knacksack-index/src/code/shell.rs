use std::collections::{BTreeMap, BTreeSet};

use super::{
    Budget, CodeFindings, Finding, LimitReached, Reason,
    launch::{package_path, package_root_path, url_host},
    tables::{self, Arguments, Environment, WriteOperands},
};

mod lexer;

use lexer::{Lexer, Op, Piece, Redirect, RedirectKind, Token, Word, identifier};

pub(super) const MAX_DEPTH: usize = 32;
const UNKNOWN_HOST: &str = "(host given at run time)";
const UNKNOWN_PATH: &str = "(path built at run time)";

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Language {
    Shell,
    Python,
    JavaScript,
}

impl Language {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Shell => "shell",
            Self::Python => "python",
            Self::JavaScript => "javascript",
        }
    }
}

#[derive(Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct EmbeddedCode {
    pub language: Language,
    pub text: String,
    pub file: String,
    pub line: usize,
}

#[derive(Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Edge {
    pub path: String,
    pub file: String,
    pub line: usize,
    pub kind: EdgeKind,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum EdgeKind {
    Script {
        language: Option<Language>,
        rooted: bool,
    },
    UnsupportedScript {
        rooted: bool,
    },
    Command,
    JavaScriptImport,
    PythonImport {
        required: bool,
    },
}

#[derive(Debug, Default)]
pub struct ReadOutput {
    pub findings: CodeFindings,
    pub embedded: Vec<EmbeddedCode>,
    pub edges: Vec<Edge>,
}

impl ReadOutput {
    pub(super) fn finish(&mut self) {
        self.findings.finish();
        self.embedded.sort_unstable_by(|a, b| {
            (&a.file, a.line, a.language, &a.text).cmp(&(&b.file, b.line, b.language, &b.text))
        });
        self.embedded.dedup();
        self.edges.sort_unstable();
        self.edges.dedup();
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct Value {
    texts: Vec<String>,
    dynamic: bool,
    line: usize,
}

impl Value {
    fn literal(text: &str, line: usize) -> Self {
        Self {
            texts: vec![text.into()],
            dynamic: false,
            line,
        }
    }

    fn unknown(line: usize) -> Self {
        Self {
            dynamic: true,
            line,
            ..Self::default()
        }
    }

    pub(super) fn is(&self, text: &str) -> bool {
        self.texts.iter().any(|value| value == text)
    }

    pub(super) fn starts_with(&self, prefix: char) -> bool {
        self.texts.iter().any(|value| value.starts_with(prefix))
    }

    pub(super) fn has_prefix(&self, prefixes: &[&str]) -> bool {
        self.texts
            .iter()
            .any(|value| prefixes.iter().any(|prefix| value.starts_with(prefix)))
    }

    fn stripping(&self, prefix: &str) -> Self {
        Self {
            texts: self
                .texts
                .iter()
                .filter_map(|text| text.strip_prefix(prefix).map(str::to_owned))
                .collect(),
            ..*self
        }
    }

    fn append(&mut self, other: &Value, budget: &mut Budget) -> Result<(), LimitReached> {
        self.dynamic |= other.dynamic;
        if other.texts.is_empty() {
            return Ok(());
        }
        if self.texts.len() > 1 && other.texts.len() > 1 {
            self.texts.clear();
            self.dynamic = true;
            return Ok(());
        }
        if let [prefix] = self.texts.as_slice() {
            if let [suffix] = other.texts.as_slice() {
                budget.spend(suffix.len().max(1))?;
                self.texts[0].push_str(suffix);
                return Ok(());
            }
            for text in &other.texts {
                budget.spend(prefix.len().saturating_add(text.len()).max(1))?;
            }
            self.texts = other
                .texts
                .iter()
                .map(|text| format!("{prefix}{text}"))
                .collect();
        } else {
            for prefix in &mut self.texts {
                let suffix = &other.texts[0];
                budget.spend(suffix.len().max(1))?;
                prefix.push_str(suffix);
            }
        }
        Ok(())
    }
}

struct Reader<'a, 'b> {
    file: &'a str,
    budget: &'b mut Budget,
    output: &'b mut ReadOutput,
    scopes: Vec<Scope>,
}

#[derive(Default)]
struct Scope {
    locals: BTreeMap<String, Value>,
    functions: BTreeSet<String>,
}

#[derive(Default)]
struct Command<'a, 's> {
    words: Vec<&'a Word<'s>>,
    redirects: Vec<&'a Redirect<'s>>,
    pipe_in: bool,
}

impl<'a, 's> Command<'a, 's> {
    fn empty(&self) -> bool {
        self.words.is_empty() && self.redirects.is_empty()
    }
}

/// Read one shell input. Nested code uses the same input and step budget.
pub fn read_shell(text: &str, file: &str, line: usize, budget: &mut Budget) -> ReadOutput {
    if budget.add_input(text.len()).is_err() {
        let mut output = ReadOutput::default();
        output.findings.uncertain(Reason::LimitReached, file, line);
        output.finish();
        return output;
    }
    read_admitted_shell(text, file, line, budget)
}

pub(super) fn read_admitted_shell(
    text: &str,
    file: &str,
    line: usize,
    budget: &mut Budget,
) -> ReadOutput {
    read_nested_shell(text, file, line, budget, 0)
}

pub(super) fn read_nested_shell(
    text: &str,
    file: &str,
    line: usize,
    budget: &mut Budget,
    depth: usize,
) -> ReadOutput {
    let mut output = ReadOutput::default();
    Reader::new(file, budget, &mut output).shell(text, line, depth);
    output.finish();
    output
}

pub(super) fn read_argv(
    program: &str,
    args: &[&str],
    file: &str,
    budget: &mut Budget,
) -> ReadOutput {
    let size = args.iter().fold(program.len(), |size, word| {
        size.saturating_add(word.len()).saturating_add(1)
    });
    if budget.add_input(size).is_err() {
        let mut output = ReadOutput::default();
        output.findings.uncertain(Reason::LimitReached, file, 1);
        output.finish();
        return output;
    }
    read_nested_argv(program, args, file, 1, budget, 0)
}

pub(super) fn read_nested_argv(
    program: &str,
    args: &[&str],
    file: &str,
    line: usize,
    budget: &mut Budget,
    depth: usize,
) -> ReadOutput {
    let mut output = ReadOutput::default();
    if depth >= MAX_DEPTH {
        output.findings.uncertain(Reason::LimitReached, file, line);
    } else {
        let args: Vec<_> = args.iter().map(|word| Value::literal(word, line)).collect();
        let mut reader = Reader::new(file, budget, &mut output);
        if reader
            .program(program, &args, &[], false, line, depth, false)
            .is_err()
        {
            reader.uncertain(Reason::LimitReached, line);
        }
    }
    output.finish();
    output
}

impl<'a, 'b> Reader<'a, 'b> {
    fn new(file: &'a str, budget: &'b mut Budget, output: &'b mut ReadOutput) -> Self {
        Self {
            file,
            budget,
            output,
            scopes: vec![Scope::default()],
        }
    }

    fn scope(&mut self) -> &mut Scope {
        self.scopes.last_mut().expect("root shell scope")
    }

    fn push_scope(&mut self) -> Result<(), LimitReached> {
        if self.scopes.len() >= MAX_DEPTH {
            return Err(LimitReached);
        }
        self.scopes.push(Scope::default());
        Ok(())
    }

    fn uncertain(&mut self, reason: Reason, line: usize) {
        self.output.findings.uncertain(reason, self.file, line);
    }

    fn shell(&mut self, text: &str, line: usize, depth: usize) {
        match Lexer::new(text, line, self.budget).tokens(depth, None) {
            Ok(tokens) => {
                if self.visit(&tokens, depth).is_err() {
                    self.uncertain(Reason::LimitReached, line);
                }
            }
            Err(error) => self.uncertain(error.reason, error.line),
        }
    }

    fn nested(&mut self) -> Reader<'_, '_> {
        Reader::new(self.file, self.budget, self.output)
    }

    fn visit(&mut self, tokens: &[Token<'_>], depth: usize) -> Result<(), LimitReached> {
        if depth >= MAX_DEPTH {
            return Err(LimitReached);
        }
        let mut command = Command::default();
        let mut index = 0;
        let mut cases = Vec::new();
        let mut braces = Vec::new();
        let mut function_body = false;
        let mut test = false;
        let mut branch = 0usize;
        while let Some(token) = tokens.get(index) {
            self.budget.spend(1)?;
            index += 1;
            if let Some(name) = function_name(token, tokens.get(index..).unwrap_or_default())
                && command.empty()
                && !test
                && !cases.last().is_some_and(|pattern| *pattern)
            {
                self.scope().functions.insert(name.into());
                function_body = true;
                index += if bare(token) == Some("function") {
                    1
                } else {
                    0
                };
                if matches!(
                    tokens.get(index..index + 2),
                    Some([Token::Op(Op::Open), Token::Op(Op::Close)])
                ) {
                    index += 2;
                }
                continue;
            }
            if test {
                if bare(token) == Some("]]") {
                    self.command(std::mem::take(&mut command), depth, branch)?;
                    test = false;
                } else if let Token::Word(word) = token {
                    command.words.push(word);
                }
                continue;
            }
            if let Some(pattern) = cases.last_mut()
                && *pattern
            {
                match token {
                    Token::Op(Op::Close) => *pattern = false,
                    _ if bare(token) == Some("esac") => {
                        cases.pop();
                        branch = branch.saturating_sub(1);
                    }
                    Token::Word(word)
                        if word.pieces.iter().any(|piece| {
                            matches!(
                                piece,
                                Piece::Substitution(_) | Piece::Variable { .. } | Piece::Unknown(_)
                            )
                        }) =>
                    {
                        self.resolve(word, depth)?;
                    }
                    _ => {}
                }
                continue;
            }
            match token {
                Token::Word(word) => match word.bare() {
                    Some("in")
                        if command.words.first().and_then(|word| word.bare()) == Some("case") =>
                    {
                        self.command(std::mem::take(&mut command), depth, branch)?;
                        cases.push(true);
                        branch += 1;
                    }
                    Some("esac") if command.empty() => {
                        cases.pop();
                        branch = branch.saturating_sub(1);
                    }
                    Some("if" | "while" | "until") if command.empty() => branch += 1,
                    Some("fi" | "done") if command.empty() => branch = branch.saturating_sub(1),
                    Some("{") if command.empty() => {
                        braces.push(function_body);
                        if function_body {
                            self.push_scope()?;
                            function_body = false;
                        }
                    }
                    Some("}") if command.empty() => {
                        if braces.pop() == Some(true) {
                            self.scopes.pop();
                        }
                    }
                    Some("then" | "else" | "elif" | "do" | "!" | "time") if command.empty() => {}
                    Some("[[") if command.empty() => {
                        test = true;
                        command.words.push(word);
                    }
                    _ => command.words.push(word),
                },
                Token::Redirect(redirect) => command.redirects.push(redirect),
                Token::Op(op) => {
                    let was_empty = command.empty();
                    let pipe_in = command.pipe_in;
                    self.command(std::mem::take(&mut command), depth, branch)?;
                    match op {
                        Op::Open => {
                            self.push_scope()?;
                            function_body = false;
                        }
                        Op::Close if self.scopes.len() > 1 => {
                            self.scopes.pop();
                        }
                        _ => {}
                    }
                    command.pipe_in =
                        *op == Op::Pipe || (*op == Op::Newline && was_empty && pipe_in);
                    if *op == Op::CaseEnd
                        && let Some(pattern) = cases.last_mut()
                    {
                        *pattern = true;
                    }
                }
            }
        }
        self.command(command, depth, branch)?;
        if test || !cases.is_empty() {
            self.uncertain(Reason::FileNotRead, 1);
        }
        Ok(())
    }

    fn resolve(&mut self, word: &Word<'_>, depth: usize) -> Result<Value, LimitReached> {
        let mut value = Value::literal("", word.line);
        for piece in &word.pieces {
            self.budget.spend(1)?;
            let part = match piece {
                Piece::Literal(text) => {
                    self.budget.spend(text.len())?;
                    Value::literal(text, word.line)
                }
                Piece::Variable { name, raw, quoted } => {
                    if let Some(local) = self
                        .scopes
                        .iter()
                        .rev()
                        .find_map(|scope| scope.locals.get(*name))
                    {
                        for text in &local.texts {
                            self.budget.spend(text.len().max(1))?;
                        }
                        let mut local = local.clone();
                        local.dynamic |= !quoted
                            && local.texts.iter().any(|text| {
                                text.contains(|ch: char| ch.is_whitespace() || "*?[".contains(ch))
                            });
                        local
                    } else {
                        if !tables::SHELL_VARIABLES.contains(name) {
                            self.output
                                .findings
                                .env
                                .push(Finding::new(*name, self.file, word.line));
                        }
                        match *name {
                            "CLAUDE_PLUGIN_ROOT" | "PLUGIN_ROOT" => Value::literal(raw, word.line),
                            _ => Value {
                                dynamic: true,
                                ..Value::literal(raw, word.line)
                            },
                        }
                    }
                }
                Piece::Unknown(reason) => {
                    self.uncertain(*reason, word.line);
                    Value::unknown(word.line)
                }
                Piece::Glob(ch) => Value {
                    dynamic: true,
                    ..Value::literal(&ch.to_string(), word.line)
                },
                Piece::Substitution(tokens) => {
                    self.nested().visit(tokens, depth + 1)?;
                    Value::unknown(word.line)
                }
            };
            value.append(&part, self.budget)?;
        }
        Ok(value)
    }

    fn command(
        &mut self,
        command: Command<'_, '_>,
        depth: usize,
        branch: usize,
    ) -> Result<(), LimitReached> {
        let mut values = Vec::new();
        for word in &command.words {
            values.push(self.resolve(word, depth)?);
        }
        let mut redirects = Vec::new();
        for redirect in command.redirects {
            let kind = redirect.kind;
            let target = if let Some(body) = &redirect.body {
                if body.expand {
                    let word = Lexer::new(&body.text, body.line, self.budget).template(depth + 1);
                    match word {
                        Ok(word) => {
                            self.resolve(&word, depth + 1)?;
                        }
                        Err(error) => self.uncertain(error.reason, error.line),
                    }
                }
                Value::literal("", redirect.target.line)
            } else {
                self.resolve(&redirect.target, depth)?
            };
            if matches!(kind, RedirectKind::Read | RedirectKind::ReadWrite) {
                self.sensitive(&target);
            }
            if matches!(kind, RedirectKind::Write | RedirectKind::ReadWrite) {
                self.write(&target);
            }
            redirects.push(redirect);
        }
        let assignments = command
            .words
            .iter()
            .take_while(|word| assignment_name(word).is_some())
            .count();
        if assignments == values.len() {
            for (word, value) in command.words.iter().zip(&values) {
                self.assign(word, value, branch);
            }
            return Ok(());
        }
        let (program, args) = values[assignments..]
            .split_first()
            .expect("command has a word");
        let command_word = command.words[assignments];
        match command_word.bare() {
            Some("for" | "select") => {
                if let [name, keyword, items @ ..] = args
                    && keyword.is("in")
                    && let [name] = name.texts.as_slice()
                    && identifier(name)
                {
                    let mut values = Value::unknown(program.line);
                    values.dynamic = false;
                    for item in items {
                        values.dynamic |= item.dynamic;
                        values.texts.extend(item.texts.iter().cloned());
                    }
                    values.texts.sort_unstable();
                    values.texts.dedup();
                    self.scope().locals.insert(name.clone(), values);
                } else {
                    self.uncertain(Reason::CommandBuiltAtRunTime, program.line);
                }
            }
            Some("case") => {}
            Some("local" | "declare" | "typeset" | "export" | "readonly") => {
                for (word, value) in command.words[assignments + 1..].iter().zip(args) {
                    self.assign(word, value, branch);
                }
                if program.is("export") {
                    self.environment(Environment::Export, args, program.line);
                }
            }
            Some("unset" | "read" | "readarray" | "mapfile" | "getopts") => {
                for arg in args {
                    for name in &arg.texts {
                        if identifier(name) {
                            self.scope()
                                .locals
                                .insert(name.clone(), Value::unknown(arg.line));
                        }
                    }
                }
            }
            Some("command" | "builtin" | "exec") => {
                if program.is("exec") {
                    self.uncertain(Reason::RunsCodeBuiltAtRunTime, program.line);
                }
                let args = if args.first().is_some_and(|arg| arg.is("-p")) {
                    &args[1..]
                } else {
                    args
                };
                let args = if args.first().is_some_and(|arg| arg.is("--")) {
                    &args[1..]
                } else {
                    args
                };
                if let Some((program, args)) = args.split_first()
                    && !program.starts_with('-')
                {
                    self.program_value(program, args, &redirects, command.pipe_in, depth, true)?;
                }
            }
            _ => self.program_value(program, args, &redirects, command.pipe_in, depth, true)?,
        }
        Ok(())
    }

    fn assign(&mut self, word: &Word<'_>, value: &Value, branch: usize) {
        if let Some(name) = assignment_name(word) {
            let mut value = value.stripping(&word.raw[..name.len() + 1]);
            value.dynamic |= branch > 0;
            self.scope().locals.insert(name.into(), value);
        }
    }

    fn program_value(
        &mut self,
        program: &Value,
        args: &[Value],
        redirects: &[&Redirect<'_>],
        pipe_in: bool,
        depth: usize,
        shell: bool,
    ) -> Result<(), LimitReached> {
        if program.dynamic {
            self.uncertain(Reason::ProgramFromVariable, program.line);
        }
        for candidate in &program.texts {
            if candidate.is_empty()
                || (program.dynamic
                    && candidate.contains(|ch: char| ch.is_whitespace() || "$*?[".contains(ch)))
            {
                continue;
            }
            self.program(
                candidate,
                args,
                redirects,
                pipe_in,
                program.line,
                depth,
                shell,
            )?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn program(
        &mut self,
        program: &str,
        args: &[Value],
        redirects: &[&Redirect<'_>],
        pipe_in: bool,
        line: usize,
        depth: usize,
        shell: bool,
    ) -> Result<(), LimitReached> {
        self.budget.spend(5)?;
        let name = program.rsplit('/').next().unwrap_or(program);
        if shell
            && self
                .scopes
                .iter()
                .rev()
                .any(|scope| scope.functions.contains(program))
        {
            return Ok(());
        }
        if !shell || !tables::BUILTINS.contains(&program) {
            self.output.findings.programs.push(Finding::new(
                package_path(program),
                self.file,
                line,
            ));
        }
        if is_script_path(program) {
            self.script_edge(program, line, None);
        }
        if shell {
            match program {
                "source" | "." => {
                    self.source(args.first(), line, Language::Shell);
                    return Ok(());
                }
                "eval" | "exec" | "trap" | "alias" => {
                    self.uncertain(Reason::RunsCodeBuiltAtRunTime, line)
                }
                _ => {}
            }
        }
        if let Some((_, kind)) = tables::ENVIRONMENT_READERS
            .iter()
            .find(|(reader, _)| name == *reader)
        {
            self.environment(*kind, args, line);
        }
        let downloader = matches_table(tables::DOWNLOADERS, name, args);
        if downloader {
            self.uncertain(Reason::DownloadsAndRuns, line);
        }
        let wrapper = matches_table(tables::WRAPPERS, name, args);
        if wrapper {
            self.uncertain(Reason::RunsThroughAWrapper, line);
        }
        let network = downloader
            || tables::NETWORK_PROGRAMS.contains(&name)
            || (name == "git" && args.iter().any(|arg| arg.is("clone") || arg.is("fetch")));
        self.urls(args, name, network, line)?;
        if name == "security"
            && args
                .iter()
                .flat_map(|arg| &arg.texts)
                .any(|text| text.starts_with("find-"))
        {
            self.output
                .findings
                .reads
                .push(Finding::new("keychain", self.file, line));
        }
        if let Some((_, operands, options)) = tables::WRITE_PROGRAMS
            .iter()
            .find(|(program, _, _)| name == *program)
        {
            self.write_program(*operands, options, args, line);
        } else if !matches!(name, "echo" | "printf" | ":" | "test" | "[" | "[[") {
            for arg in args {
                self.sensitive(arg);
            }
        } else if matches!(name, "test" | "[" | "[[") {
            for pair in args.windows(2) {
                if pair[0].is("-r") || pair[0].is("-e") || pair[0].is("-f") || pair[0].is("-d") {
                    self.sensitive(&pair[1]);
                }
            }
        } else if name == "printf" && args.first().is_some_and(|arg| arg.is("-v")) {
            self.uncertain(Reason::ComputedAccess, line);
        }
        if let Some(language) = interpreter(name) {
            self.interpret(language, args, redirects, pipe_in, line, depth);
        } else if matches!(
            name,
            "ruby" | "pwsh" | "powershell" | "perl" | "lua" | "php" | "Rscript" | "tclsh"
        ) {
            if args.iter().any(|arg| {
                ["-e", "-E", "-c", "-Command"]
                    .iter()
                    .any(|flag| arg.is(flag))
            }) {
                self.uncertain(Reason::RunsThroughAWrapper, line);
            } else if let Some(arg) = args.iter().find(|arg| !arg.starts_with('-')) {
                if arg.dynamic {
                    self.uncertain(Reason::LoadsCodeAtRunTime, arg.line);
                } else {
                    for path in &arg.texts {
                        self.edge(
                            package_path(path),
                            arg.line,
                            EdgeKind::UnsupportedScript {
                                rooted: package_root_path(path).is_some(),
                            },
                        );
                    }
                }
            }
        }
        Ok(())
    }

    fn environment(&mut self, kind: Environment, args: &[Value], line: usize) {
        match kind {
            Environment::Whole if args.iter().all(|arg| arg.starts_with('-')) => {
                self.uncertain(Reason::ReadsWholeEnvironment, line)
            }
            Environment::Export if args.iter().any(|arg| arg.is("-p")) => {
                self.uncertain(Reason::ReadsWholeEnvironment, line)
            }
            Environment::Names => {
                let mut names = args.iter().filter(|arg| !arg.starts_with('-')).peekable();
                if names.peek().is_none() {
                    self.uncertain(Reason::ReadsWholeEnvironment, line);
                }
                for arg in names {
                    if arg.dynamic {
                        self.uncertain(Reason::EnvNameAtRunTime, arg.line);
                    }
                    for name in arg.texts.iter().filter(|name| identifier(name)) {
                        self.output
                            .findings
                            .env
                            .push(Finding::new(name, self.file, arg.line));
                    }
                }
            }
            _ => {}
        }
    }

    fn urls(
        &mut self,
        args: &[Value],
        name: &str,
        network: bool,
        line: usize,
    ) -> Result<(), LimitReached> {
        let mut found = false;
        let ssh_destination = (name == "ssh")
            .then(|| tables::ssh_destination(args))
            .flatten();
        let mut curl_data = false;
        for (index, arg) in args.iter().enumerate() {
            self.budget.spend(1)?;
            let contact = network
                && (name != "ssh" || ssh_destination == Some(index))
                && !curl_data
                && (name != "curl" || !arg.has_prefix(tables::CURL_DATA_OPTIONS));
            curl_data = name == "curl" && tables::CURL_DATA_OPTIONS.iter().any(|flag| arg.is(flag));
            for text in &arg.texts {
                for url in urls(text) {
                    if contact {
                        let host = url_host(url)
                            .filter(|host| !host.contains('$'))
                            .unwrap_or(UNKNOWN_HOST);
                        self.output
                            .findings
                            .hosts
                            .push(Finding::new(host, self.file, arg.line));
                        found = true;
                    } else {
                        self.output
                            .findings
                            .mentions
                            .push(Finding::new(url, self.file, arg.line));
                    }
                }
            }
        }
        if network && !found {
            let destination = if name == "ssh" {
                ssh_destination.and_then(|index| args.get(index))
            } else if matches!(
                name,
                "scp"
                    | "sftp"
                    | "nc"
                    | "ncat"
                    | "netcat"
                    | "ping"
                    | "ftp"
                    | "telnet"
                    | "dig"
                    | "host"
                    | "nslookup"
            ) {
                args.iter().find(|arg| !arg.starts_with('-'))
            } else {
                None
            };
            let host = destination
                .filter(|arg| !arg.dynamic)
                .and_then(|arg| arg.texts.first())
                .and_then(|text| text.rsplit('@').next())
                .and_then(|text| text.split(':').next())
                .filter(|text| {
                    !text.is_empty()
                        && text
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
                })
                .unwrap_or(UNKNOWN_HOST);
            self.output
                .findings
                .hosts
                .push(Finding::new(host, self.file, line));
        }
        Ok(())
    }

    fn sensitive(&mut self, arg: &Value) {
        for text in &arg.texts {
            if tables::sensitive_path(text) {
                self.output
                    .findings
                    .reads
                    .push(Finding::new(text, self.file, arg.line));
            } else if text.contains("/../") || text.ends_with("/..") {
                self.uncertain(Reason::ComputedAccess, arg.line);
            }
        }
        if arg.dynamic && !arg.texts.iter().any(|text| tables::sensitive_path(text)) {
            self.uncertain(Reason::ComputedAccess, arg.line);
        }
    }

    fn write(&mut self, arg: &Value) {
        if arg.dynamic {
            self.output
                .findings
                .writes
                .push(Finding::new(UNKNOWN_PATH, self.file, arg.line));
            self.uncertain(Reason::ComputedAccess, arg.line);
        }
        for text in &arg.texts {
            if !matches!(text.as_str(), "" | "-" | "/dev/null")
                && !text.starts_with("/dev/std")
                && (!arg.dynamic || (text.contains('$') && text.contains('/')))
            {
                self.output
                    .findings
                    .writes
                    .push(Finding::new(text, self.file, arg.line));
            }
        }
    }

    fn write_program(
        &mut self,
        kind: WriteOperands,
        option_values: &[&str],
        args: &[Value],
        line: usize,
    ) {
        let mut positionals = Vec::new();
        let mut options = true;
        let mut next_value = false;
        let mut sed_in_place = false;
        let mut sed_expression = false;
        let mut target_directory = false;
        for arg in args {
            if next_value {
                if target_directory {
                    self.write(arg);
                    target_directory = false;
                }
                next_value = false;
            } else if options && arg.is("--") {
                options = false;
            } else if options
                && (arg.is("-t") || arg.is("--target-directory"))
                && matches!(kind, WriteOperands::Destination | WriteOperands::Move)
            {
                target_directory = true;
                next_value = true;
            } else if options && arg.starts_with('-') && !arg.is("-") {
                next_value = option_values.iter().any(|option| arg.is(option));
                sed_in_place |= arg
                    .texts
                    .iter()
                    .any(|text| text.starts_with("-i") || text.starts_with("--in-place"));
                sed_expression |= next_value;
                if let Some(value) = arg
                    .texts
                    .iter()
                    .find_map(|text| text.strip_prefix("--target-directory="))
                {
                    self.write(&Value::literal(value, arg.line));
                }
            } else {
                positionals.push(arg);
            }
        }
        match kind {
            WriteOperands::All | WriteOperands::Move => {
                for arg in positionals {
                    if matches!(kind, WriteOperands::Move) {
                        self.sensitive(arg);
                    }
                    self.write(arg);
                }
            }
            WriteOperands::Destination => {
                if let Some((dest, sources)) = positionals.split_last() {
                    for source in sources {
                        self.sensitive(source);
                    }
                    self.write(dest);
                }
            }
            WriteOperands::Sed => {
                for arg in positionals.into_iter().skip(usize::from(!sed_expression)) {
                    self.sensitive(arg);
                    if sed_in_place {
                        self.write(arg);
                    }
                }
            }
            WriteOperands::Dd => {
                for arg in positionals {
                    let input = arg.stripping("if=");
                    let output = arg.stripping("of=");
                    if !input.texts.is_empty() {
                        self.sensitive(&input);
                    }
                    if !output.texts.is_empty() || arg.dynamic {
                        self.write(&output);
                    }
                }
            }
        }
        if next_value {
            self.uncertain(Reason::ComputedAccess, line);
        }
    }

    fn interpret(
        &mut self,
        language: Language,
        args: &[Value],
        redirects: &[&Redirect<'_>],
        pipe_in: bool,
        line: usize,
        depth: usize,
    ) {
        let code = match language {
            Language::Shell | Language::Python => &["-c"][..],
            Language::JavaScript => &["-e", "--eval", "-p", "--print"][..],
        };
        let mut takes_stdin = true;
        let mut command_mode = false;
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            let attached = match language {
                Language::Python => &["-c"][..],
                Language::JavaScript => &["--eval=", "--print="][..],
                Language::Shell => &[][..],
            };
            if !arg.dynamic
                && let [value] = arg.texts.as_slice()
                && let Some(text) = attached.iter().find_map(|flag| value.strip_prefix(flag))
                && !text.is_empty()
            {
                self.embedded(language, text, arg.line, depth);
                return;
            }
            if code.iter().any(|flag| arg.is(flag))
                || (language == Language::Shell
                    && arg.texts.iter().any(|word| {
                        word.starts_with('-') && !word.starts_with("--") && word.contains('c')
                    }))
            {
                command_mode = true;
                if let Some(text) = args.next() {
                    if text.dynamic {
                        self.uncertain(Reason::RunsThroughAWrapper, text.line);
                    } else {
                        for text_code in &text.texts {
                            self.embedded(language, text_code, text.line, depth);
                        }
                    }
                } else {
                    self.uncertain(Reason::RunsThroughAWrapper, line);
                }
                break;
            }
            if arg.is("-m") && language == Language::Python {
                self.uncertain(Reason::LoadsCodeAtRunTime, arg.line);
                return;
            }
            if !arg.starts_with('-') || arg.is("-") {
                takes_stdin = arg.is("-");
                if !takes_stdin {
                    self.source(Some(arg), line, language);
                }
                break;
            }
        }
        if takes_stdin && !command_mode {
            let input = redirects.iter().rev().find(|redirect| {
                matches!(
                    redirect.kind,
                    RedirectKind::Read
                        | RedirectKind::Here
                        | RedirectKind::HereTabs
                        | RedirectKind::HereString
                )
            });
            if let Some(body) = input.and_then(|redirect| redirect.body.as_ref()) {
                if body.expand
                    && body
                        .text
                        .as_bytes()
                        .iter()
                        .any(|byte| matches!(byte, b'$' | b'`' | b'\\'))
                {
                    self.uncertain(Reason::RunsThroughAWrapper, body.line);
                }
                self.embedded(language, &body.text, body.line, depth);
            } else if input.is_some() || pipe_in || args.len() == 0 {
                self.uncertain(Reason::RunsThroughAWrapper, line);
            }
        }
    }

    fn embedded(&mut self, language: Language, text: &str, line: usize, depth: usize) {
        if language == Language::Shell {
            self.nested().shell(text, line, depth + 1);
        } else {
            self.output.embedded.push(EmbeddedCode {
                language,
                text: text.into(),
                file: self.file.into(),
                line,
            });
            if language == Language::Python {
                let read = super::python::read_admitted_python(
                    text,
                    self.file,
                    line,
                    self.budget,
                    depth + 1,
                );
                if read
                    .findings
                    .unfollowed
                    .iter()
                    .any(|item| matches!(item.reason, Reason::FileNotRead | Reason::LimitReached))
                {
                    self.uncertain(Reason::RunsThroughAWrapper, line);
                }
                self.output.findings.extend(read.findings);
                self.output.edges.extend(read.edges);
                self.output.embedded.extend(read.embedded);
            } else if language == Language::JavaScript && depth + 1 < MAX_DEPTH {
                let read =
                    super::js::read_admitted_js(text, self.file, line, self.budget, depth + 1);
                self.output.findings.extend(read.findings);
                self.output.embedded.extend(read.embedded);
                self.output.edges.extend(read.edges);
            } else if language == Language::JavaScript {
                self.uncertain(Reason::LimitReached, line);
            } else {
                self.uncertain(Reason::RunsThroughAWrapper, line);
            }
        }
    }

    fn source(&mut self, value: Option<&Value>, line: usize, language: Language) {
        if let Some(value) = value {
            if value.dynamic {
                self.uncertain(Reason::LoadsCodeAtRunTime, value.line);
            } else {
                for text in &value.texts {
                    self.script_edge(text, value.line, Some(language));
                }
            }
        } else {
            self.uncertain(Reason::LoadsCodeAtRunTime, line);
        }
    }

    fn script_edge(&mut self, path: &str, line: usize, language: Option<Language>) {
        self.edge(
            package_path(path),
            line,
            EdgeKind::Script {
                language,
                rooted: package_root_path(path).is_some(),
            },
        );
    }

    fn edge(&mut self, path: &str, line: usize, kind: EdgeKind) {
        self.output.edges.push(Edge {
            path: path.into(),
            file: self.file.into(),
            line,
            kind,
        });
    }
}

pub(super) enum PythonProcess<'a> {
    Command(&'a str),
    Argv(&'a [std::borrow::Cow<'a, str>]),
}

// The Python lexer already admitted these bytes. Carry the nesting limit
// across the language boundary when an interpreter starts another interpreter.
pub(super) fn read_python_process(
    process: PythonProcess<'_>,
    file: &str,
    line: usize,
    budget: &mut Budget,
    depth: usize,
) -> ReadOutput {
    let mut output = ReadOutput::default();
    let mut reader = Reader::new(file, budget, &mut output);
    if depth >= MAX_DEPTH {
        reader.uncertain(Reason::LimitReached, line);
    } else {
        match process {
            PythonProcess::Command(text) => reader.shell(text, line, depth),
            PythonProcess::Argv([program, args @ ..]) => {
                let args: Vec<_> = args.iter().map(|word| Value::literal(word, line)).collect();
                if reader
                    .program(program, &args, &[], false, line, depth, false)
                    .is_err()
                {
                    reader.uncertain(Reason::LimitReached, line);
                }
            }
            PythonProcess::Argv([]) => {}
        }
    }
    output.finish();
    output
}

fn bare<'a>(token: &Token<'a>) -> Option<&'a str> {
    match token {
        Token::Word(word) => word.bare(),
        _ => None,
    }
}

fn function_name<'a>(token: &Token<'a>, rest: &[Token<'a>]) -> Option<&'a str> {
    let name = bare(token)?;
    if name == "function" {
        rest.first().and_then(bare).filter(|name| identifier(name))
    } else if identifier(name) && matches!(rest, [Token::Op(Op::Open), Token::Op(Op::Close), ..]) {
        Some(name)
    } else {
        None
    }
}

fn assignment_name<'a>(word: &Word<'a>) -> Option<&'a str> {
    let (name, _) = word.raw.split_once('=')?;
    identifier(name).then_some(name)
}

fn interpreter(name: &str) -> Option<Language> {
    match name {
        "sh" | "bash" | "dash" | "zsh" | "ksh" => Some(Language::Shell),
        "node" | "nodejs" => Some(Language::JavaScript),
        _ if name == "python"
            || name.strip_prefix("python").is_some_and(|suffix| {
                !suffix.is_empty()
                    && suffix
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || byte == b'.')
            }) =>
        {
            Some(Language::Python)
        }
        _ => None,
    }
}

fn is_script_path(word: &str) -> bool {
    word.starts_with("./")
        || (word.contains('/')
            && !word.starts_with("/usr/")
            && !word.starts_with("/bin/")
            && !word.starts_with("/sbin/"))
        || word.rsplit_once('.').is_some_and(|(_, ext)| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "sh" | "bash"
                    | "py"
                    | "js"
                    | "mjs"
                    | "cjs"
                    | "ts"
                    | "mts"
                    | "cts"
                    | "bat"
                    | "cmd"
                    | "ps1"
                    | "rb"
                    | "pl"
                    | "exe"
                    | "lua"
                    | "php"
                    | "r"
                    | "tcl"
            )
        })
}

fn matches_table(rows: &[(&str, Arguments)], name: &str, args: &[Value]) -> bool {
    rows.iter()
        .any(|(program, matcher)| *program == name && matcher.matches(args))
}

pub(super) fn urls(text: &str) -> impl Iterator<Item = &str> {
    text.split(|ch: char| {
        ch.is_whitespace() || matches!(ch, '\'' | '"' | '<' | '>' | '(' | ')' | '=')
    })
    .filter(|word| {
        word.starts_with("http://")
            || word.starts_with("https://")
            || word.starts_with("ssh://")
            || word.starts_with("ftp://")
    })
}
