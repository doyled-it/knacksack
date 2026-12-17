use std::collections::{BTreeMap, BTreeSet};

use super::{
    Budget, CodeFindings, Edge, Finding, Language, MAX_INPUT_BYTES, ReadOutput, Reason, js,
    launch::{
        BinPath, Launch, fixed_system_env, launch_env, launches, package_root_path,
        preload_variable, url_host,
    },
    python, shell,
    shell::{EdgeKind, SearchPath},
};
use crate::{
    checksum::{Entry, EntryKind, fold_package_path},
    executable::{ExecPart, ExecutableParts},
};

const OUTSIDE_PACKAGE: &str = "runs a file that is not in the package";
const INPUT_LIMIT: &str = "input exceeds 32 MiB per part";
const JS_EXTENSIONS: &[&str] = &[".js", ".mjs", ".cjs", ".ts", ".mts", ".cts"];

pub(super) fn read_part(
    entries: &[Entry],
    parts: &ExecutableParts,
    part: &ExecPart,
) -> CodeFindings {
    let mut files = BTreeMap::new();
    let mut package_bin = BTreeSet::new();
    for entry in entries {
        files
            .entry(fold_package_path(&entry.path))
            .and_modify(|entry| *entry = None)
            .or_insert(Some(entry));
        if entry.kind != EntryKind::File
            && let Some(program) = entry.path.strip_prefix("bin/")
            && !program.contains('/')
        {
            package_bin.insert(program.to_owned());
        }
    }
    let mut reader = Reader {
        files,
        package_bin,
        reach: parts
            .reach(part)
            .iter()
            .map(|path| fold_package_path(path))
            .collect(),
        pending: BTreeMap::new(),
        seen: BTreeMap::new(),
        findings: CodeFindings::default(),
        budget: Budget::default(),
    };
    if part.definitions.is_empty() {
        reader
            .findings
            .skip(&part.definition_path, "no launch found");
    }
    for (file, launch, definition) in launches(part) {
        let mut bin = BinPath::Absent;
        for (name, value) in launch_env(definition) {
            let name = name.to_ascii_uppercase();
            if preload_variable(&name) && !value.is_some_and(|value| fixed_system_env(&name, value))
            {
                reader
                    .findings
                    .uncertain(Reason::LoadsCodeAtRunTime, file, 1);
            }
            if name == "PATH" {
                bin = value.map_or(BinPath::Absent, BinPath::from_value);
            }
        }
        reader.launch(file, launch, bin);
    }
    while let Some(((_, edge), entry)) = reader.pending.pop_first() {
        reader.read(entry, &edge);
    }
    reader.findings.finish();
    reader.findings
}

