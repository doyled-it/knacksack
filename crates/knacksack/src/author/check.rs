use std::{
    collections::{BTreeMap, HashSet},
    env, fs,
    io::{self, Read},
    path::Path,
    process::{Command, ExitStatus, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use knacksack_index::code::read_parts;
use serde_json::Value;

use crate::{
    ExitCode,
    agents::{
        AdapterError,
        build::{inspect_exclusions, root_skill_file},
        parts::PartsError,
    },
    checksum::entries_from_dir,
    executable::{
        EntryFiles, ExecPart, ExecutableError, ExecutableParts, MANIFESTS, PartKind, Runs,
        executable_parts, runs,
    },
    lock::Lock,
    manifest::{
        self, Agent, Dependency, Manifest, Marketplace, MarketplaceLocation, MarketplacePlugin,
        MarketplaceRemote, Package, Powers, absolute_marketplace_path,
    },
    output::{
        code::{self, MarkdownShell, PartFindings, part_findings},
        diagnostic::Diagnostic,
        sanitize,
    },
    source::public_url,
    store::{Store, StoreEnv, cache_dir},
    sync::trust::{findings_part_name, locked_part_runs_on},
};

use super::{
    Generation, Kind, build, catalog::entries_by_name, claude, codex, detect::find_kind,
    generated::read_document, local_dependencies, optional, read_object, read_skill,
    relative_error, scan_components,
};

#[derive(Default)]
pub(crate) struct Findings {
    pub(crate) problems: Vec<Finding>,
    pub(crate) warnings: Vec<Finding>,
    pub(crate) plugins: usize,
    pub(crate) remote_plugins: usize,
    pub(crate) code: Option<Vec<PackageCode>>,
}

pub(crate) struct PackageCode {
    pub(crate) folder: Option<String>,
    pub(crate) name: String,
    pub(crate) parts: Vec<PartCode>,
    pub(crate) markdown_shell: Vec<MarkdownShell>,
}

pub(crate) struct PartCode {
    pub(crate) kind: PartKind,
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) path: String,
    pub(crate) findings: PartFindings,
    pub(crate) sandbox: crate::sandbox::part::States,
    pub(crate) address: Option<String>,
}

pub(crate) struct Finding {
    pub(crate) diagnostic: Diagnostic,
    pub(crate) plugin: Option<String>,
}

impl Findings {
    pub(crate) fn problem(&mut self, diagnostic: Diagnostic) {
        self.problems.push(Finding {
            diagnostic,
            plugin: None,
        });
    }

    pub(crate) fn warning(&mut self, diagnostic: Diagnostic) {
        self.warnings.push(Finding {
            diagnostic,
            plugin: None,
        });
    }
}

impl Finding {
    fn for_plugin(mut self, path: &str) -> Self {
        let directory = format!("`{path}`");
        let prefix = format!("{path}/");
        let includes_path = |text: &str| text.contains(&directory) || text.contains(&prefix);
        if !includes_path(&self.diagnostic.headline)
            && !self
                .diagnostic
                .causes
                .iter()
                .any(|cause| includes_path(cause))
        {
            self.diagnostic
                .headline
                .push_str(&format!(" in {directory}"));
        }
        self.plugin = Some(path.to_owned());
        self
    }
}

pub(crate) fn inspect(
    root: &Path,
    remote: bool,
    allow_project: bool,
    findings: &mut Findings,
) -> Result<Option<Kind>, Diagnostic> {
    let text = optional(fs::read_to_string(root.join("ks.toml"))).map_err(|error| {
        problem("cannot read ks.toml")
            .cause(error.to_string())
            .help("run ks check from the package or marketplace folder")
    })?;
    let manifest = text
        .as_deref()
        .map(manifest::parse)
        .transpose()
        .map_err(Diagnostic::from)?;
    let marketplace = manifest
        .as_ref()
        .is_some_and(|manifest| manifest.marketplace.is_some());
    let detection_error = |cause| {
        problem("cannot detect an authoring folder")
            .cause(cause)
            .help("run ks new --skill, ks new --plugin, or ks new --marketplace to create one")
    };
    let kind = find_kind(root, marketplace).map_err(|error| {
        if let Some(link) = error
            .get_ref()
            .and_then(|cause| cause.downcast_ref::<PartsError>())
        {
            root_skill_link_problem(root, manifest.as_ref(), link)
        } else {
            detection_error(relative_error(root, &error))
        }
    })?;
    let Some(kind) = kind else {
        let has_folder = manifest.as_ref().is_some_and(|manifest| {
            manifest
                .marketplaces
                .values()
                .any(|location| matches!(location, MarketplaceLocation::Path(_)))
        });
        if allow_project
            || has_folder
            || manifest
                .as_ref()
                .is_some_and(|manifest| manifest.package.is_none() && has_exclusions(manifest))
        {
            if let Some(manifest) = &manifest {
                for (name, entry) in &manifest.marketplaces {
                    if let MarketplaceLocation::Path(path) = entry
                        && absolute_marketplace_path(path)
                    {
                        findings.warning(
                            Diagnostic::warning(format!(
                                "the absolute path for marketplace `{name}` is machine specific"
                            ))
                            .cause(sanitize::text(path).into_owned()),
                        );
                    }
                }
                check_without(root, root, manifest, findings);
                if manifest
                    .powers_tables()
                    .any(|(_, _, entries)| !entries.is_empty())
                {
                    check_executable_powers(root, root, manifest, findings);
                }
            }
            return Ok(None);
        }
        return Err(detection_error(
            "nothing to check; expected a marketplace, plugin, or SKILL.md".into(),
        ));
    };
    let manifest = manifest.ok_or_else(|| {
        problem("cannot read ks.toml")
            .cause("the current folder has no ks.toml manifest")
            .help("add ks.toml to this folder")
    })?;
    check_without(root, root, &manifest, findings);
    let inherited = if kind == Kind::Marketplace || root.join(".git").exists() {
        BTreeMap::new()
    } else {
        local_dependencies::parent_marketplace(root, None)?
            .map_or_else(BTreeMap::new, |(_, parent)| parent.marketplaces)
    };
    warn_local_dependencies(root, &manifest, &inherited, findings);
    match kind {
        Kind::Skill => {
            let expected = root.file_name().unwrap_or_default().to_string_lossy();
            let skill =
                root_skill_file(root).map_err(|error| detection_error(error.to_string()))?;
            check_skill(
                root,
                skill.as_deref().unwrap_or("SKILL.md"),
                &expected,
                findings,
            );
            check_executable_powers(root, root, &manifest, findings);
        }
        Kind::Plugin => check_plugin(root, root, &manifest, true, findings),
        Kind::Marketplace => check_marketplace(
            root,
            manifest.marketplace.as_ref().expect("marketplace detected"),
            &manifest.marketplaces,
            remote,
            findings,
        ),
    }
    Ok(Some(kind))
}

fn warn_local_dependencies(
    root: &Path,
    manifest: &Manifest,
    inherited: &BTreeMap<String, MarketplaceLocation>,
    findings: &mut Findings,
) {
    for cause in local_dependencies::manifest_causes(root, manifest, inherited, false)
        .into_iter()
        .chain(local_dependencies::generated_causes(
            root, manifest, inherited,
        ))
    {
        findings.warning(Diagnostic::warning(cause).help(local_dependencies::HELP));
    }
}

fn has_exclusions(manifest: &Manifest) -> bool {
    manifest
        .dependencies
        .values()
        .any(|dep| matches!(dep, Dependency::Table(spec) if !spec.without.is_empty()))
}

fn check_without(root: &Path, report_root: &Path, manifest: &Manifest, findings: &mut Findings) {
    if !has_exclusions(manifest) {
        return;
    }
    let mut local = None;
    let manifest_path = build::relative_path(report_root, &root.join("ks.toml"));
    for (name, dependency) in &manifest.dependencies {
        let Dependency::Table(spec) = dependency else {
            continue;
        };
        if spec.without.is_empty() {
            continue;
        }
        let package = if let Some(path) = &spec.path {
            root.join(path)
        } else {
            let (lock, store) = local.get_or_insert_with(|| {
                let lock = fs::read_to_string(root.join("ks.lock"))
                    .ok()
                    .and_then(|text| Lock::parse(&text).ok());
                let store = cache_dir(&StoreEnv::from_process())
                    .ok()
                    .and_then(|cache| Store::open(cache).ok());
                (lock, store)
            });
            let Some(package) = lock
                .as_ref()
                .and_then(|lock| lock.packages.iter().find(|package| &package.name == name))
            else {
                continue;
            };
            let Some(store) = store
                .as_ref()
                .filter(|store| store.contains(&package.checksum))
            else {
                continue;
            };
            store.tree_path(&package.checksum)
        };
        let (unmatched, files) = match inspect_exclusions(&package, &spec.without) {
            Ok(audit) => audit,
            Err(error) => {
                findings.warning(
                    Diagnostic::warning(format!(
                        "cannot check exclusions for `{name}` in `{manifest_path}`"
                    ))
                    .cause(
                        error
                            .to_string()
                            .replace(&format!("{}/", package.display()), ""),
                    ),
                );
                continue;
            }
        };
        for selector in &unmatched {
            findings.warning(Diagnostic::warning(format!(
                "`{selector}` matches no part of `{name}` in `{manifest_path}`"
            )));
        }
        for file in files {
            let path = package.join(&file);
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            for selector in spec
                .without
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
            {
                if !unmatched.contains(&selector.as_str()) && names_exclusion(&text, selector) {
                    let path = if path.starts_with(report_root) {
                        build::relative_path(report_root, &path)
                    } else {
                        file.display().to_string()
                    };
                    findings.warning(Diagnostic::warning(format!(
                        "`{path}` in `{name}` refers to excluded part `{selector}`"
                    )));
                }
            }
        }
    }
}

fn names_exclusion(text: &str, selector: &str) -> bool {
    let token = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '/' | ':' | '.');
    if matches!(selector, "hooks" | "agents" | "commands") {
        let prefix = format!("{selector}/");
        return text.match_indices(&prefix).any(|(index, _)| {
            let before = text[..index].chars().next_back();
            let after = text[index + prefix.len()..].chars().next();
            before.is_none_or(|c| c == '/' || !token(c))
                && after.is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '-'))
        });
    }
    let names = |name: &str| {
        text.match_indices(name).any(|(index, _)| {
            let before = text[..index].chars().next_back();
            let after = text[index + name.len()..].chars().next();
            !before.is_some_and(token) && !after.is_some_and(token)
        })
    };
    names(selector)
        || selector
            .strip_prefix("mcp:")
            .is_some_and(|server| text.contains(&format!("mcp__{server}__")))
        || selector.starts_with("skills/") && names(&format!("{selector}/SKILL.md"))
        || selector.strip_prefix("hook:").is_some_and(names)
}

