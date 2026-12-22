use std::{
    collections::BTreeSet,
    io::ErrorKind,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use crate::{
    agents::{
        Adapter, AdapterWarning, Agent, AgentEnv, Owned, ScopeId, VerifyIssue, VerifyKind,
        env::{CommandOutput, CommandRunner, CommandSpec, RunError},
        marker::OwnedPackage,
        state,
    },
    output::diagnostic::Diagnostic,
    sync::{desired, notices::codex_project_mcp_notices, session::SkipReason},
};

use super::{
    BytecodeNote, Doctor, Finding, SKIPPED_BYTECODE, Scoped, Selected, Severity, inventory, ks,
};

struct VerifyRunner {
    inner: Arc<dyn CommandRunner>,
    deadline: Instant,
}

impl CommandRunner for VerifyRunner {
    fn run(&self, spec: &CommandSpec) -> Result<CommandOutput, RunError> {
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(RunError::Io("doctor verification budget exhausted".into()));
        }
        let mut spec = spec.clone();
        spec.timeout = spec.timeout.min(remaining);
        self.inner.run(&spec)
    }
}

pub(super) fn agent(
    doctor: &Doctor<'_>,
    adapter: &dyn Adapter,
    selected: &Selected<'_>,
    budget: &mut Duration,
    result: &mut Scoped,
) {
    let env = doctor.env;
    let verbose = doctor.verbose;
    let scope = &selected.session.scope;
    let agent = adapter.agent();
    let present = env.has_executable(agent.as_str());
    let relevant = selected.lock.is_some_and(|lock| {
        lock.packages
            .iter()
            .any(|package| desired::targets(package, agent))
    });
    let explicitly_targeted = selected.lock.is_some_and(|lock| {
        lock.packages
            .iter()
            .any(|package| package.agents.contains(&agent))
    });
    if !present && explicitly_targeted {
        result.findings.push(Finding::new(
            "missing_agent",
            Severity::Problem,
            Some(agent),
            Some(scope),
            Diagnostic::problem(format!("{} was not found", agent.display_name())).help(format!(
                "install {} and run {}",
                agent.display_name(),
                ks(scope, "sync", "")
            )),
        ));
    } else if !present && relevant && verbose {
        result.findings.push(Finding::new(
            "missing_agent",
            Severity::Note,
            Some(agent),
            Some(scope),
            Diagnostic::warning(format!("agents not found: {}", agent.as_str())),
        ));
    }
    let owned = match adapter.owned(env, scope) {
        Ok(owned) => owned,
        Err(error) => {
            result.findings.push(Finding::new(
                "ownership_unreadable",
                Severity::Problem,
                Some(agent),
                Some(scope),
                error.into(),
            ));
            return;
        }
    };
    super::sandbox::check_launcher(selected, agent, &owned, result);
    super::sandbox::check_wrappers(doctor, selected, agent, &owned, result);
    let settings_valid = inventory::settings_paths(env, agent, scope.root())
        .iter()
        .all(|path| inventory::settings_issue(path, agent).is_none());
    let mut inspected_drift = Vec::new();
    if present || owned.is_some() || relevant {
        match adapter.inspect(env, scope) {
            Ok(inspection) => {
                bytecode_notes(result, agent, scope, inspection.skipped_bytecode);
                if settings_valid && !inspection.drift.is_empty() {
                    inspected_drift = inspection.drift;
                    let can_repair = repairable(selected, &owned);
                    let mut diagnostic = Diagnostic::problem(format!(
                        "{} managed files or settings have changed",
                        agent.display_name()
                    ));
                    diagnostic.causes = inspected_drift
                        .iter()
                        .map(|cause| {
                            if !verbose
                                && let Some(detail) =
                                    missing_generated(env, scope, agent, &owned, cause)
                            {
                                return detail;
                            }
                            cause.clone()
                        })
                        .collect();
                    diagnostic.help.push(if can_repair {
                        ks(scope, "doctor", " --fix")
                    } else {
                        ks(scope, "sync", "")
                    });
                    result.findings.push(Finding::new(
                        "drift",
                        Severity::Problem,
                        Some(agent),
                        Some(scope),
                        diagnostic,
                    ));
                    if can_repair && present {
                        result.offer_repair(agent);
                    }
                }
                for orphan in inspection.orphans {
                    let location = if agent == Agent::Codex {
                        let section = if orphan == scope.marketplace_name() {
                            "marketplaces"
                        } else {
                            "plugins"
                        };
                        format!(
                            "`{section}.{orphan:?}` in `{}`",
                            env.codex_dir().join("config.toml").display()
                        )
                    } else {
                        orphan
                    };
                    result.findings.push(Finding::new(
                        "orphaned_key",
                        Severity::Warning,
                        Some(agent),
                        Some(scope),
                        Diagnostic::warning(
                            "agent settings contain a ks entry without an ownership record",
                        )
                        .cause(location)
                        .help("review the file and remove the key by hand"),
                    ));
                }
                for warning in inspection.warnings {
                    if let AdapterWarning::ProjectNotTrusted { project } = warning {
                        result.findings.push(Finding::new("project_not_trusted", Severity::Warning, Some(agent), Some(scope),
                            Diagnostic::warning("Codex has yet to trust this project")
                                .cause(project.display().to_string())
                                .help(format!("review the project and set `projects.{:?}.trust_level = \"trusted\"` in Codex config.toml", project.display().to_string()))));
                    }
                }
            }
            Err(error) if settings_valid => result.findings.push(Finding::new(
                "inspection_failed",
                Severity::Problem,
                Some(agent),
                Some(scope),
                error.into(),
            )),
            Err(_) => {}
        }
    }
    if !present
        || !owned
            .as_ref()
            .is_some_and(|owner| !owner.packages.is_empty())
    {
        return;
    }
    let start = Instant::now();
    let deadline = start + *budget;
    let bounded = AgentEnv {
        runner: Arc::new(VerifyRunner {
            inner: Arc::clone(&env.runner),
            deadline,
        }),
        ..env.clone()
    };
    let issues = if Instant::now() >= deadline {
        vec![could_not_check(
            "the 60-second verification deadline expired",
        )]
    } else {
        match adapter.verify(&bounded, scope, &owned) {
            Ok(verification) => {
                bytecode_notes(result, agent, scope, verification.skipped_bytecode);
                for warning in verification.warnings {
                    let id = match warning {
                        AdapterWarning::HookEventUnsupported { .. } => "hook_event_unsupported",
                        _ => "hook_command_unsupported",
                    };
                    result.findings.push(Finding::new(
                        id,
                        Severity::Note,
                        Some(agent),
                        Some(scope),
                        warning.diagnostic_with_details(verbose || doctor.json),
                    ));
                }
                verification.issues
            }
            Err(error) => vec![could_not_check(error)],
        }
    };
    *budget = budget.saturating_sub(start.elapsed());
    let hook_grants = match (adapter.hook_trust(), owned.as_ref()) {
        (Some(hooks), Some(owner))
            if issues
                .iter()
                .any(|issue| issue.kind == VerifyKind::HookUntrusted) =>
        {
            Some((
                hooks
                    .missing_grants(env, scope, owner, false)
                    .unwrap_or_default(),
                hooks
                    .missing_grants(env, scope, owner, true)
                    .unwrap_or_default(),
            ))
        }
        _ => None,
    };
    for issue in issues {
        if !settings_valid && matches!(issue.kind, VerifyKind::Disabled | VerifyKind::Drift) {
            continue;
        }
        if issue.kind == VerifyKind::Drift && inspected_drift.contains(&issue.detail) {
            continue;
        }
        let can_repair = repairable(selected, &owned);
        let hook_sync_flags = issue.untrusted_hook_key().and_then(|key| {
            let (unreviewed, all) = hook_grants.as_ref()?;
            all.iter().any(|(hook, _)| hook == key).then(|| {
                if doctor.interactive && unreviewed.iter().any(|(hook, _)| hook == key) {
                    ""
                } else {
                    " --trust"
                }
            })
        });
        let (finding, repair) = verification(agent, scope, issue, can_repair, hook_sync_flags);
        if repair {
            result.offer_repair(agent);
        }
        result.findings.push(finding);
    }
}

