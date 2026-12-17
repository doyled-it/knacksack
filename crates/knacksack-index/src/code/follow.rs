use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

use super::{
    Budget, CodeFindings, Edge, Finding, Language, MAX_INPUT_BYTES, ReadOutput, Reason,
    budget::{MAX_PACKAGE_INPUT_BYTES, STEPS_PER_BYTE},
    js,
    launch::{
        self, Launch, ROOT_ENV, launches, package_path, package_root_path, preload_env, url_host,
    },
    python, read_shell, shell,
    shell::EdgeKind,
};
use crate::{
    checksum::{Entry, EntryKind, fold_package_path},
    executable::{ExecPart, ExecutableParts},
};

const OUTSIDE_PACKAGE: &str = "runs a file that is not in the package";
const FILE_LIMIT: &str = "file exceeds 4 MiB";
const PART_LIMIT: &str = "input exceeds 4 MiB per part";
const PACKAGE_LIMIT: &str = "package reading limit reached";
const JS_EXTENSIONS: &[&str] = &[".js", ".mjs", ".cjs", ".ts", ".mts", ".cts"];

pub(super) fn read_parts(
    entries: &[Entry],
    parts: &ExecutableParts,
    requested: &[&ExecPart],
) -> Vec<CodeFindings> {
    let mut files = BTreeMap::new();
    for entry in entries {
        files
            .entry(fold_package_path(&entry.path))
            .and_modify(|entry| *entry = None)
            .or_insert(Some(entry));
    }
    let mut package = Package {
        files,
        contents: BTreeMap::new(),
        readings: BTreeMap::new(),
        reach: BTreeMap::new(),
        bytes_left: MAX_PACKAGE_INPUT_BYTES,
        steps_left: MAX_PACKAGE_INPUT_BYTES * STEPS_PER_BYTE,
        exhausted: false,
    };
    requested
        .iter()
        .map(|part| package.read(parts, part))
        .collect()
}

type Reach = Rc<BTreeSet<String>>;
type Content<'a> = Result<(&'a str, Option<Language>), &'static str>;

struct CachedReading {
    output: ReadOutput,
    replay_steps: usize,
}

struct Package<'a, 'p> {
    files: BTreeMap<String, Option<&'a Entry>>,
    contents: BTreeMap<&'a str, Content<'a>>,
    readings: BTreeMap<(&'a str, Language), Rc<CachedReading>>,
    reach: BTreeMap<&'p [String], Reach>,
    bytes_left: usize,
    steps_left: usize,
    exhausted: bool,
}

impl<'a, 'p> Package<'a, 'p> {
    fn read(&mut self, parts: &ExecutableParts, part: &'p ExecPart) -> CodeFindings {
        let reach = match (!self.exhausted).then(|| self.reach(parts, part)) {
            Some(Ok(reach)) => reach,
            _ => {
                let mut findings = CodeFindings::default();
                findings.package_limit(&part.definition_path);
                findings.finish();
                return findings;
            }
        };
        Reader {
            package: self,
            reach,
            pending: BTreeMap::new(),
            seen: BTreeSet::new(),
            seen_paths: BTreeSet::new(),
            findings: CodeFindings::default(),
            bytes_left: MAX_INPUT_BYTES,
        }
        .read_part(part)
    }

    fn reach(
        &mut self,
        parts: &ExecutableParts,
        part: &'p ExecPart,
    ) -> Result<Reach, &'static str> {
        let key = part.definition_paths.as_slice();
        if let Some(reach) = self.reach.get(key) {
            return Ok(Rc::clone(reach));
        }
        let paths = parts.reach(part);
        let steps = paths.iter().fold(0usize, |steps, path| {
            steps.saturating_add(path.len().saturating_add(64).saturating_mul(16))
        });
        self.spend(steps)?;
        let reach = Rc::new(paths.iter().map(|path| fold_package_path(path)).collect());
        self.reach.insert(key, Rc::clone(&reach));
        Ok(reach)
    }

    fn admit(&mut self, bytes: usize) -> Result<(), &'static str> {
        match self.bytes_left.checked_sub(bytes) {
            Some(left) => {
                self.bytes_left = left;
                Ok(())
            }
            None => {
                self.exhausted = true;
                Err(PACKAGE_LIMIT)
            }
        }
    }

    fn spend(&mut self, steps: usize) -> Result<(), &'static str> {
        match self.steps_left.checked_sub(steps) {
            Some(left) => {
                self.steps_left = left;
                Ok(())
            }
            None => {
                self.exhausted = true;
                Err(PACKAGE_LIMIT)
            }
        }
    }

    fn measure(
        &mut self,
        bytes: usize,
        read: impl FnOnce(&mut Budget) -> ReadOutput,
    ) -> ReadOutput {
        let steps = bytes * STEPS_PER_BYTE;
        let allowed = steps.min(self.steps_left);
        let mut budget = Budget::limited(allowed);
        let output = read(&mut budget);
        self.steps_left -= allowed - budget.steps_left;
        self.exhausted |= allowed < steps && budget.denied_step;
        output
    }
}

