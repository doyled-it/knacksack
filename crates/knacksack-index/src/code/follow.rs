use std::collections::{BTreeMap, BTreeSet};

use super::{
    Budget, CodeFindings, Edge, Finding, Language, MAX_INPUT_BYTES, ReadOutput, Reason, js,
    launch::{Launch, launches, package_root_path, preload_env, url_host},
    python, read_shell, shell,
    shell::EdgeKind,
};
use crate::{
    checksum::{Entry, EntryKind, fold_package_path},
    executable::{ExecPart, ExecutableParts},
};

mod javascript;

use javascript::JsPackageError;

const OUTSIDE_PACKAGE: &str = "runs a file that is not in the package";
const INPUT_LIMIT: &str = "input exceeds 32 MiB per part";

pub(super) fn read_part(
    entries: &[Entry],
    parts: &ExecutableParts,
    part: &ExecPart,
) -> CodeFindings {
    let mut files = BTreeMap::new();
    for entry in entries {
        files
            .entry(fold_package_path(&entry.path))
            .and_modify(|entry| *entry = None)
            .or_insert(Some(entry));
    }
    let mut reader = Reader {
        files,
        reach: parts
            .reach(part)
            .iter()
            .map(|path| fold_package_path(path))
            .collect(),
        pending: BTreeMap::new(),
        javascript_packages: BTreeMap::new(),
        seen: BTreeMap::new(),
        findings: CodeFindings::default(),
        budget: Budget::default(),
    };
    if part.definitions.is_empty() {
        reader
            .findings
            .skip(&part.definition_path, "no launch found");
    }
    for (file, _name) in preload_env(part) {
        reader
            .findings
            .uncertain(Reason::LoadsCodeAtRunTime, file, 1);
    }
    for (file, launch) in launches(part) {
        reader.launch(file, launch);
    }
    while let Some(((_, edge), entry)) = reader.pending.pop_first() {
        reader.read(entry, &edge);
    }
    reader.findings.finish();
    reader.findings
}

struct Reader<'a> {
    files: BTreeMap<String, Option<&'a Entry>>,
    reach: BTreeSet<String>,
    pending: BTreeMap<(&'a str, Edge), &'a Entry>,
    seen: BTreeMap<&'a str, Result<(), &'static str>>,
    javascript_packages: javascript::PackageCache<'a>,
    findings: CodeFindings,
    budget: Budget,
}

