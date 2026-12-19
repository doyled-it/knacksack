use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
};

use crate::{
    agents::{
        Adapter, Agent, AgentEnv, NativePlugin, NativeScope, NativeSource, ScopeId,
        marker::OwnedPackage, version::tested_versions,
    },
    output::diagnostic::Diagnostic,
    source::SourceId,
};

use super::{Doctor, Finding, NativeDuplicate, Selected, Severity, ks, shell_arg};

pub(super) fn settings_paths(env: &AgentEnv, agent: Agent, project: Option<&Path>) -> Vec<PathBuf> {
    match agent {
        Agent::Claude => std::iter::once(env.claude_dir().join("settings.json"))
            .chain(project.into_iter().flat_map(|root| {
                [
                    root.join(".claude/settings.json"),
                    root.join(".claude/settings.local.json"),
                ]
            }))
            .collect(),
        Agent::Codex => std::iter::once(env.codex_dir().join("config.toml"))
            .chain(project.map(|root| root.join(".codex/config.toml")))
            .collect(),
    }
}

pub(super) fn settings_issue(path: &Path, agent: Agent) -> Option<Diagnostic> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
        Err(error) => return Some(invalid_settings(path, agent, error)),
    };
    let parse = match agent {
        Agent::Claude => serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&text)
            .map(|_| ())
            .map_err(|error| error.to_string()),
        Agent::Codex => text
            .parse::<toml_edit::DocumentMut>()
            .map(|_| ())
            .map_err(|error| error.to_string()),
    };
    parse
        .err()
        .map(|error| invalid_settings(path, agent, error))
}

fn invalid_settings(path: &Path, agent: Agent, error: impl std::fmt::Display) -> Diagnostic {
    Diagnostic::problem(format!("cannot read {} settings", agent.display_name()))
        .cause(format!("`{}` {error}", path.display()))
        .help(format!("correct `{}` and run `ks doctor`", path.display()))
}

pub(super) fn enable(agent: Agent, plugin: &str, scope: &str) -> String {
    match agent {
        Agent::Claude => format!(
            "`claude plugin enable {} --scope {scope}`",
            shell_arg(plugin)
        ),
        Agent::Codex => format!(
            "set `plugins.{plugin:?}.enabled = true` in the Codex config.toml for this scope"
        ),
    }
}

