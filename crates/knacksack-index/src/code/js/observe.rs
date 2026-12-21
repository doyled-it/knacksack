use std::{borrow::Cow, ops::Range};

use super::{
    Reader,
    binding::{Binding, Target},
    calls::Action,
    lexer::{self, Kind},
};
use crate::code::{
    EmbeddedCode, Finding, Language, LimitReached, ReadOutput, Reason, launch::url_host, shell,
    tables,
};

const UNKNOWN_HOST: &str = "(host given at run time)";

fn complete_url_prefix(text: &str) -> Option<&str> {
    let (_, authority) = text.split_once("://")?;
    authority
        .contains(['/', '\\', '?', '#'])
        .then(|| url_host(text))
        .flatten()
}
const UNKNOWN_PATH: &str = "(path built at run time)";
const UNKNOWN_PROGRAM: &str = "(a program chosen at run time)";

fn is_rooted(path: &str) -> bool {
    path.starts_with('/')
        || path == "~"
        || path.starts_with("~/")
        || path == "__dirname"
        || path.starts_with("__dirname/")
}

fn home_relative(path: &str) -> Option<&str> {
    if path == "~" || path == "/root" {
        return Some("");
    }
    if let Some(rest) = path
        .strip_prefix("~/")
        .or_else(|| path.strip_prefix("/root/"))
    {
        return Some(rest);
    }
    let rest = path
        .strip_prefix("/home/")
        .or_else(|| path.strip_prefix("/Users/"))?;
    Some(rest.split_once('/').map_or("", |(_, tail)| tail))
}