#[cfg(test)]
#[test]
fn bare_exclusion_selectors_require_a_path() {
    for selector in ["commands", "agents", "hooks"] {
        assert!(!names_exclusion(
            &format!("Use {selector} with care."),
            selector
        ));
        assert!(names_exclusion(
            &format!("Read `{selector}/sample.md`."),
            selector
        ));
        assert!(!names_exclusion(&format!("Read `{selector}/`."), selector));
    }
    for selector in ["skills/example", "mcp:server", "hook:session_start"] {
        assert!(names_exclusion(&format!("Use `{selector}`."), selector));
    }
}

fn check_skill(root: &Path, path: &str, expected: &str, findings: &mut Findings) {
    match read_skill(&root.join(path)) {
        Ok(skill) if skill.name == expected => {}
        Ok(skill) => findings.problem(
            problem(format!("skill name does not match its folder in `{path}`"))
                .cause(format!("found `{}`, expected `{expected}`", skill.name))
                .help(format!(
                    "set the frontmatter name to `{expected}` in `{path}`"
                )),
        ),
        Err(error) => findings.problem(
            problem(format!("invalid skill metadata in `{path}`"))
                .cause(relative_error(root, &error))
                .help(format!(
                    "set a single-line name and description in `{path}` frontmatter"
                )),
        ),
    }
}

