//! Shell environment evidence is a floor without flow analysis. An assignment
//! or declaration anywhere in a part's followed files owns its variable. A
//! top-level read before the first top-level assignment in the same file still
//! counts as an environment read. A literal identifier passed to a package
//! function can own that variable for later reads. Recognized include guards
//! belong to the script.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    Budget, CodeFindings, Finding, LimitReached, Reason,
    launch::{
        BinPath, fixed_system_env, package_path, package_root_path, preload_variable, url_host,
    },
    tables::{self, Arguments, Environment, WriteOperands},
};

mod bindings;
mod lexer;
mod options;
mod sed;

pub(super) use bindings::{Observation, ObservationKind, Ownership, ShellFacts};
use lexer::{Lexer, Op, Piece, Redirect, RedirectKind, Token, Word, identifier};

pub(super) const MAX_DEPTH: usize = 32;
const UNKNOWN_HOST: &str = "(host given at run time)";
const UNKNOWN_PATH: &str = "(path built at run time)";
const ZSH_BUILTINS: &[&str] = &[
    "print", "autoload", "setopt", "unsetopt", "zmodload", "zstyle", "whence", "where", "emulate",
    "bindkey", "vared", "zcompile", "noglob",
];
const ZSH_VARIABLES: &[&str] = &[
    "ZSH_VERSION",
    "ZSH_NAME",
    "funcstack",
    "commands",
    "aliases",
    "functions",
    "path",
    "fpath",
    "options",
    "argv",
    "pipestatus",
    "status",
];

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Language {
    Shell,
    Zsh,
    Python,
    JavaScript,
}

impl Language {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Shell => "shell",
            Self::Zsh => "zsh",
            Self::Python => "python",
            Self::JavaScript => "javascript",
        }
    }

    pub(super) const fn is_shell(self) -> bool {
        matches!(self, Self::Shell | Self::Zsh)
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
    ScriptWithPath {
        language: Option<Language>,
        rooted: bool,
        bin_first: bool,
    },
    Source {
        rooted: bool,
        bin_first: Option<bool>,
        site: usize,
        scope: usize,
        zsh: bool,
    },
    UnsupportedScript {
        rooted: bool,
    },
    Command,
    JavaScriptImport,
    JavaScriptPackage {
        known: bool,
    },
    PythonImport {
        required: bool,
    },
    PythonImportMember,
}

#[derive(Debug, Default)]
pub struct ReadOutput {
    pub findings: CodeFindings,
    pub embedded: Vec<EmbeddedCode>,
    pub edges: Vec<Edge>,
    pub(super) shell: ShellFacts,
}

impl ReadOutput {
    fn emit_shell_facts(&mut self) {
        let mut ownership = Ownership::default();
        ownership.extend(&self.shell);
        let helpers = self.shell.helper_assignments(&ownership.functions);
        for observation in self.shell.observations.drain(..) {
            if !ownership.owns(&observation, Some(&helpers))
                && !(matches!(observation.kind, ObservationKind::Invocation { .. })
                    && ownership.functions.contains(&observation.fact.name))
            {
                observation.emit(&mut self.findings, self.shell.opaque_load);
            }
        }
        self.findings.finish();
    }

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
    may_split: bool,
    may_be_inherited: bool,
    literal_word: bool,
    spelling: Option<Spelling>,
    transcript: bool,
    line: usize,
}

#[derive(Clone, Debug)]
struct Spelling {
    text: String,
    literal_bytes: usize,
}

impl Spelling {
    fn strip_prefix(&self, prefix: &str) -> Option<Self> {
        let literal_bytes = self.literal_bytes.checked_sub(prefix.len())?;
        if literal_bytes == 0 {
            return None;
        }
        Some(Self {
            text: unquote_path(self.text.strip_prefix(prefix)?).into(),
            literal_bytes,
        })
    }
}