fn bytecode_notes(
    result: &mut Scoped,
    agent: Agent,
    scope: &ScopeId,
    skipped: BTreeSet<(String, String)>,
) {
    for (package, path) in skipped {
        let mut note = Finding::new(
            SKIPPED_BYTECODE,
            Severity::Note,
            Some(agent),
            Some(scope),
            Diagnostic::warning(format!(
                "ignored Python bytecode cache `{path}` in {package}"
            )),
        );
        note.bytecode = Some(BytecodeNote {
            package,
            folder: path,
        });
        if !result.findings.contains(&note) {
            result.findings.push(note);
        }
    }
}

// Match the adapter's path to the marker before describing a missing generated entry.
fn missing_generated(
    env: &AgentEnv,
    scope: &ScopeId,
    agent: Agent,
    owned: &Owned,
    cause: &str,
) -> Option<String> {
    let owner = owned.as_ref()?;
    let generated = state::marketplace_dir(&env.state_dir, agent, scope, owner.generation);
    let is_missing = |path: &Path| {
        cause
            .strip_prefix(path.to_string_lossy().as_ref())
            .is_some_and(|tail| tail.starts_with([':', ' ']))
            && path
                .symlink_metadata()
                .is_err_and(|error| error.kind() == ErrorKind::NotFound)
    };
    for package in &owner.packages {
        if is_missing(&generated.join("plugins").join(&package.name)) {
            return Some(format!(
                "the generated plugin folder for {} is missing",
                package.name
            ));
        }
    }
    for stamp in &owner.last_files {
        if stamp.path.starts_with(&generated) && is_missing(&stamp.path) {
            let relative = stamp.path.strip_prefix(&env.state_dir).ok()?;
            return Some(format!(
                "a generated file is missing: {}",
                relative.display()
            ));
        }
    }
    None
}