fn check_plugin(
    root: &Path,
    report_root: &Path,
    manifest: &Manifest,
    check_metadata: bool,
    findings: &mut Findings,
) {
    if let Err(error) = root_skill_file(root)
        && error.is_symlink()
    {
        findings.problem(root_skill_link_problem(root, Some(manifest), &error));
        return;
    }
    let relative = |path: &str| build::relative_path(report_root, &root.join(path));
    let manifest_path = relative("ks.toml");
    match scan_components(root) {
        Ok(components) => {
            for name in &components.skills {
                let path = relative(&format!("skills/{name}/SKILL.md"));
                check_skill(report_root, &path, name, findings);
            }
            check_executable_powers(root, report_root, manifest, findings);
        }
        Err(error) => findings.problem(
            problem("cannot read plugin components")
                .cause(relative_error(report_root, &error))
                .help("repair the indicated plugin component and run ks check again"),
        ),
    }
    if check_metadata {
        for path in [claude::PLUGIN_FILE, codex::PLUGIN_FILE] {
            check_plugin_metadata(root, path, manifest.package.as_ref(), findings);
        }
    }

    let targets = targeted_agents(manifest);
    if targets.contains(&Agent::Codex) && root.join("agents").is_dir() {
        let cause = if root == report_root {
            "the plugin contains an agents/ directory".to_owned()
        } else {
            format!("the plugin contains a `{}/` directory", relative("agents"))
        };
        use crate::agents::{parts, support::loadable};
        let mut diagnostic = match parts::parse(root) {
            Ok(parts) if parts.agents.is_empty() => {
                Diagnostic::note("the plugin's agents/ directory has no agent definitions")
            }
            Ok(parts) if loadable(Agent::Codex, root, &parts) => Diagnostic::note(
                "agent definitions are used by Claude Code only; the plugin still installs on Codex",
            ),
            Ok(_) => Diagnostic::warning("agents are ignored on Codex"),
            Err(_) => Diagnostic::note("agents/ can only be used by Claude Code")
                .cause("the plugin's components could not be read"),
        }.cause(cause);
        if !diagnostic.is_note && targets.contains(&Agent::Claude) {
            diagnostic = diagnostic.help(format!(
                "set agents = [\"claude\"] under [package] in {manifest_path}"
            ));
        }
        findings.warning(diagnostic);
    }
}