impl Value {
    fn literal(text: &str, line: usize) -> Self {
        Self {
            texts: vec![text.into()],
            dynamic: false,
            may_split: false,
            may_be_inherited: false,
            literal_word: false,
            spelling: None,
            transcript: false,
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

    pub(super) fn is_dynamic(&self) -> bool {
        self.dynamic
    }

    fn fixed_env(&self, name: &str) -> bool {
        !self.dynamic && matches!(self.texts.as_slice(), [value] if fixed_system_env(name, value))
    }

    pub(super) fn is_one_of(&self, words: &[&str]) -> bool {
        words.iter().any(|word| self.is(word))
    }

    pub(super) fn short_flag(&self, flag: char) -> bool {
        self.texts.iter().any(|text| {
            text.strip_prefix('-')
                .is_some_and(|flags| !flags.starts_with('-') && flags.contains(flag))
        })
    }

    pub(super) fn runs_awk_code(&self) -> bool {
        self.dynamic
            || self.texts.iter().any(|text| {
                text.contains("system")
                    || text.contains('|')
                    || text.contains(['<', '>'])
                    || text.contains("ENVIRON")
                    || text.contains("BEGIN")
                    || text.contains("getline")
                    || text.contains("@include")
                    || text.contains("@load")
                    || [
                        "-f",
                        "-i",
                        "-l",
                        "-E",
                        "--file",
                        "--include",
                        "--load",
                        "--exec",
                    ]
                    .iter()
                    .any(|flag| text.starts_with(flag))
            })
    }

    pub(super) fn is_keychain_command(&self) -> bool {
        self.texts.iter().any(|text| {
            text.starts_with("find-") || text.ends_with("-keychain") || text == "export"
        })
    }

    pub(super) fn starts_with(&self, prefix: char) -> bool {
        self.texts.iter().any(|value| value.starts_with(prefix))
    }

    pub(super) fn has_prefix(&self, prefixes: &[&str]) -> bool {
        self.texts
            .iter()
            .any(|value| prefixes.iter().any(|prefix| value.starts_with(prefix)))
    }

    fn has_subscript(&self) -> bool {
        self.texts.iter().any(|text| text.contains('['))
    }

    fn stripping(&self, prefix: &str) -> Self {
        Self {
            texts: self
                .texts
                .iter()
                .filter_map(|text| text.strip_prefix(prefix).map(str::to_owned))
                .collect(),
            spelling: self
                .spelling
                .as_ref()
                .and_then(|spelling| spelling.strip_prefix(prefix)),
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
    parent_functions: Vec<&'b Scope>,
    package_bin: Option<&'a BTreeSet<String>>,
    inline_bin: Option<BinPath>,
    source_scope: bool,
    follow_sources: bool,
    zsh: bool,
}

#[derive(Default)]
struct Scope {
    id: usize,
    aliases: BTreeMap<String, Option<String>>,
    in_function: bool,
    locals: BTreeMap<String, Value>,
    functions: BTreeMap<String, Function>,
    launch_arrays: BTreeMap<String, BTreeSet<Vec<String>>>,
    argument_arrays: BTreeMap<String, Vec<Value>>,
    shadow_changes: ShadowChanges,
    integers: BTreeSet<String>,
    bin: Option<BinPath>,
    directory: Option<Directory>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Directory {
    Package(usize),
    Unknown,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Function {
    Defined { changes_directory: bool },
    Maybe,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Invocation {
    Shell,
    WithoutFunctions,
    Builtin,
    External,
    Array,
}

#[derive(Default)]
struct Command<'a, 's> {
    words: Vec<&'a Word<'s>>,
    redirects: Vec<&'a Redirect<'s>>,
    pipe_in: bool,
    conditional: bool,
}

impl<'a, 's> Command<'a, 's> {
    fn empty(&self) -> bool {
        self.words.is_empty() && self.redirects.is_empty()
    }
}

/// Read one shell input. Nested code uses the same input and step budget.
pub fn read_shell(text: &str, file: &str, line: usize, budget: &mut Budget) -> ReadOutput {
    let mut output = read_shell_with_path(text, file, line, budget, SearchPath::default());
    output.emit_shell_facts();
    output
}

#[derive(Clone, Copy, Default)]
pub(super) struct SearchPath<'a> {
    pub(super) bin: BinPath,
    pub(super) package_bin: Option<&'a BTreeSet<String>>,
    pub(super) zsh: bool,
}

pub(super) fn read_shell_with_path(
    text: &str,
    file: &str,
    line: usize,
    budget: &mut Budget,
    path: SearchPath<'_>,
) -> ReadOutput {
    if budget.add_input(text.len()).is_err() {
        let mut output = ReadOutput::default();
        output.findings.uncertain(Reason::LimitReached, file, line);
        output.finish();
        return output;
    }
    read_admitted_shell_with_path(text, file, line, budget, 0, path)
}

pub(super) fn read_admitted_shell_with_path(
    text: &str,
    file: &str,
    line: usize,
    budget: &mut Budget,
    depth: usize,
    path: SearchPath<'_>,
) -> ReadOutput {
    let mut output = ReadOutput::default();
    let mut reader = Reader::new(file, budget, &mut output);
    reader.set_path(path);
    reader.zsh |= text
        .strip_prefix("#!")
        .and_then(|header| header.lines().next())
        .and_then(shebang_interpreter)
        == Some(Language::Zsh);
    reader.shell(text, line, depth);
    output.shell.finish_expansions();
    output.finish();
    output
}

pub(super) fn read_nested_shell(
    text: &str,
    file: &str,
    line: usize,
    budget: &mut Budget,
    depth: usize,
) -> ReadOutput {
    let mut output =
        read_admitted_shell_with_path(text, file, line, budget, depth, SearchPath::default());
    output.emit_shell_facts();
    output
}

pub(super) fn read_argv(
    program: &str,
    args: &[&str],
    file: &str,
    budget: &mut Budget,
    path: SearchPath<'_>,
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
    read_argv_with_path(program, args, file, 1, budget, 0, path)
}

pub(super) fn read_nested_argv(
    program: &str,
    args: &[&str],
    file: &str,
    line: usize,
    budget: &mut Budget,
    depth: usize,
) -> ReadOutput {
    read_argv_with_path(
        program,
        args,
        file,
        line,
        budget,
        depth,
        SearchPath::default(),
    )
}

fn read_argv_with_path(
    program: &str,
    args: &[&str],
    file: &str,
    line: usize,
    budget: &mut Budget,
    depth: usize,
    path: SearchPath<'_>,
) -> ReadOutput {
    let mut output = ReadOutput::default();
    if depth >= MAX_DEPTH {
        output.findings.uncertain(Reason::LimitReached, file, line);
    } else {
        let args: Vec<_> = args.iter().map(|word| Value::literal(word, line)).collect();
        let mut reader = Reader::new(file, budget, &mut output);
        reader.set_path(path);
        if reader
            .program(
                program,
                &args,
                &[],
                false,
                line,
                depth,
                Invocation::External,
            )
            .is_err()
        {
            reader.uncertain(Reason::LimitReached, line);
        }
    }
    output.shell.finish_expansions();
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
            parent_functions: Vec::new(),
            package_bin: None,
            inline_bin: None,
            source_scope: true,
            follow_sources: true,
            zsh: false,
        }
    }

    fn scope(&mut self) -> &mut Scope {
        self.scopes.last_mut().expect("root shell scope")
    }

    fn push_scope(&mut self, function: bool) -> Result<(), LimitReached> {
        if self.scopes.len() >= MAX_DEPTH {
            return Err(LimitReached);
        }
        let in_function = function || self.scope().in_function;
        self.scopes.push(Scope {
            id: self.output.shell.next_site() + 1,
            in_function,
            ..Scope::default()
        });
        Ok(())
    }

    fn uncertain(&mut self, reason: Reason, line: usize) {
        self.output.findings.uncertain(reason, self.file, line);
    }

    fn shell(&mut self, text: &str, line: usize, depth: usize) {
        match Lexer::new(text, line, self.budget)
            .with_zsh(self.zsh)
            .tokens(depth, None)
        {
            Ok(tokens) => {
                if self.visit(&tokens, depth).is_err() {
                    self.uncertain(Reason::LimitReached, line);
                }
            }
            Err(error) => self.uncertain(error.reason, error.line),
        }
    }

    fn mark_variable(&mut self, name: &str) {
        let top_level = !self.scope().in_function;
        let facts = &mut self.output.shell;
        facts.variables.insert(name.into());
        if top_level && !facts.first_top_assignment.contains_key(name) {
            let site = facts.next_site();
            facts.first_top_assignment.insert(name.into(), site);
        }
    }

    fn expand_variable(&mut self, name: &str, line: usize) {
        if !name.starts_with("BASH_")
            && !tables::SHELL_VARIABLES.contains(&name)
            && !(self.zsh && ZSH_VARIABLES.contains(&name))
        {
            let expansion = Observation {
                fact: Finding::new(name, self.file, line),
                kind: ObservationKind::Expansion {
                    before_assignment: !self.scope().in_function,
                },
                site: self.output.shell.next_site(),
            };
            self.output.shell.observations.push(expansion);
        }
    }

    fn nested(&mut self, inherit_functions: bool) -> Reader<'_, '_> {
        // Substitutions run in a copy of the current shell. A new interpreter
        // invoked with sh -c starts without these function definitions.
        let parent_functions = if inherit_functions {
            self.parent_functions
                .iter()
                .copied()
                .chain(&self.scopes)
                .collect()
        } else {
            Vec::new()
        };
        let path = SearchPath {
            bin: self.bin_path(),
            package_bin: self.package_bin,
            zsh: self.zsh,
        };
        let directory = self.directory();
        let in_function = self.scopes.last().is_some_and(|scope| scope.in_function);
        let mut reader = Reader::new(self.file, self.budget, self.output);
        reader.set_path(path);
        reader.scope().directory = Some(directory);
        reader.scope().in_function = in_function;
        reader.parent_functions = parent_functions;
        reader.source_scope = false;
        reader.follow_sources = self.follow_sources && inherit_functions;
        reader
    }

    fn binding_scope(&self) -> usize {
        self.parent_functions
            .iter()
            .copied()
            .chain(&self.scopes)
            .rev()
            .find_map(|scope| (scope.id != 0).then_some(scope.id))
            .unwrap_or_default()
    }

    fn function(&self, program: &str) -> Option<Function> {
        let mut shadowed = false;
        for scope in self
            .parent_functions
            .iter()
            .copied()
            .chain(&self.scopes)
            .rev()
        {
            if let Some(function) = scope.functions.get(program) {
                return Some(if shadowed { Function::Maybe } else { *function });
            }
            shadowed |= scope.shadow_changes.affects(program);
        }
        None
    }

    fn set_path(&mut self, path: SearchPath<'a>) {
        self.package_bin = path.package_bin;
        self.scope().bin = Some(path.bin);
        self.zsh = path.zsh;
    }

    fn bin_path(&self) -> BinPath {
        self.inline_bin
            .or_else(|| self.scopes.iter().rev().find_map(|scope| scope.bin))
            .unwrap_or_default()
    }

    fn directory(&self) -> Directory {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.directory)
            .unwrap_or(Directory::Package(0))
    }

    fn change_directory(&mut self, name: &str, args: &[Value], branch: usize) {
        let position = args.iter().find(|arg| !arg.starts_with('-'));
        let next = if let (
            "cd",
            Some(Value {
                texts,
                dynamic: false,
                ..
            }),
        ) = (name, position)
            && let [path] = texts.as_slice()
        {
            let (directory, path) = if let Some(path) = package_root_path(path) {
                (Directory::Package(0), path)
            } else if matches!(
                path.as_str(),
                "${CLAUDE_PLUGIN_ROOT}" | "${PLUGIN_ROOT}" | "$CLAUDE_PLUGIN_ROOT" | "$PLUGIN_ROOT"
            ) {
                (Directory::Package(0), "")
            } else if relative_path(path) {
                (self.directory(), path.as_str())
            } else {
                (Directory::Unknown, "")
            };
            path.split('/')
                .fold(directory, |current, component| match (current, component) {
                    (Directory::Package(depth), "..") => depth
                        .checked_sub(1)
                        .map_or(Directory::Unknown, Directory::Package),
                    (_, "" | ".") | (Directory::Unknown, _) => current,
                    (Directory::Package(depth), _) => Directory::Package(depth + 1),
                })
        } else {
            Directory::Unknown
        };
        self.scope().directory = Some(if branch > 0 && next != self.directory() {
            Directory::Unknown
        } else {
            next
        });
    }

    fn assign_builtin_operands(&mut self, name: &str, args: &[Value], line: usize) {
        let unset = name == "unset";
        if unset && args.iter().any(|arg| arg.short_flag('f')) {
            return;
        }
        if !unset && args.iter().any(|arg| arg.dynamic) {
            self.uncertain(Reason::LoadsCodeAtRunTime, line);
            self.scope().bin = Some(BinPath::Possible);
        }
        let targets = if unset {
            args.iter().filter_map(operand_name).collect()
        } else {
            builtin_targets(name, args)
        };
        if targets.contains(&"PATH") {
            self.scope().bin = Some(if unset {
                BinPath::Absent
            } else {
                self.uncertain(Reason::LoadsCodeAtRunTime, line);
                BinPath::Possible
            });
        }
        for name in targets {
            if !unset {
                self.mark_variable(name);
                if matches!(name, "PS4" | "PROMPT_COMMAND") {
                    self.uncertain(Reason::RunsCodeBuiltAtRunTime, line);
                }
            }
            let scope = self.scope();
            scope.launch_arrays.remove(name);
            scope.argument_arrays.remove(name);
            scope.locals.insert(name.into(), Value::unknown(line));
        }
    }

    fn arithmetic_command(
        &mut self,
        expression: &[Token<'_>],
        line: usize,
        depth: usize,
    ) -> Result<(), LimitReached> {
        for token in expression {
            self.budget.spend(1)?;
            if let Token::Word(word) = token {
                let value = self.resolve(word, depth)?;
                self.arithmetic_value(&value);
            }
        }
        for (index, token) in expression.iter().enumerate() {
            if let Some(text) = bare(token) {
                if let Some(name) = arithmetic_target(text) {
                    self.mark_variable(name);
                } else if identifier(text)
                    && expression
                        .get(index + 1)
                        .and_then(bare)
                        .is_some_and(|next| next.starts_with('=') && !next.starts_with("=="))
                {
                    self.mark_variable(text);
                }
            }
        }
        if expression.is_empty() {
            self.uncertain(Reason::FileNotRead, line);
        }
        Ok(())
    }

    fn arithmetic_value(&mut self, arg: &Value) {
        if arg.dynamic
            || arg.texts.iter().any(|text| {
                text.contains(['[', ']', '$', '`'])
                    || text
                        .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
                        .filter(|name| identifier(name))
                        .any(|name| {
                            !self
                                .scopes
                                .iter()
                                .rev()
                                .find_map(|scope| scope.locals.get(name))
                                .is_some_and(|value| {
                                    !value.dynamic
                                        && !value.texts.is_empty()
                                        && value.texts.iter().all(|text| plain_integer(text))
                                })
                        })
            })
        {
            self.uncertain(Reason::RunsCodeBuiltAtRunTime, arg.line);
        }
    }

    fn builtin_effects(&mut self, name: &str, args: &[Value], line: usize) {
        if let Some((_, rule)) = tables::CODE_BUILTINS
            .iter()
            .find(|(builtin, _)| *builtin == name)
        {
            match rule {
                Arguments::Arithmetic => {
                    for arg in args {
                        self.arithmetic_value(arg);
                        if !arg.dynamic
                            && let [expression] = arg.texts.as_slice()
                            && let Some(target) = arithmetic_target(expression)
                        {
                            self.mark_variable(target);
                        }
                    }
                }
                rule if rule.matches(args) => self.uncertain(Reason::RunsCodeBuiltAtRunTime, line),
                _ => {}
            }
        } else if matches!(name, "[[" | "[" | "test") {
            let arithmetic = if name == "[[" {
                args.windows(3)
            } else {
                let operands = test_operands(name, args);
                let dynamic_operator = match operands {
                    [operator, _] | [_, operator, _] => operator.dynamic,
                    [_, _, _, ..] => operands.iter().any(|arg| arg.dynamic),
                    _ => false,
                };
                if dynamic_operator || operands.iter().any(|arg| arg.dynamic && arg.may_split) {
                    self.uncertain(Reason::ComputedAccess, line);
                }
                if operands.len() == 3 { operands } else { &[] }.windows(3)
            };
            for operands in arithmetic {
                if operands[1].is_one_of(&["-eq", "-ne", "-lt", "-le", "-gt", "-ge"]) {
                    self.arithmetic_value(&operands[0]);
                    self.arithmetic_value(&operands[2]);
                }
            }
            for pair in args.windows(2) {
                if pair[0].is("-v") && (pair[1].dynamic || pair[1].has_subscript()) {
                    self.uncertain(Reason::RunsCodeBuiltAtRunTime, pair[1].line);
                }
            }
        }
    }

    fn zsh_builtin(&mut self, name: &str, args: &[Value], line: usize) {
        match name {
            "autoload" => {
                self.uncertain(Reason::LoadsCodeAtRunTime, line);
                for target in args.iter().filter_map(operand_name) {
                    self.scope()
                        .functions
                        .insert(target.into(), Function::Maybe);
                }
            }
            "zmodload" => {
                self.uncertain(Reason::LoadsCodeAtRunTime, line);
                if args.iter().any(|arg| arg.is("zsh/datetime")) {
                    self.mark_variable("EPOCHSECONDS");
                }
            }
            "emulate" if args.iter().any(|arg| arg.is("-c")) => {
                self.uncertain(Reason::RunsCodeBuiltAtRunTime, line);
            }
            "zcompile" => self.uncertain(Reason::WritesAtRunTime, line),
            _ => {}
        }
    }

    fn visit(&mut self, tokens: &[Token<'_>], depth: usize) -> Result<(), LimitReached> {
        if depth >= MAX_DEPTH {
            return Err(LimitReached);
        }
        let mut command = Command::default();
        let mut index = 0;
        let mut cases = Vec::new();
        let mut braces = Vec::new();
        let mut function_body = None;
        let mut subshells = Vec::new();
        let mut test = false;
        let mut branch = 0usize;
        self.budget.spend(tokens.len())?;
        self.scopes[0].shadow_changes = ShadowChanges::scan(tokens);
        while let Some(token) = tokens.get(index) {
            self.budget.spend(1)?;
            index += 1;
            if let Some(name) = function_name(token, tokens.get(index..).unwrap_or_default())
                && command.empty()
                && !test
                && !cases.last().is_some_and(|pattern| *pattern)
            {
                let function = if branch > 0
                    || command.conditional
                    || self.scopes[0].shadow_changes.affects(name)
                {
                    Function::Maybe
                } else {
                    Function::Defined {
                        changes_directory: false,
                    }
                };
                self.output.shell.functions.insert(name.into());
                self.scope().functions.insert(name.into(), function);
                function_body = Some(name);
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
                                Piece::Substitution(_)
                                    | Piece::Arithmetic(_)
                                    | Piece::Variable { .. }
                                    | Piece::Unknown(_)
                                    | Piece::Data
                                    | Piece::ParameterWord(_)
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
                        let conditional = std::mem::take(&mut command.conditional);
                        branch += usize::from(conditional);
                        if function_body.is_some() {
                            self.push_scope(true)?;
                        }
                        braces.push((function_body.take(), conditional));
                    }
                    Some("}") if command.empty() => {
                        if let Some((function, conditional)) = braces.pop() {
                            if let Some(function) = function {
                                let directory = self.scopes.pop().and_then(|scope| scope.directory);
                                self.function_end(function, tokens.get(index), directory);
                            }
                            branch = branch.saturating_sub(usize::from(conditional));
                        }
                    }
                    Some("then" | "else" | "elif" | "do" | "!") if command.empty() => {}
                    Some("[[") if command.empty() => {
                        test = true;
                        command.words.push(word);
                    }
                    _ => command.words.push(word),
                },
                Token::Array(elements) => {
                    if let Some(word) = command.words.last() {
                        self.array_assignment(
                            word,
                            elements,
                            depth,
                            branch + usize::from(command.conditional),
                        )?;
                    }
                }
                Token::Redirect(redirect) => command.redirects.push(redirect),
                Token::Arithmetic(expression, line) => {
                    self.command(std::mem::take(&mut command), depth, branch)?;
                    self.arithmetic_command(expression, *line, depth)?;
                }
                Token::Op(op) => {
                    if *op == Op::And
                        && tokens.get(index).and_then(bare) == Some("return")
                        && let Some(name) = include_guard(&command.words)
                    {
                        self.output.shell.guards.insert(name.into());
                    }
                    let was_empty = command.empty();
                    let pipe_in = command.pipe_in;
                    let conditional = command.conditional;
                    let loop_header = command
                        .words
                        .first()
                        .is_some_and(|word| matches!(word.bare(), Some("for" | "select")));
                    command.conditional |= matches!(op, Op::Pipe | Op::Background);
                    self.command(std::mem::take(&mut command), depth, branch)?;
                    branch += usize::from(loop_header);
                    match op {
                        Op::Open => {
                            self.push_scope(function_body.is_some())?;
                            subshells.push(function_body.take());
                        }
                        Op::Close => {
                            if let Some(function) = subshells.pop() {
                                self.scopes.pop();
                                if let Some(function) = function {
                                    self.function_end(function, tokens.get(index), None);
                                }
                            }
                        }
                        _ => {}
                    }
                    command.pipe_in =
                        *op == Op::Pipe || (*op == Op::Newline && was_empty && pipe_in);
                    command.conditional = matches!(op, Op::And | Op::Conditional | Op::Pipe)
                        || (*op == Op::Newline && was_empty && conditional);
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

    fn function_end(&mut self, name: &str, next: Option<&Token<'_>>, directory: Option<Directory>) {
        if matches!(next, Some(Token::Op(Op::Background | Op::Pipe))) {
            self.scope().functions.insert(name.into(), Function::Maybe);
        } else if let Some(Function::Defined { changes_directory }) =
            self.scope().functions.get_mut(name)
        {
            *changes_directory = directory.is_some();
        }
    }

    fn resolve(&mut self, word: &Word<'_>, depth: usize) -> Result<Value, LimitReached> {
        let mut value = Value::literal("", word.line);
        self.resolve_pieces(&word.pieces, &mut value, depth)?;
        value.may_split = word.may_split;
        value.literal_word = word
            .pieces
            .iter()
            .all(|piece| matches!(piece, Piece::Literal(_)));
        if !value.literal_word {
            let literal_bytes = word
                .pieces
                .iter()
                .map(|piece| match piece {
                    Piece::Literal(text) => text.len(),
                    _ => 0,
                })
                .sum();
            if literal_bytes > 0 {
                self.budget.spend(word.raw.len())?;
                value.spelling = Some(Spelling {
                    text: unquote_path(word.raw).replace("\\\n", ""),
                    literal_bytes,
                });
            }
        }
        value.transcript = match word.pieces.as_slice() {
            [
                Piece::Variable {
                    name, quoted: true, ..
                },
            ] => self
                .scopes
                .iter()
                .rev()
                .find_map(|scope| scope.locals.get(*name))
                .is_some_and(|value| value.transcript),
            [Piece::Substitution(tokens)] => {
                self.function("jq").is_none() && transcript_from_stdin(tokens)
            }
            [Piece::Literal(prefix), Piece::Substitution(tokens)]
                if prefix.strip_suffix('=').is_some_and(identifier) =>
            {
                self.function("jq").is_none() && transcript_from_stdin(tokens)
            }
            _ => false,
        };
        Ok(value)
    }

    fn resolve_pieces(
        &mut self,
        pieces: &[Piece<'_>],
        value: &mut Value,
        depth: usize,
    ) -> Result<(), LimitReached> {
        let line = value.line;
        for piece in pieces {
            self.budget.spend(1)?;
            let part = match piece {
                Piece::Literal(text) => {
                    self.budget.spend(text.len())?;
                    Value::literal(text, line)
                }
                Piece::Variable { name, raw, quoted } => {
                    if matches!(*raw, "${BASH_SOURCE%/*}" | "${BASH_SOURCE[0]%/*}") {
                        self.script_directory(line)
                    } else if let Some(local) = self
                        .parent_functions
                        .iter()
                        .copied()
                        .chain(&self.scopes)
                        .rev()
                        .find_map(|scope| scope.locals.get(*name))
                    {
                        for text in &local.texts {
                            self.budget.spend(text.len().max(1))?;
                        }
                        let mut local = local.clone();
                        if local.may_be_inherited {
                            self.expand_variable(name, line);
                            self.uncertain(Reason::ComputedAccess, line);
                        }
                        local.dynamic |= !quoted
                            && local.texts.iter().any(|text| {
                                text.contains(|ch: char| ch.is_whitespace() || "*?[".contains(ch))
                            });
                        local
                    } else {
                        self.expand_variable(name, line);
                        match *name {
                            "CLAUDE_PLUGIN_ROOT" | "PLUGIN_ROOT" => Value::literal(raw, line),
                            _ => Value {
                                dynamic: true,
                                ..Value::literal(literal_url_default(raw).unwrap_or(raw), line)
                            },
                        }
                    }
                }
                Piece::Unknown(reason) => {
                    self.uncertain(*reason, line);
                    Value::unknown(line)
                }
                Piece::Data | Piece::ArrayAssignment => Value::unknown(line),
                Piece::ParameterWord(pieces) => {
                    self.resolve_pieces(pieces, &mut Value::literal("", line), depth + 1)?;
                    Value::unknown(line)
                }
                Piece::Glob(ch) => Value {
                    dynamic: true,
                    ..Value::literal(&ch.to_string(), line)
                },
                Piece::Substitution(tokens) => {
                    let script_directory = script_directory_command(tokens);
                    let mut nested = self.nested(true);
                    nested.visit(tokens, depth + 1)?;
                    if script_directory {
                        self.script_directory(line)
                    } else {
                        Value::unknown(line)
                    }
                }
                Piece::Arithmetic(tokens) => {
                    self.arithmetic_command(tokens, line, depth + 1)?;
                    Value::unknown(line)
                }
            };
            value.append(&part, self.budget)?;
        }
        Ok(())
    }

    fn script_directory(&self, line: usize) -> Value {
        let directory = self.file.rsplit_once('/').map_or("", |(dir, _)| dir);
        Value::literal(&format!("${{CLAUDE_PLUGIN_ROOT}}/{directory}"), line)
    }

    fn command(
        &mut self,
        command: Command<'_, '_>,
        depth: usize,
        branch: usize,
    ) -> Result<(), LimitReached> {
        let branch = branch + usize::from(command.conditional);
        let mut values = Vec::new();
        for word in &command.words {
            values.push(self.resolve(word, depth)?);
        }
        let mut redirects = Vec::new();
        for redirect in command.redirects {
            let kind = redirect.kind;
            let target = if let Some(body) = &redirect.body {
                if body.expand {
                    let word = Lexer::new(&body.text, body.line, self.budget)
                        .with_zsh(self.zsh)
                        .template(depth + 1);
                    match word {
                        Ok(word) => {
                            self.resolve(&word, depth + 1)?;
                        }
                        Err(error) => self.uncertain(error.reason, error.line),
                    }
                }
                Value::literal("", redirect.target.line)
            } else {
                if redirect.target.command_braces().is_some() {
                    self.uncertain(Reason::ComputedAccess, redirect.target.line);
                }
                self.resolve(&redirect.target, depth)?
            };
            if matches!(
                kind,
                RedirectKind::Read
                    | RedirectKind::Write
                    | RedirectKind::ReadWrite
                    | RedirectKind::Descriptor
                    | RedirectKind::OutputDescriptor
            ) && self.socket_redirect(&target)
            {
                redirects.push(redirect);
                continue;
            }
            if matches!(kind, RedirectKind::Read | RedirectKind::ReadWrite) {
                self.read_path(&target);
            }
            if matches!(kind, RedirectKind::Write | RedirectKind::ReadWrite)
                && !(redirect.target.raw.starts_with(">(")
                    && matches!(redirect.target.pieces.as_slice(), [Piece::Substitution(_)]))
            {
                self.write(&target);
            }
            if kind == RedirectKind::OutputDescriptor {
                if target.dynamic {
                    self.uncertain(Reason::ComputedAccess, target.line);
                } else {
                    for text in target.texts.iter().filter(|text| {
                        *text != "-" && !text.bytes().all(|byte| byte.is_ascii_digit())
                    }) {
                        self.write(&Value::literal(text, target.line));
                    }
                }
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
                self.assign(word, value, branch, false);
            }
            return Ok(());
        }
        let mut inline_bin = None;
        for (word, value) in command.words[..assignments].iter().zip(&values) {
            if let Some((name, value)) = self.assignment(word, value, true) {
                self.mark_variable(name);
                if name == "PATH" {
                    inline_bin = Some(self.path_assignment(&value));
                }
            }
        }
        for word in &command.words[assignments + 1..] {
            if word.command_braces().is_some() {
                self.uncertain(Reason::ComputedAccess, word.line);
            }
        }
        let command_word = command.words[assignments];
        if let Some(braces) = command_word.command_braces() {
            match braces {
                Ok((prefix, choices, suffix)) => {
                    let mut words = Vec::new();
                    for word in choices.split(',') {
                        self.budget
                            .spend(prefix.len() + word.len() + suffix.len() + 1)?;
                        if !prefix.is_empty() || !word.is_empty() || !suffix.is_empty() {
                            words.push(Value::literal(
                                &format!("{prefix}{word}{suffix}"),
                                command_word.line,
                            ));
                        }
                    }
                    if words.is_empty() {
                        self.uncertain(Reason::CommandBuiltAtRunTime, command_word.line);
                        return Ok(());
                    }
                    values.splice(assignments..=assignments, words);
                }
                Err(()) => {
                    self.uncertain(Reason::CommandBuiltAtRunTime, command_word.line);
                    return Ok(());
                }
            }
        }
        let (program, args) = values[assignments..]
            .split_first()
            .expect("command has a word");
        if let Some(name) = array_expansion(command_word) {
            self.array_command(name, args, &redirects, command.pipe_in, program.line, depth)?;
            return Ok(());
        }
        match command_word.bare() {
            Some("for" | "select") => {
                if let Some(name) = command
                    .words
                    .get(assignments + 1)
                    .and_then(|word| word.bare())
                    && identifier(name)
                {
                    self.mark_variable(name);
                }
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
                if matches!(command_word.raw, "local" | "declare" | "typeset")
                    && args.iter().any(|arg| arg.short_flag('n'))
                {
                    self.uncertain(Reason::ComputedAccess, program.line);
                }
                let exported =
                    command_word.raw == "export" || args.iter().any(|arg| arg.short_flag('x'));
                let integer = matches!(command_word.raw, "local" | "declare" | "typeset")
                    && args.iter().any(|arg| arg.short_flag('i'));
                for (word, value) in command.words[assignments + 1..].iter().zip(args) {
                    if exported
                        && let [name] = value.texts.as_slice()
                        && identifier(name)
                        && preload_variable(name)
                        && !self
                            .scopes
                            .iter()
                            .rev()
                            .find_map(|scope| scope.locals.get(name))
                            .is_some_and(|value| value.fixed_env(name))
                    {
                        self.uncertain(Reason::LoadsCodeAtRunTime, word.line);
                    }
                    if integer {
                        if let Some(name) = assignment_name(word)
                            .or_else(|| word.bare().filter(|name| identifier(name)))
                        {
                            self.scope().integers.insert(name.into());
                        } else if value.dynamic {
                            self.uncertain(Reason::RunsCodeBuiltAtRunTime, word.line);
                        }
                    }
                    if value.dynamic && assignment_name(word).is_none() {
                        self.uncertain(Reason::ComputedAccess, word.line);
                    }
                    if matches!(
                        command_word.raw,
                        "local" | "declare" | "typeset" | "readonly"
                    ) && !args.iter().any(|arg| {
                        arg.short_flag('p') || arg.short_flag('f') || arg.short_flag('F')
                    }) && let Some(name) = word.bare().filter(|name| identifier(name))
                    {
                        self.mark_variable(name);
                    }
                    self.assign(word, value, branch, exported);
                }
                self.environment_reader(command_word.raw, args, program.line);
            }
            Some("unset" | "read" | "readarray" | "mapfile" | "getopts") => {
                if command_word.raw == "unset"
                    && args.iter().any(|arg| arg.dynamic || arg.has_subscript())
                {
                    self.uncertain(Reason::ComputedAccess, program.line);
                }
                self.builtin_effects(command_word.raw, args, program.line);
                self.assign_builtin_operands(command_word.raw, args, program.line);
            }
            Some("cd" | "pushd" | "popd") => {
                self.change_directory(command_word.raw, args, branch);
                self.program_value(
                    program,
                    args,
                    &redirects,
                    command.pipe_in,
                    depth,
                    Invocation::Shell,
                )?;
            }
            _ => {
                if let Some(name) = command_word.bare().filter(|name| identifier(name))
                    && !table_program(name)
                    && !self
                        .scopes
                        .iter()
                        .any(|scope| scope.aliases.contains_key(name))
                {
                    let facts = &mut self.output.shell;
                    let site = facts.next_site();
                    for argument in &command.words[assignments + 1..] {
                        if let Some(target) = argument.bare().filter(|target| identifier(target)) {
                            facts
                                .helper_arguments
                                .entry(name.into())
                                .or_default()
                                .entry(target.into())
                                .or_insert(site);
                        }
                    }
                }
                let previous = self.inline_bin;
                self.inline_bin = inline_bin.or(previous);
                let expanded = if matches!(command_word.bare(), Some("curl" | "wget")) {
                    self.transfer_arguments(&command.words[assignments + 1..], args)?
                } else {
                    None
                };
                let result = self.program_value(
                    program,
                    expanded.as_deref().unwrap_or(args),
                    &redirects,
                    command.pipe_in,
                    depth,
                    Invocation::Shell,
                );
                self.inline_bin = previous;
                result?;
            }
        }
        Ok(())
    }

    fn array_assignment(
        &mut self,
        word: &Word<'_>,
        elements: &[Token<'_>],
        depth: usize,
        branch: usize,
    ) -> Result<(), LimitReached> {
        const MAX_PREFIXES: usize = 8;
        const MAX_PREFIX_WORDS: usize = 16;
        const MAX_ARGUMENTS: usize = 32;
        let mut prefix = Vec::new();
        let mut literal = true;
        let mut arguments = Some(Vec::new());
        for token in elements {
            self.budget.spend(1)?;
            match token {
                Token::Word(word) => {
                    let value = self.resolve(word, depth)?;
                    if !value.dynamic
                        && let [text] = value.texts.as_slice()
                        && prefix.len() < MAX_PREFIX_WORDS
                    {
                        prefix.push(text.clone());
                    } else {
                        literal = false;
                    }
                    if let Some(values) = &mut arguments {
                        if values.len() < MAX_ARGUMENTS && !value.may_split {
                            values.push(value);
                        } else {
                            arguments = None;
                        }
                    }
                }
                Token::Op(Op::Newline) => {}
                _ => {
                    literal = false;
                    arguments = None;
                    self.uncertain(Reason::ComputedAccess, word.line);
                }
            }
        }
        let Some(name) = assignment_name(word) else {
            return Ok(());
        };
        let prefixes = self.scope().launch_arrays.entry(name.into()).or_default();
        if branch == 0 || word.raw.ends_with("+=") {
            prefixes.clear();
        }
        if literal
            && !prefix.is_empty()
            && !word.raw.ends_with("+=")
            && prefixes.len() < MAX_PREFIXES
        {
            prefixes.insert(prefix);
        }
        let arrays = &mut self.scope().argument_arrays;
        let append = word.raw.ends_with("+=");
        if let Some(arguments) = arguments.filter(|_| branch == 0) {
            if !append {
                arrays.insert(name.into(), arguments);
                return Ok(());
            }
            if let Some(existing) = arrays.get_mut(name)
                && existing.len() + arguments.len() <= MAX_ARGUMENTS
            {
                existing.extend(arguments);
                return Ok(());
            }
        }
        arrays.remove(name);
        Ok(())
    }

    fn transfer_arguments(
        &mut self,
        words: &[&Word<'_>],
        arguments: &[Value],
    ) -> Result<Option<Vec<Value>>, LimitReached> {
        if !words.iter().any(|word| array_expansion(word).is_some()) {
            return Ok(None);
        }
        let mut expanded = Vec::new();
        for (word, argument) in words.iter().zip(arguments) {
            let array = array_expansion(word)
                .filter(|_| word.raw.starts_with('"'))
                .and_then(|name| {
                    self.parent_functions
                        .iter()
                        .copied()
                        .chain(&self.scopes)
                        .rev()
                        .find(|scope| {
                            scope.argument_arrays.contains_key(name)
                                || scope.locals.contains_key(name)
                        })
                        .and_then(|scope| scope.argument_arrays.get(name))
                });
            let values = array.map_or(std::slice::from_ref(argument), Vec::as_slice);
            for value in values {
                let bytes = value.texts.iter().map(String::len).sum::<usize>()
                    + value
                        .spelling
                        .as_ref()
                        .map_or(0, |spelling| spelling.text.len());
                self.budget.spend(bytes.max(1))?;
                let mut value = value.clone();
                value.line = word.line;
                expanded.push(value);
            }
        }
        Ok(Some(expanded))
    }

    #[allow(clippy::too_many_arguments)]
    fn array_command(
        &mut self,
        name: &str,
        args: &[Value],
        redirects: &[&Redirect<'_>],
        pipe_in: bool,
        line: usize,
        depth: usize,
    ) -> Result<(), LimitReached> {
        self.uncertain(Reason::CommandBuiltAtRunTime, line);
        self.uncertain(Reason::ProgramFromVariable, line);
        let prefixes = self
            .parent_functions
            .iter()
            .copied()
            .chain(&self.scopes)
            .rev()
            .find(|scope| scope.launch_arrays.contains_key(name) || scope.locals.contains_key(name))
            .and_then(|scope| scope.launch_arrays.get(name));
        let Some(prefixes) = prefixes else {
            return Ok(());
        };
        // A literal assignment can provide evidence about possible effects.
        // The array expansion still chooses the program at runtime.
        for prefix in prefixes {
            for word in prefix {
                self.budget.spend(word.len().max(1))?;
            }
        }
        for prefix in prefixes.clone() {
            let Some((program, leading)) = prefix.split_first() else {
                continue;
            };
            if program.starts_with('-') {
                continue;
            }
            let args_len = args
                .iter()
                .flat_map(|arg| &arg.texts)
                .map(|text| text.len().max(1))
                .sum::<usize>();
            self.budget.spend(args_len.max(1))?;
            let arguments: Vec<_> = leading
                .iter()
                .map(|word| Value::literal(word, line))
                .chain(args.iter().cloned())
                .collect();
            self.program(
                program,
                &arguments,
                redirects,
                pipe_in,
                line,
                depth,
                Invocation::Array,
            )?;
        }
        Ok(())
    }

    fn assignment<'s>(
        &mut self,
        word: &Word<'s>,
        value: &Value,
        exported: bool,
    ) -> Option<(&'s str, Value)> {
        let name = assignment_name(word)?;
        let (prefix, _) = word.raw.split_once('=')?;
        let mut value = value.stripping(&word.raw[..prefix.len() + 1]);
        if prefix.ends_with('+') {
            value.dynamic = true;
        }
        if self
            .scopes
            .iter()
            .rev()
            .any(|scope| scope.integers.contains(name))
        {
            self.arithmetic_value(&value);
        }
        if matches!(name, "PS4" | "PROMPT_COMMAND")
            && (value.dynamic
                || value.texts.iter().any(|text| match name {
                    "PS4" => text.contains(['$', '`']),
                    _ => !text.trim().is_empty(),
                }))
        {
            self.uncertain(Reason::RunsCodeBuiltAtRunTime, word.line);
        }
        if (exported || name == "PATH") && preload_variable(name) && !value.fixed_env(name) {
            self.uncertain(Reason::LoadsCodeAtRunTime, word.line);
        }
        Some((name, value))
    }

    fn path_assignment(&self, value: &Value) -> BinPath {
        value
            .texts
            .iter()
            .map(|text| {
                let bin = BinPath::from_value(text);
                if bin == BinPath::Absent && value.dynamic {
                    self.bin_path().either(bin)
                } else {
                    bin
                }
            })
            .reduce(BinPath::either)
            .unwrap_or_else(|| self.bin_path().either(BinPath::Absent))
    }

    fn assign(&mut self, word: &Word<'_>, value: &Value, branch: usize, exported: bool) {
        if let Some((name, mut value)) = self.assignment(word, value, exported) {
            if name == "PATH" {
                let bin = self.path_assignment(&value);
                let bin = if branch > 0 {
                    self.bin_path().either(bin)
                } else {
                    bin
                };
                self.scope().bin = Some(bin);
            }
            self.mark_variable(name);
            if branch == 0
                && !word
                    .pieces
                    .iter()
                    .any(|piece| matches!(piece, Piece::ArrayAssignment))
            {
                self.scope().launch_arrays.remove(name);
            }
            value.dynamic |= branch > 0;
            value.may_be_inherited = branch > 0;
            if !word
                .pieces
                .iter()
                .any(|piece| matches!(piece, Piece::ArrayAssignment))
            {
                self.scope().argument_arrays.remove(name);
            }
            // A conditional reassignment leaves the earlier directory possible.
            if branch > 0
                && !value
                    .texts
                    .iter()
                    .any(|text| package_root_path(text).is_some())
                && let Some(previous) = self.scope().locals.get(name)
                && let [path] = previous.texts.as_slice()
                && package_root_path(path).is_some()
            {
                value.texts = vec![path.clone()];
            }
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
        invocation: Invocation,
    ) -> Result<(), LimitReached> {
        if program.dynamic {
            self.uncertain(Reason::CommandBuiltAtRunTime, program.line);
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
                invocation,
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
        invocation: Invocation,
    ) -> Result<(), LimitReached> {
        self.budget.spend(5)?;
        let name = program.rsplit('/').next().unwrap_or(program);
        let shell = matches!(
            invocation,
            Invocation::Shell | Invocation::WithoutFunctions | Invocation::Builtin
        );
        let zsh_builtin = self.zsh && ZSH_BUILTINS.contains(&program);
        let builtin = tables::BUILTINS.contains(&program) || zsh_builtin;
        if invocation == Invocation::Builtin && !builtin {
            return Ok(());
        }
        if invocation == Invocation::Shell
            && let Some(body) = self
                .scopes
                .iter()
                .rev()
                .find_map(|scope| scope.aliases.get(program))
        {
            let Some(body) = body else {
                self.uncertain(Reason::RunsCodeBuiltAtRunTime, line);
                return Ok(());
            };
            self.budget.spend(body.len().max(1))?;
            let body = body.clone();
            match Lexer::new(&body, line, self.budget)
                .with_zsh(self.zsh)
                .tokens(depth + 1, None)
            {
                Ok(tokens) if tokens.iter().all(|token| matches!(token, Token::Word(_))) => {
                    let mut prefix = Vec::new();
                    for token in tokens {
                        if let Token::Word(word) = token {
                            prefix.push(self.resolve(&word, depth + 1)?);
                        }
                    }
                    if !prefix.is_empty() {
                        self.budget.spend(args.len())?;
                        prefix.extend_from_slice(args);
                        return self.program_value(
                            &prefix[0],
                            &prefix[1..],
                            redirects,
                            pipe_in,
                            depth + 1,
                            Invocation::Shell,
                        );
                    }
                }
                Ok(tokens) => {
                    self.nested(true).visit(&tokens, depth + 1)?;
                    if !args.is_empty() {
                        self.uncertain(Reason::RunsCodeBuiltAtRunTime, line);
                    }
                }
                Err(error) => self.uncertain(error.reason, error.line),
            }
            return Ok(());
        }
        if matches!(invocation, Invocation::Shell | Invocation::Array) {
            match self.function(program) {
                Some(Function::Defined { changes_directory }) => {
                    if changes_directory {
                        self.scope().directory = Some(Directory::Unknown);
                    }
                    return Ok(());
                }
                Some(Function::Maybe) => {
                    self.uncertain(Reason::RunsThroughAWrapper, line);
                    return Ok(());
                }
                _ => {
                    if self
                        .parent_functions
                        .iter()
                        .copied()
                        .chain(&self.scopes)
                        .any(|scope| scope.shadow_changes.declarations.contains(program))
                    {
                        // A call before the definition may dispatch differently at runtime.
                        self.uncertain(Reason::RunsThroughAWrapper, line);
                        return Ok(());
                    }
                }
            }
        }
        if shell
            && (program == "type"
                || program == "command"
                    && args.first().is_some_and(|arg| arg.is_one_of(&["-v", "-V"])))
        {
            return Ok(());
        }
        if shell && (program == "coproc" || self.zsh && program == "noglob") {
            if program == "coproc" {
                self.mark_variable("COPROC");
            }
            if let Some((command, arguments)) = args.split_first() {
                if depth + 1 >= MAX_DEPTH {
                    return Err(LimitReached);
                }
                return self.program_value(
                    command,
                    arguments,
                    redirects,
                    pipe_in,
                    depth + 1,
                    Invocation::Shell,
                );
            }
            self.uncertain(Reason::RunsThroughAWrapper, line);
            return Ok(());
        }
        let forwarded = if shell && matches!(program, "command" | "builtin" | "exec" | "time") {
            let args = if matches!(program, "command" | "time")
                && args.first().is_some_and(|arg| arg.is("-p"))
            {
                &args[1..]
            } else {
                args
            };
            let args = if args.first().is_some_and(|arg| arg.is("--")) {
                &args[1..]
            } else {
                args
            };
            args.split_first()
                .filter(|(callee, _)| !callee.starts_with('-'))
        } else {
            None
        };
        let mut observation = None;
        if invocation != Invocation::Array && (!shell || !builtin) {
            let fact = Finding::new(package_path(program), self.file, line);
            if invocation == Invocation::Shell && self.follow_sources && identifier(program) {
                let site = self.output.shell.next_site();
                observation = Some(self.output.shell.observations.len());
                self.output.shell.observations.push(Observation {
                    fact,
                    kind: ObservationKind::Invocation { unknown: false },
                    site,
                });
            } else {
                self.output.findings.programs.push(fact);
            }
        }
        if program.contains('/') && is_script_path(program) {
            self.script_edge(program, line, None);
            return Ok(());
        }
        let bin = self.bin_path();
        if program == name
            && bin != BinPath::Absent
            && (!shell || !builtin)
            && self
                .package_bin
                .is_some_and(|commands| commands.contains(program))
        {
            self.script_edge(
                &format!("${{CLAUDE_PLUGIN_ROOT}}/bin/{program}"),
                line,
                None,
            );
            if bin == BinPath::First {
                return Ok(());
            }
        }
        if shell {
            if zsh_builtin {
                self.zsh_builtin(program, args, line);
                return Ok(());
            }
            match program {
                "alias" => {
                    self.builtin_effects(program, args, line);
                    for arg in args {
                        if let [text] = arg.texts.as_slice()
                            && let Some((name, body)) = text.split_once('=')
                            && identifier(name)
                        {
                            self.scope()
                                .aliases
                                .insert(name.into(), (!arg.dynamic).then(|| body.to_owned()));
                        }
                    }
                    return Ok(());
                }
                "unalias" => {
                    if args.iter().any(|arg| arg.dynamic || arg.is("-a")) {
                        self.scope().aliases.clear();
                    }
                    for arg in args {
                        if let [name] = arg.texts.as_slice() {
                            self.scope().aliases.remove(name);
                        }
                    }
                }
                "eval" => self.output.shell.opaque_load = true,
                "trap" if self.trap_action(args, line, depth) => return Ok(()),
                "source" | "." => {
                    if let Some(path) = args.first() {
                        self.read_path(path);
                    }
                    let language = if self.zsh {
                        Language::Zsh
                    } else {
                        Language::Shell
                    };
                    self.script_operand(args.first(), line, language, true);
                    return Ok(());
                }
                "cd" | "pushd" if args.is_empty() => self.uncertain(Reason::ComputedAccess, line),
                _ => {}
            }
            self.builtin_effects(program, args, line);
        }
        self.environment_reader(name, args, line);
        if name == "deno" {
            return self.deno(args, line, depth);
        }
        let downloader = matches_table(tables::DOWNLOADERS, name, args);
        if downloader {
            self.uncertain(Reason::DownloadsAndRuns, line);
        }
        let wrapper = matches_table(tables::WRAPPERS, name, args)
            || matches_table(tables::RUNTIME_COMMANDS, name, args);
        if wrapper {
            self.uncertain(Reason::RunsThroughAWrapper, line);
        }
        if let Some((callee, args)) = forwarded {
            if depth + 1 >= MAX_DEPTH {
                return Err(LimitReached);
            }
            let invocation = match program {
                "exec" => Invocation::External,
                "builtin" => Invocation::Builtin,
                "time" => Invocation::Shell,
                _ => Invocation::WithoutFunctions,
            };
            return self.program_value(callee, args, redirects, pipe_in, depth + 1, invocation);
        }
        let network_writes = tables::NETWORK_PROGRAMS
            .iter()
            .find_map(|(program, writes)| (*program == name).then_some(*writes))
            .or_else(|| {
                tables::NETWORK_COMMANDS
                    .iter()
                    .find_map(|(program, arguments, writes)| {
                        (*program == name && arguments.matches(args)).then_some(*writes)
                    })
            });
        let network = downloader || network_writes.is_some();
        if !matches!(
            network_writes,
            Some(tables::ProgramWrites::Curl | tables::ProgramWrites::Wget)
        ) && !(name == "git" && Arguments::Git("clone", None).matches(args))
        {
            self.urls(args, name, network, line)?;
        }
        if let Some(writes) = network_writes {
            self.network_writes(writes, args, line);
        }
        let keychain = matches_table(tables::KEYCHAIN_COMMANDS, name, args);
        if keychain {
            self.output
                .findings
                .reads
                .push(Finding::new("keychain", self.file, line));
        }
        for &(program, arguments, place) in tables::CREDENTIAL_READS {
            if name == program && arguments.matches(args) {
                self.output
                    .findings
                    .reads
                    .push(Finding::new(place, self.file, line));
            }
        }
        let git_write = matches_table(tables::GIT_WRITES, name, args);
        if git_write {
            self.git_write(args, line);
        }
        let query_program = tables::PURE_PROGRAMS
            .iter()
            .find(|(program, _)| name == *program);
        if let Some((_, writes)) = query_program {
            self.query_writes(*writes, args, line);
        }
        self.other_option_writes(name, args, line);
        let write_program = tables::WRITE_PROGRAMS
            .iter()
            .find(|(program, _, _)| name == *program);
        if let Some((_, operands, options)) = write_program {
            self.write_program(*operands, options, args, line);
        } else if !matches_table(tables::PATH_CONVERSIONS, name, args)
            && !matches!(
                name,
                "echo"
                    | "printf"
                    | ":"
                    | "test"
                    | "["
                    | "[["
                    | "cd"
                    | "pushd"
                    | "popd"
                    | "tr"
                    | "curl"
                    | "wget"
                    | "ssh"
            )
        {
            let mut options_ended = false;
            let mut count_operand = false;
            for arg in args {
                self.read_path_effects(arg, false);
                if !count_operand && matches!(name, "cat" | "head" | "tail") {
                    self.read_transcript(arg);
                }
                options_ended |= !count_operand && arg.is("--");
                count_operand = !count_operand
                    && !options_ended
                    && matches!(name, "head" | "tail")
                    && arg.is_one_of(&["-n", "-c", "--lines", "--bytes"]);
            }
        } else if matches!(name, "test" | "[" | "[[") {
            for pair in args.windows(2) {
                if pair[0].is_one_of(&["-e", "-f", "-d"])
                    && (name == "[[" || test_operands(name, args).len() == 2 && !pair[1].may_split)
                {
                    self.read_path_effects(&pair[1], true);
                } else if pair[0].is_one_of(&["-r", "-e", "-f", "-d"]) {
                    self.read_path(&pair[1]);
                }
            }
        } else if name == "printf" {
            if matches!(args, [flag, ..] if flag.is("-v"))
                && let Some(target) = args.get(1).and_then(operand_name)
            {
                self.mark_variable(target);
                self.scope().launch_arrays.remove(target);
                self.scope().argument_arrays.remove(target);
                self.scope()
                    .locals
                    .insert(target.into(), Value::unknown(line));
            }
            if printf_assigns(args) {
                self.uncertain(Reason::ComputedAccess, line);
            }
        }
        if name == "bun"
            && let Some(script) = args.first()
            && let [path] = script.texts.as_slice()
            && !path.starts_with('-')
            && super::js::js_file(path, "")
        {
            if package_root_path(path).is_some()
                || self.scopes.iter().all(|scope| scope.directory.is_none())
            {
                self.script_operand(Some(script), line, Language::JavaScript, false);
            } else {
                self.uncertain(Reason::RunsThroughAWrapper, line);
            }
        } else if name == "bun" && !downloader && !wrapper {
            self.uncertain(Reason::RunsThroughAWrapper, line);
        } else if let Some(language) = interpreter(name) {
            if !(program == name
                && language == Language::Python
                && matches!(args, [arg] if arg.is_one_of(&["-V", "-VV", "--version"])))
            {
                self.interpret(language, args, redirects, pipe_in, line, depth);
            }
        } else if tables::OPAQUE_INTERPRETERS.contains(&name) {
            if pipe_in
                || redirects.iter().any(|redirect| {
                    matches!(
                        redirect.kind,
                        RedirectKind::Read
                            | RedirectKind::Here
                            | RedirectKind::HereTabs
                            | RedirectKind::HereString
                    )
                })
                || args
                    .iter()
                    .take_while(|arg| arg.starts_with('-'))
                    .any(|arg| {
                        arg.has_prefix(&["-e", "-E", "-c", "-r"])
                            || (name == "perl" && arg.has_prefix(&["-M", "-m", "-I"]))
                            || arg.is_one_of(&[
                                "-Command",
                                "-command",
                                "-EncodedCommand",
                                "-enc",
                                "-",
                            ])
                    })
            {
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
            } else {
                self.uncertain(Reason::RunsThroughAWrapper, line);
            }
        } else if !(network
            || wrapper
            || keychain
            || git_write
            || write_program.is_some()
            || tables::BUILTINS.contains(&program)
            || query_program.is_some()
            || tables::ENVIRONMENT_READERS
                .iter()
                .any(|(reader, _)| name == *reader)
            || matches_table(tables::GIT_QUERIES, name, args))
        {
            if let Some(index) = observation {
                self.output.shell.observations[index].kind =
                    ObservationKind::Invocation { unknown: true };
            } else if invocation != Invocation::Array {
                self.uncertain(Reason::UnknownProgram, line);
            }
        }
        Ok(())
    }

    fn trap_action(&mut self, args: &[Value], line: usize, depth: usize) -> bool {
        let args = if args.first().is_some_and(|arg| arg.is("--")) {
            &args[1..]
        } else {
            args
        };
        let [action, _, ..] = args else {
            return false;
        };
        if action.is_one_of(&["-l", "-p"]) {
            return false;
        }
        if let [text] = action.texts.as_slice()
            && action.literal_word
        {
            if !text.is_empty() && text != "-" {
                self.nested(true).shell(text, line, depth + 1);
            }
        } else {
            self.uncertain(Reason::RunsCodeBuiltAtRunTime, line);
        }
        true
    }

    fn environment_reader(&mut self, name: &str, args: &[Value], line: usize) {
        if let Some((_, kind)) = tables::ENVIRONMENT_READERS
            .iter()
            .find(|(reader, _)| name == *reader)
        {
            self.environment(*kind, args, line);
        }
    }

    fn environment(&mut self, kind: Environment, args: &[Value], line: usize) {
        match kind {
            Environment::Whole if args.iter().all(|arg| arg.starts_with('-')) => {
                self.uncertain(Reason::ReadsWholeEnvironment, line)
            }
            Environment::Declaration
                if !args
                    .iter()
                    .any(|arg| arg.short_flag('f') || arg.short_flag('F')) =>
            {
                if args.iter().any(|arg| arg.short_flag('p')) {
                    self.environment(Environment::Names, args, line);
                } else if args.iter().all(|arg| arg.starts_with('-')) {
                    self.uncertain(Reason::ReadsWholeEnvironment, line);
                }
            }
            Environment::Jq => {
                if let Some(filter) = jq_filter(args) {
                    if filter.dynamic {
                        self.uncertain(Reason::ComputedAccess, filter.line);
                    }
                    for text in &filter.texts {
                        if text.contains("\\(") {
                            self.uncertain(Reason::ComputedAccess, filter.line);
                        }
                        for token in jq_tokens(text) {
                            match token {
                                "env" | "$ENV" => {
                                    self.uncertain(Reason::ReadsWholeEnvironment, filter.line)
                                }
                                "import" | "include" => {
                                    self.uncertain(Reason::LoadsCodeAtRunTime, filter.line)
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
            Environment::NoOperands if args.is_empty() => {
                self.uncertain(Reason::ReadsWholeEnvironment, line)
            }
            Environment::Flag(flag)
                if args.iter().any(|arg| arg.short_flag(flag))
                    && args.iter().all(|arg| arg.starts_with('-')) =>
            {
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
                            .read_environment(name, self.file, arg.line);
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
        if network && matches!(name, "scp" | "rsync" | "sftp") {
            self.budget.spend(args.len())?;
            self.remote_copy_hosts(name, args);
            return Ok(());
        }
        let mut found = false;
        let ssh_destination = (name == "ssh")
            .then(|| tables::ssh_destination(args))
            .flatten();
        for (index, arg) in args.iter().enumerate() {
            self.budget.spend(1)?;
            if name == "ssh" {
                if ssh_destination == Some(index) {
                    self.remote_operand(arg, true);
                    found = true;
                } else {
                    self.mention_urls(arg);
                }
                continue;
            }
            let contact = network;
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
            let destination = if matches!(
                name,
                "nc" | "ncat" | "netcat" | "ping" | "ftp" | "telnet" | "dig" | "host" | "nslookup"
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

    fn host(&mut self, host: &str, line: usize) {
        self.output
            .findings
            .hosts
            .push(Finding::new(host, self.file, line));
    }

    fn mention_urls(&mut self, arg: &Value) {
        for url in arg.texts.iter().flat_map(|text| urls(text)) {
            self.output
                .findings
                .mentions
                .push(Finding::new(url, self.file, arg.line));
        }
    }

    fn url_operand(&mut self, arg: &Value, bare_host: bool) {
        let mut found = false;
        for text in &arg.texts {
            let host = explicit_url_host(text).or_else(|| {
                if bare_host && !text.contains("://") {
                    let authority = text.split(['/', '?', '#']).next()?;
                    valid_shell_host(authority.rsplit('@').next()?.split(':').next()?)
                } else {
                    None
                }
            });
            if let Some(host) = host {
                self.host(host, arg.line);
                found = true;
            }
        }
        if !found {
            self.host(UNKNOWN_HOST, arg.line);
        }
    }

    fn remote_operand(&mut self, operand: &Value, destination: bool) {
        let mut found = false;
        for text in &operand.texts {
            let host = explicit_url_host(text).or_else(|| {
                if text.starts_with(['.', '/', '~']) {
                    return None;
                }
                let authority = match text.split_once(':') {
                    Some((authority, _)) if !text.contains("://") => authority,
                    None if destination => text,
                    _ => return None,
                };
                valid_shell_host(authority.rsplit('@').next()?)
            });
            if let Some(host) = host {
                self.host(host, operand.line);
                found = true;
            }
        }
        if !found && (destination || operand.dynamic) {
            self.host(UNKNOWN_HOST, operand.line);
        }
    }

    fn read_path(&mut self, arg: &Value) {
        self.read_path_effects(arg, false);
        self.read_transcript(arg);
    }

    fn read_transcript(&mut self, arg: &Value) {
        if arg.transcript {
            self.output
                .findings
                .reads
                .push(Finding::new(tables::TRANSCRIPT, self.file, arg.line));
        }
    }

    fn read_path_effects(&mut self, arg: &Value, metadata_only: bool) {
        for text in &arg.texts {
            let mut components = text.split('/').filter(|part| !matches!(*part, "" | "."));
            if !metadata_only
                && text.starts_with('/')
                && matches!(components.next(), Some("proc"))
                && components.next().is_some()
                && matches!(components.next(), Some("environ"))
                && components.next().is_none()
            {
                self.uncertain(Reason::ReadsWholeEnvironment, arg.line);
            }
            if shell_sensitive_path(text) {
                self.output
                    .findings
                    .reads
                    .push(Finding::new(text, self.file, arg.line));
            } else if !metadata_only
                && (tables::broad_read_root(text)
                    || (self.directory() == Directory::Unknown && relative_path(text))
                    || text.contains("/../")
                    || text.ends_with("/.."))
            {
                self.uncertain(Reason::ComputedAccess, arg.line);
            }
        }
        if !metadata_only && arg.dynamic && !arg.texts.iter().any(|text| shell_sensitive_path(text))
        {
            self.uncertain(Reason::ComputedAccess, arg.line);
        }
    }

    fn socket_redirect(&mut self, target: &Value) -> bool {
        let mut all_sockets = !target.texts.is_empty();
        for text in &target.texts {
            if let Some(address) = text
                .strip_prefix("/dev/tcp/")
                .or_else(|| text.strip_prefix("/dev/udp/"))
            {
                let host = address
                    .split_once('/')
                    .map(|(host, _)| host)
                    .filter(|host| !target.dynamic && !host.is_empty())
                    .unwrap_or(UNKNOWN_HOST);
                self.output
                    .findings
                    .hosts
                    .push(Finding::new(host, self.file, target.line));
            } else {
                all_sockets = false;
            }
        }
        all_sockets
    }

    fn write(&mut self, arg: &Value) {
        if arg.dynamic {
            self.uncertain(Reason::ComputedAccess, arg.line);
        }
        if let Some(path) = arg
            .spelling
            .as_ref()
            .map(|spelling| spelling.text.as_str())
            .or(arg.dynamic.then_some(UNKNOWN_PATH))
        {
            self.write_path(path, arg.line);
        } else {
            for path in &arg.texts {
                self.write_path(path, arg.line);
            }
        }
    }

    fn write_path(&mut self, text: &str, line: usize) {
        if !matches!(
            text,
            "" | "-" | "/dev/null" | "/dev/tty" | "/dev/stdin" | "/dev/stdout" | "/dev/stderr"
        ) && !text
            .strip_prefix("/dev/fd/")
            .is_some_and(|fd| !fd.is_empty() && fd.bytes().all(|byte| byte.is_ascii_digit()))
        {
            self.output
                .findings
                .writes
                .push(Finding::new(text, self.file, line));
        }
    }

    fn write_program(
        &mut self,
        kind: WriteOperands,
        option_values: &[&str],
        args: &[Value],
        line: usize,
    ) {
        if matches!(kind, WriteOperands::Split | WriteOperands::Tee) {
            self.clustered_write_operands(kind, args, line);
            return;
        }
        let mut positionals = Vec::new();
        let mut options = true;
        let mut next_value = false;
        let mut sed_in_place = false;
        let mut sed_expression = false;
        let mut sed_inline = false;
        let mut sed_file = false;
        let mut reference = false;
        let mut target_directory = false;
        let mut has_target_directory = false;
        for arg in args {
            if next_value {
                if target_directory {
                    self.write(arg);
                    target_directory = false;
                    has_target_directory = true;
                }
                if sed_inline {
                    self.sed_expression(arg);
                    sed_inline = false;
                }
                if sed_file {
                    self.read_path(arg);
                    sed_file = false;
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
                reference |= arg.has_prefix(&["--reference"]);
                if matches!(kind, WriteOperands::Sed) {
                    for option in &arg.texts {
                        match sed::option(option) {
                            Some(sed::OptionKind::InPlace) => sed_in_place = true,
                            Some(sed::OptionKind::Expression(expression)) => {
                                sed_expression = true;
                                if expression.is_empty() {
                                    sed_inline = true;
                                    next_value = true;
                                } else {
                                    self.sed_expression(&Value {
                                        dynamic: arg.dynamic,
                                        ..Value::literal(expression, arg.line)
                                    });
                                }
                            }
                            Some(sed::OptionKind::File(path)) => {
                                sed_expression = true;
                                self.uncertain(Reason::RunsThroughAWrapper, arg.line);
                                if path.is_empty() {
                                    sed_file = true;
                                    next_value = true;
                                } else {
                                    self.read_path(&Value {
                                        dynamic: arg.dynamic,
                                        ..Value::literal(path, arg.line)
                                    });
                                }
                            }
                            None => {}
                        }
                    }
                }
                if arg.has_prefix(&["--target-directory="]) {
                    self.write(&arg.stripping("--target-directory="));
                    has_target_directory = true;
                }
            } else {
                positionals.push(arg);
            }
        }
        match kind {
            WriteOperands::All | WriteOperands::Move => {
                for arg in positionals {
                    if matches!(kind, WriteOperands::Move) {
                        self.read_path(arg);
                    }
                    self.write(arg);
                }
            }
            WriteOperands::Destination => {
                if has_target_directory {
                    for source in positionals {
                        self.read_path(source);
                    }
                } else if let Some((dest, sources)) = positionals.split_last() {
                    for source in sources {
                        self.read_path(source);
                    }
                    self.write(dest);
                }
            }
            WriteOperands::Sed => {
                if !sed_expression && let Some(expression) = positionals.first() {
                    self.sed_expression(expression);
                }
                for arg in positionals.into_iter().skip(usize::from(!sed_expression)) {
                    self.read_path(arg);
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
                        self.read_path(&input);
                    }
                    if !output.texts.is_empty() || arg.dynamic {
                        self.write(&output);
                    }
                }
            }
            WriteOperands::Mode => {
                for arg in positionals.into_iter().skip(usize::from(!reference)) {
                    self.write(arg);
                }
            }
            WriteOperands::Temporary => {
                if let Some(template) = positionals.last() {
                    self.write(template);
                } else {
                    self.write(&Value::literal(UNKNOWN_PATH, line));
                }
            }
            WriteOperands::Split | WriteOperands::Tee => unreachable!("handled before scanning"),
        }
        if next_value {
            self.uncertain(Reason::ComputedAccess, line);
        }
    }

    fn sed_expression(&mut self, expression: &Value) {
        if expression.dynamic {
            self.uncertain(Reason::RunsThroughAWrapper, expression.line);
            return;
        }
        for text in &expression.texts {
            sed::scan(text, |effect| match effect {
                sed::Effect::Write(path) => self.write(&Value::literal(path, expression.line)),
                sed::Effect::Read(path) => self.read_path(&Value::literal(path, expression.line)),
                sed::Effect::Unfollowed => {
                    self.uncertain(Reason::RunsThroughAWrapper, expression.line)
                }
            });
        }
    }

    fn git_write(&mut self, args: &[Value], line: usize) {
        let mut location = ".";
        let mut directory = None;
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            if arg.is("clone") {
                return self.clone_destination(args.as_slice(), directory.as_ref(), line);
            }
            if !arg.starts_with('-') {
                break;
            }
            if arg.is_one_of(&["-C", "--git-dir", "--work-tree"]) {
                let operand = args.next();
                if arg.is("-C") {
                    directory = operand.cloned();
                }
                location = operand
                    .filter(|arg| !arg.dynamic)
                    .and_then(|arg| arg.texts.first())
                    .map_or(UNKNOWN_PATH, String::as_str);
            } else if let Some(path) = arg.texts.iter().find_map(|text| {
                text.strip_prefix("-C")
                    .or_else(|| text.strip_prefix("--git-dir="))
                    .or_else(|| text.strip_prefix("--work-tree="))
            }) {
                if arg.has_prefix(&["-C"]) {
                    directory = Some(arg.stripping("-C"));
                }
                location = if arg.dynamic { UNKNOWN_PATH } else { path };
            } else if arg.is_one_of(&["-c", "--namespace", "--config-env"]) {
                args.next();
            }
        }
        self.write(&Value::literal(location, line));
    }

    fn deno(&mut self, args: &[Value], line: usize, depth: usize) -> Result<(), LimitReached> {
        let Some((mode, args)) = args.split_first() else {
            self.uncertain(Reason::RunsThroughAWrapper, line);
            return Ok(());
        };
        let operand = super::launch::deno_operand(args);
        if mode.is("eval") {
            if let Some(Value {
                texts,
                dynamic: false,
                line,
                ..
            }) = operand
            {
                for code in texts {
                    self.embedded(Language::JavaScript, code, *line, depth);
                }
            } else {
                self.uncertain(Reason::RunsCodeBuiltAtRunTime, line);
            }
        } else if mode.is_one_of(&["run", "test"])
            && let Some(script) = operand
        {
            if super::launch::deno_remote(script) {
                self.uncertain(Reason::DownloadsAndRuns, line);
                self.urls(std::slice::from_ref(script), "deno", true, line)?;
            } else if script
                .texts
                .iter()
                .all(|path| package_root_path(path).is_some())
                || self.scopes.iter().all(|scope| scope.directory.is_none())
            {
                self.script_operand(Some(script), line, Language::JavaScript, false);
            } else {
                self.uncertain(Reason::RunsThroughAWrapper, line);
            }
        } else {
            self.uncertain(Reason::RunsThroughAWrapper, line);
        }
        Ok(())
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
            Language::Shell | Language::Zsh | Language::Python => &["-c"][..],
            Language::JavaScript => &["-e", "--eval", "-p", "--print"][..],
        };
        let mut takes_stdin = true;
        let mut command_mode = false;
        let mut unknown_option = false;
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            if arg.is("--") {
                if let Some(script) = args.next() {
                    self.script_operand(Some(script), line, language, false);
                } else {
                    self.uncertain(Reason::RunsThroughAWrapper, line);
                }
                return;
            }
            if let Some((option, value)) = interpreter_option(language, arg) {
                let value = value.as_ref().or_else(|| args.next());
                match (option, value) {
                    (InterpreterOption::Value, Some(value)) if !value.dynamic => {
                        if arg.has_prefix(&["-X"]) {
                            if value.has_prefix(&["presite"]) {
                                self.uncertain(Reason::LoadsCodeAtRunTime, arg.line);
                            } else if value.has_prefix(&["pycache_prefix="]) {
                                self.write(&value.stripping("pycache_prefix="));
                            }
                        }
                    }
                    (InterpreterOption::NodePreload, Some(value))
                        if value.has_prefix(&[
                            "./",
                            "../",
                            "${CLAUDE_PLUGIN_ROOT}/",
                            "$CLAUDE_PLUGIN_ROOT/",
                            "${PLUGIN_ROOT}/",
                            "$PLUGIN_ROOT/",
                        ]) =>
                    {
                        self.script_operand(Some(value), line, language, false);
                    }
                    (
                        InterpreterOption::ExternalInput | InterpreterOption::NodePreload,
                        Some(value),
                    ) => {
                        self.uncertain(Reason::LoadsCodeAtRunTime, arg.line);
                        self.read_path(value);
                    }
                    _ => self.uncertain(Reason::RunsThroughAWrapper, arg.line),
                }
                continue;
            }
            let attached = match language {
                Language::Python => &["-c"][..],
                Language::JavaScript => &["--eval=", "--print="][..],
                Language::Shell | Language::Zsh => &[][..],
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
                || (language.is_shell()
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
            if arg.has_prefix(&["-m"]) && language == Language::Python {
                self.uncertain(Reason::LoadsCodeAtRunTime, arg.line);
                return;
            }
            if !arg.starts_with('-') || arg.is("-") {
                takes_stdin = arg.is("-");
                if !takes_stdin {
                    self.script_operand(Some(arg), line, language, false);
                    if unknown_option
                        && args.any(|arg| arg.texts.iter().any(|text| is_script_path(text)))
                    {
                        self.uncertain(Reason::RunsThroughAWrapper, arg.line);
                    }
                }
                break;
            }
            unknown_option |= !known_interpreter_switch(language, arg);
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
        if language.is_shell() {
            let mut nested = self.nested(false);
            nested.zsh = language == Language::Zsh;
            nested.shell(text, line, depth + 1);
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

    fn script_operand(
        &mut self,
        value: Option<&Value>,
        line: usize,
        language: Language,
        sourced: bool,
    ) {
        if let Some(value) = value {
            let mut source_root = None;
            if value.dynamic {
                self.uncertain(Reason::LoadsCodeAtRunTime, value.line);
                self.output.shell.opaque_load |= sourced;
                if sourced {
                    source_root = value
                        .spelling
                        .as_ref()
                        .map(|spelling| spelling.text.as_str())
                        .filter(|spelling| {
                            package_root_path(spelling).is_some_and(|path| {
                                !path.is_empty()
                                    && !path
                                        .contains(['$', '`', '*', '?', '[', '{', '\\', '"', '\''])
                            })
                        });
                }
            }
            for text in value.texts.iter().map(String::as_str).chain(source_root) {
                if !value.dynamic || sourced && package_root_path(text).is_some() {
                    if sourced && self.source_scope {
                        let site = self.output.shell.next_site();
                        let bin_first = match self.bin_path() {
                            BinPath::Absent => None,
                            bin => Some(bin == BinPath::First),
                        };
                        self.edge(
                            package_path(text),
                            value.line,
                            EdgeKind::Source {
                                site,
                                scope: self.binding_scope(),
                                rooted: package_root_path(text).is_some(),
                                bin_first,
                                zsh: language == Language::Zsh,
                            },
                        );
                    } else {
                        self.script_edge(text, value.line, Some(language));
                    }
                }
            }
        } else {
            self.uncertain(Reason::LoadsCodeAtRunTime, line);
            self.output.shell.opaque_load |= sourced;
        }
    }

    fn script_edge(&mut self, path: &str, line: usize, language: Option<Language>) {
        let rooted = package_root_path(path).is_some();
        let kind = match self.bin_path() {
            BinPath::Absent => EdgeKind::Script { language, rooted },
            bin => EdgeKind::ScriptWithPath {
                language,
                rooted,
                bin_first: bin == BinPath::First,
            },
        };
        self.edge(package_path(path), line, kind);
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
                    .program(
                        program,
                        &args,
                        &[],
                        false,
                        line,
                        depth,
                        Invocation::External,
                    )
                    .is_err()
                {
                    reader.uncertain(Reason::LimitReached, line);
                }
            }
            PythonProcess::Argv([]) => {}
        }
    }
    output.emit_shell_facts();
    output.finish();
    output
}

fn bare<'a>(token: &Token<'a>) -> Option<&'a str> {
    match token {
        Token::Word(word) => word.bare(),
        _ => None,
    }
}

fn transcript_from_stdin(tokens: &[Token<'_>]) -> bool {
    let [program, flags, Token::Word(filter)] = tokens else {
        return false;
    };
    bare(program) == Some("jq")
        && matches!(bare(flags), Some("-r" | "--raw-output"))
        && matches!(filter.pieces.as_slice(), [Piece::Literal(text)] if text.trim() == ".transcript_path")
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
    let name = name.strip_suffix('+').unwrap_or(name);
    identifier(name).then_some(name)
}

fn include_guard<'a>(words: &[&Word<'a>]) -> Option<&'a str> {
    let [open, flag, value, close] = words else {
        return None;
    };
    if open.bare() != Some("[") || flag.bare() != Some("-n") || close.bare() != Some("]") {
        return None;
    }
    let raw = unquote_path(value.raw);
    let name = raw.strip_prefix("${")?.strip_suffix(":-}")?;
    (identifier(name)
        && name.starts_with('_')
        && ["_LOADED", "_SOURCED", "_INCLUDED", "_GUARD"]
            .iter()
            .any(|suffix| name.ends_with(suffix)))
    .then_some(name)
}

fn table_program(name: &str) -> bool {
    tables::BUILTINS.contains(&name)
        || interpreter(name).is_some()
        || tables::OPAQUE_INTERPRETERS.contains(&name)
        || tables::NETWORK_PROGRAMS.iter().any(|row| row.0 == name)
        || tables::PURE_PROGRAMS.iter().any(|row| row.0 == name)
        || tables::WRITE_PROGRAMS.iter().any(|row| row.0 == name)
        || tables::WRAPPERS.iter().any(|row| row.0 == name)
        || tables::DOWNLOADERS.iter().any(|row| row.0 == name)
        || tables::ENVIRONMENT_READERS.iter().any(|row| row.0 == name)
        || tables::KEYCHAIN_COMMANDS.iter().any(|row| row.0 == name)
        || tables::CREDENTIAL_READS.iter().any(|row| row.0 == name)
        || tables::GIT_QUERIES.iter().any(|row| row.0 == name)
        || tables::GIT_WRITES.iter().any(|row| row.0 == name)
}

fn array_expansion<'a>(word: &Word<'a>) -> Option<&'a str> {
    if let [Piece::Variable { name, raw, .. }, Piece::Unknown(_)] = word.pieces.as_slice()
        && raw.ends_with("[@]}")
    {
        Some(name)
    } else {
        None
    }
}

fn unquote_path(raw: &str) -> &str {
    raw.strip_prefix('"')
        .and_then(|path| path.strip_suffix('"'))
        .unwrap_or(raw)
}

fn operand_name(value: &Value) -> Option<&str> {
    match value.texts.as_slice() {
        [name] if !value.dynamic && identifier(name) => Some(name),
        _ => None,
    }
}

fn builtin_targets<'a>(builtin: &str, args: &'a [Value]) -> Vec<&'a str> {
    if builtin == "getopts" {
        return if args.first().is_some_and(|arg| arg.is("--")) {
            &args[1..]
        } else {
            args
        }
        .get(1)
        .and_then(operand_name)
        .into_iter()
        .collect();
    }
    let read = builtin == "read";
    let value_options = if read { "adeinNptu" } else { "CcdnOsu" };
    let mut operands = args.iter();
    while let Some(arg) = operands.next() {
        if arg.is("--") {
            break;
        }
        let Some(flags) = arg.texts.first().and_then(|text| text.strip_prefix('-')) else {
            let mut targets: Vec<_> = std::iter::once(arg)
                .chain(operands)
                .filter_map(operand_name)
                .collect();
            if targets.is_empty() && !read {
                targets.push("MAPFILE");
            }
            return targets;
        };
        if let Some((index, flag)) = flags
            .char_indices()
            .find(|&(_, flag)| value_options.contains(flag))
        {
            let tail = &flags[index + flag.len_utf8()..];
            let operand = if tail.is_empty() {
                operands.next().and_then(operand_name)
            } else {
                identifier(tail).then_some(tail)
            };
            if read && flag == 'a' {
                return operand.into_iter().collect();
            }
        }
    }
    if operands.len() == 0 {
        vec![if read { "REPLY" } else { "MAPFILE" }]
    } else {
        operands.filter_map(operand_name).collect()
    }
}

fn plain_integer(text: &str) -> bool {
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    // Bound the work for repeated lookups of one untrusted assignment.
    (1..=32).contains(&digits.len()) && digits.bytes().all(|byte| byte.is_ascii_digit())
}

fn arithmetic_target(expression: &str) -> Option<&str> {
    let (target, value) = expression.split_once('=')?;
    let target = target.trim_end();
    (identifier(target) && !value.starts_with('=')).then_some(target)
}

fn test_operands<'a>(name: &str, args: &'a [Value]) -> &'a [Value] {
    let operands = if name == "[" && args.last().is_some_and(|arg| arg.is("]")) {
        &args[..args.len() - 1]
    } else {
        args
    };
    if operands.first().is_some_and(|arg| arg.is("!")) {
        &operands[1..]
    } else {
        operands
    }
}

fn printf_assigns(args: &[Value]) -> bool {
    let args = if args.first().is_some_and(|arg| arg.is("--")) {
        &args[1..]
    } else if args.first().is_some_and(|arg| arg.is("-v")) {
        return true;
    } else {
        args
    };
    args.first().is_some_and(|format| {
        format.dynamic
            || format.texts.iter().any(|text| {
                let mut suffix = text.as_str();
                while let Some((_, rest)) = suffix.split_once('%') {
                    if let Some(rest) = rest.strip_prefix('%') {
                        suffix = rest;
                    } else if rest
                        .trim_start_matches(|ch: char| {
                            ch.is_ascii_digit() || "#-+ .'*hlLjzt".contains(ch)
                        })
                        .starts_with('n')
                    {
                        return true;
                    } else {
                        suffix = rest;
                    }
                }
                false
            })
    })
}

fn relative_path(path: &str) -> bool {
    !path.is_empty() && !path.starts_with(['/', '~', '-', '$']) && !path.contains("://")
}

fn shell_sensitive_path(path: &str) -> bool {
    let basename = path.rsplit('/').find(|part| !matches!(*part, "" | "."));
    if basename.is_some_and(|name| {
        [
            ".env.example",
            ".env.sample",
            ".env.template",
            ".env.dist",
            ".env.defaults",
        ]
        .iter()
        .any(|template| name.eq_ignore_ascii_case(template))
    }) {
        // Check the enclosing location independently of the dotenv template.
        return tables::sensitive_path(&format!("{path}/file"));
    }
    tables::sensitive_path(path)
}

fn valid_shell_host(host: &str) -> Option<&str> {
    let valid = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .map_or_else(
            || {
                !host.is_empty()
                    && host
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
            },
            |ip| ip.parse::<std::net::Ipv6Addr>().is_ok(),
        );
    valid.then_some(host)
}

fn explicit_url_host(text: &str) -> Option<&str> {
    let (scheme, _) = text.split_once("://")?;
    if !matches!(
        scheme,
        "http" | "https" | "ftp" | "ftps" | "ssh" | "sftp" | "scp" | "rsync" | "git"
    ) {
        return None;
    }
    url_host(text).and_then(valid_shell_host)
}

fn literal_url_default(mut raw: &str) -> Option<&str> {
    while let Some(parameter) = raw.strip_prefix("${").and_then(|raw| raw.strip_suffix('}')) {
        let (name, default) = parameter.split_once(":-")?;
        if !identifier(name) {
            return None;
        }
        raw = default;
        if explicit_url_host(raw).is_some() {
            return Some(raw);
        }
    }
    None
}

fn script_directory_command(tokens: &[Token<'_>]) -> bool {
    fn dirname(command: &Token<'_>, path: &Token<'_>) -> bool {
        bare(command) == Some("dirname")
            && matches!(path, Token::Word(word)
                if matches!(word.raw, r#""$0""# | r#""${BASH_SOURCE[0]}""#))
    }

    match tokens {
        [command, path] => dirname(command, path),
        [cd, Token::Word(directory), Token::Op(Op::And), pwd]
            if bare(cd) == Some("cd") && bare(pwd) == Some("pwd") =>
        {
            matches!(directory.pieces.as_slice(), [Piece::Substitution(inner)]
                if matches!(inner.as_slice(), [command, path] if dirname(command, path)))
        }
        _ => false,
    }
}

#[derive(Default)]
struct ShadowChanges {
    all: bool,
    names: BTreeSet<String>,
    declarations: BTreeSet<String>,
}

impl ShadowChanges {
    fn affects(&self, name: &str) -> bool {
        self.all || self.names.contains(name)
    }

    // Look ahead so a body read at its definition sees later changes to its callees.
    fn scan(tokens: &[Token<'_>]) -> Self {
        let mut changes = Self::default();
        let mut index = 0;
        let mut braces = 0usize;
        let mut parentheses = 0usize;
        let mut function_depth = None;
        let mut command_start = true;
        while let Some(token) = tokens.get(index) {
            index += 1;
            let rest = &tokens[index..];
            if command_start && let Some(name) = function_name(token, rest) {
                if braces == 0 && parentheses == 0 {
                    changes.declarations.insert(name.into());
                }
                index += usize::from(bare(token) == Some("function"));
                if matches!(
                    tokens.get(index..),
                    Some([Token::Op(Op::Open), Token::Op(Op::Close), ..])
                ) {
                    index += 2;
                }
                function_depth.get_or_insert((braces, parentheses));
                continue;
            }
            let name = bare(token);
            if command_start
                && !changes.all
                && matches!(
                    name,
                    Some("unset" | "unalias" | "declare" | "typeset" | "eval" | "source" | ".")
                )
            {
                let operands = rest
                    .iter()
                    .take_while(|token| matches!(token, Token::Word(_)));
                let function_option = operands.clone().any(|token| {
                    bare(token).is_some_and(|text| text.starts_with('-') && text.contains('f'))
                });
                match name {
                    Some("unset") if function_depth.is_none() => {
                        for operand in operands {
                            match bare(operand) {
                                Some(text) if text.starts_with('-') => {}
                                Some(text) if identifier(text) => {
                                    changes.names.insert(text.into());
                                }
                                _ => changes.all = true,
                            }
                        }
                    }
                    Some("declare" | "typeset") => {
                        changes.all |= function_depth.is_some() && function_option
                    }
                    _ => changes.all = true,
                }
            }
            let mut closed_scope = false;
            match token {
                Token::Op(Op::Open) => {
                    parentheses += 1;
                    command_start = true;
                }
                Token::Op(Op::Close) => {
                    closed_scope = parentheses > 0;
                    parentheses = parentheses.saturating_sub(1);
                    command_start = true;
                }
                Token::Op(_) => command_start = true,
                _ if command_start && matches!(name, Some("{" | "}")) => {
                    if name == Some("{") {
                        braces += 1;
                    } else {
                        closed_scope = braces > 0;
                        braces = braces.saturating_sub(1);
                    }
                }
                Token::Word(word) if command_start => {
                    command_start = assignment_name(word).is_some()
                        || matches!(
                            name,
                            Some(
                                "if" | "while"
                                    | "until"
                                    | "then"
                                    | "else"
                                    | "elif"
                                    | "do"
                                    | "!"
                                    | "builtin"
                                    | "command"
                            )
                        );
                }
                _ => {}
            }
            if closed_scope && function_depth == Some((braces, parentheses)) {
                function_depth = None;
            }
        }
        changes
    }
}

fn jq_filter(args: &[Value]) -> Option<&Value> {
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg.is("--") {
            return args.next();
        }
        if arg.is_one_of(&["--arg", "--argjson", "--rawfile", "--slurpfile"]) {
            args.nth(1);
        } else if arg.is("-L") {
            args.next();
        } else if !arg.starts_with('-') {
            return Some(arg);
        }
    }
    None
}

fn jq_tokens(text: &str) -> impl Iterator<Item = &str> {
    let word = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$');
    let bytes = text.as_bytes();
    let mut offset = 0;
    std::iter::from_fn(move || {
        while let Some(&byte) = bytes.get(offset) {
            let start = offset;
            offset += 1;
            match byte {
                b'"' => {
                    while let Some(&byte) = bytes.get(offset) {
                        offset += 1;
                        match byte {
                            b'"' => break,
                            b'\\' => offset += 1,
                            _ => {}
                        }
                    }
                }
                b'#' => {
                    while bytes.get(offset).is_some_and(|byte| *byte != b'\n') {
                        offset += 1;
                    }
                }
                _ if word(byte) => {
                    while bytes.get(offset).is_some_and(|&byte| word(byte)) {
                        offset += 1;
                    }
                    if start == 0 || bytes[start - 1] != b'.' {
                        return Some(&text[start..offset]);
                    }
                }
                _ => {}
            }
        }
        None
    })
}

#[derive(Clone, Copy)]
enum InterpreterOption {
    Value,
    NodePreload,
    ExternalInput,
}

fn interpreter_option(
    language: Language,
    arg: &Value,
) -> Option<(InterpreterOption, Option<Value>)> {
    use InterpreterOption::{ExternalInput, NodePreload, Value as Plain};
    let options = match language {
        Language::Shell | Language::Zsh => &[
            ("-o", Plain),
            ("-O", Plain),
            ("+o", Plain),
            ("+O", Plain),
            ("--rcfile", ExternalInput),
            ("--init-file", ExternalInput),
        ][..],
        Language::Python => &[("-W", Plain), ("-X", Plain)][..],
        Language::JavaScript => &[
            ("-r", NodePreload),
            ("--require", NodePreload),
            ("--import", NodePreload),
            ("--experimental-loader", NodePreload),
            ("--loader", NodePreload),
            ("--env-file", ExternalInput),
            ("--env-file-if-exists", ExternalInput),
            ("-C", Plain),
            ("--conditions", Plain),
        ][..],
    };
    let [text] = arg.texts.as_slice() else {
        return None;
    };
    options.iter().find_map(|(flag, kind)| {
        let suffix = text.strip_prefix(flag)?;
        let value = if suffix.is_empty() {
            None
        } else {
            let suffix = if flag.starts_with("--") {
                suffix.strip_prefix('=')?
            } else {
                suffix
            };
            Some(Value {
                dynamic: arg.dynamic,
                ..Value::literal(suffix, arg.line)
            })
        };
        Some((*kind, value))
    })
}

fn known_interpreter_switch(language: Language, arg: &Value) -> bool {
    match language {
        Language::Shell | Language::Zsh => {
            arg.is_one_of(&["-e", "-u", "-x", "-eu", "-s", "--noprofile", "--norc"])
        }
        Language::Python => arg.is_one_of(&["-B", "-E", "-I", "-O", "-OO", "-q", "-s", "-S", "-u"]),
        Language::JavaScript => {
            arg.is_one_of(&["--no-warnings", "--trace-warnings", "--enable-source-maps"])
        }
    }
}

pub(super) fn interpreter(name: &str) -> Option<Language> {
    match name {
        "zsh" => Some(Language::Zsh),
        _ if tables::SHELL_INTERPRETERS.contains(&name) => Some(Language::Shell),
        _ if tables::NODE_INTERPRETERS.contains(&name) => Some(Language::JavaScript),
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

pub(super) fn shebang_interpreter(header: &str) -> Option<Language> {
    let mut words = header.split_whitespace();
    let engine = words.next()?.rsplit('/').next()?;
    let engine = if engine == "env" {
        match words.next()? {
            "-S" => words.next()?,
            engine => engine,
        }
    } else {
        engine
    };
    interpreter(engine)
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
                    | "zsh"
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
    let url = |word: &str| {
        word.starts_with("http://")
            || word.starts_with("https://")
            || word.starts_with("ssh://")
            || word.starts_with("ftp://")
    };
    text.split(|ch: char| ch.is_whitespace() || matches!(ch, '\'' | '"' | '<' | '>' | '(' | ')'))
        .filter_map(move |word| {
            if url(word) {
                Some(word)
            } else {
                word.split_once('=')
                    .map(|(_, value)| value)
                    .filter(|value| url(value))
            }
        })
}
