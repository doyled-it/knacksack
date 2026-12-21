//! Plan adoption and retire native copies after managed verification.

mod code;
mod plan;
mod removal;

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::{
    agents::{
        Adapter, Agent, AgentEnv, NativePlugin, NativeScope, NativeSource, same_project,
        tree_compare::SourceCaches,
    },
    checksum::Checksum,
    lock::{Lock, LockedPackage},
    output::diagnostic::Diagnostic,
    store::Store,
    sync::{
        edit::AddSpec,
        session::{Session, SkipReason},
        trust::Needed,
    },
};

pub(crate) use code::{CodeChange, revisions_match};
pub(crate) use plan::Planner;
pub(crate) use removal::{Confirmation, PreviewEdit, remove};

#[derive(Clone)]
pub(crate) struct Candidate {
    pub agent: Agent,
    pub native: NativePlugin,
    pub source: NativeSource,
    pub native_match: Option<NativeMatch>,
    pub history_timed_out: bool,
}

#[derive(Clone)]
pub(crate) struct NativeMatch {
    pub revision: String,
    pub checksum: Checksum,
    pub source_caches: SourceCaches,
}

impl Candidate {
    pub fn installed_revision(&self) -> Option<&str> {
        if self.agent == Agent::Codex {
            self.native_match
                .as_ref()
                .map(|matched| matched.revision.as_str())
        } else {
            self.native.reported_revision()
        }
    }

    pub fn note_key(&self) -> (&'static str, String, NativeScope) {
        (
            self.agent.as_str(),
            self.native.key.clone(),
            self.native.scope,
        )
    }

    pub fn note(&self, detail: &str) -> String {
        format!("{} ({}): {detail}", self.native.key, self.agent.as_str())
    }
}

pub(crate) struct Package {
    pub already_declared: bool,
    pub edit: Option<AddSpec>,
    pub locked: LockedPackage,
    pub rows: Vec<Candidate>,
    pub unconfirmed_tags: BTreeSet<&'static str>,
    pub comparison_timed_out: bool,
    pub ready: bool,
}

#[derive(Default)]
pub(crate) struct Plan {
    pub packages: Vec<Package>,
    pub lock: Option<Lock>,
    pub skipped: Vec<Skipped>,
    pub inventory_failed: Vec<(Agent, Skipped)>,
    pub warnings: Vec<Diagnostic>,
    pub notes: Vec<String>,
    pub inventory_note: Option<String>,
    pub preview_rows: Vec<Candidate>,
    pub preview_notes: BTreeMap<(&'static str, String, NativeScope), PreviewEdit>,
    pub target_reviews: Vec<Needed>,
    pub code_changes: BTreeMap<String, CodeChange>,
    pub implicit_selection: bool,
}

#[derive(Serialize)]
pub(crate) struct Skipped {
    pub plugin: String,
    pub reason: String,
    #[serde(skip)]
    pub help: Option<String>,
    #[serde(skip)]
    pub row: Option<(Agent, NativeScope)>,
    #[serde(skip)]
    pub problem: bool,
    #[serde(skip)]
    pub previewed: bool,
    #[serde(skip)]
    pub hook_blocker: Option<String>,
}

impl Skipped {
    pub fn new(plugin: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            plugin: plugin.into(),
            reason: reason.into(),
            help: None,
            row: None,
            problem: true,
            previewed: false,
            hook_blocker: None,
        }
    }

    pub fn candidate(candidate: &Candidate, reason: impl Into<String>) -> Self {
        Self {
            row: Some((candidate.agent, candidate.native.scope)),
            ..Self::new(&candidate.native.key, reason)
        }
    }

    pub fn help(mut self, help: String) -> Self {
        self.help = Some(help);
        self
    }

    fn unsupported(
        candidate: &Candidate,
        reason: SkipReason,
        implicit_selection: bool,
        has_other_copy: bool,
    ) -> Self {
        let agent = candidate.agent.display_name();
        let reason = match reason {
            SkipReason::AgentsOnly if !has_other_copy => format!(
                "{agent} cannot load this plugin's agent definitions, so there is nothing to adopt for it."
            ),
            SkipReason::AgentsOnly => format!(
                "{agent} cannot load this plugin's agent definitions. The native copy was kept."
            ),
            SkipReason::HookFiles => format!(
                "This plugin has hooks in more than one file, which {agent} cannot load. The native copy was kept."
            ),
        };
        let mut skip = Self::candidate(candidate, reason);
        skip.problem = !implicit_selection;
        if skip.problem {
            skip.help = Some(format!("There is nothing to retry on {agent}."));
        }
        skip
    }
}

#[derive(Default)]
pub(crate) struct ResultSet {
    pub adopted: BTreeSet<String>,
    pub removed: Vec<Removed>,
    pub skipped: Vec<Skipped>,
    pub inventory_error: Option<Diagnostic>,
    pub inventory_failed: bool,
    pub target_reviews: Vec<Needed>,
    pub notes: Vec<String>,
    pub warnings: Vec<Diagnostic>,
}

