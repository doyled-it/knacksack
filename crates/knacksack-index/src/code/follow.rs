use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

use super::{
    Budget, CodeFindings, Edge, Finding, Language, MAX_INPUT_BYTES, ReadOutput, Reason,
    budget::{MAX_PACKAGE_INPUT_BYTES, STEPS_PER_BYTE},
    js,
    launch::{
        self, BinPath, EnvironmentEffect, Launch, ROOT_ENV, SourceLines, fixed_system_env,
        launch_env, launches, package_path, package_root_path,
    },
    python, shell,
    shell::{EdgeKind, Observation, ObservationKind, Ownership, SearchPath, ShellFacts},
};
use crate::{
    checksum::{Entry, EntryKind, fold_package_path},
    executable::{ExecPart, ExecutableParts, PartKind},
};

mod javascript;

use javascript::JsPackageError;

const OUTSIDE_PACKAGE: &str = "runs a file that is not in the package";
const FILE_LIMIT: &str = "file exceeds 4 MiB";
const PART_LIMIT: &str = "input exceeds 4 MiB per part";
const PACKAGE_LIMIT: &str = "package reading limit reached";

pub(super) fn read_parts(
    entries: &[Entry],
    parts: &ExecutableParts,
    requested: &[&ExecPart],
) -> Vec<CodeFindings> {
    let mut package_bin = BTreeSet::new();
    let mut package = package_files(entries, &mut package_bin);
    requested
        .iter()
        .map(|part| package.read(parts, part))
        .collect()
}

pub(super) fn read_scripts<'a>(
    entries: &'a [Entry],
    parts: &ExecutableParts,
    scripts: Vec<&'a Entry>,
) -> Vec<super::gaps::ReadOnlyScript> {
    if scripts.is_empty() {
        return Vec::new();
    }
    let mut package_bin = BTreeSet::new();
    let mut package = package_files(entries, &mut package_bin);
    // Digest reach is an upper bound. Use the paths the reader encountered
    // from actual launches to avoid hiding unrelated shipped scripts.
    let mut covered = BTreeSet::new();
    for part in crate::executable::approval_parts(parts) {
        let files = package.read(parts, part).files;
        covered.extend(files.read.iter().map(|path| fold_package_path(path)));
        covered.extend(
            files
                .skipped
                .iter()
                .map(|(path, _)| fold_package_path(path)),
        );
        if package.exhausted {
            break;
        }
    }
    let reach = Rc::new(package.files.keys().cloned().collect());
    scripts
        .into_iter()
        .filter(|entry| !covered.contains(&fold_package_path(&entry.path)))
        .map(|entry| super::gaps::ReadOnlyScript {
            path: entry.path.clone(),
            findings: package.read_script(entry, Rc::clone(&reach)),
        })
        .collect()
}

fn package_files<'a, 'p>(
    entries: &'a [Entry],
    package_bin: &'a mut BTreeSet<String>,
) -> Package<'a, 'p> {
    let mut files = BTreeMap::new();
    let mut python_native = BTreeSet::new();
    let mut python_site_packages = BTreeSet::new();
    for entry in entries {
        let path = fold_package_path(&entry.path);
        if let Some(native) = python_native_module(&path) {
            python_native.insert(native);
        }
        if let Some(module) = python_site_package(&path) {
            python_site_packages.insert(module.into());
        }
        files
            .entry(path)
            .and_modify(|entry| *entry = None)
            .or_insert(Some(entry));
        if entry.kind != EntryKind::File
            && let Some(program) = entry.path.strip_prefix("bin/")
            && !program.contains('/')
        {
            package_bin.insert(program.to_owned());
        }
    }
    Package {
        files,
        package_bin,
        python_native,
        python_site_packages,
        contents: BTreeMap::new(),
        readings: BTreeMap::new(),
        loader_lines: BTreeMap::new(),
        reach: BTreeMap::new(),
        bytes_left: MAX_PACKAGE_INPUT_BYTES,
        steps_left: MAX_PACKAGE_INPUT_BYTES * STEPS_PER_BYTE,
        exhausted: false,
    }
}

type Reach = Rc<BTreeSet<String>>;
type ReadingKey<'a> = (&'a str, Language, BinPath);
type Content<'a> = Result<Script<'a>, &'static str>;

#[derive(Clone, Copy)]
struct Script<'a> {
    text: &'a str,
    extension: Option<Language>,
    extensionless: bool,
    // A present shebang may name an unsupported interpreter.
    shebang: Option<Option<Language>>,
    batch: bool,
}

struct CachedReading {
    output: ReadOutput,
    replay_steps: usize,
}

struct Package<'a, 'p> {
    files: BTreeMap<String, Option<&'a Entry>>,
    contents: BTreeMap<&'a str, Content<'a>>,
    package_bin: &'a BTreeSet<String>,
    python_native: BTreeSet<String>,
    python_site_packages: BTreeSet<String>,
    readings: BTreeMap<ReadingKey<'a>, Rc<CachedReading>>,
    loader_lines: BTreeMap<&'a str, Option<Rc<SourceLines>>>,
    reach: BTreeMap<&'p [String], Reach>,
    bytes_left: usize,
    steps_left: usize,
    exhausted: bool,
}