fn root_skill_link_problem(
    root: &Path,
    manifest: Option<&Manifest>,
    error: &PartsError,
) -> Diagnostic {
    let folder = root.file_name().unwrap_or_default().to_string_lossy();
    let name = manifest
        .and_then(|manifest| manifest.package.as_ref())
        .map_or(folder.as_ref(), |package| package.name.as_str());
    AdapterError::invalid_package(name, error).into()
}

fn targeted_agents(manifest: &Manifest) -> Vec<Agent> {
    let package_targets = manifest
        .package
        .as_ref()
        .and_then(|package| package.agents.as_ref());
    [Agent::Claude, Agent::Codex]
        .into_iter()
        .filter(|agent| {
            package_targets
                .into_iter()
                .chain(manifest.agents.as_ref())
                .all(|agents| agents.contains(agent))
        })
        .collect()
}

fn check_executable_powers(
    root: &Path,
    report_root: &Path,
    manifest: &Manifest,
    findings: &mut Findings,
) {
    let manifest_path = build::relative_path(report_root, &root.join("ks.toml"));
    let loader_problem = |error| {
        problem(format!(
            "cannot inspect executable parts in `{manifest_path}`"
        ))
        .cause(error)
        .help("repair the indicated executable loader and run ks check again")
    };
    let entries = match entries_from_dir(root) {
        Ok(entries) => entries,
        Err(error) => {
            findings.problem(loader_problem(relative_error(report_root, &error)));
            return;
        }
    };
    let selection = match executable_parts(&entries, &EntryFiles::new(&entries)) {
        Ok(selection) => selection,
        // The plugin metadata check or marketplace build already reports this parse error.
        Err(ExecutableError::Loader { path, .. })
            if MANIFESTS.contains(&path.as_str()) && read_object(&root.join(&path)).is_err() =>
        {
            return;
        }
        Err(error) => {
            findings.problem(loader_problem(error.to_string()));
            return;
        }
    };
    let targets = targeted_agents(manifest);
    for (kind, section, declarations) in manifest.powers_tables() {
        check_powers(
            kind,
            section,
            &manifest_path,
            declarations,
            &selection,
            &targets,
            findings,
        );
    }
    if let Some(code) = &mut findings.code {
        let kind = crate::agents::build::package_kind(|path| {
            let path = crate::checksum::fold_package_path(path);
            entries.iter().any(|entry| {
                crate::checksum::fold_package_path(&entry.path) == path
                    && entry.kind != crate::checksum::EntryKind::Symlink
            })
        });
        let markdown_shell =
            code::markdown_shell(&entries, kind, targets.contains(&Agent::Claude), &[]);
        let requested: Vec<_> = selection
            .parts
            .iter()
            .filter(|part| {
                targets
                    .iter()
                    .any(|&agent| locked_part_runs_on(part, agent))
            })
            .collect();
        if !requested.is_empty() || !markdown_shell.is_empty() {
            let parts = requested
                .iter()
                .zip(read_parts(&entries, &selection, &requested))
                .map(|(part, findings)| {
                    use crate::sandbox::{
                        capability::Capability,
                        part::{self, Launch, Run, States},
                    };
                    let capability = Capability::detect();
                    let table = manifest
                        .powers_table(part.kind.into())
                        .get(&part.id)
                        .map(crate::manifest::Powers::table);
                    let sandbox = States(
                        targets
                            .iter()
                            .copied()
                            .filter(|&agent| locked_part_runs_on(part, agent))
                            .map(|agent| {
                                (
                                    agent.as_str(),
                                    part::state(
                                        capability,
                                        Run::On,
                                        Launch::for_part(part, agent),
                                        table.as_ref(),
                                    ),
                                )
                            })
                            .collect(),
                    );
                    PartCode {
                        kind: part.kind,
                        id: part.id.clone(),
                        label: findings_part_name(part),
                        path: part.definition_path.clone(),
                        findings: part_findings(part, findings),
                        sandbox,
                        address: part::agent_address(part).map(str::to_owned),
                    }
                })
                .collect();
            let folder = (root != report_root).then(|| build::relative_path(report_root, root));
            let name = manifest.package.as_ref().map_or_else(
                || {
                    root.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                },
                |package| package.name.clone(),
            );
            code.push(PackageCode {
                folder,
                name,
                parts,
                markdown_shell,
            });
        }
    }
}