pub(super) fn collect(
    doctor: &Doctor<'_>,
    adapter: &dyn Adapter,
    selected: Option<&Selected<'_>>,
    findings: &mut Vec<Finding>,
    versions: &mut Vec<String>,
) {
    let env = doctor.env;
    let agent = adapter.agent();
    let selected_scope = selected.map(|selected| &selected.session.scope);
    let selected_project = selected_scope.and_then(ScopeId::root);
    let settings: BTreeMap<_, _> = settings_paths(env, agent, selected_project)
        .into_iter()
        .map(|path| {
            let error = settings_issue(&path, agent);
            (path, error)
        })
        .collect();
    for diagnostic in settings.values().flatten() {
        findings.push(Finding::new(
            "settings_unparsable",
            Severity::Problem,
            Some(agent),
            None,
            diagnostic.clone(),
        ));
    }
    if !env.has_executable(agent.as_str()) {
        return;
    }
    match adapter.detect(env) {
        Ok(detection) => {
            let raw = detection.raw_version.trim();
            let installed = match detection.version {
                Some(version) => version.to_string(),
                None if raw.is_empty() => "unknown".into(),
                None => raw.to_owned(),
            };
            let coverage = if detection.support.covered() {
                ""
            } else {
                ", not covered"
            };
            versions.push(format!(
                "{} {installed} (tested {}{coverage})",
                agent.display_name(),
                tested_versions(agent),
            ));
        }
        Err(error) => findings.push(Finding::new(
            "agent_version_unchecked",
            Severity::Warning,
            Some(agent),
            None,
            error.into(),
        )),
    }
    let native = match adapter.list_native(env) {
        Ok(native) => native,
        Err(error) => {
            findings.push(Finding::new(
                "native_inventory_failed",
                Severity::Warning,
                Some(agent),
                None,
                error.into(),
            ));
            return;
        }
    };
    if let Some(note) = native.remote_catalog_note() {
        findings.push(Finding::new(
            "native_inventory_note",
            Severity::Note,
            Some(agent),
            None,
            Diagnostic::note(note),
        ));
    }
    findings.extend(native.warnings.into_iter().map(|diagnostic| {
        Finding::new(
            "native_inventory_warning",
            Severity::Warning,
            Some(agent),
            None,
            diagnostic,
        )
    }));
    native_plugins(agent, &native.plugins, doctor, findings);
    let mut checked_other_projects = BTreeMap::new();
    for plugin in native.plugins.iter().filter(|plugin| !plugin.enabled) {
        let root = plugin
            .project
            .as_deref()
            .filter(|root| root.is_absolute() && root.is_dir());
        let valid = settings_paths(env, agent, root).into_iter().all(|path| {
            if let Some(issue) = settings.get(&path) {
                return issue.is_none();
            }
            *checked_other_projects
                .entry(path)
                .or_insert_with_key(|path| {
                    if let Some(issue) = settings_issue(path, agent) {
                        findings.push(Finding::new(
                            "settings_unparsable",
                            Severity::Problem,
                            Some(agent),
                            None,
                            issue,
                        ));
                        false
                    } else {
                        true
                    }
                })
        });
        if valid {
            findings.push(Finding::new(
                "disabled",
                Severity::Warning,
                Some(agent),
                None,
                Diagnostic::warning(format!(
                    "{} is disabled in {}",
                    plugin.key,
                    agent.display_name()
                ))
                .cause(plugin.project.as_ref().map_or_else(
                    || plugin.scope.as_str().to_string(),
                    |project| project.display().to_string(),
                ))
                .help(enable(agent, &plugin.key, plugin.scope.as_str())),
            ));
        }
    }
    let owned: Vec<_> = adapter
        .scopes(env)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|scope| {
            adapter
                .owned(env, &scope)
                .ok()
                .flatten()
                .map(|owner| (scope, owner))
        })
        .collect();
    if doctor.verbose {
        let occupied: BTreeSet<_> = native
            .plugins
            .iter()
            .map(|plugin| plugin.marketplace.as_str())
            .chain(
                owned
                    .iter()
                    .filter(|(_, owner)| !owner.packages.is_empty() || owner.pending.is_some())
                    .map(|(_, owner)| owner.marketplace.as_str()),
            )
            .collect();
        stale_marketplaces(adapter, env, &occupied, findings);
    }
    for (scope, owner) in &owned {
        if scope.root().is_some() && selected_scope != Some(scope) {
            continue;
        }
        for package in &owner.packages {
            for native in native.plugins.iter().filter(|native| {
                native.name == package.name
                    && (native.scope == NativeScope::User
                        || native
                            .project
                            .as_deref()
                            .is_some_and(|path| Some(path) == scope.root().or(selected_project)))
            }) {
                native_duplicate(doctor, adapter, scope, package, native, findings);
            }
        }
    }
    if let Some(project_scope) = selected_scope.filter(|scope| scope.root().is_some()) {
        let global = owned.iter().find(|(scope, _)| scope.root().is_none());
        let project = owned.iter().find(|(scope, _)| scope == project_scope);
        if let (Some((_, global)), Some((_, project))) = (global, project) {
            scoped_duplicates(
                doctor,
                agent,
                project_scope,
                &project.packages,
                &global.packages,
                findings,
            );
        }
    }
}

fn native_plugins(
    agent: Agent,
    plugins: &[NativePlugin],
    doctor: &Doctor<'_>,
    findings: &mut Vec<Finding>,
) {
    if plugins.is_empty() {
        return;
    }
    let count = plugins.len();
    let mut diagnostic = Diagnostic::warning(format!(
        "{count} {} {} installed outside ks",
        agent.display_name(),
        if count == 1 { "plugin" } else { "plugins" }
    ))
    .help("`ks adopt --dry-run` or `ks adopt -g --dry-run` for user installations");
    if doctor.verbose {
        diagnostic.causes.extend(plugins.iter().map(|plugin| {
            let scope = plugin.scope.as_str();
            let key = &plugin.key;
            let project = plugin
                .project
                .as_ref()
                .map_or_else(String::new, |project| format!(", {}", project.display()));
            if doctor.json {
                return format!("{key} ({scope}{project})");
            }
            let source = match (&plugin.read_from_folder, &plugin.marketplace_source) {
                (Some(path), _) | (_, Some(NativeSource::Local { path })) => {
                    format!("the local folder {}", path.display())
                }
                (_, Some(NativeSource::Git { url, .. })) => format!("Git {url}"),
                _ => format!("marketplace {}", plugin.marketplace),
            };
            format!(
                "{key} ({scope} scope{project}), installed from {source}, {}",
                plugin.installed_version_label()
            )
        }));
    }
    findings.push(Finding::new(
        "native_plugins",
        Severity::Note,
        Some(agent),
        None,
        diagnostic,
    ));
}