impl<'a, 'p> Package<'a, 'p> {
    fn loader_lines(&mut self, path: &str) -> Option<Rc<SourceLines>> {
        let entry = self
            .files
            .get(&fold_package_path(path))
            .copied()
            .flatten()?;
        if let Some(lines) = self.loader_lines.get(entry.path.as_str()) {
            return lines.clone();
        }
        let lines = if entry.kind != EntryKind::Symlink
            && path.ends_with(".json")
            && entry.bytes.len() <= MAX_INPUT_BYTES
            && self.spend(entry.bytes.len()).is_ok()
        {
            SourceLines::parse(&entry.bytes).map(Rc::new)
        } else {
            None
        };
        self.loader_lines.insert(entry.path.as_str(), lines.clone());
        lines
    }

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
        Reader::new(self, reach).read_part(part)
    }

    fn read_script(&mut self, entry: &'a Entry, reach: Reach) -> CodeFindings {
        let mut reader = Reader::new(self, reach);
        if !reader.package.exhausted {
            reader.follow(
                Edge {
                    path: entry.path.clone(),
                    file: entry.path.clone(),
                    line: 1,
                    kind: EdgeKind::Script {
                        language: None,
                        rooted: true,
                    },
                },
                "",
            );
        }
        reader.complete(&entry.path)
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
    javascript_packages: javascript::PackageCache<'a>,
    seen: BTreeSet<ReadingKey<'a>>,
    seen_paths: BTreeSet<&'a str>,
    findings: CodeFindings,
    shell_observations: Vec<Observation>,
    shell_files: BTreeMap<&'a str, Rc<CachedReading>>,
    shell_launches: Vec<(String, ShellFacts)>,
    shell_sources: BTreeMap<String, BTreeSet<String>>,
    opaque_shell_loads: BTreeSet<String>,
    bytes_left: usize,
}

impl<'a, 'p, 'r> Reader<'a, 'p, 'r> {
    fn new(package: &'r mut Package<'a, 'p>, reach: Reach) -> Self {
        Self {
            package,
            reach,
            pending: BTreeMap::new(),
            javascript_packages: BTreeMap::new(),
            seen: BTreeSet::new(),
            seen_paths: BTreeSet::new(),
            findings: CodeFindings::default(),
            shell_observations: Vec::new(),
            shell_files: BTreeMap::new(),
            shell_launches: Vec::new(),
            shell_sources: BTreeMap::new(),
            opaque_shell_loads: BTreeSet::new(),
            bytes_left: MAX_INPUT_BYTES,
        }
    }
}

impl<'a> Reader<'a, '_, '_> {
    fn read_part(mut self, part: &ExecPart) -> CodeFindings {
        if part.definitions.is_empty() {
            self.findings.skip(&part.definition_path, "no launch found");
        }
        for (file, launch, definition) in launches(part) {
            let loader = self.package.loader_lines(file);
            let source = loader
                .as_deref()
                .and_then(|lines| lines.definition(part, definition));
            if let Launch::Remote(url) = launch {
                self.remote(file, url, definition, source);
            } else {
                let cwd = launch::launch_cwd(definition);
                if let Some(cwd) = cwd.and_then(serde_json::Value::as_str)
                    && !self.admit_launch(cwd.len(), file)
                {
                    break;
                }
                let package_cwd = cwd
                    .and_then(serde_json::Value::as_str)
                    .and_then(package_directory);
                if cwd.is_some() && package_cwd.is_none() {
                    self.findings
                        .uncertain(Reason::WorkingDirectoryOutsidePackage, file, 1);
                }
                if let Some(bin) =
                    self.launch_environment(file, definition, package_cwd.as_deref(), source)
                {
                    // Preserve relative entry points for argv definitions without an
                    // explicit cwd. A hook command starts in the project by default.
                    let directory = package_cwd.as_deref().or_else(|| {
                        (cwd.is_none()
                            && part.kind != PartKind::Hook
                            && matches!(launch, Launch::Argv { .. }))
                        .then_some("")
                    });
                    self.launch(
                        file,
                        launch,
                        bin,
                        directory,
                        part.kind == PartKind::Hook,
                        source,
                    );
                }
            }
            if self.package.exhausted {
                break;
            }
        }
        self.complete(&part.definition_path)
    }

    fn complete(mut self, path: &str) -> CodeFindings {
        while !self.package.exhausted {
            let Some(((_, edge), entry)) = self.pending.pop_first() else {
                break;
            };
            self.read(entry, &edge);
        }
        let mut ownership = Ownership::default();
        let facts = self
            .shell_files
            .iter()
            .map(|(&file, reading)| (file, &reading.output.shell))
            .chain(
                self.shell_launches
                    .iter()
                    .map(|(file, facts)| (file.as_str(), facts)),
            );
        for (_, facts) in facts.clone() {
            ownership.extend(facts);
        }
        let source_functions = source_functions(&self.shell_sources, facts.clone().collect());
        let helpers = facts
            .filter(|(_, facts)| !facts.helper_arguments.is_empty())
            .map(|(file, facts)| {
                (
                    file.to_owned(),
                    facts.helper_assignments(&ownership.functions),
                )
            })
            .collect::<BTreeMap<_, _>>();
        for observation in std::mem::take(&mut self.shell_observations) {
            let name = observation.fact.name.as_str();
            let file = observation.fact.file.as_str();
            let is_function = matches!(observation.kind, ObservationKind::Invocation { .. })
                && source_functions
                    .get(file)
                    .is_some_and(|names| names.contains(name));
            if !ownership.owns(&observation, helpers.get(&observation.fact.file)) && !is_function {
                let opaque_load = self.opaque_shell_loads.contains(&observation.fact.file);
                observation.emit(&mut self.findings, opaque_load);
            }
        }
        if self.package.exhausted {
            self.findings.package_limit(path);
        }
        self.findings.finish();
        self.findings
    }