fn part_runs_on_targets(part: &ExecPart, targets: &[Agent]) -> bool {
    targets
        .iter()
        .any(|&agent| runs(agent, part.source) == Runs::Yes)
}

fn check_powers(
    kind: crate::lock::ApprovalKind,
    section: &str,
    manifest_path: &str,
    declarations: &BTreeMap<String, Powers>,
    selection: &ExecutableParts,
    targets: &[Agent],
    findings: &mut Findings,
) {
    use crate::lock::ApprovalKind;
    let component = match kind {
        ApprovalKind::Hook => "hook",
        ApprovalKind::Mcp => "MCP server",
        ApprovalKind::Lsp => "language server",
        ApprovalKind::Monitor => "monitor",
        ApprovalKind::Module => "module",
        ApprovalKind::Setting => "status line",
    };
    let matches_kind = |part: &crate::executable::ExecPart| ApprovalKind::from(part.kind) == kind;
    let mut detected: Vec<_> = selection
        .parts
        .iter()
        .filter(|part| matches_kind(part) && part_runs_on_targets(part, targets))
        .map(|part| part.id.as_str())
        .collect();
    detected.sort_unstable();
    for &name in &detected {
        if !declarations.contains_key(name) {
            let table = toml_edit::Key::new(name);
            findings.warning(
                Diagnostic::warning(format!("Powers for {component} `{name}` are undeclared. It is treated as able to read and write anything."))
                    .help(format!("add `[{section}.{table}]` in `{manifest_path}` with fs, net, env, and exec permissions")),
            );
        }
    }
    for name in declarations.keys() {
        if detected.binary_search(&name.as_str()).is_err() {
            let table = toml_edit::Key::new(name);
            let real = if detected.is_empty() {
                "none".to_owned()
            } else {
                detected
                    .iter()
                    .map(|id| format!("`{id}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let mut diagnostic = problem(format!(
                "powers table `[{section}.{table}]` in `{manifest_path}` has no matching {component}"
            ));
            if let Some(part) = selection
                .parts
                .iter()
                .find(|part| matches_kind(part) && part.id == *name)
            {
                let reason = match targets {
                    [agent] => match runs(*agent, part.source) {
                        Runs::No(reason) => reason,
                        Runs::Yes => unreachable!("a runnable part would have matched"),
                    },
                    [] => "the manifest targets no agents",
                    _ => "no supported agent runs this part",
                };
                diagnostic = diagnostic.cause(reason);
            }
            findings.problem(
                diagnostic
                    .cause(format!("real {component} IDs: {real}"))
                    .help(format!(
                        "remove the table or correct the component name in `{manifest_path}`"
                    )),
            );
        }
    }
}

fn check_plugin_metadata(
    root: &Path,
    path: &str,
    package: Option<&Package>,
    findings: &mut Findings,
) {
    let file = root.join(path);
    let fix = "edit the file or run ks marketplace build from the marketplace root";
    match read_object(&file) {
        Ok(Some(document)) => {
            let name = package.map(|package| package.name.as_str());
            let version = package.map(|package| package.version.to_string());
            for (key, expected) in [("name", name), ("version", version.as_deref())] {
                let value = document
                    .get(key)
                    .and_then(serde_json::Value::as_str)
                    .filter(|value| !value.trim().is_empty());
                match (value, expected) {
                    (Some(actual), Some(expected)) if actual != expected => findings.problem(
                        problem(format!("plugin metadata in `{path}` differs from ks.toml"))
                            .cause(format!("`{key}` is `{actual}`, expected `{expected}`"))
                            .help(fix),
                    ),
                    (None, _) => findings.problem(
                        problem(format!("invalid plugin metadata in `{path}`"))
                            .cause(format!("expected a non-empty string at `{key}`"))
                            .help(fix),
                    ),
                    _ => {}
                }
            }
        }
        Ok(None) if file.parent().is_some_and(Path::is_dir) => findings.problem(
            problem(format!("missing plugin metadata `{path}`"))
                .help("create the file with the package name and version, or run ks marketplace build from the marketplace root"),
        ),
        Ok(None) => {}
        Err(error) => findings.problem(
            problem(format!("invalid plugin metadata in `{path}`"))
                .cause(relative_error(root, &error))
                .help(fix),
        ),
    }
}

fn check_marketplace(
    root: &Path,
    marketplace: &Marketplace,
    inherited: &BTreeMap<String, MarketplaceLocation>,
    probe: bool,
    findings: &mut Findings,
) {
    for file in [claude::MARKETPLACE_FILE, codex::MARKETPLACE_FILE] {
        let Ok(Some(document)) = read_document(&root.join(file)) else {
            continue;
        };
        for (name, entry) in entries_by_name(document.get("plugins")) {
            if entry
                .get("source")
                .and_then(|source| source.get("source"))
                .and_then(Value::as_str)
                == Some("git")
            {
                findings.warning(Diagnostic::warning(format!(
                    "catalog entry `{}` uses source kind `git`, which is rejected when published",
                    sanitize::text(name)
                )).cause(file).help("use source kind `url` for a Git repository"));
            }
        }
    }
    let plan = build::prepare_marketplace(root, marketplace);
    let catalog_path = root.join(claude::MARKETPLACE_FILE);
    let catalog = plan
        .files
        .iter()
        .find(|file| file.path() == catalog_path)
        .and_then(|_| read_document(&catalog_path).ok().flatten());
    let catalog_entries = entries_by_name(
        catalog
            .as_ref()
            .and_then(|document| document.get("plugins")),
    );
    if probe {
        let remotes = marketplace
            .plugin
            .iter()
            .filter(|entry| matches!(entry, MarketplacePlugin::Remote(_)))
            .count();
        crate::progress::phase("Probing remote plugins", Some(remotes));
    }
    for entry in &marketplace.plugin {
        match entry {
            MarketplacePlugin::Local { .. } => findings.plugins += 1,
            MarketplacePlugin::Remote(remote) => {
                findings.remote_plugins += 1;
                check_remote_pins(remote, findings);
                if probe {
                    crate::progress::step(&remote.name);
                    if let Err(error) = probe_remote(root, remote, findings) {
                        findings.problem(error);
                    }
                }
            }
        }
    }
    if plan.problems.is_empty() {
        let stale: Vec<_> = plan
            .files
            .iter()
            .filter(|file| file.generation() == Generation::Written)
            .map(|file| build::relative_path(root, file.path()))
            .collect();
        if !stale.is_empty() {
            findings.problem(build::stale_diagnostic(&stale));
        }
    }
    for (plugin, diagnostic) in plan.problems {
        let mut finding = Finding {
            diagnostic,
            plugin: None,
        };
        if let Some(path) = plugin {
            finding = finding.for_plugin(&path);
        }
        findings.problems.push(finding);
    }
    for (path, manifest) in plan.plugins {
        let mut plugin = Findings {
            code: findings.code.as_ref().map(|_| Vec::new()),
            ..Findings::default()
        };
        let directory = root.join(&path);
        let package = manifest
            .package
            .as_ref()
            .expect("listed plugin has a package");
        if let Some(entry) = catalog_entries.get(package.name.as_str()) {
            check_catalog_dependencies(
                &directory,
                &package.name,
                entry.get("dependencies"),
                &mut plugin,
            );
        }
        // The build plan already compares the generated plugin metadata.
        check_without(&directory, root, &manifest, &mut plugin);
        warn_local_dependencies(&directory, &manifest, inherited, &mut plugin);
        check_plugin(&directory, root, &manifest, false, &mut plugin);
        findings.problems.extend(
            plugin
                .problems
                .into_iter()
                .map(|entry| entry.for_plugin(&path)),
        );
        findings.warnings.extend(
            plugin
                .warnings
                .into_iter()
                .map(|entry| entry.for_plugin(&path)),
        );
        if let (Some(code), Some(plugin_code)) = (&mut findings.code, plugin.code) {
            code.extend(plugin_code);
        }
    }
}

fn check_catalog_dependencies(
    root: &Path,
    name: &str,
    catalog: Option<&Value>,
    findings: &mut Findings,
) {
    let Ok(document) = read_document(&root.join(claude::PLUGIN_FILE)) else {
        return;
    };
    let plugin = document
        .as_ref()
        .and_then(|document| document.get("dependencies"));
    let matches = match (
        catalog.and_then(Value::as_array),
        plugin.and_then(Value::as_array),
    ) {
        (Some(catalog), Some(plugin)) => {
            catalog.iter().collect::<HashSet<_>>() == plugin.iter().collect::<HashSet<_>>()
        }
        _ => catalog == plugin,
    };
    if !matches {
        let display = |value: Option<&Value>| {
            value.map_or_else(
                || "absent".to_owned(),
                |value| sanitize::text(&value.to_string()).into_owned(),
            )
        };
        findings.warning(
            Diagnostic::warning(format!(
                "catalog dependencies differ from plugin.json for `{name}`"
            ))
            .cause(format!("catalog dependencies: {}", display(catalog)))
            .cause(format!("plugin.json dependencies: {}", display(plugin)))
            .help("edit the entry or plugin.json so they match"),
        );
    }
}

fn check_remote_pins(remote: &MarketplaceRemote, findings: &mut Findings) {
    let name = &remote.name;
    if remote.unpinned {
        findings.warning(
            Diagnostic::warning(format!("remote plugin `{name}` follows the default branch"))
                .cause("`unpinned = true` in ks.toml")
                .help("replace `unpinned` with `rev` to pin the commit"),
        );
    } else if remote.tag.is_some() && remote.rev.is_none() {
        findings.warning(
            Diagnostic::warning(format!("a tag can move for remote plugin `{name}`"))
                .help("add rev for a reproducible pin"),
        );
    }
}

fn probe_remote(
    root: &Path,
    remote: &MarketplaceRemote,
    findings: &mut Findings,
) -> Result<(), Diagnostic> {
    let name = &remote.name;
    let url = public_url(&remote.git);
    let failure = |reason: String| {
        problem(format!(
            "could not reach Git repository for remote plugin `{name}`"
        ))
        .cause(format!("`{url}`: {reason}"))
        .help("check the Git URL, network access and Git credentials, then rerun ks check --remote")
    };
    let mut command = Command::new("git");
    command
        .current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .args(["ls-remote", "--", &remote.git]);
    if env::var_os("GIT_SSH_COMMAND").is_none() && env::var_os("GIT_SSH").is_none() {
        command.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
    }
    let (status, stdout) = git_probe_output(&mut command)
        .map_err(|error| failure(format!("git ls-remote {error}")))?;
    if !status.success() {
        return Err(failure(format!("git ls-remote failed with {status}")));
    }

    let output = String::from_utf8_lossy(&stdout);
    let refs = || output.lines().filter_map(|line| line.split_once('\t'));
    if let Some(rev) = &remote.rev
        && !refs().any(|(hash, _)| hash == rev)
    {
        findings.warning(
            Diagnostic::warning(format!("could not confirm rev for remote plugin `{name}`"))
                .cause(format!("`{url}` does not advertise `{rev}` as a ref tip"))
                .help("verify that the commit exists in the remote repository"),
        );
    }
    if let Some(tag) = &remote.tag {
        let reference = format!("refs/tags/{tag}");
        let peeled = format!("{reference}^{{}}");
        let find =
            |reference: &str| refs().find_map(|(hash, found)| (found == reference).then_some(hash));
        let commit = find(&peeled).or_else(|| find(&reference)).ok_or_else(|| {
            problem(format!("could not find tag for remote plugin `{name}`"))
                .cause(format!("`{url}` does not advertise tag `{tag}`"))
                .help("check the tag name and push the tag if it only exists locally")
        })?;
        if let Some(rev) = &remote.rev
            && commit != rev
        {
            findings.warning(
                Diagnostic::warning(format!(
                    "tag points to a different commit than rev for remote plugin `{name}`"
                ))
                .cause(format!("tag `{tag}` at `{url}` does not point to `{rev}`"))
                .help("choose a matching tag and rev, or remove the tag to pin only the rev"),
            );
        }
    }
    Ok(())
}

fn git_probe_output(command: &mut Command) -> io::Result<(ExitStatus, Vec<u8>)> {
    crate::progress::git(Some("ls-remote"));
    const TIMEOUT: Duration = Duration::from_secs(30);
    let timed_out = || {
        io::Error::new(
            io::ErrorKind::TimedOut,
            format!("timed out after {} seconds", TIMEOUT.as_secs()),
        )
    };
    let start = Instant::now();
    let mut child = command
        .stdout(Stdio::piped())
        // Git can echo credentials from URLs, redirects, or local URL rewrites.
        .stderr(Stdio::null())
        .spawn()?;
    let mut stdout = child.stdout.take().expect("Git stdout is piped");
    let (send, receive) = mpsc::sync_channel(1);
    let remaining = || TIMEOUT.saturating_sub(start.elapsed());
    let result = (|| {
        // Drain stdout while Git runs, so a large ref list cannot fill the pipe.
        thread::Builder::new().spawn(move || {
            let mut bytes = Vec::new();
            let _ = send.send(stdout.read_to_end(&mut bytes).map(|_| bytes));
        })?;
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            let left = remaining();
            if left.is_zero() {
                return Err(timed_out());
            }
            thread::sleep(left.min(Duration::from_millis(20)));
        };
        if !status.success() {
            return Ok((status, Vec::new()));
        }
        let bytes = receive
            .recv_timeout(remaining())
            .map_err(|error| match error {
                mpsc::RecvTimeoutError::Timeout => timed_out(),
                mpsc::RecvTimeoutError::Disconnected => {
                    io::Error::other("could not read Git output")
                }
            })??;
        Ok((status, bytes))
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

fn problem(headline: impl Into<String>) -> Diagnostic {
    Diagnostic::new(headline, ExitCode::Failure)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        checksum::{Entry, EntryKind},
        lock::ApprovalKind,
    };

    #[test]
    fn check_rejects_a_powers_table_for_a_part_no_supported_agent_runs() {
        let entries = [Entry {
            path: "agents/fixture.md".into(),
            kind: EntryKind::File,
            bytes: b"---\nhooks: {PreToolUse: [{hooks: [{command: fixture}]}]}\n---\n".to_vec(),
        }];
        let selection = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
        let manifest = manifest::parse("[hooks.\"agents/fixture.md:pre_tool_use:0:0\"]").unwrap();
        let mut findings = Findings::default();
        check_powers(
            ApprovalKind::Hook,
            "hooks",
            "ks.toml",
            &manifest.hooks,
            &selection,
            &[Agent::Claude, Agent::Codex],
            &mut findings,
        );
        assert!(findings.warnings.is_empty());
        assert_eq!(findings.problems.len(), 1);
        assert_eq!(
            findings.problems[0].diagnostic.causes,
            ["no supported agent runs this part", "real hook IDs: none"]
        );
    }
}