struct Reader<'a, 'p, 'r> {
    package: &'r mut Package<'a, 'p>,
    reach: Reach,
    pending: BTreeMap<(&'a str, Edge), &'a Entry>,
    seen: BTreeSet<(&'a str, Language)>,
    seen_paths: BTreeSet<&'a str>,
    findings: CodeFindings,
    bytes_left: usize,
}

impl<'a> Reader<'a, '_, '_> {
    fn read_part(mut self, part: &ExecPart) -> CodeFindings {
        if part.definitions.is_empty() {
            self.findings.skip(&part.definition_path, "no launch found");
        }
        for (file, _name) in preload_env(part) {
            self.findings.uncertain(Reason::LoadsCodeAtRunTime, file, 1);
        }
        for (file, launch) in launches(part) {
            self.launch(file, launch);
            if self.package.exhausted {
                break;
            }
        }
        while !self.package.exhausted {
            let Some(((_, edge), entry)) = self.pending.pop_first() else {
                break;
            };
            self.read(entry, &edge);
        }
        if self.package.exhausted {
            self.findings.package_limit(&part.definition_path);
        }
        self.findings.finish();
        self.findings
    }

    fn admit(&mut self, bytes: usize) -> Result<(), &'static str> {
        self.bytes_left = self.bytes_left.checked_sub(bytes).ok_or(PART_LIMIT)?;
        Ok(())
    }

    fn launch(&mut self, file: &str, launch: Launch<'_>) {
        let bytes = match &launch {
            Launch::Argv { program, args } => args.iter().fold(program.len(), |size, word| {
                size.saturating_add(word.len()).saturating_add(1)
            }),
            Launch::Shell { command, .. } => command.len(),
            Launch::Remote(url) | Launch::Module(url) => url.len(),
            Launch::Unread => return self.findings.skip(file, "no launch found"),
        };
        if self
            .admit(bytes)
            .and_then(|()| self.package.admit(bytes))
            .is_err()
        {
            self.findings.uncertain(Reason::LimitReached, file, 1);
            return;
        }
        let mut output = match &launch {
            Launch::Argv { program, args } => self.package.measure(bytes, |budget| {
                shell::read_argv(program, args, file, budget)
            }),
            Launch::Shell { command, shell } if shell.is_none_or(shell_name) => self
                .package
                .measure(bytes, |budget| read_shell(command, file, 1, budget)),
            Launch::Shell { .. } => return self.findings.skip(file, "language not read"),
            Launch::Remote(url) => {
                let host =
                    Finding::new(url_host(url).unwrap_or("(host given at run time)"), file, 1);
                self.findings.files.remote.push(host.clone());
                self.findings.hosts.push(host);
                return;
            }
            Launch::Module(path) => {
                self.follow(
                    Edge {
                        path: (*path).into(),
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
            Launch::Unread => unreachable!("unread launch was handled before admission"),
        };
        if self.package.spend(output_steps(&output)).is_err() {
            return;
        }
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
        self.move_launch_facts(file, &launch, &mut output);
        self.collect(output, "");
    }

    fn move_launch_facts(&self, file: &str, launch: &Launch<'_>, output: &mut ReadOutput) {
        let findings = &mut output.findings;
        if let Some((word, line)) = launch.starting_word() {
            let path = package_path(word);
            let package_file = package_root_path(word).is_some()
                || self.lookup(path).is_some_and(|(_, entry)| entry.is_some());
            if launch::interpreter(word) || package_file {
                findings.files.launch.push(Finding::new(path, file, line));
                // If the command also names this program elsewhere, keep the finding.
                let mentioned_again = matches!(launch, Launch::Shell { command, .. }
                    if launch::repeats_word(command, word));
                let runs_in_embedded_code = output
                    .embedded
                    .iter()
                    .any(|embedded| embedded.text.contains(path));
                if !mentioned_again && !runs_in_embedded_code {
                    findings
                        .programs
                        .retain(|fact| fact.name != path || fact.line != line);
                }
            }
        }
        for name in ROOT_ENV {
            let (expansion, other) = launch
                .arguments()
                .map(|text| launch::root_mentions(text, name))
                .fold((false, false), |(a, b), (expansion, other)| {
                    (a || expansion, b || other)
                });
            if expansion {
                findings.files.launch.push(Finding::new(*name, file, 1));
                let read_in_embedded_code = output.embedded.iter().any(|embedded| {
                    let (expansion, other) = launch::root_mentions(&embedded.text, name);
                    expansion || other
                });
                if !other && !read_in_embedded_code {
                    findings.env.retain(|fact| fact.name != *name);
                }
            }
        }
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
        self.package
            .files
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
        match self.read_file(entry, edge.kind) {
            Ok(Some(reading)) => {
                let path = entry.path.as_str();
                let directory = path.rsplit_once('/').map_or("", |(directory, _)| directory);
                for edge in &reading.output.edges {
                    self.follow(
                        Edge {
                            path: edge.path.clone(),
                            file: edge.file.clone(),
                            line: edge.line,
                            kind: edge.kind,
                        },
                        directory,
                    );
                }
                self.findings.extend(reading.output.findings.clone());
            }
            Ok(None) => {}
            Err(why) => {
                if matches!(why, FILE_LIMIT | PART_LIMIT | PACKAGE_LIMIT) {
                    self.findings
                        .uncertain(Reason::LimitReached, &entry.path, 1);
                }
                self.skip(&entry.path, why, edge);
            }
        }
    }

    fn read_file(
        &mut self,
        entry: &'a Entry,
        kind: EdgeKind,
    ) -> Result<Option<Rc<CachedReading>>, &'static str> {
        if entry.kind == EntryKind::Symlink {
            return Err("file is a symlink");
        }
        let bytes = entry.bytes.len();
        if bytes > MAX_INPUT_BYTES {
            return Err(FILE_LIMIT);
        }
        let path = entry.path.as_str();
        if !self.seen_paths.contains(path) {
            self.admit(bytes)?;
            self.seen_paths.insert(path);
        }
        let (content, new_file) = if let Some(content) = self.package.contents.get(path) {
            (*content, false)
        } else {
            self.package.admit(bytes)?;
            let content = file_content(entry);
            self.package.contents.insert(path, content);
            (content, true)
        };
        let (text, detected) = content?;
        let language = language(path, detected, kind).ok_or("language not read")?;
        if !self.seen.insert((path, language)) {
            return Ok(None);
        }
        let key = (path, language);
        let reading = if let Some(reading) = self.package.readings.get(&key) {
            Rc::clone(reading)
        } else {
            if !new_file {
                self.package.admit(bytes)?;
            }
            let output = self.package.measure(bytes, |budget| {
                budget
                    .add_input(bytes)
                    .expect("checked the file input limit");
                read_script(language, text, path, budget)
            });
            let replay_steps = output_steps(&output);
            let reading = Rc::new(CachedReading {
                output,
                replay_steps,
            });
            self.package.readings.insert(key, Rc::clone(&reading));
            reading
        };
        self.package.spend(reading.replay_steps)?;
        Ok(Some(reading))
    }

    fn skip(&mut self, path: &str, why: &str, edge: &Edge) {
        self.findings.files.skipped.push((path.into(), why.into()));
        self.findings
            .uncertain(Reason::FileNotRead, &edge.file, edge.line);
    }
}

fn file_content(entry: &Entry) -> Content<'_> {
    if entry.bytes.contains(&0) {
        return Err("not a script");
    }
    let text = std::str::from_utf8(&entry.bytes).map_err(|_| "file is not UTF-8")?;
    let path = &entry.path;
    let detected = if python::is_python_file(path, text) {
        Some(Language::Python)
    } else if js::js_file(path, text) {
        Some(Language::JavaScript)
    } else if path
        .rsplit_once('.')
        .is_some_and(|(_, ext)| shell_name(&ext.to_ascii_lowercase()))
        || shell_shebang(text)
    {
        Some(Language::Shell)
    } else {
        None
    };
    Ok((text, detected))
}

fn read_script(language: Language, text: &str, path: &str, budget: &mut Budget) -> ReadOutput {
    let mut output = match language {
        Language::Shell => shell::read_admitted_shell(text, path, 1, budget),
        Language::Python => python::read_admitted_python(text, path, 1, budget, 0),
        Language::JavaScript => js::read_admitted_js(text, path, 1, budget, 0),
    };
    let unread = &mut output.findings.unfollowed;
    let files = &mut output.findings.files;
    if unread
        .iter()
        .any(|item| item.reason == Reason::LimitReached)
    {
        files
            .skipped
            .push((path.into(), "step or lexer storage limit reached".into()));
    } else if unread.iter().any(|item| item.reason == Reason::FileNotRead) {
        files
            .skipped
            .push((path.into(), "file contains unread code".into()));
    } else {
        files.read.push(path.into());
    }
    // At this layer the package contents can resolve an otherwise unknown command.
    unread.retain(|item| item.reason != Reason::UnknownProgram);
    // Nested code has already been read by the language readers.
    output.embedded = Vec::new();
    output
}

fn output_steps(output: &ReadOutput) -> usize {
    let findings = &output.findings;
    let facts = [
        &findings.hosts,
        &findings.programs,
        &findings.writes,
        &findings.env,
        &findings.reads,
        &findings.mentions,
    ]
    .into_iter()
    .flatten()
    .map(|fact| size_of::<Finding>() + fact.name.len() + fact.file.len());
    let edges = output
        .edges
        .iter()
        .map(|edge| size_of::<Edge>() + edge.path.len() + edge.file.len());
    let unfollowed = findings
        .unfollowed
        .iter()
        .map(|item| size_of_val(item) + item.file.len());
    // Replaying results costs work and copies output into each requesting part.
    // Count a small allocation as well as the stored bytes to bound that amplification.
    facts
        .chain(edges)
        .chain(unfollowed)
        .fold(64, |steps, bytes| {
            steps.saturating_add(bytes.saturating_mul(16))
        })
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

fn language(path: &str, detected: Option<Language>, kind: EdgeKind) -> Option<Language> {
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
        _ => detected,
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
