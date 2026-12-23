//! Collect doctor findings and clean up owned state for stale projects.

mod inventory;
mod registry;
mod sandbox;
mod scoped;
mod stale;

use std::{path::Path, time::Duration};

use serde::Serialize;

use crate::{
    agents::{Adapter, Agent, AgentEnv, ScopeId},
    lock::Lock,
    output::diagnostic::Diagnostic,
    store::Store,
    sync::session::{Session, Stamp},
};

pub(crate) use registry::check_registry;
pub(crate) use sandbox::DENIALS;
pub(crate) use sandbox::repair_launcher;
pub(crate) use stale::StaleProject;

/// How a finding affects the result of doctor.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Severity {
    Problem,
    Warning,
    Note,
}

pub(crate) const SKIPPED_BYTECODE: &str = "skipped_python_bytecode";

/// A diagnosis with context and a way to address it when available.
#[derive(Debug, Eq, PartialEq, Serialize)]
pub(crate) struct Finding {
    pub id: &'static str,
    pub severity: Severity,
    pub agent: Option<&'static str>,
    pub scope: Option<String>,
    pub headline: String,
    pub causes: Vec<String>,
    pub fix: Vec<String>,
    #[serde(skip)]
    pub native_duplicate: Option<NativeDuplicate>,
    #[serde(flatten)]
    pub bytecode: Option<BytecodeNote>,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub(crate) struct BytecodeNote {
    pub package: String,
    pub folder: String,
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) struct NativeDuplicate {
    pub agent: Agent,
    pub adopt: String,
    pub remove: String,
}

impl Finding {
    fn new(
        id: &'static str,
        severity: Severity,
        agent: Option<Agent>,
        scope: Option<&ScopeId>,
        diagnostic: Diagnostic,
    ) -> Self {
        Self {
            id,
            severity,
            agent: agent.map(Agent::as_str),
            scope: scope.map(|scope| {
                scope
                    .root()
                    .map_or_else(|| "global".into(), |root| root.display().to_string())
            }),
            headline: diagnostic.headline,
            causes: diagnostic.causes,
            fix: diagnostic.help,
            native_duplicate: None,
            bytecode: None,
        }
    }

    /// Convert a command or input failure to a doctor problem.
    pub(crate) fn failure(
        id: &'static str,
        scope: Option<&ScopeId>,
        diagnostic: Diagnostic,
    ) -> Self {
        Self::new(id, Severity::Problem, None, scope, diagnostic)
    }

    /// Warn when an optional diagnostic check could not run.
    pub(crate) fn warning(
        id: &'static str,
        scope: Option<&ScopeId>,
        diagnostic: Diagnostic,
    ) -> Self {
        Self::new(id, Severity::Warning, None, scope, diagnostic)
    }

    /// Convert to the shared renderer's diagnostic.
    pub(crate) fn diagnostic(&self) -> Diagnostic {
        let mut diagnostic = if self.severity == Severity::Problem {
            Diagnostic::problem(&self.headline)
        } else {
            Diagnostic::warning(&self.headline)
        };
        diagnostic.causes.clone_from(&self.causes);
        diagnostic.help.clone_from(&self.fix);
        diagnostic
    }
}

/// Read-only inputs for examining one selected scope.
pub(crate) struct Selected<'a> {
    pub session: &'a Session,
    pub lock: Option<&'a Lock>,
    pub stamp: Option<&'a Stamp>,
}

/// Scope findings and the agents that can repair managed installations.
#[derive(Default)]
pub(crate) struct Scoped {
    pub findings: Vec<Finding>,
    pub sandbox_status: Vec<serde_json::Value>,
    pub repair: Vec<Agent>,
    pub repair_launcher: bool,
    launcher_links: std::collections::BTreeSet<std::path::PathBuf>,
    sandbox_probe: Option<bool>,
    claude_stale: std::collections::BTreeSet<String>,
}

impl Scoped {
    fn offer_repair(&mut self, agent: Agent) {
        if !self.repair.contains(&agent) {
            self.repair.push(agent);
        }
    }
}

/// Results of the machine-wide pass, including confirmed cleanup candidates.
#[derive(Default)]
pub(crate) struct Machine {
    pub findings: Vec<Finding>,
    pub stale: Vec<StaleProject>,
}

/// Dependencies used by the collectors.
pub(crate) struct Doctor<'a> {
    pub env: &'a AgentEnv,
    pub adapters: &'a [&'a dyn Adapter],
    pub store: &'a Store,
    pub global_lock: Option<&'a Lock>,
    pub global_root: Option<&'a Path>,
    pub verbose: bool,
    pub json: bool,
    pub interactive: bool,
}

impl Doctor<'_> {
    /// Collect scope findings with one cumulative verification subprocess budget.
    pub(crate) fn scoped(&self, selected: &Selected<'_>, verify_budget: &mut Duration) -> Scoped {
        crate::progress::phase("Verifying agents", Some(self.adapters.len()));
        let mut result = Scoped::default();
        for adapter in self.adapters {
            crate::progress::step(adapter.agent().as_str());
            scoped::agent(self, *adapter, selected, verify_budget, &mut result);
        }
        scoped::skipped(selected, &mut result.findings);
        scoped::codex_gap(self, selected, &mut result.findings);
        sandbox::summarize(self, selected, &mut result);
        #[cfg(target_os = "linux")]
        sandbox::missing_paths(self, selected, &mut result.findings);
        result
    }

    /// Read agent inventory once and find abandoned project state.
    pub(crate) fn machine(&self, selected: Option<&Selected<'_>>) -> Machine {
        crate::progress::phase("Reading agent inventory", Some(self.adapters.len()));
        let mut result = Machine::default();
        sandbox::storage(self, &mut result.findings);
        let mut versions = Vec::new();
        for adapter in self.adapters {
            crate::progress::step(adapter.agent().as_str());
            inventory::collect(
                self,
                *adapter,
                selected,
                &mut result.findings,
                &mut versions,
            );
        }
        if !versions.is_empty() {
            result.findings.push(Finding::new(
                "agent_versions",
                Severity::Note,
                None,
                None,
                Diagnostic::warning(format!("agent versions: {}", versions.join(", "))),
            ));
        }
        stale::collect(self, &mut result);
        result
    }

    /// Find eligible cleanup work without running any agent listings.
    pub(crate) fn stale_projects(&self) -> Vec<StaleProject> {
        let mut result = Machine::default();
        stale::collect(self, &mut result);
        result.stale
    }
}

fn ks(scope: &ScopeId, command: &str, args: &str) -> String {
    let global = if scope.root().is_none() { " -g" } else { "" };
    format!("`ks {command}{global}{args}`")
}

fn shell_arg(value: &str) -> String {
    if !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.@/".contains(&byte))
    {
        value.to_owned()
    } else {
        format!("'{}'", value.replace('\'', "'\"'\"'"))
    }
}