impl<'a> Reader<'a> {
    fn launch(&mut self, file: &str, launch: Launch<'_>) {
        let output = match launch {
            Launch::Argv { program, args } => {
                shell::read_argv(program, &args, file, &mut self.budget)
            }
            Launch::Shell { command, shell } if shell.is_none_or(shell_name) => {
                read_shell(command, file, 1, &mut self.budget)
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
        for program in &output.findings.programs {
            if !program.name.contains('/') {
                self.follow(
                    Edge {
                        path: program.name.clone(),
                        file: program.file.clone(),
                        line: program.line,
                        kind: EdgeKind::Command,
                    },
                    "",
                );
            }
        }
        self.collect(output, "");
    }

    fn collect(&mut self, mut output: ReadOutput, directory: &str) {
        // At this layer the package contents can resolve an otherwise unknown command.
        output
            .findings
            .unfollowed
            .retain(|item| item.reason != Reason::UnknownProgram);
        for edge in output.edges {
            self.follow(edge, directory);
        }
        self.findings.extend(output.findings);
    }

    fn follow(&mut self, edge: Edge, directory: &str) {
        if let EdgeKind::JavaScriptPackage { known } = edge.kind {
            let result = self.javascript_package(directory, &edge.path);
            match result {
                Ok(Some(entry)) if self.reach.contains(&fold_package_path(&entry.path)) => {
                    self.pending.insert((&entry.path, edge), entry);
                }
                Ok(Some(entry)) => {
                    self.skip(&entry.path, "file is outside the part's reach", &edge)
                }
                Ok(None) if !known => {
                    self.findings
                        .uncertain(Reason::UnknownPackage, &edge.file, edge.line)
                }
                Ok(None) => {}
                Err(JsPackageError::Unread) => {
                    self.skip(&edge.path, "package entry point not read", &edge)
                }
                Err(JsPackageError::Limit) => {
                    self.findings
                        .uncertain(Reason::LimitReached, &edge.file, edge.line)
                }
            }
            return;
        }
        let (directory, target) = match edge.kind {
            EdgeKind::Script { rooted: true, .. }
            | EdgeKind::UnsupportedScript { rooted: true } => ("", edge.path.as_str()),
            EdgeKind::JavaScriptImport => package_root_path(&edge.path)
                .map_or((directory, edge.path.as_str()), |path| ("", path)),
            _ => (directory, edge.path.as_str()),
        };
        let Some(path) = normalize(directory, target) else {
            if edge.kind == EdgeKind::UnknownCommand {
                self.findings
                    .uncertain(Reason::UnknownProgram, &edge.file, edge.line);
            } else {
                self.skip(&edge.path, OUTSIDE_PACKAGE, &edge);
            }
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
            None if matches!(
                edge.kind,
                EdgeKind::Command | EdgeKind::PythonImport { required: false }
            ) => {}
            None if edge.kind == EdgeKind::UnknownCommand => {
                self.findings
                    .uncertain(Reason::UnknownProgram, &edge.file, edge.line);
            }
            None => self.skip(&path, OUTSIDE_PACKAGE, &edge),
        }
    }

    fn lookup(&self, path: &str) -> Option<(&str, Option<&'a Entry>)> {
        self.files
            .get_key_value(&fold_package_path(path))
            .map(|(key, entry)| (key.as_str(), *entry))
    }

    fn python(&self, path: &str) -> Option<(&str, Option<&'a Entry>)> {
        self.lookup(&format!("{path}/__init__.py"))
            .or_else(|| self.lookup(&format!("{path}.py")))
    }

    fn read(&mut self, entry: &'a Entry, edge: &Edge) {
        let path = entry.path.as_str();
        if let Some(result) = self.seen.get(path) {
            if let Err(why) = *result {
                self.skip(path, why, edge);
            }
            return;
        }
        match self.read_file(entry, edge.kind) {
            Ok(output) => {
                self.seen.insert(path, Ok(()));
                let directory = path.rsplit_once('/').map_or("", |(directory, _)| directory);
                self.collect(output, directory);
            }
            Err(why) => {
                self.seen.insert(path, Err(why));
                self.skip(path, why, edge);
            }
        }
    }

    fn read_file(&mut self, entry: &Entry, kind: EdgeKind) -> Result<ReadOutput, &'static str> {
        if entry.kind == EntryKind::Symlink {
            return Err("file is a symlink");
        }
        if entry.bytes.len() > MAX_INPUT_BYTES {
            return Err(INPUT_LIMIT);
        }
        if self.budget.add_input(entry.bytes.len()).is_err() {
            self.findings
                .uncertain(Reason::LimitReached, &entry.path, 1);
            return Err(INPUT_LIMIT);
        }
        if entry.bytes.contains(&0) {
            return Err("not a script");
        }
        let content = std::str::from_utf8(&entry.bytes).map_err(|_| "file is not UTF-8")?;
        let path = &entry.path;
        let language = language(path, content, kind).ok_or("language not read")?;
        let mut output = match language {
            Language::Shell => shell::read_admitted_shell(content, path, 1, &mut self.budget),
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

    fn skip(&mut self, path: &str, why: &str, edge: &Edge) {
        self.findings.files.skipped.push((path.into(), why.into()));
        self.findings
            .uncertain(Reason::FileNotRead, &edge.file, edge.line);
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

fn language(path: &str, text: &str, kind: EdgeKind) -> Option<Language> {
    let extension = path
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase());
    if matches!(extension.as_deref(), Some("bat" | "cmd")) {
        return None;
    }
    match kind {
        EdgeKind::Script {
            language: Some(language),
            ..
        } => Some(language),
        EdgeKind::UnsupportedScript { .. } => None,
        EdgeKind::PythonImport { .. } => Some(Language::Python),
        EdgeKind::JavaScriptImport | EdgeKind::JavaScriptPackage { .. } => {
            (extension.is_none() || js::js_file(path, "")).then_some(Language::JavaScript)
        }
        _ if python::is_python_file(path, text) => Some(Language::Python),
        _ if js::js_file(path, text) => Some(Language::JavaScript),
        _ if extension.as_deref().is_some_and(shell_name) || shell_shebang(text) => {
            Some(Language::Shell)
        }
        _ => None,
    }
}

fn shell_name(name: &str) -> bool {
    matches!(
        name.rsplit('/').next().unwrap_or(name),
        "sh" | "bash" | "dash" | "zsh" | "ksh"
    )
}

fn shell_shebang(text: &str) -> bool {
    let Some(shebang) = text.lines().next().and_then(|line| line.strip_prefix("#!")) else {
        return false;
    };
    let mut words = shebang.split_whitespace();
    let Some(engine) = words.next() else {
        return false;
    };
    shell_name(engine)
        || (engine.rsplit('/').next() == Some("env")
            && words
                .find(|word| !word.starts_with('-'))
                .is_some_and(shell_name))
}