fn repairable(selected: &Selected<'_>, owned: &Owned) -> bool {
    selected.lock.is_some()
        && owned
            .as_ref()
            .is_some_and(|owner| !owner.packages.is_empty())
}

fn could_not_check(error: impl ToString) -> VerifyIssue {
    VerifyIssue {
        kind: VerifyKind::CouldNotCheck,
        plugin: None,
        detail: error.to_string(),
    }
}

fn verification(
    agent: Agent,
    scope: &ScopeId,
    issue: VerifyIssue,
    can_repair: bool,
    hook_sync_flags: Option<&str>,
) -> (Finding, bool) {
    use VerifyKind::*;
    let repair =
        can_repair && matches!(issue.kind, Drift | Missing | PartMissing | VersionMismatch);
    let id = match issue.kind {
        Drift => "verify_drift",
        Missing => "missing",
        PartMissing => "part_missing",
        VersionMismatch => "version_mismatch",
        Disabled => "disabled",
        EnabledUnexpectedly => "enabled_unexpectedly",
        HookUntrusted => "hook_untrusted",
        CouldNotCheck => "could_not_check",
        UntestedHookEvent | Other => "verify_other",
    };
    let severity = if issue.kind == Disabled {
        Severity::Warning
    } else {
        Severity::Problem
    };
    let headline = format!("{} does not match what ks installed", agent.display_name());
    let mut diagnostic = if severity == Severity::Problem {
        Diagnostic::problem(headline)
    } else {
        Diagnostic::warning(headline)
    };
    let kind = issue.kind;
    let plugin = issue.plugin.clone();
    let (detail, help) = issue.into_detail();
    diagnostic.causes.push(detail);
    diagnostic.help = help;
    match kind {
        Drift | Missing | PartMissing | VersionMismatch => {
            if kind == PartMissing {
                diagnostic.causes.push(format!(
                    "restart {} first and check again",
                    agent.display_name()
                ));
            }
            diagnostic.help.push(if repair {
                ks(scope, "doctor", " --fix")
            } else {
                ks(scope, "sync", "")
            });
        }
        Disabled => {
            if let Some(plugin) = plugin {
                if agent == Agent::Codex && scope.root().is_none() {
                    diagnostic.causes = vec![format!(
                        "{plugin} is disabled in the Codex user configuration"
                    )];
                }
                diagnostic.help.push(inventory::enable(
                    agent,
                    &plugin,
                    if scope.root().is_some() {
                        "local"
                    } else {
                        "user"
                    },
                ));
            }
        }
        EnabledUnexpectedly => {
            if let Some(plugin) = plugin {
                diagnostic.help.push(format!(
                    "set `plugins.{plugin:?}.enabled = false` in the Codex user config.toml"
                ));
            }
        }
        HookUntrusted => {
            diagnostic
                .causes
                .push("read what the hook runs before trusting it".into());
            if let Some(flags) = hook_sync_flags {
                diagnostic.help.push(ks(scope, "sync", flags));
            } else {
                diagnostic.help.push("review this hook in Codex".into());
            }
        }
        CouldNotCheck | Other if diagnostic.help.is_empty() => {
            diagnostic.help.push(ks(scope, "doctor", " -v"))
        }
        CouldNotCheck | UntestedHookEvent | Other => {}
    }
    (
        Finding::new(id, severity, Some(agent), Some(scope), diagnostic),
        repair,
    )
}