impl<'a> Reader<'a, '_> {
    pub(super) fn call(
        &mut self,
        action: Action,
        open: usize,
        end: usize,
        line: usize,
    ) -> Result<(), LimitReached> {
        let syntax = self.syntax;
        let first = syntax.arg(open, end, 0);
        match action {
            Action::Shell | Action::Process | Action::Fork => {
                self.process(action, open, end, line)?
            }
            Action::Worker => self.worker(first, syntax.arg(open, end, 1), line)?,
            Action::DynamicLoad => self.uncertain(Reason::LoadsCodeAtRunTime, line),
            Action::Chdir => self.change_directory(first, line)?,
            Action::ProgramUnknown => self.program(UNKNOWN_PROGRAM, line),
            Action::Browser => {
                self.program(UNKNOWN_PROGRAM, line);
                self.host(UNKNOWN_HOST, line);
            }
            Action::Git => self.program("git", line),
            Action::GitNetwork => {
                self.program("git", line);
                self.destination(first, false, line)?;
            }
            Action::GitClient | Action::NetworkClient => {
                self.uncertain(Reason::ComputedAccess, line)
            }
            Action::Url => self.destination(first, false, line)?,
            Action::UrlSecond => self.destination(syntax.arg(open, end, 1), false, line)?,
            Action::Host => self.destination(first, true, line)?,
            Action::Socket => {
                let second = syntax.arg(open, end, 1);
                let host = syntax
                    .property(first.clone(), &["host", "hostname"])
                    .or_else(|| (!second.is_empty()).then_some(second))
                    .unwrap_or(first);
                self.destination(host, true, line)?;
            }
            Action::XhrOpen => self.destination(syntax.arg(open, end, 1), false, line)?,
            Action::XhrConstructor => {}
            // A listening server uses the network, with no outbound host to name.
            Action::Listen => self.host("(listens for connections)", line),
            Action::Network => self.host(UNKNOWN_HOST, line),
            Action::Write => self.write(first, line)?,
            Action::WriteUnknown => {
                self.output
                    .findings
                    .writes
                    .push(Finding::new(UNKNOWN_PATH, self.file, line))
            }
            Action::Move => {
                self.write(first, line)?;
                self.write(syntax.arg(open, end, 1), line)?;
            }
            Action::Copy => {
                self.read(first, line)?;
                self.write(syntax.arg(open, end, 1), line)?;
            }
            Action::Open => {
                self.open_file(first, syntax.arg(open, end, 1), line)?;
            }
            Action::Read => self.read(first, line)?,
            Action::Metadata => {}
            Action::ReadFile => {
                // Node's file readers also accept an open descriptor. Descriptor 0
                // is inherited stdin, whose launch redirection is read separately.
                if first.len() != 1 || !syntax.is(first.start, "0") {
                    self.read(first, line)?;
                }
            }
            Action::EnvFile => {
                if first.is_empty() {
                    self.read_default_env(line);
                } else {
                    self.read(first, line)?;
                }
            }
            Action::ReadGlob => {
                let cwd = syntax.property(syntax.arg(open, end, 1), &["cwd"]);
                if let Some(cwd) = cwd {
                    self.read(cwd, line)?;
                }
                if let Some(close) = syntax
                    .close(first.start, "[")
                    .filter(|end| *end + 1 == first.end)
                {
                    for path in syntax.range_arg(first.start, close) {
                        self.read(path, line)?;
                    }
                } else {
                    self.read(first, line)?;
                }
            }
            Action::Dotenv => {
                if let Some(path) = syntax.property(first, &["path"]) {
                    self.read(path, line)?;
                } else if syntax.arg(open, end, 0).is_empty() || syntax.is(open + 1, "{") {
                    self.read_default_env(line);
                } else {
                    self.uncertain(Reason::ComputedAccess, line);
                }
            }
            Action::Eval => self.uncertain(Reason::RunsCodeBuiltAtRunTime, line),
            Action::Timer => {
                if self.literal(first)?.is_some() {
                    self.uncertain(Reason::RunsCodeBuiltAtRunTime, line);
                }
            }
            Action::Env => {
                if let Some(name) = self.literal(first)? {
                    self.output.findings.read_environment(name, self.file, line);
                } else {
                    self.uncertain(Reason::EnvNameAtRunTime, line);
                }
            }
            Action::WholeEnv => self.whole_env(line),
            Action::TaggedShell
            | Action::Load
            | Action::BuiltinLoad
            | Action::OpenHandle
            | Action::RequireFactory
            | Action::SocketObject => {
                self.uncertain(Reason::ComputedAccess, line);
            }
        }
        Ok(())
    }

    pub(super) fn open_file(
        &mut self,
        path: Range<usize>,
        flags: Range<usize>,
        line: usize,
    ) -> Result<(), LimitReached> {
        match self.open_flags(flags)? {
            Some((read, write)) => {
                if write {
                    self.write(path.clone(), line)?;
                }
                if read {
                    self.read(path, line)?;
                }
            }
            None => self.uncertain(Reason::ComputedAccess, line),
        }
        Ok(())
    }

    fn open_flags(&mut self, flags: Range<usize>) -> Result<Option<(bool, bool)>, LimitReached> {
        if flags.is_empty() {
            return Ok(Some((true, false)));
        }
        if let Some(flags) = self.literal(flags.clone())? {
            return Ok(Some((
                flags.starts_with('r'),
                flags.starts_with(['w', 'a']) || flags.contains('+'),
            )));
        }
        let syntax = self.syntax;
        let mut cursor = flags.start;
        let mut read = true;
        let mut write = false;
        while cursor < flags.end {
            let (target, after) = self.target(cursor)?;
            if target.module != "fs.constants" || after > flags.end {
                return Ok(None);
            }
            match target.name {
                "O_WRONLY" => (read, write) = (false, true),
                "O_RDWR" => write = true,
                "O_APPEND" | "O_CREAT" | "O_TRUNC" => write = true,
                "O_RDONLY" | "O_EXCL" | "O_SYNC" | "O_NOFOLLOW" => {}
                _ => return Ok(None),
            }
            if after == flags.end {
                return Ok(Some((read, write)));
            }
            if !syntax.is(after, "|") {
                return Ok(None);
            }
            cursor = after + 1;
        }
        Ok(None)
    }

    fn host(&mut self, host: &str, line: usize) {
        self.output
            .findings
            .hosts
            .push(Finding::new(host, self.file, line));
    }

    fn program(&mut self, program: &str, line: usize) {
        self.output
            .findings
            .programs
            .push(Finding::new(program, self.file, line));
    }

    fn worker(
        &mut self,
        input: Range<usize>,
        options: Range<usize>,
        line: usize,
    ) -> Result<(), LimitReached> {
        let syntax = self.syntax;
        if !options.is_empty() {
            let object = syntax
                .close(options.start, "{")
                .filter(|end| *end + 1 == options.end);
            if !object.is_some_and(|end| {
                syntax.range_arg(options.start, end).all(|field| {
                    let key = syntax.atom(field.start);
                    key.is_some()
                        && syntax.is(field.start + 1, ":")
                        && (key != Some("eval")
                            || (field.len() == 3 && syntax.is(field.start + 2, "false")))
                })
            }) {
                self.uncertain(Reason::RunsCodeBuiltAtRunTime, line);
                return Ok(());
            }
        }
        if let Some(path) = self
            .literal(input)?
            .filter(|path| super::local_import(path) || path.starts_with('/'))
        {
            self.import_edge(path, line);
        } else {
            self.uncertain(Reason::LoadsCodeAtRunTime, line);
        }
        Ok(())
    }

    fn destination(
        &mut self,
        input: Range<usize>,
        plain_host: bool,
        line: usize,
    ) -> Result<(), LimitReached> {
        let syntax = self.syntax;
        let option = syntax.property(input.clone(), &["hostname", "host", "url"]);
        let allow_bare = plain_host || option.is_some();
        let input = option.unwrap_or(input);
        let line = self.argument_line(&input, line);
        if let Some((host, source)) = self.literal_url_host(input.clone())? {
            self.contacts.insert(source);
            self.host(&host, line);
        } else {
            let bare = if allow_bare {
                self.literal(input)?
            } else {
                None
            };
            self.host(bare.unwrap_or(UNKNOWN_HOST), line);
        }
        Ok(())
    }

    pub(super) fn literal_url_host(
        &mut self,
        input: Range<usize>,
    ) -> Result<Option<(String, usize)>, LimitReached> {
        let syntax = self.syntax;
        if input.is_empty() {
            return Ok(None);
        }
        let at = input.start;
        if let Some(text) = self.literal(input.clone())? {
            return Ok(url_host(text).map(|host| (host.to_owned(), at)));
        }
        if syntax.member(at + 1) == Some(("url", input.end))
            && let Some(Binding::ObjectUrl(source)) = self.lookup(at)?
            && !self.used_mutable_objects.contains(&source)
            && let Some(host) = syntax.literal(source).and_then(url_host)
        {
            return Ok(Some((host.to_owned(), source)));
        }
        if input.len() == 1
            && let Some(Binding::UrlHost(source)) = self.lookup(at)?
        {
            let (host, evidence) = &self.constant_urls[&source];
            self.budget.spend(host.len().max(1))?;
            return Ok(Some((host.clone(), *evidence)));
        }
        if syntax.is(at, "new")
            && syntax.is(at + 1, "URL")
            && self.lookup(at + 1)?.is_none()
            && let Some(close) = syntax.close(at + 2, "(")
            && close + 1 == input.end
        {
            let arg = syntax.arg(at + 2, close, 0);
            let source = arg.start;
            return Ok(self
                .literal(arg)?
                .and_then(url_host)
                .map(|host| (host.to_owned(), source)));
        }
        if syntax.is(at + 1, "+")
            && let Some(text) = self.literal(at..at + 1)?
        {
            return Ok(complete_url_prefix(text).map(|host| (host.to_owned(), at)));
        }
        let Kind::TemplateText(chunk) = syntax.0[at].kind else {
            return Ok(None);
        };
        if !syntax.0[at].template_start {
            return Ok(None);
        }
        let Some(mut prefix) = lexer::decoded(chunk).map(Cow::into_owned) else {
            return Ok(None);
        };
        self.budget.spend(prefix.len().max(1))?;
        let mut cursor = at + 1;
        while let Some(close) = syntax
            .close(cursor, "\u{24}{")
            .filter(|close| *close < input.end)
        {
            self.budget.spend(prefix.len().max(1))?;
            if let Some(host) = complete_url_prefix(&prefix) {
                return Ok(Some((host.to_owned(), at)));
            }
            let Some(value) = self.literal(cursor + 1..close)? else {
                return Ok(None);
            };
            let Some(Kind::TemplateText(chunk)) = syntax.0.get(close + 1).map(|token| &token.kind)
            else {
                return Ok(None);
            };
            let Some(chunk) = lexer::decoded(chunk) else {
                return Ok(None);
            };
            self.budget.spend(value.len() + chunk.len() + 1)?;
            prefix.push_str(value);
            prefix.push_str(&chunk);
            cursor = close + 2;
        }
        Ok((cursor == input.end)
            .then(|| url_host(&prefix).map(|host| (host.to_owned(), at)))
            .flatten())
    }

    fn write(&mut self, path: Range<usize>, line: usize) -> Result<(), LimitReached> {
        let line = self.argument_line(&path, line);
        let path = self.path(path, 0)?.unwrap_or(Cow::Borrowed(UNKNOWN_PATH));
        self.output
            .findings
            .writes
            .push(Finding::new(path, self.file, line));
        Ok(())
    }

    fn read(&mut self, path: Range<usize>, line: usize) -> Result<(), LimitReached> {
        let line = self.argument_line(&path, line);
        if self.transcript_path_end(path.start)? == Some(path.end) {
            self.output
                .findings
                .reads
                .push(Finding::new(tables::TRANSCRIPT, self.file, line));
            return Ok(());
        }
        let exact = self.path(path.clone(), 0)?;
        let candidate = if exact.is_none() {
            self.uncertain(Reason::ComputedAccess, line);
            self.resolve_path(path, 0, true)?
        } else {
            exact
        };
        if let Some(path) = candidate {
            let (resolved, escaped_home) = self.resolved_path(&path)?;
            let relative_home = home_relative(&resolved);
            if tables::sensitive_path(&resolved)
                || relative_home.is_some_and(|rest| tables::sensitive_path(&format!("~/{rest}")))
            {
                let display = if self.cwd.is_some() && !is_rooted(&path) {
                    resolved.as_str()
                } else {
                    path.as_ref()
                };
                self.output
                    .findings
                    .reads
                    .push(Finding::new(display, self.file, line));
            } else if escaped_home || resolved == "/" || relative_home == Some("") {
                self.uncertain(Reason::ComputedAccess, line);
            }
        }
        Ok(())
    }

    fn argument_line(&self, argument: &Range<usize>, fallback: usize) -> usize {
        self.syntax
            .0
            .get(argument.start)
            .filter(|_| !argument.is_empty())
            .map_or(fallback, |token| token.line)
    }

    pub(super) fn stdin_json_end(&mut self, start: usize) -> Result<Option<usize>, LimitReached> {
        let syntax = self.syntax;
        if !syntax.is(start, "JSON")
            || self.lookup(start)?.is_some()
            || syntax.member(start + 1) != Some(("parse", start + 3))
        {
            return Ok(None);
        }
        let open = start + 3;
        let Some(close) = syntax.close(open, "(") else {
            return Ok(None);
        };
        let input = syntax.arg(open, close, 0);
        let (target, cursor) = self.target(input.start)?;
        if target != Target::new("fs", "readFileSync")
            || syntax.close(cursor, "(") != input.end.checked_sub(1)
        {
            return Ok(None);
        }
        let descriptor = syntax.arg(cursor, input.end - 1, 0);
        Ok((descriptor.len() == 1 && syntax.is(descriptor.start, "0")).then_some(close + 1))
    }

    pub(super) fn transcript_path_end(&mut self, at: usize) -> Result<Option<usize>, LimitReached> {
        Ok(match self.lookup(at)? {
            Some(Binding::Transcript) => Some(at + 1),
            Some(Binding::StdinJson) => self
                .syntax
                .member(at + 1)
                .filter(|(name, _)| *name == "transcript_path")
                .map(|(_, end)| end),
            _ => None,
        })
    }

    fn change_directory(&mut self, path: Range<usize>, line: usize) -> Result<(), LimitReached> {
        if let Some(path) = self.path(path, 0)? {
            let (resolved, escaped_home) = self.resolved_path(&path)?;
            if !escaped_home && is_rooted(&resolved) && self.cwd.is_none() {
                self.cwd = Some(resolved);
                return Ok(());
            }
        }
        // Keep the previously observed directory as a possible origin.
        self.uncertain(Reason::ComputedAccess, line);
        Ok(())
    }

    fn resolved_path(&mut self, path: &str) -> Result<(String, bool), LimitReached> {
        let path = match &self.cwd {
            Some(directory) if !is_rooted(path) => {
                self.budget
                    .spend(directory.len().saturating_add(path.len()).max(1))?;
                Cow::Owned(format!("{directory}/{path}"))
            }
            _ => {
                self.budget.spend(path.len().max(1))?;
                Cow::Borrowed(path)
            }
        };
        let mut parts = Vec::new();
        let mut escaped_home = false;
        for part in path.split('/') {
            match part {
                "" | "." => {}
                ".." => match parts.last() {
                    Some(&"~") => escaped_home = true,
                    Some(&"..") | None if !path.starts_with('/') => parts.push(".."),
                    _ => {
                        parts.pop();
                    }
                },
                _ => parts.push(part),
            }
        }
        let root = if path.starts_with('/') { "/" } else { "" };
        Ok((format!("{root}{}", parts.join("/")), escaped_home))
    }

    pub(super) fn read_default_env(&mut self, line: usize) {
        self.output
            .findings
            .reads
            .push(Finding::new(".env", self.file, line));
    }

    pub(super) fn tagged_shell(&mut self, at: usize) -> Result<(), LimitReached> {
        let token = &self.syntax.0[at];
        if let Kind::Literal(text) = &token.kind {
            self.budget.spend(text.len().max(1))?;
            self.contacts.insert(at);
            self.shell_command(text, token.line);
        } else {
            self.uncertain(Reason::CommandBuiltAtRunTime, token.line);
        }
        Ok(())
    }

    fn process(
        &mut self,
        action: Action,
        open: usize,
        end: usize,
        line: usize,
    ) -> Result<(), LimitReached> {
        let syntax = self.syntax;
        let first = syntax.arg(open, end, 0);
        if matches!(action, Action::Shell) {
            if let Some(command) = self.literal(first.clone())? {
                self.contacts.insert(first.start);
                self.shell_command(command, line);
            } else {
                self.uncertain(Reason::CommandBuiltAtRunTime, line);
            }
            return Ok(());
        }

        let mut argv = Vec::new();
        let mut dynamic = false;
        if matches!(action, Action::Fork) {
            argv.push("node");
        }
        let second = syntax.arg(open, end, 1);
        let third = syntax.arg(open, end, 2);
        let args = if let Some(command) = syntax.property(first.clone(), &["command"]) {
            let Some(program) = self.literal(command)? else {
                self.uncertain(Reason::CommandBuiltAtRunTime, line);
                return Ok(());
            };
            argv.push(program);
            syntax
                .property(first.clone(), &["args"])
                .unwrap_or(end..end)
        } else if let Some(cmd) = syntax.property(first.clone(), &["cmd"]) {
            cmd
        } else if syntax.is(first.start, "[") {
            first.clone()
        } else {
            let Some(program) = self.literal(first.clone())? else {
                let (target, after) = self.target(first.start)?;
                if target == Target::new("process", "execPath") && after == first.end {
                    self.program("process.execPath", line);
                }
                self.uncertain(Reason::CommandBuiltAtRunTime, line);
                return Ok(());
            };
            argv.push(program);
            syntax
                .property(second.clone(), &["args"])
                .unwrap_or(second.clone())
        };
        if let Some(close) = syntax
            .close(args.start, "[")
            .filter(|close| *close + 1 == args.end)
        {
            for arg in syntax.range_arg(args.start, close) {
                if let Some(word) = self.literal(arg)? {
                    argv.push(word);
                } else {
                    dynamic = true;
                    // Later arguments cannot be interpreted at their original positions.
                    break;
                }
            }
        } else if !args.is_empty() && !syntax.is(args.start, "{") {
            dynamic = true;
        }
        if dynamic || argv.is_empty() {
            self.uncertain(Reason::CommandBuiltAtRunTime, line);
        }
        if let Some((&program, args)) = argv.split_first() {
            let shell = [first, second, third]
                .into_iter()
                .find_map(|options| syntax.property(options, &["shell"]));
            if let Some(flag) = shell.filter(|flag| syntax.word(flag.start) != Some("false")) {
                if !dynamic
                    && (syntax.word(flag.start) == Some("true") || self.literal(flag)?.is_some())
                {
                    self.shell_command(&argv.join(" "), line);
                } else {
                    self.output
                        .findings
                        .programs
                        .push(Finding::new(program, self.file, line));
                    self.uncertain(Reason::RunsThroughAWrapper, line);
                }
            } else {
                let result = shell::read_nested_argv(
                    program,
                    args,
                    self.file,
                    line,
                    self.budget,
                    self.depth + 1,
                );
                self.merge(result);
            }
        }
        Ok(())
    }

    fn shell_command(&mut self, text: &str, line: usize) {
        self.output.embedded.push(EmbeddedCode {
            language: Language::Shell,
            text: text.into(),
            file: self.file.into(),
            line,
        });
        let result = shell::read_nested_shell(text, self.file, line, self.budget, self.depth + 1);
        self.merge(result);
    }

    fn merge(&mut self, result: ReadOutput) {
        self.output.findings.extend(result.findings);
        self.output.edges.extend(result.edges);
        self.output.embedded.extend(result.embedded);
    }

    fn literal(&mut self, expr: Range<usize>) -> Result<Option<&'a str>, LimitReached> {
        let syntax = self.syntax;
        let end = if syntax.is(expr.start + 1, "as") {
            expr.start + 1
        } else {
            expr.end
        };
        if expr.start + 1 != end {
            return Ok(None);
        }
        if let Some(text) = syntax.literal(expr.start) {
            return Ok(Some(text));
        }
        let value = self.lookup(expr.start)?;
        if let Some(Binding::Literal(text)) = value {
            self.budget.spend(text.len().max(1))?;
            Ok(Some(text))
        } else {
            Ok(None)
        }
    }

    pub(super) fn path(
        &mut self,
        expr: Range<usize>,
        depth: usize,
    ) -> Result<Option<Cow<'a, str>>, LimitReached> {
        self.resolve_path(expr, depth, false)
    }

    pub(super) fn fallback_path_end(
        &mut self,
        start: usize,
        target: Target<'a>,
        cursor: usize,
    ) -> Result<Option<usize>, LimitReached> {
        let syntax = self.syntax;
        if target == Target::new("path", "join") {
            return Ok(syntax
                .close(cursor, "(")
                .map(|end| end + 1)
                .filter(|end| syntax.ends_expression(*end)));
        }
        let Some((_, operator)) = syntax.member(cursor).filter(|_| target.is_env()) else {
            return Ok(None);
        };
        if !syntax.is(operator, "??") {
            return Ok(None);
        }
        let mut end = operator + 1;
        while end < syntax.0.len() {
            self.budget.spend(1)?;
            end = syntax.next(end);
            if syntax.ends_expression(end) {
                return Ok(Some(end).filter(|end| *end > start));
            }
        }
        Ok(None)
    }

    pub(super) fn resolve_path(
        &mut self,
        expr: Range<usize>,
        depth: usize,
        fallback: bool,
    ) -> Result<Option<Cow<'a, str>>, LimitReached> {
        if let Some(text) = self.literal(expr.clone())? {
            return Ok(Some(Cow::Borrowed(text)));
        }
        if expr.is_empty() || depth == 8 {
            return Ok(None);
        }
        if expr.len() == 1 {
            match self.lookup(expr.start)? {
                Some(Binding::Home) => return Ok(Some(Cow::Borrowed("~"))),
                None if self.syntax.is(expr.start, "__dirname") => {
                    return Ok(Some(Cow::Borrowed("__dirname")));
                }
                Some(Binding::Path(index)) => {
                    let path = &self.constant_paths[&index];
                    self.budget.spend(path.len().max(1))?;
                    return Ok(Some(Cow::Owned(path.clone())));
                }
                Some(Binding::FallbackPath(index)) if fallback => {
                    let path = &self.constant_paths[&index];
                    self.budget.spend(path.len().max(1))?;
                    return Ok(Some(Cow::Owned(path.clone())));
                }
                _ => {}
            }
        }
        let syntax = self.syntax;
        if matches!(syntax.0[expr.start].kind, Kind::TemplateText(_)) {
            return self.template_path(expr, depth);
        }
        let (target, cursor) = self.target(expr.start)?;
        if fallback
            && target.is_env()
            && let Some((_, end)) = syntax.member(cursor)
            && syntax.is(end, "??")
            && end + 1 < expr.end
        {
            return self.resolve_path(end + 1..expr.end, depth + 1, true);
        }
        if target.is_env()
            && syntax
                .member(cursor)
                .is_some_and(|(name, end)| name == "HOME" && end == expr.end)
        {
            return Ok(Some(Cow::Borrowed("~")));
        }
        if target == Target::new("os", "homedir")
            && syntax
                .close(cursor, "(")
                .is_some_and(|close| close == cursor + 1 && close + 1 == expr.end)
        {
            return Ok(Some(Cow::Borrowed("~")));
        }
        if target == Target::new("path", "join")
            && let Some(close) = syntax
                .close(cursor, "(")
                .filter(|close| *close + 1 == expr.end)
        {
            let mut path = String::new();
            for arg in syntax.range_arg(cursor, close) {
                let Some(segment) = self.resolve_path(arg, depth + 1, fallback)? else {
                    return Ok(None);
                };
                self.budget.spend(segment.len().max(1))?;
                if segment.is_empty() {
                    continue;
                }
                if !path.is_empty() && !path.ends_with('/') {
                    path.push('/');
                }
                path.push_str(if path.is_empty() {
                    &segment
                } else {
                    segment.trim_start_matches('/')
                });
            }
            return Ok(Some(Cow::Owned(path)));
        }
        // Only concatenate literal segments and recognized home expressions.
        let mut at = expr.start;
        while at < expr.end {
            if syntax.is(at, "+") {
                let prefix = self.path(expr.start..at, depth + 1)?;
                let suffix = self.path(at + 1..expr.end, depth + 1)?;
                return match (prefix, suffix) {
                    (Some(prefix), Some(suffix)) => {
                        self.budget
                            .spend(prefix.len().saturating_add(suffix.len()).max(1))?;
                        Ok(Some(Cow::Owned(format!("{prefix}{suffix}"))))
                    }
                    _ => Ok(None),
                };
            }
            at = syntax.next(at);
        }
        Ok(None)
    }

    fn template_path(
        &mut self,
        expr: Range<usize>,
        depth: usize,
    ) -> Result<Option<Cow<'a, str>>, LimitReached> {
        let syntax = self.syntax;
        let mut value = String::new();
        let mut cursor = expr.start;
        while cursor < expr.end {
            let Kind::TemplateText(text) = syntax.0[cursor].kind else {
                return Ok(None);
            };
            let Some(text) = lexer::decoded(text) else {
                return Ok(None);
            };
            self.budget.spend(text.len().max(1))?;
            value.push_str(&text);
            cursor += 1;
            if cursor == expr.end {
                return Ok(Some(Cow::Owned(value)));
            }
            let Some(close) = syntax.close(cursor, "${").filter(|close| *close < expr.end) else {
                return Ok(None);
            };
            let Some(segment) = self.path(cursor + 1..close, depth + 1)? else {
                return Ok(None);
            };
            self.budget.spend(segment.len().max(1))?;
            value.push_str(&segment);
            cursor = close + 1;
        }
        Ok(None)
    }
}