pub(crate) fn marketplace_unreachable(reason: &str) -> bool {
    reason.contains("git ls-remote") || reason.contains("could not read the HTTPS marketplace")
}

#[derive(Serialize)]
pub(crate) struct Removed {
    pub agent: &'static str,
    pub plugin: String,
    pub scope: String,
}

pub(crate) struct Adoption<'a> {
    pub env: &'a AgentEnv,
    pub session: &'a Session,
    pub adapters: &'a [&'a dyn Adapter],
    pub store: &'a Store,
}

impl Adoption<'_> {
    pub fn compare_code(&self, plan: &mut Plan) -> Result<(), Diagnostic> {
        for package in &plan.packages {
            if let Some(change) = code::compare(self, package)? {
                plan.code_changes
                    .insert(package.locked.name.clone(), change);
            }
        }
        Ok(())
    }

    pub fn preview_edits(&self, plan: &mut Plan) {
        plan.preview_notes = removal::preview_edits(self, &plan.packages);
    }
    fn adapter(&self, agent: Agent) -> &dyn Adapter {
        self.adapters
            .iter()
            .copied()
            .find(|a| a.agent() == agent)
            .expect("candidate came from a selected adapter")
    }

    pub fn collect(&self, names: &[String], agent: Option<Agent>) -> Plan {
        crate::progress::phase("Finding native plugins", None);
        let root = self.session.scope.root();
        let mut plan = Plan {
            implicit_selection: names.is_empty(),
            ..Plan::default()
        };
        let mut matched = BTreeSet::new();
        for adapter in self
            .adapters
            .iter()
            .copied()
            .filter(|a| agent.is_none_or(|agent| a.agent() == agent))
        {
            let agent = adapter.agent();
            if !self.env.has_executable(agent.as_str()) {
                continue;
            }
            if root.is_some() && agent == Agent::Codex {
                plan.notes.push(
                    "Codex native plugins use user scope. Run `ks adopt -g --agent codex`.".into(),
                );
                continue;
            }
            let inventory = match adapter.list_native(self.env) {
                Ok(inventory) => inventory,
                Err(error) => {
                    let help = if agent == Agent::Codex {
                        "Check the registered marketplaces with `codex plugin marketplace list --json`.".into()
                    } else {
                        format!("`{} plugin list --json`", agent.as_str())
                    };
                    plan.inventory_failed.push((
                        agent,
                        Skipped::new(agent.as_str(), error.to_string()).help(help),
                    ));
                    continue;
                }
            };
            if let Some(note) = inventory.remote_catalog_note() {
                plan.inventory_note = Some(note);
            }
            plan.warnings.extend(inventory.warnings);
            let user_keys: BTreeSet<_> = inventory
                .plugins
                .iter()
                .filter(|row| row.scope == NativeScope::User && row.enabled)
                .map(|row| row.key.clone())
                .collect();
            let mut noted = BTreeSet::new();
            let mut selected_plugins = Vec::new();
            for native in inventory.plugins {
                let eligible = match native.scope {
                    NativeScope::User => root.is_none(),
                    NativeScope::Project | NativeScope::Local => {
                        root.is_some() && same_project(native.project.as_deref(), root)
                    }
                };
                if !eligible || native.marketplace == "builtin" {
                    continue;
                }
                let mut selected = names.is_empty();
                for name in names
                    .iter()
                    .filter(|name| **name == native.key || **name == native.name)
                {
                    matched.insert(name);
                    selected = true;
                }
                if !selected {
                    continue;
                }
                if root.is_some()
                    && user_keys.contains(&native.key)
                    && noted.insert(native.key.clone())
                {
                    plan.notes.push(format!(
                        "The user-scope copy of {} remains installed after project adoption.",
                        native.key
                    ));
                }
                selected_plugins.push(native);
            }
            let sources = adapter.native_sources(self.env, &selected_plugins);
            for (native, source) in selected_plugins.into_iter().zip(sources) {
                plan.preview_rows.push(Candidate {
                    agent,
                    native,
                    source,
                    native_match: None,
                    history_timed_out: false,
                });
            }
        }
        for name in names.iter().filter(|name| !matched.contains(name)) {
            plan.skipped.push(Skipped::new(
                name,
                "no matching native installation in this scope",
            ));
        }
        plan
    }

    pub fn owned_matches(&self, row: &Candidate, locked: &LockedPackage) -> bool {
        self.adapter(row.agent)
            .owned(self.env, &self.session.scope)
            .ok()
            .flatten()
            .is_some_and(|owner| {
                owner.pending.is_none()
                    && owner.packages.iter().any(|package| {
                        package.name == locked.name
                            && package.source == locked.source
                            && package.store_checksum == locked.checksum
                    })
            })
    }
}

fn locked_package<'a>(lock: &'a Lock, name: &str) -> Option<&'a LockedPackage> {
    lock.packages.iter().find(|package| package.name == name)
}