pub(super) fn skipped(selected: &Selected<'_>, findings: &mut Vec<Finding>) {
    let Some(skipped) = selected.stamp.map(|stamp| &stamp.skipped) else {
        return;
    };
    let scope = &selected.session.scope;
    for (name, reason) in skipped.get("codex").into_iter().flatten() {
        let reason = match reason {
            SkipReason::AgentsOnly => "it only has agent definitions, which Codex does not load",
            SkipReason::HookFiles => "its hooks use multiple files",
        };
        findings.push(Finding::new(
            "skipped",
            Severity::Note,
            Some(Agent::Codex),
            Some(scope),
            Diagnostic::warning(format!("{name} is not installed for Codex: {reason}")),
        ));
    }
}

pub(super) fn codex_gap(doctor: &Doctor<'_>, selected: &Selected<'_>, findings: &mut Vec<Finding>) {
    if !doctor.env.has_executable(Agent::Codex.as_str()) {
        return;
    }
    let scope = &selected.session.scope;
    let Some(project) = scope.root() else { return };
    let Some(lock) = selected.lock else { return };
    let global = doctor
        .adapters
        .iter()
        .find(|adapter| adapter.agent() == Agent::Codex)
        .and_then(|adapter| adapter.owned(doctor.env, &ScopeId::global()).ok().flatten());
    let global_root = doctor.global_root;
    let same_source = |package: &crate::lock::LockedPackage, source: &crate::source::SourceId| {
        if package.source != *source {
            return false;
        }
        let Some(relative) = source.as_str().strip_prefix("path+") else {
            return true;
        };
        project
            .join(relative)
            .canonicalize()
            .ok()
            .zip(global_root.and_then(|root| root.join(relative).canonicalize().ok()))
            .is_some_and(|(left, right)| left == right)
    };
    let names: BTreeSet<_> = lock
        .packages
        .iter()
        .filter(|package| desired::targets(package, Agent::Codex))
        .filter(|package| {
            selected
                .stamp
                .is_none_or(|stamp| !stamp.is_skipped(Agent::Codex, &package.name))
        })
        .filter(|package| {
            !global
                .iter()
                .flat_map(|owner| &owner.packages)
                .any(|global: &OwnedPackage| same_source(package, &global.source))
        })
        .filter(|package| {
            !doctor
                .global_lock
                .iter()
                .flat_map(|lock| &lock.packages)
                .any(|global| {
                    desired::targets(global, Agent::Codex) && same_source(package, &global.source)
                })
        })
        .map(|package| package.name.clone())
        .collect();
    if names.is_empty() {
        return;
    }
    match desired::prepare_available(lock, doctor.store) {
        Ok(prepared) => findings.extend(
            codex_project_mcp_notices(&prepared, &names, lock)
                .into_iter()
                .map(|diagnostic| {
                    Finding::new(
                        "codex_project_mcp",
                        Severity::Warning,
                        Some(Agent::Codex),
                        Some(scope),
                        diagnostic,
                    )
                }),
        ),
        Err(error) => findings.push(Finding::new(
            "codex_project_mcp_unchecked",
            Severity::Warning,
            Some(Agent::Codex),
            Some(scope),
            error.into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use crate::agents::env::FakeRunner;
    use std::sync::Mutex;

    use super::*;

    #[test]
    fn adapter_help_stays_separate_in_doctor_json() {
        let issue = VerifyIssue {
            kind: VerifyKind::Other,
            plugin: None,
            detail: "a hook command differs\nhelp: run `ks sync`".into(),
        };
        let (finding, _) = verification(Agent::Codex, &ScopeId::global(), issue, false, None);
        let document = crate::output::doctor::json_document(&[finding], &[]);
        assert_eq!(
            document["findings"][0]["causes"],
            serde_json::json!(["a hook command differs"])
        );
        assert_eq!(
            document["findings"][0]["fix"],
            serde_json::json!(["run `ks sync`"])
        );
    }

    #[test]
    fn verification_has_one_deadline_for_all_child_commands() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let inner = Arc::new(FakeRunner::with_handler({
            let seen = Arc::clone(&seen);
            move |spec| {
                seen.lock().unwrap().push(spec.timeout);
                Ok(CommandOutput {
                    status: 0,
                    stdout: String::new(),
                    stderr: String::new(),
                })
            }
        }));
        let scratch = tempfile::tempdir().unwrap();
        let env = AgentEnv::new(
            scratch.path().to_owned(),
            scratch.path().join("state"),
            inner.clone(),
        );
        let spec = env.spec("codex", Vec::new());
        let deadline = Instant::now() + Duration::from_secs(1);
        let runner = VerifyRunner {
            inner: inner.clone(),
            deadline,
        };
        runner.run(&spec).unwrap();
        let runner = VerifyRunner {
            inner,
            deadline: Instant::now(),
        };
        assert_eq!(
            runner.run(&spec).unwrap_err().to_string(),
            "doctor verification budget exhausted"
        );
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert!(seen[0] <= Duration::from_secs(1));
    }

    #[test]
    fn verification_keeps_the_fix_and_severity_for_each_issue() {
        let scope = ScopeId::global();
        use VerifyKind::*;
        for (kind, severity, fixes, repair) in [
            (Drift, Severity::Problem, "`ks doctor -g --fix`", true),
            (Missing, Severity::Problem, "`ks doctor -g --fix`", true),
            (
                VersionMismatch,
                Severity::Problem,
                "`ks doctor -g --fix`",
                true,
            ),
            (PartMissing, Severity::Problem, "`ks doctor -g --fix`", true),
            (
                Disabled,
                Severity::Warning,
                "`claude plugin enable demo@ks-global --scope user`",
                false,
            ),
            (
                EnabledUnexpectedly,
                Severity::Problem,
                "set `plugins.\"demo@ks-global\".enabled = false` in the Codex user config.toml",
                false,
            ),
            (
                HookUntrusted,
                Severity::Problem,
                "`ks sync -g --trust`",
                false,
            ),
            (CouldNotCheck, Severity::Problem, "`ks doctor -g -v`", false),
            (Other, Severity::Problem, "`ks doctor -g -v`", false),
        ] {
            let issue = VerifyIssue {
                kind,
                plugin: Some("demo@ks-global".into()),
                detail: "fixture detail".into(),
            };
            let (finding, offered) =
                verification(Agent::Claude, &scope, issue, true, Some(" --trust"));
            assert_eq!(
                finding.headline,
                "Claude Code does not match what ks installed"
            );
            assert_eq!(finding.severity, severity);
            assert_eq!(finding.fix, [fixes]);
            assert_eq!(offered, repair);
            assert_eq!(finding.causes[0], "fixture detail");
            if kind == PartMissing {
                assert_eq!(
                    finding.causes[1],
                    "restart Claude Code first and check again"
                );
            }
        }
    }
}