    fn admit(&mut self, bytes: usize) -> Result<(), &'static str> {
        self.bytes_left = self.bytes_left.checked_sub(bytes).ok_or(PART_LIMIT)?;
        Ok(())
    }

    fn admit_launch(&mut self, bytes: usize, file: &str) -> bool {
        if self
            .admit(bytes)
            .and_then(|()| self.package.admit(bytes))
            .is_ok()
        {
            return true;
        }
        self.findings.uncertain(Reason::LimitReached, file, 1);
        false
    }

    fn launch_environment(
        &mut self,
        file: &str,
        definition: &serde_json::Value,
        directory: Option<&str>,
        source: Option<&SourceLines>,
    ) -> Option<BinPath> {
        let bytes = launch_env(definition).fold(0usize, |size, (name, value)| {
            size.saturating_add(name.len())
                .saturating_add(value.map_or(0, str::len))
        });
        if !self.admit_launch(bytes, file) {
            return None;
        }
        let mut bin = BinPath::Absent;
        for (name, value) in launch_env(definition) {
            let line = source
                .and_then(|source| source.field("env"))
                .and_then(|env| env.field(name))
                .map_or(1, |site| site.evidence_line(value));
            let name = name.to_ascii_uppercase();
            let effect = launch::environment_effect(&name);
            match effect {
                EnvironmentEffect::Load | EnvironmentEffect::LoadAndWrite => {
                    if !value.is_some_and(|value| fixed_system_env(&name, value)) {
                        self.findings
                            .uncertain(Reason::LoadsCodeAtRunTime, file, line);
                    }
                }
                EnvironmentEffect::Proxy if value != Some("") => {
                    let host = value
                        .and_then(launch::remote_host)
                        .filter(|(_, literal)| *literal)
                        .map_or("(host given at run time)", |(host, _)| host);
                    self.findings.hosts.push(Finding::new(host, file, line));
                }
                _ => {}
            }
            if matches!(
                effect,
                EnvironmentEffect::Write | EnvironmentEffect::LoadAndWrite
            ) && value != Some("")
            {
                self.findings.uncertain(Reason::WritesAtRunTime, file, line);
            }
            if name == "PATH" {
                bin = value.map_or(BinPath::Absent, |path| launch_bin(path, directory));
            }
        }
        Some(bin)
    }

    fn remote(
        &mut self,
        file: &str,
        url: &str,
        definition: &serde_json::Value,
        source: Option<&SourceLines>,
    ) {
        let line = source
            .and_then(|site| site.field("url"))
            .map_or(1, |site| site.evidence_line(Some(url)));
        let bytes = launch::remote_environment(definition)
            .fold(0usize, |size, (text, _)| size.saturating_add(text.len()));
        if !self.admit_launch(bytes, file) {
            return;
        }
        let names = launch::remote_environment(definition)
            .flat_map(|(text, explicit_name)| launch::remote_env_names(text, explicit_name))
            .collect::<BTreeSet<_>>();
        for name in names {
            self.findings.read_environment(name, file, line);
        }
        let (host, literal) =
            launch::remote_host(url).unwrap_or(("(host given at run time)", false));
        let host = Finding::new(host, file, line);
        self.findings.files.remote.push(host.clone());
        if literal {
            self.findings.hosts.push(host);
        } else {
            self.findings
                .uncertain(Reason::RemoteHostUnresolved, file, line);
        }
        for command in launch::header_helpers(definition) {
            self.launch(
                file,
                Launch::Shell {
                    command,
                    shell: None,
                    header_helper: true,
                },
                BinPath::Absent,
                None,
                false,
                None,
            );
        }
    }

    fn launch(
        &mut self,
        file: &str,
        launch: Launch<'_>,
        bin: BinPath,
        directory: Option<&str>,
        hook: bool,
        source: Option<&SourceLines>,
    ) {
        let bytes = match &launch {
            Launch::Argv { program, args } => args.iter().fold(program.len(), |size, word| {
                size.saturating_add(word.len()).saturating_add(1)
            }),
            Launch::Shell { command, .. } => command.len(),
            Launch::Module(path) => path.len(),
            Launch::Remote(_) => unreachable!("remote launch has its own reader"),
            Launch::Unread => return self.findings.skip(file, "no launch found"),
        };
        if !self.admit_launch(bytes, file) {
            return;
        }
        let search_path = SearchPath {
            bin,
            package_bin: Some(self.package.package_bin),
            zsh: matches!(launch, Launch::Shell { shell: Some(shell), .. }
                if shell.rsplit('/').next() == Some("zsh")),
        };
        let mut output = match &launch {
            Launch::Argv { program, args }
                if std::iter::once(program)
                    .chain(args)
                    .any(|word| word.contains("${user_config.")) =>
            {
                return self.findings.uncertain(
                    Reason::CommandBuiltAtRunTime,
                    file,
                    launch.definition_line(source),
                );
            }
            Launch::Argv { program, args } => self.package.measure(bytes, |budget| {
                shell::read_argv(program, args, file, budget, search_path)
            }),
            Launch::Shell { command, shell, .. } if shell.is_none_or(launch::shell_name) => {
                self.package.measure(bytes, |budget| {
                    shell::read_shell_with_path(command, file, 1, budget, search_path)
                })
            }
            Launch::Shell { .. } => return self.findings.skip(file, "language not read"),
            Launch::Remote(_) => unreachable!("remote launch has its own reader"),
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
        self.move_launch_facts(file, &launch, bin, directory, hook, &mut output);
        if let Some(source) = source {
            launch.place_evidence(source, &mut output);
        }
        if let Launch::Argv {
            program: "bun",
            args,
        } = &launch
        {
            self.follow_bun_script(args, directory, search_path, file);
        }
        if let (Some(task), Some(directory)) = (launch.deno_task(), directory) {
            self.follow_deno_task(task, directory, file, launch.definition_line(source));
        }
        for edge in output.edges {
            if let Some(directory) = directory {
                self.follow(edge, directory);
            } else if matches!(
                edge.kind,
                EdgeKind::Script { rooted: false, .. }
                    | EdgeKind::ScriptWithPath { rooted: false, .. }
                    | EdgeKind::UnsupportedScript { rooted: false }
                    | EdgeKind::Source { rooted: false, .. }
            ) {
                self.skip(&edge.path, OUTSIDE_PACKAGE, &edge);
            } else {
                self.follow(edge, "");
            }
        }
        self.shell_observations
            .append(&mut output.shell.observations);
        if output.shell.opaque_load {
            self.opaque_shell_loads.insert(file.into());
        }
        self.shell_launches.push((file.into(), output.shell));
        self.findings.extend(output.findings);
    }

    fn follow_deno_task(&mut self, name: &str, directory: &str, file: &str, line: usize) {
        let Some(path) = normalize(directory, "deno.json") else {
            return;
        };
        let Some((key, Some(entry))) = self.lookup(&path) else {
            return;
        };
        if entry.kind == EntryKind::Symlink || !self.reach.contains(key) {
            return;
        }
        let bytes = entry.bytes.len();
        if bytes > MAX_INPUT_BYTES
            || self
                .admit(bytes)
                .and_then(|()| self.package.admit(bytes))
                .and_then(|()| self.package.spend(bytes.max(1)))
                .is_err()
        {
            self.findings.uncertain(Reason::LimitReached, file, line);
            return;
        }
        if let Ok(manifest) = crate::executable::read_json_strict(&entry.bytes)
            && let Some(path) = launch::trivial_deno_task(&manifest, name)
        {
            self.follow(
                Edge {
                    path,
                    file: file.into(),
                    line,
                    kind: EdgeKind::Script {
                        language: Some(Language::JavaScript),
                        rooted: false,
                    },
                },
                directory,
            );
        }
    }

    fn move_launch_facts(
        &self,
        file: &str,
        launch: &Launch<'_>,
        bin: BinPath,
        directory: Option<&str>,
        hook: bool,
        output: &mut ReadOutput,
    ) {
        let findings = &mut output.findings;
        if let Some((word, line)) = launch.starting_word() {
            let path = package_path(word);
            let package_file = package_root_path(word).is_some()
                || (bin == BinPath::First && self.package.package_bin.contains(word))
                || (word.contains('/')
                    && directory
                        .and_then(|directory| normalize(directory, path))
                        .and_then(|path| self.lookup(&path))
                        .is_some_and(|(_, entry)| entry.is_some()));
            if launch::interpreter(word) || package_file {
                findings.files.launch.push(Finding::new(path, file, line));
                // If the command also names this program elsewhere, keep the finding.
                let mentioned_again = matches!(launch, Launch::Shell { command, .. }
                    if launch::repeats_word(command, word));
                let runs_in_embedded_code = output
                    .embedded
                    .iter()
                    .any(|embedded| embedded.text.contains(path));
                let header_helper = matches!(
                    launch,
                    Launch::Shell {
                        header_helper: true,
                        ..
                    }
                );
                if !(hook && package_file
                    || mentioned_again
                    || runs_in_embedded_code
                    || header_helper)
                {
                    findings
                        .programs
                        .retain(|fact| fact.name != path || fact.line != line);
                    output.shell.observations.retain(|observation| {
                        !matches!(observation.kind, ObservationKind::Invocation { .. })
                            || observation.fact.name != path
                            || observation.fact.line != line
                    });
                }
            }
        }
        for name in ROOT_ENV {
            if launch
                .arguments()
                .any(|text| launch::expands_variable(text, name))
            {
                findings.files.launch.push(Finding::new(*name, file, 1));
            }
        }
    }

    fn follow(&mut self, edge: Edge, directory: &str) {
        if self.package.spend(1).is_err() {
            self.findings
                .uncertain(Reason::LimitReached, &edge.file, edge.line);
            return;
        }
        match edge.kind {
            EdgeKind::PythonImport { required } => {
                self.follow_python(edge, directory, required);
                return;
            }
            EdgeKind::PythonImportMember => {
                self.follow_python(edge, directory, false);
                return;
            }
            _ => {}
        }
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
            | EdgeKind::ScriptWithPath { rooted: true, .. }
            | EdgeKind::UnsupportedScript { rooted: true }
            | EdgeKind::Source { rooted: true, .. } => ("", edge.path.as_str()),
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
            None => self.skip(&path, OUTSIDE_PACKAGE, &edge),
        }
    }

    fn lookup(&self, path: &str) -> Option<(&str, Option<&'a Entry>)> {
        self.package
            .files
            .get_key_value(&fold_package_path(path))
            .map(|(key, entry)| (key.as_str(), *entry))
    }

    fn python(&self, path: &str) -> Option<(&str, Option<&'a Entry>)> {
        self.lookup(&format!("{path}/__init__.py"))
            .or_else(|| self.lookup(&format!("{path}.py")))
    }

    fn follow_python(&mut self, edge: Edge, directory: &str, required: bool) {
        let target = edge.path.as_str();
        let relative = target.starts_with('.');
        let member = edge.kind == EdgeKind::PythonImportMember;
        let Some(path) = normalize(directory, target) else {
            self.skip(target, OUTSIDE_PACKAGE, &edge);
            return;
        };
        for candidate in std::iter::once(path.as_str())
            .chain((!relative && !directory.is_empty()).then_some(target))
        {
            if !member && !self.follow_python_parents(candidate, &edge) {
                return;
            }
            if self
                .package
                .python_native
                .contains(&fold_package_path(candidate))
            {
                self.skip(candidate, "Python extension module is not read", &edge);
                return;
            }
            match self.python(candidate) {
                Some((folded, Some(entry))) if self.reach.contains(folded) => {
                    self.pending.insert((&entry.path, edge), entry);
                    return;
                }
                Some((_, Some(entry))) => {
                    self.skip(&entry.path, "file is outside the part's reach", &edge);
                    return;
                }
                Some((_, None)) => {
                    self.skip(candidate, "file name is ambiguous", &edge);
                    return;
                }
                None if self.python_unread(candidate) => {
                    self.skip(candidate, "Python module has no readable source", &edge);
                    return;
                }
                None => {}
            }
        }
        if required {
            self.skip(&path, OUTSIDE_PACKAGE, &edge);
        } else if !relative && !member {
            let root = target.split('/').next().unwrap_or_default();
            if self
                .package
                .python_site_packages
                .contains(&fold_package_path(root))
            {
                self.skip(target, "bundled Python site package is not read", &edge);
            } else if !python::known_import(target) {
                self.findings
                    .uncertain(Reason::UnknownPackage, &edge.file, edge.line);
            }
        }
    }

    fn follow_python_parents(&mut self, candidate: &str, edge: &Edge) -> bool {
        let module = edge.path.trim_start_matches(['.', '/']);
        // The normalized prefix is the importer's directory. Only the names
        // in the import itself can execute their package initializers.
        let Some(prefix) = candidate.strip_suffix(module) else {
            return true;
        };
        let mut tail = module;
        let mut end = prefix.len();
        while let Some((part, rest)) = tail.split_once('/') {
            end += part.len();
            let path = &candidate[..end];
            if self
                .package
                .spend(path.len() + edge.file.len() + 1)
                .is_err()
            {
                self.findings
                    .uncertain(Reason::LimitReached, &edge.file, edge.line);
                return false;
            }
            if self
                .package
                .python_native
                .contains(&fold_package_path(path))
            {
                self.skip(path, "Python extension module is not read", edge);
                return false;
            }
            if let Some((folded, entry)) = self.lookup(&format!("{path}/__init__.py")) {
                match entry {
                    Some(entry) if self.reach.contains(folded) => {
                        self.pending.insert(
                            (
                                &entry.path,
                                Edge {
                                    path: path.into(),
                                    file: edge.file.clone(),
                                    line: edge.line,
                                    kind: edge.kind,
                                },
                            ),
                            entry,
                        );
                    }
                    Some(entry) => self.skip(&entry.path, "file is outside the part's reach", edge),
                    None => self.skip(path, "file name is ambiguous", edge),
                }
            } else if self.lookup(&format!("{path}/__init__.pyc")).is_some() {
                self.skip(path, "Python module has no readable source", edge);
                return false;
            }
            end += 1;
            tail = rest;
        }
        true
    }

    fn python_unread(&self, path: &str) -> bool {
        let folded = fold_package_path(path);
        let prefix = format!("{folded}/");
        self.lookup(&format!("{path}.pyc")).is_some()
            || self.lookup(&format!("{path}/__init__.pyc")).is_some()
            || self
                .package
                .files
                .range(prefix.clone()..)
                .next()
                .is_some_and(|(file, _)| file.starts_with(&prefix))
    }

    fn read(&mut self, entry: &'a Entry, edge: &Edge) {
        let reading = self.read_file(entry, edge.kind);
        if reading.is_ok() && matches!(edge.kind, EdgeKind::Source { .. }) {
            self.shell_sources
                .entry(edge.file.clone())
                .or_default()
                .insert(entry.path.clone());
            self.shell_sources
                .entry(entry.path.clone())
                .or_default()
                .insert(edge.file.clone());
        }
        match reading {
            Ok(Some(reading)) => {
                let path = entry.path.as_str();
                if reading.output.shell.opaque_load {
                    self.opaque_shell_loads.insert(path.into());
                }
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
                self.shell_observations
                    .extend_from_slice(&reading.output.shell.observations);
                if !reading.output.shell.variables.is_empty()
                    || !reading.output.shell.functions.is_empty()
                    || !reading.output.shell.guards.is_empty()
                    || !reading.output.shell.helper_arguments.is_empty()
                {
                    self.shell_files.insert(path, Rc::clone(&reading));
                }
                self.findings.extend(reading.output.findings.clone());
            }
            Ok(None) => {}
            Err(error) => {
                if matches!(error.why, FILE_LIMIT | PART_LIMIT | PACKAGE_LIMIT) {
                    self.findings
                        .uncertain(Reason::LimitReached, &entry.path, 1);
                }
                self.skip_with_reason(&entry.path, error, edge);
            }
        }
    }

    fn read_file(
        &mut self,
        entry: &'a Entry,
        kind: EdgeKind,
    ) -> Result<Option<Rc<CachedReading>>, ReadFailure> {
        if entry.kind == EntryKind::Symlink {
            return Err(ReadFailure::unread("file is a symlink"));
        }
        self.package.spend(1).map_err(|_| ReadFailure {
            reason: Reason::LimitReached,
            why: "step limit reached",
        })?;
        let bytes = entry.bytes.len();
        if bytes > MAX_INPUT_BYTES {
            return Err(ReadFailure::unread(FILE_LIMIT));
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
        let script = content?;
        let language = language(script, kind)?;
        if script.batch && !shell_operand(kind) {
            self.findings
                .files
                .skipped
                .push((path.into(), "Windows batch half not read".into()));
            self.findings.uncertain(Reason::FileNotRead, path, 1);
        }
        let bin = match (language, kind) {
            (
                Language::Shell | Language::Zsh,
                EdgeKind::ScriptWithPath {
                    bin_first: true, ..
                },
            ) => BinPath::First,
            (Language::Shell | Language::Zsh, EdgeKind::ScriptWithPath { .. }) => BinPath::Possible,
            (
                Language::Shell | Language::Zsh,
                EdgeKind::Source {
                    bin_first: Some(true),
                    ..
                },
            ) => BinPath::First,
            (
                Language::Shell | Language::Zsh,
                EdgeKind::Source {
                    bin_first: Some(false),
                    ..
                },
            ) => BinPath::Possible,
            _ => BinPath::Absent,
        };
        let key = (path, language, bin);
        if !self.seen.insert(key) {
            return Ok(None);
        }
        let reading = if let Some(reading) = self.package.readings.get(&key) {
            Rc::clone(reading)
        } else {
            if !new_file {
                self.package.admit(bytes)?;
            }
            let search_path = SearchPath {
                bin,
                package_bin: Some(self.package.package_bin),
                zsh: language == Language::Zsh,
            };
            let output = self.package.measure(bytes, |budget| {
                budget
                    .add_input(bytes)
                    .expect("checked the file input limit");
                read_script(language, script.text, path, budget, search_path)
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

    fn skip(&mut self, path: &str, why: &'static str, edge: &Edge) {
        self.skip_with_reason(path, ReadFailure::unread(why), edge);
    }

    fn skip_with_reason(&mut self, path: &str, error: ReadFailure, edge: &Edge) {
        if matches!(edge.kind, EdgeKind::Source { .. }) {
            self.opaque_shell_loads.insert(edge.file.clone());
        }
        self.findings
            .files
            .skipped
            .push((path.into(), error.why.into()));
        self.findings.uncertain(error.reason, &edge.file, edge.line);
    }
}

fn source_functions<'a>(
    sources: &'a BTreeMap<String, BTreeSet<String>>,
    files: BTreeMap<&'a str, &'a ShellFacts>,
) -> BTreeMap<&'a str, Rc<BTreeSet<&'a str>>> {
    // Sourced files share the caller's shell. A script started as a separate
    // program has its own function definitions.
    let mut by_file = BTreeMap::new();
    let mut visited = BTreeSet::new();
    for root in sources.keys().map(String::as_str) {
        if !visited.insert(root) {
            continue;
        }
        let mut pending = vec![root];
        let mut component = Vec::new();
        let mut functions = BTreeSet::new();
        while let Some(file) = pending.pop() {
            component.push(file);
            if let Some(facts) = files.get(file) {
                functions.extend(facts.functions.iter().map(String::as_str));
            }
            for neighbor in sources[file].iter().map(String::as_str) {
                if visited.insert(neighbor) {
                    pending.push(neighbor);
                }
            }
        }
        let functions = Rc::new(functions);
        by_file.extend(
            component
                .into_iter()
                .map(|file| (file, Rc::clone(&functions))),
        );
    }
    by_file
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

impl From<&'static str> for ReadFailure {
    fn from(why: &'static str) -> Self {
        Self::unread(why)
    }
}

fn file_content(entry: &Entry) -> Content<'_> {
    if entry.bytes.contains(&0) {
        return Err("not a script");
    }
    let text = std::str::from_utf8(&entry.bytes).map_err(|_| "file is not UTF-8")?;
    let path = &entry.path;
    let extension = path
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase());
    let batch = matches!(extension.as_deref(), Some("bat" | "cmd"));
    let extensionless = extension.is_none();
    let extension = extension_language(path, extension.as_deref());
    let shebang = text.strip_prefix("#!").map(|_| {
        let line = text.lines().next().unwrap_or_default();
        shebang_engine(&line[2..], text)
    });
    Ok(Script {
        text,
        extension,
        extensionless,
        shebang,
        batch,
    })
}

fn extension_language(path: &str, extension: Option<&str>) -> Option<Language> {
    match extension {
        _ if python::is_python_file(path, "") => Some(Language::Python),
        _ if js::js_file(path, "") => Some(Language::JavaScript),
        Some("zsh") => Some(Language::Zsh),
        Some(ext) if launch::shell_name(ext) => Some(Language::Shell),
        _ => None,
    }
}

pub(super) fn is_bin_script(entry: &Entry) -> bool {
    let path = &entry.path;
    let extension = path
        .rsplit_once('.')
        .map(|(_, suffix)| suffix.to_ascii_lowercase());
    let has_script_extension = extension_language(path, extension.as_deref()).is_some();
    if entry.kind == EntryKind::Symlink {
        return has_script_extension;
    }

    // Identify a shebang without reading a large file ahead of the reader's
    // budget. The reader still validates and reads the full script itself.
    let header = &entry.bytes[..entry.bytes.len().min(4096)];
    if header.contains(&0) {
        return false;
    }
    let text = match std::str::from_utf8(header) {
        Ok(text) => text,
        Err(error) if error.error_len().is_none() && header.len() < entry.bytes.len() => {
            std::str::from_utf8(&header[..error.valid_up_to()]).expect("validated UTF-8 prefix")
        }
        Err(_) => return false,
    };
    has_script_extension
        || text
            .lines()
            .next()
            .and_then(|line| line.strip_prefix("#!"))
            .is_some_and(|shebang| shebang_engine(shebang, text).is_some())
}

fn read_script(
    language: Language,
    text: &str,
    path: &str,
    budget: &mut Budget,
    search_path: SearchPath<'_>,
) -> ReadOutput {
    let mut output = match language {
        Language::Shell | Language::Zsh => {
            shell::read_admitted_shell_with_path(text, path, 1, budget, 0, search_path)
        }
        Language::Python => python::read_admitted_python(text, path, 1, budget, 0),
        Language::JavaScript => js::read_admitted_js(text, path, 1, budget, 0),
    };
    let unread = &output.findings.unfollowed;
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
    let shell = output
        .shell
        .observations
        .iter()
        .map(|item| size_of::<Observation>() + item.fact.name.len() + item.fact.file.len());
    let names = output
        .shell
        .variables
        .iter()
        .chain(&output.shell.functions)
        .chain(&output.shell.guards)
        .map(|name| size_of::<String>() + name.len());
    let arguments = output
        .shell
        .helper_arguments
        .iter()
        .flat_map(|(program, arguments)| {
            arguments
                .keys()
                .map(move |name| size_of::<Observation>() + program.len() + name.len())
        });
    // Replaying results costs work and copies output into each requesting part.
    // Count a small allocation as well as the stored bytes to bound that amplification.
    facts
        .chain(edges)
        .chain(unfollowed)
        .chain(shell)
        .chain(names)
        .chain(arguments)
        .fold(64, |steps, bytes| {
            steps.saturating_add(bytes.saturating_mul(16))
        })
}

fn python_native_module(path: &str) -> Option<String> {
    if !path.ends_with(".so") && !path.ends_with(".pyd") {
        return None;
    }
    let (directory, file) = path.rsplit_once('/').unwrap_or(("", path));
    let (module, _) = file.split_once('.')?;
    if module == "__init__" {
        Some(directory.into())
    } else if directory.is_empty() {
        Some(module.into())
    } else {
        Some(format!("{directory}/{module}"))
    }
}

fn python_site_package(path: &str) -> Option<&str> {
    let (_, package) = path
        .strip_prefix("site-packages/")
        .map(|rest| ("", rest))
        .or_else(|| path.split_once("/site-packages/"))
        .or_else(|| path.split_once("/dist-packages/"))?;
    package
        .split(['/', '.'])
        .next()
        .filter(|name| !name.is_empty())
}

fn package_directory(cwd: &str) -> Option<String> {
    if matches!(
        cwd,
        "${CLAUDE_PLUGIN_ROOT}" | "${PLUGIN_ROOT}" | "$CLAUDE_PLUGIN_ROOT" | "$PLUGIN_ROOT"
    ) {
        return Some(String::new());
    }
    let path = package_root_path(cwd)?;
    if path.contains(['$', '~']) {
        return None;
    }
    normalized_components("", path).map(|components| components.join("/"))
}

fn launch_bin(path: &str, directory: Option<&str>) -> BinPath {
    let first = path.split(':').next().unwrap_or_default();
    let path = if let Some(relative) = package_root_path(first) {
        normalize("", relative)
    } else {
        directory.and_then(|directory| normalize(directory, first))
    };
    if path.as_deref() == Some("bin") {
        BinPath::First
    } else {
        BinPath::Absent
    }
}

fn normalize(directory: &str, target: &str) -> Option<String> {
    let parts = normalized_components(directory, target)?;
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn normalized_components<'a>(directory: &'a str, target: &'a str) -> Option<Vec<&'a str>> {
    if target.starts_with('/') || target.contains(['\\', ':', '\0']) {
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
    Some(parts)
}

fn language(script: Script<'_>, kind: EdgeKind) -> Result<Language, ReadFailure> {
    if script.batch {
        let header = script.text.split('\n').next().unwrap_or_default();
        if matches!(header, ": << 'CMDBLOCK'" | ": << \"CMDBLOCK\"")
            && (shell_operand(kind)
                || matches!(
                    kind,
                    EdgeKind::Script { language: None, .. }
                        | EdgeKind::ScriptWithPath { language: None, .. }
                        | EdgeKind::Command
                ))
        {
            // Let the shell lexer consume the quoted heredoc and check its terminator.
            return Ok(Language::Shell);
        }
        return Err(ReadFailure::unread("language not read"));
    }
    let inferred = match kind {
        EdgeKind::Script {
            language: Some(language),
            ..
        }
        | EdgeKind::ScriptWithPath {
            language: Some(language),
            ..
        } => Some(language),
        EdgeKind::Source { zsh, .. } => Some(if zsh { Language::Zsh } else { Language::Shell }),
        EdgeKind::UnsupportedScript { .. } => None,
        EdgeKind::PythonImport { .. } | EdgeKind::PythonImportMember => Some(Language::Python),
        EdgeKind::JavaScriptImport | EdgeKind::JavaScriptPackage { .. } => (script.extensionless
            || script.extension == Some(Language::JavaScript))
        .then_some(Language::JavaScript),
        EdgeKind::Script { language: None, .. }
        | EdgeKind::ScriptWithPath { language: None, .. }
        | EdgeKind::Command => {
            if let Some(engine) = script.shebang {
                if let Some(extension) = script.extension
                    && Some(extension) != engine
                    && !(extension.is_shell() && engine.is_some_and(Language::is_shell))
                {
                    return Err(ReadFailure {
                        reason: Reason::RunsThroughAWrapper,
                        why: "shebang disagrees with the file extension",
                    });
                }
                engine
            } else {
                script.extension
            }
        }
    };
    inferred.ok_or_else(|| ReadFailure::unread("language not read"))
}

fn shell_operand(kind: EdgeKind) -> bool {
    matches!(
        kind,
        EdgeKind::Script {
            language: Some(Language::Shell | Language::Zsh),
            ..
        } | EdgeKind::ScriptWithPath {
            language: Some(Language::Shell | Language::Zsh),
            ..
        } | EdgeKind::Source { .. }
    )
}

fn shebang_engine(shebang: &str, text: &str) -> Option<Language> {
    if js::js_file("", text) {
        return Some(Language::JavaScript);
    }
    shell::shebang_interpreter(shebang)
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
        let package_bin = BTreeSet::new();
        let mut package = Package {
            files: BTreeMap::from([(entry.path.clone(), Some(&entry))]),
            package_bin: &package_bin,
            python_native: BTreeSet::new(),
            python_site_packages: BTreeSet::new(),
            contents: BTreeMap::new(),
            readings: BTreeMap::new(),
            loader_lines: BTreeMap::new(),
            reach: BTreeMap::new(),
            bytes_left: MAX_PACKAGE_INPUT_BYTES,
            steps_left: 1,
            exhausted: false,
        };
        let mut reader = Reader::new(&mut package, Rc::new(BTreeSet::from([entry.path.clone()])));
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

    #[test]
    fn following_an_edge_and_opening_a_file_each_spend_a_step() {
        let entry = Entry {
            path: "lib.py".into(),
            kind: EntryKind::File,
            bytes: Vec::new(),
        };
        let package_bin = BTreeSet::new();
        let mut package = Package {
            files: BTreeMap::from([(entry.path.clone(), Some(&entry))]),
            package_bin: &package_bin,
            python_native: BTreeSet::new(),
            python_site_packages: BTreeSet::new(),
            contents: BTreeMap::new(),
            readings: BTreeMap::new(),
            loader_lines: BTreeMap::new(),
            reach: BTreeMap::new(),
            bytes_left: MAX_PACKAGE_INPUT_BYTES,
            steps_left: 1,
            exhausted: false,
        };
        let mut reader = Reader::new(&mut package, Rc::new(BTreeSet::from([entry.path.clone()])));
        reader.follow(
            Edge {
                path: "lib".into(),
                file: "main.py".into(),
                line: 1,
                kind: EdgeKind::PythonImport { required: true },
            },
            "",
        );
        assert_eq!(
            reader.package.steps_left, 0,
            "following an edge must spend a step"
        );

        let ((_, edge), entry) = reader.pending.pop_first().unwrap();
        let error = reader.read_file(entry, edge.kind).err().unwrap();
        assert_eq!(
            error.reason,
            Reason::LimitReached,
            "opening a file must spend a step"
        );
        assert!(reader.package.contents.is_empty());
    }
}