fn stale_marketplaces(
    adapter: &dyn Adapter,
    env: &AgentEnv,
    occupied: &BTreeSet<&str>,
    findings: &mut Vec<Finding>,
) {
    let agent = adapter.agent();
    let registered = match adapter.registered_marketplaces(env) {
        Ok(registered) => registered,
        Err(error) => {
            findings.push(Finding::new(
                "marketplace_inventory_failed",
                Severity::Warning,
                Some(agent),
                None,
                error.into(),
            ));
            return;
        }
    };
    let stale: BTreeSet<_> = registered
        .into_iter()
        .filter(|name| name != "builtin" && !occupied.contains(name.as_str()))
        .collect();
    if stale.is_empty() {
        return;
    }
    let mut diagnostic = Diagnostic::warning(format!(
        "{} {} {} without installed plugins",
        stale.len(),
        agent.display_name(),
        if stale.len() == 1 {
            "marketplace"
        } else {
            "marketplaces"
        }
    ));
    diagnostic.causes.extend(stale.iter().cloned());
    diagnostic.help.extend(
        stale
            .iter()
            .filter(|name| !name.starts_with('-'))
            .map(|name| {
                format!(
                    "`{} plugin marketplace remove {}`",
                    agent.as_str(),
                    shell_arg(name)
                )
            }),
    );
    findings.push(Finding::new(
        "stale_marketplaces",
        Severity::Note,
        Some(agent),
        None,
        diagnostic,
    ));
}

fn native_duplicate(
    doctor: &Doctor<'_>,
    adapter: &dyn Adapter,
    scope: &ScopeId,
    package: &OwnedPackage,
    native: &NativePlugin,
    findings: &mut Vec<Finding>,
) {
    let root = scope.root().or(doctor.global_root);
    // A marketplace address alone describes a catalog, not the plugin it lists.
    let different = match adapter.native_source(doctor.env, native) {
        Ok(NativeSource::Git {
            url,
            subdir: Some(subdir),
            ..
        }) => SourceId::parse_git(&url, Some(&subdir)).is_ok_and(|native| package.source != native),
        Ok(NativeSource::Local { path }) => root
            .zip(package.source.as_str().strip_prefix("path+"))
            .and_then(|(root, relative)| root.join(relative).canonicalize().ok())
            .zip(
                native
                    .read_from_folder
                    .clone()
                    .or_else(|| native.subdir.as_ref().map(|relative| path.join(relative)))
                    .and_then(|source| source.canonicalize().ok()),
            )
            .is_some_and(|(left, right)| left != right),
        _ => false,
    };
    let description = if different {
        "a different plugin with the same name"
    } else {
        "the same name is installed outside ks and in ks"
    };
    let remove = ks(scope, "remove", &format!(" {}", package.name));
    let adopt = (!different).then(|| {
        let global = if native.scope == NativeScope::User {
            " -g"
        } else {
            ""
        };
        let mut command = format!("`ks adopt{global} --dry-run`");
        if let Some(project) = &native.project {
            command.push_str(&format!(" from `{}`", project.display()));
        }
        command
    });
    let fix = adopt
        .as_ref()
        .map_or_else(|| remove.clone(), |adopt| format!("{adopt} or {remove}"));
    let agent = adapter.agent();
    let mut finding = Finding::new(
        "duplicate_plugin",
        Severity::Warning,
        Some(agent),
        Some(scope),
        Diagnostic::warning(if different {
            format!("{} has {description}", agent.display_name())
        } else {
            format!("in {}, {description}", agent.display_name())
        })
        .cause(format!("{} and {}", native.key, package.plugin_key))
        .help(fix),
    );
    finding.native_duplicate = adopt.map(|adopt| NativeDuplicate {
        agent,
        adopt,
        remove,
    });
    findings.push(finding);
}