struct Reader<'a> {
    files: BTreeMap<String, Option<&'a Entry>>,
    package_bin: BTreeSet<String>,
    reach: BTreeSet<String>,
    pending: BTreeMap<(&'a str, Edge), &'a Entry>,
    seen: BTreeMap<(&'a str, EdgeKind), Result<(), ReadFailure>>,
    findings: CodeFindings,
    budget: Budget,
}

impl<'a> Reader<'a> {
    fn launch(&mut self, file: &str, launch: Launch<'_>, bin: BinPath) {
        let search_path = SearchPath {
            bin,
            package_bin: Some(&self.package_bin),
        };
        let direct_program = match &launch {
            Launch::Argv { program, .. } => Some(*program),
            Launch::Shell { command, .. } => Some(command.trim()),
            _ => None,
        };
        let mut output = match launch {
            Launch::Argv { program, args } => {
                shell::read_argv(program, &args, file, &mut self.budget, search_path)
            }
            Launch::Shell { command, shell } if shell.is_none_or(shell_name) => {
                shell::read_shell_with_path(command, file, 1, &mut self.budget, search_path)
            }
            Launch::Shell { .. } => return self.findings.skip(file, "language not read"),
            Launch::Remote(url) => {
                self.findings.hosts.push(Finding::new(
                    url_host(url).unwrap_or("(host given at run time)"),
                    file,
                    1,
                ));
                return;
            }
            Launch::Module(path) => {
                if self.budget.add_input(path.len()).is_err() {
                    self.findings.uncertain(Reason::LimitReached, file, 1);
                    return;
                }
                self.follow(
                    Edge {
                        path: path.into(),
                        file: file.into(),
                        line: 1,
                        kind: EdgeKind::Script {
                            language: None,
                            rooted: true,
                        },
                    },
                    "",
                );
                return;
            }
            Launch::Unread => return self.findings.skip(file, "no launch found"),
        };
        // A definition that directly names a package entry can launch it. Commands
        // discovered inside the launched code use shell PATH lookup instead.
        if let Some(program) = direct_program
            && !program.contains('/')
            && output
                .findings
                .programs
                .iter()
                .any(|item| item.name == program)
            && !(bin == BinPath::First && self.package_bin.contains(program))
            && self.lookup(program).is_some()
        {
            output
                .findings
                .unfollowed
                .retain(|item| item.reason != Reason::UnknownProgram);
            self.follow(
                Edge {
                    path: program.into(),
                    file: file.into(),
                    line: 1,
                    kind: if bin == BinPath::Absent {
                        EdgeKind::Command
                    } else {
                        EdgeKind::ScriptWithPath {
                            language: None,
                            rooted: true,
                            bin_first: bin == BinPath::First,
                        }
                    },
                },
                "",
            );
        }
        self.collect(output, "");
    }

    fn collect(&mut self, output: ReadOutput, directory: &str) {
        for edge in output.edges {
            self.follow(edge, directory);
        }
        self.findings.extend(output.findings);
    }

    fn follow(&mut self, edge: Edge, directory: &str) {
        if self.budget.spend(1).is_err() {
            self.findings
                .uncertain(Reason::LimitReached, &edge.file, edge.line);
            return;
        }
        let (directory, target) = match edge.kind {
            EdgeKind::Script { rooted: true, .. }
            | EdgeKind::ScriptWithPath { rooted: true, .. }
            | EdgeKind::UnsupportedScript { rooted: true } => ("", edge.path.as_str()),
            EdgeKind::JavaScriptImport => package_root_path(&edge.path)
                .map_or((directory, edge.path.as_str()), |path| ("", path)),
            _ => (directory, edge.path.as_str()),
        };
        let Some(path) = normalize(directory, target) else {
            self.skip(&edge.path, OUTSIDE_PACKAGE, &edge);
            return;
        };
        let candidate = match edge.kind {
            EdgeKind::JavaScriptImport => self.javascript(&path),
            EdgeKind::PythonImport { .. } => self.python(&path).or_else(|| {
                (!directory.is_empty() && !target.starts_with('.'))
                    .then(|| self.python(target))
                    .flatten()
            }),
            _ => self.lookup(&path),
        };
        match candidate {
            Some((_, None)) => self.skip(&path, "file name is ambiguous", &edge),
            Some((folded, Some(entry))) => {
                if self.reach.contains(folded) {
                    self.pending.insert((&entry.path, edge), entry);
                } else {
                    self.skip(&entry.path, "file is outside the part's reach", &edge);
                }
            }
            None if matches!(edge.kind, EdgeKind::PythonImport { required: false }) => {}
            None => self.skip(&path, OUTSIDE_PACKAGE, &edge),
        }
    }

    fn lookup(&self, path: &str) -> Option<(&str, Option<&'a Entry>)> {
        self.files
            .get_key_value(&fold_package_path(path))
            .map(|(key, entry)| (key.as_str(), *entry))
    }

    fn javascript(&self, path: &str) -> Option<(&str, Option<&'a Entry>)> {
        self.lookup(path).or_else(|| {
            JS_EXTENSIONS
                .iter()
                .map(|ext| format!("{path}{ext}"))
                .chain(JS_EXTENSIONS.iter().map(|ext| format!("{path}/index{ext}")))
                .find_map(|candidate| self.lookup(&candidate))
        })
    }

    fn python(&self, path: &str) -> Option<(&str, Option<&'a Entry>)> {
        self.lookup(&format!("{path}/__init__.py"))
            .or_else(|| self.lookup(&format!("{path}.py")))
    }

    fn read(&mut self, entry: &'a Entry, edge: &Edge) {
        let path = entry.path.as_str();
        let kind = match edge.kind {
            EdgeKind::Script { language, .. } => EdgeKind::Script {
                language,
                rooted: false,
            },
            EdgeKind::ScriptWithPath {
                language,
                bin_first,
                ..
            } => EdgeKind::ScriptWithPath {
                language,
                rooted: false,
                bin_first,
            },
            kind => kind,
        };
        if let Some(result) = self.seen.get(&(path, kind)) {
            if let Err(error) = *result {
                self.skip_with_reason(path, error, edge);
            }
            return;
        }
        match self.read_file(entry, kind) {
            Ok(output) => {
                self.seen.insert((path, kind), Ok(()));
                let directory = path.rsplit_once('/').map_or("", |(directory, _)| directory);
                self.collect(output, directory);
            }
            Err(error) => {
                self.seen.insert((path, kind), Err(error));
                self.skip_with_reason(path, error, edge);
            }
        }
    }

    fn read_file(&mut self, entry: &Entry, kind: EdgeKind) -> Result<ReadOutput, ReadFailure> {
        if entry.kind == EntryKind::Symlink {
            return Err(ReadFailure::unread("file is a symlink"));
        }
        if entry.bytes.len() > MAX_INPUT_BYTES {
            return Err(ReadFailure::unread(INPUT_LIMIT));
        }
        if self.budget.add_input(entry.bytes.len()).is_err() {
            self.findings
                .uncertain(Reason::LimitReached, &entry.path, 1);
            return Err(ReadFailure::unread(INPUT_LIMIT));
        }
        self.budget.spend(1).map_err(|_| ReadFailure {
            reason: Reason::LimitReached,
            why: "step limit reached",
        })?;
        if entry.bytes.contains(&0) {
            return Err(ReadFailure::unread("not a script"));
        }
        let content = std::str::from_utf8(&entry.bytes)
            .map_err(|_| ReadFailure::unread("file is not UTF-8"))?;
        let path = &entry.path;
        let language = language(path, content, kind)?;
        let bin = match kind {
            EdgeKind::ScriptWithPath {
                bin_first: true, ..
            } => BinPath::First,
            EdgeKind::ScriptWithPath { .. } => BinPath::Possible,
            _ => BinPath::Absent,
        };
        let mut output = match language {
            Language::Shell => shell::read_admitted_shell_with_path(
                content,
                path,
                1,
                &mut self.budget,
                0,
                SearchPath {
                    bin,
                    package_bin: Some(&self.package_bin),
                },
            ),
            Language::Python => python::read_admitted_python(content, path, 1, &mut self.budget, 0),
            Language::JavaScript => js::read_admitted_js(content, path, 1, &mut self.budget, 0),
        };
        let unread = &output.findings.unfollowed;
        let files = &mut output.findings.files;
        if unread
            .iter()
            .any(|item| item.reason == Reason::LimitReached)
        {
            files
                .skipped
                .push((path.clone(), "step limit reached".into()));
        } else if unread.iter().any(|item| item.reason == Reason::FileNotRead) {
            files
                .skipped
                .push((path.clone(), "file contains unread code".into()));
        } else {
            files.read.push(path.clone());
        }
        Ok(output)
    }

    fn skip(&mut self, path: &str, why: &'static str, edge: &Edge) {
        self.skip_with_reason(path, ReadFailure::unread(why), edge);
    }

    fn skip_with_reason(&mut self, path: &str, error: ReadFailure, edge: &Edge) {
        self.findings
            .files
            .skipped
            .push((path.into(), error.why.into()));
        self.findings.uncertain(error.reason, &edge.file, edge.line);
    }
}

#[derive(Clone, Copy)]
struct ReadFailure {
    reason: Reason,
    why: &'static str,
}

impl ReadFailure {
    fn unread(why: &'static str) -> Self {
        Self {
            reason: Reason::FileNotRead,
            why,
        }
    }
}

fn normalize(directory: &str, target: &str) -> Option<String> {
    if target.is_empty() || target.starts_with('/') || target.contains(['\\', ':', '\0']) {
        return None;
    }
    let mut parts: Vec<_> = directory
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    for part in target.split('/') {
        match part {
            "." | "" => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn language(path: &str, text: &str, kind: EdgeKind) -> Result<Language, ReadFailure> {
    let extension = path
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase());
    if matches!(extension.as_deref(), Some("bat" | "cmd")) {
        return Err(ReadFailure::unread("language not read"));
    }
    let from_extension = match extension.as_deref() {
        _ if python::is_python_file(path, "") => Some(Language::Python),
        _ if js::js_file(path, "") => Some(Language::JavaScript),
        Some(ext) if shell_name(ext) => Some(Language::Shell),
        _ => None,
    };
    let inferred = match kind {
        EdgeKind::Script {
            language: Some(language),
            ..
        }
        | EdgeKind::ScriptWithPath {
            language: Some(language),
            ..
        } => Some(language),
        EdgeKind::UnsupportedScript { .. } => None,
        EdgeKind::PythonImport { .. } => Some(Language::Python),
        EdgeKind::Script { language: None, .. }
        | EdgeKind::ScriptWithPath { language: None, .. }
        | EdgeKind::Command => {
            if let Some(shebang) = text.lines().next().and_then(|line| line.strip_prefix("#!")) {
                let engine = shebang_engine(shebang, text);
                if from_extension.is_some() && from_extension != engine {
                    return Err(ReadFailure {
                        reason: Reason::RunsThroughAWrapper,
                        why: "shebang disagrees with the file extension",
                    });
                }
                engine
            } else {
                from_extension
            }
        }
        _ => from_extension.or_else(|| {
            text.lines()
                .next()
                .and_then(|line| line.strip_prefix("#!"))
                .and_then(|shebang| shebang_engine(shebang, text))
        }),
    };
    inferred.ok_or_else(|| ReadFailure::unread("language not read"))
}

fn shell_name(name: &str) -> bool {
    matches!(
        name.rsplit('/').next().unwrap_or(name),
        "sh" | "bash" | "dash" | "zsh" | "ksh"
    )
}

fn shebang_engine(shebang: &str, text: &str) -> Option<Language> {
    if js::js_file("", text) {
        return Some(Language::JavaScript);
    }
    let mut words = shebang.split_whitespace();
    let engine = words.next()?.rsplit('/').next()?;
    let engine = if engine == "env" {
        match words.next()? {
            "-S" => words.next()?,
            engine => engine,
        }
    } else {
        engine
    };
    shell::interpreter(engine)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follow_and_open_each_spend_a_step() {
        let entry = Entry {
            path: "script.sh".into(),
            kind: EntryKind::File,
            bytes: vec![],
        };
        let mut budget = Budget::default();
        budget.add_input(1).unwrap();
        budget.spend(63).unwrap();
        let mut reader = Reader {
            files: BTreeMap::from([(entry.path.clone(), Some(&entry))]),
            package_bin: BTreeSet::new(),
            reach: BTreeSet::from([entry.path.clone()]),
            pending: BTreeMap::new(),
            seen: BTreeMap::new(),
            findings: CodeFindings::default(),
            budget,
        };
        let edge = Edge {
            path: entry.path.clone(),
            file: "caller.sh".into(),
            line: 4,
            kind: EdgeKind::Script {
                language: Some(Language::Shell),
                rooted: true,
            },
        };
        reader.follow(edge, "");
        let ((_, edge), entry) = reader.pending.pop_first().unwrap();
        reader.read(entry, &edge);
        assert!(reader.findings.files.read.is_empty());
        assert!(reader.findings.unfollowed.iter().any(|finding| {
            finding.reason == Reason::LimitReached
                && finding.file == "caller.sh"
                && finding.line == 4
        }));
    }
}