fn scoped_duplicates(
    doctor: &Doctor<'_>,
    agent: Agent,
    scope: &ScopeId,
    project: &[OwnedPackage],
    global: &[OwnedPackage],
    findings: &mut Vec<Finding>,
) {
    for package in project {
        let Some(other) = global.iter().find(|other| other.name == package.name) else {
            continue;
        };
        if doctor.global_lock.is_some_and(|lock| {
            lock.packages.iter().any(|locked| {
                locked.name == other.name
                    && locked.source == other.source
                    && locked.agents == [Agent::Codex]
            })
        }) {
            continue;
        }
        let different = package.source != other.source
            || package
                .source
                .as_str()
                .strip_prefix("path+")
                .and_then(|relative| {
                    scope
                        .root()?
                        .join(relative)
                        .canonicalize()
                        .ok()
                        .zip(doctor.global_root?.join(relative).canonicalize().ok())
                })
                .is_some_and(|(left, right)| left != right);
        let description = if different {
            "a different plugin with the same name"
        } else {
            "the same plugin"
        };
        findings.push(Finding::new(
            "duplicate_plugin",
            Severity::Warning,
            Some(agent),
            Some(scope),
            Diagnostic::warning(format!(
                "{} loads {description} in project and global scope",
                agent.display_name()
            ))
            .cause(package.name.clone())
            .help(format!(
                "{} or {}",
                ks(scope, "remove", &format!(" {}", package.name)),
                ks(&ScopeId::global(), "remove", &format!(" {}", package.name))
            )),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{agents::fixture_plugin, output::theme::Theme, store::Store};

    #[cfg(unix)]
    fn codex_machine_inventory(catalogs: &str, fail: bool) -> Vec<Finding> {
        use crate::agents::{
            codex::CodexAdapter,
            env::{CommandOutput, FakeRunner, RunError},
        };
        use std::sync::Arc;

        let scratch = tempfile::tempdir().unwrap();
        let runner = Arc::new(FakeRunner::new());
        let mut env = AgentEnv::new(
            scratch.path().join("home"),
            scratch.path().join("state"),
            runner.clone(),
        );
        crate::exec_support::write_executable(&scratch.path().join("codex"), "#!/bin/sh\nexit 0\n");
        env.path = Some(scratch.path().as_os_str().to_owned());
        let queue = |args: &[&str], stdout: &str| {
            runner.push(
                "codex",
                args,
                Ok(CommandOutput {
                    status: 0,
                    stdout: stdout.into(),
                    stderr: String::new(),
                }),
            );
        };
        queue(&["--version"], "0.170.0");
        queue(&["plugin", "marketplace", "list", "--json"], catalogs);
        if fail {
            runner.push(
                "codex",
                &["plugin", "list", "--json", "--marketplace=broken"],
                Err(RunError::TimedOut { secs: 30 }),
            );
        } else {
            queue(
                &["plugin", "list", "--json", "--marketplace=local"],
                r#"{"installed":[]}"#,
            );
        }
        Doctor {
            env: &env,
            adapters: &[&CodexAdapter],
            store: &Store::open(scratch.path()).unwrap(),
            global_lock: None,
            global_root: None,
            verbose: false,
            json: false,
            interactive: false,
        }
        .machine(None)
        .findings
    }

    #[cfg(unix)]
    #[test]
    fn doctor_reports_a_marketplace_inventory_failure_once() {
        let findings = codex_machine_inventory(r#"{"marketplaces":[{"name":"broken"}]}"#, true);
        let failures: Vec<_> = findings
            .iter()
            .filter(|finding| finding.id == "native_inventory_failed")
            .collect();
        assert_eq!(failures.len(), 1);
        assert!(
            failures[0]
                .fix
                .iter()
                .any(|help| help.contains("codex plugin marketplace list --json"))
        );
        let output = serde_json::to_string(&failures[0]).unwrap();
        assert_eq!(output.matches("broken").count(), 1, "{output}");
        assert!(
            output.contains("command timed out after 30 seconds"),
            "{output}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn doctor_reports_remote_catalogs_as_one_note() {
        let findings = codex_machine_inventory(
            r#"{"marketplaces":[{"name":"hosted-catalog","marketplaceSource":{"sourceType":"api"}},{"name":"local"}]}"#,
            false,
        );
        let notes: Vec<_> = findings
            .iter()
            .filter(|finding| finding.headline.contains("remote catalog"))
            .collect();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].severity, Severity::Note);
        assert_eq!(
            notes[0].headline,
            "Codex remote catalog plugins are not checked: hosted-catalog."
        );
    }

    #[test]
    fn rehearsal_verbose_inventory_labels_git_and_folder_sources() {
        let scratch = tempfile::tempdir().unwrap();
        let env = AgentEnv::new(
            scratch.path().join("home"),
            scratch.path().join("state"),
            std::sync::Arc::new(crate::agents::env::RealRunner),
        );
        let store = Store::open(scratch.path()).unwrap();
        let doctor = Doctor {
            env: &env,
            adapters: &[],
            store: &store,
            global_lock: None,
            global_root: None,
            verbose: true,
            json: false,
            interactive: false,
        };
        let git = NativePlugin {
            marketplace_source: Some(NativeSource::Git {
                url: "https://example.org/git".into(),
                ref_: None,
                subdir: None,
            }),
            ..fixture_plugin("git-demo")
        };
        let folder = NativePlugin {
            marketplace_source: Some(NativeSource::Local {
                path: "plugins".into(),
            }),
            ..fixture_plugin("folder-demo")
        };
        let mut findings = Vec::new();
        native_plugins(Agent::Codex, &[git, folder], &doctor, &mut findings);
        let mut out = Vec::new();
        findings[0]
            .diagnostic()
            .render_labelled(&mut out, &Theme::plain(100), "note")
            .unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            concat!(
                "note: 2 Codex plugins installed outside ks\n",
                "  cause: git-demo@native (user scope), installed from Git https://example.org/git, installed version\n",
                "         unknown\n",
                "  cause: folder-demo@native (user scope), installed from the local folder plugins, installed version\n",
                "         unknown\n",
                "  help: `ks adopt --dry-run` or `ks adopt -g --dry-run` for user installations\n",
            )
        );
    }
}
