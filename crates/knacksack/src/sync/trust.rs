//! Review executable parts and resume explicitly accepted Codex grants.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{
    ExitCode,
    agents::{
        Adapter, AdapterError, Agent, AgentEnv, ApprovedTrust, Desired, ScopeId, build,
        codex::has_unverified_expansion, local_trust::LocalTrust, state::atomic_write,
    },
    checksum::Checksum,
    lock::{Approval, ApprovalKind, Lock},
    output::diagnostic::Diagnostic,
};

use super::{desired, engine::Report};

/// The reason an executable part needs confirmation.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Case {
    /// A matching lock approval is absent.
    New,
    /// This machine has yet to confirm the lock approval.
    Local,
    /// The exact Codex hook and store checksum need confirmation.
    Codex,
}

impl Case {
    /// Wording shown in an installation prompt.
    pub fn description(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Local => "the lock approves this; confirm it on this machine",
            Self::Codex => "content changed since you confirmed it",
        }
    }
}

/// An executable part shown to the user before any installation.
#[derive(Debug, Serialize)]
pub struct Needed {
    pub(crate) package: String,
    version: Option<String>,
    agent: &'static str,
    kind: &'static str,
    id: String,
    event: Option<String>,
    command: String,
    powers_declared: bool,
    pub(crate) case: Case,
    #[serde(skip)]
    approval: Approval,
    #[serde(skip)]
    grant: Option<GrantEvidence>,
}

impl Needed {
    /// Render one prompt line with the exact command or URL.
    pub fn description(&self) -> String {
        let version = self.version.as_deref().unwrap_or("untagged");
        let event = self
            .event
            .as_ref()
            .map_or_else(String::new, |event| format!(" ({event})"));
        let powers = if self.powers_declared {
            "powers declared"
        } else {
            "powers not declared"
        };
        format!(
            "{} {} [{}] {} {}{}: {} ({}, {})",
            self.package,
            version,
            self.agent,
            self.kind,
            self.id,
            event,
            self.command,
            self.case.description(),
            powers,
        )
    }
}

/// The outcome of asking for one confirmation for the whole run.
pub enum Answer {
    /// The user accepted the listed parts.
    Accepted,
    /// The user declined or closed the prompt.
    Declined,
    /// This invocation cannot display a prompt.
    Unavailable,
}

/// A terminal or test implementation of the single confirmation.
pub trait Prompter {
    /// Ask once for the given executable parts.
    fn confirm(&self, needed: &[Needed]) -> Answer;
}

pub(super) fn prepare(
    scope: &ScopeId,
    wanted: &mut Desired,
    agent: Agent,
    lock: &Lock,
    local: &LocalTrust,
    evidence: &Evidence,
    needed: &mut Vec<Needed>,
) -> Result<(), Diagnostic> {
    for package in &mut wanted.packages {
        let approvals = desired::computed_approvals(
            &package.name,
            &package.checksum,
            &package.parts,
            &package.tree,
        )?;
        if approvals.is_empty() {
            continue;
        }
        let commands = build::commands_after_without(&package.tree, &package.without)?;
        for (approval, powers_declared) in approvals {
            let present = lock.is_approved(
                &package.name,
                &package.source,
                approval.kind,
                &approval.id,
                &approval.digest,
                &approval.powers,
            );
            let source = commands.iter().find(|command| {
                command.part.kind == approval.kind && command.part.id == approval.id
            });
            let command = source.map_or("command or URL not declared", |source| {
                source.command.as_str()
            });
            let grant = if agent == Agent::Codex
                && approval.kind == ApprovalKind::Hook
                && !has_unverified_expansion(command)
            {
                Some(GrantEvidence {
                    scope: scope.key().into(),
                    plugin: scope.plugin_key(&package.name)?,
                    hook: approval.id.clone(),
                    checksum: package.checksum.clone(),
                })
            } else {
                None
            };
            let case = if !present {
                Some(Case::New)
            } else if local.local_approval_required(&package.name, &package.source, &approval) {
                Some(Case::Local)
            } else if grant
                .as_ref()
                .is_some_and(|grant| !evidence.entries.contains(grant))
                && local.hook_confirmation_required(
                    &package.name,
                    &package.source,
                    &approval,
                    &package.checksum,
                )
            {
                Some(Case::Codex)
            } else {
                None
            };
            if let Some(case) = case {
                needed.push(Needed {
                    package: package.name.clone(),
                    version: package.version.as_ref().map(ToString::to_string),
                    agent: agent.as_str(),
                    kind: approval.kind.as_str(),
                    id: approval.id.clone(),
                    event: source.and_then(|source| source.event.clone()),
                    command: command.into(),
                    powers_declared,
                    case,
                    approval: approval.clone(),
                    grant,
                });
            }
            package.approvals.push(approval);
        }
    }
    Ok(())
}

pub(super) fn add_lock_approvals(lock: &mut Lock, needed: &[Needed]) {
    for part in needed.iter().filter(|part| part.case == Case::New) {
        if let Some(package) = lock
            .packages
            .iter_mut()
            .find(|package| package.name == part.package)
        {
            package.approvals.retain(|approval| {
                approval.kind != part.approval.kind || approval.id != part.approval.id
            });
            package.approvals.push(part.approval.clone());
        }
    }
}

pub(super) fn record_local(
    local: &mut LocalTrust,
    lock: &Lock,
    needed: &[Needed],
) -> Result<(), AdapterError> {
    for part in needed {
        let package = lock
            .packages
            .iter()
            .find(|package| package.name == part.package)
            .expect("needed package is locked");
        local.record(&package.name, &package.source, &part.approval)?;
    }
    Ok(())
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct GrantEvidence {
    scope: String,
    plugin: String,
    hook: String,
    checksum: Checksum,
}

/// Scope-local evidence of exact grants accepted but not yet committed by Codex.
pub(super) struct Evidence {
    path: PathBuf,
    entries: Vec<GrantEvidence>,
}

impl Evidence {
    pub(super) fn read(path: &Path, scope: &ScopeId) -> Result<Self, AdapterError> {
        let entries: Vec<GrantEvidence> = match fs::read(path) {
            Ok(bytes) => {
                serde_json::from_slice(&bytes).map_err(|error| AdapterError::io(path, error))?
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(AdapterError::io(path, error)),
        };
        Ok(Self {
            path: path.into(),
            entries: entries
                .into_iter()
                .filter(|entry| entry.scope == scope.key())
                .collect(),
        })
    }

    fn write(&self) -> Result<(), AdapterError> {
        if self.entries.is_empty() {
            return match fs::remove_file(&self.path) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(AdapterError::io(&self.path, error)),
            };
        }
        let bytes = serde_json::to_vec(&self.entries).expect("grant evidence serializes");
        atomic_write(&self.path, &bytes).map_err(|error| AdapterError::io(&self.path, error))
    }

    pub(super) fn clear_committed(
        &mut self,
        owner: &crate::agents::marker::Owner,
    ) -> Result<(), AdapterError> {
        let count = self.entries.len();
        self.entries.retain(|entry| {
            let key = format!("{}:{}", entry.plugin, entry.hook);
            !owner.trusted.iter().any(|record| {
                record.plugin_key == entry.plugin
                    && record.store_checksum == entry.checksum
                    && record.keys.contains(&key)
            })
        });
        if self.entries.len() != count {
            self.write()?;
        }
        Ok(())
    }

    pub(super) fn prune(&mut self, scope: &ScopeId, lock: &Lock) -> Result<(), AdapterError> {
        let count = self.entries.len();
        self.entries.retain(|entry| {
            lock.packages.iter().any(|package| {
                package.checksum == entry.checksum
                    && scope
                        .plugin_key(&package.name)
                        .is_ok_and(|plugin| plugin == entry.plugin)
            })
        });
        if self.entries.len() != count {
            self.write()?;
        }
        Ok(())
    }

    pub(super) fn accept(&mut self, needed: &[Needed]) -> Result<(), AdapterError> {
        let count = self.entries.len();
        for entry in needed.iter().filter_map(|part| part.grant.as_ref()) {
            if !self.entries.contains(entry) {
                self.entries.push(entry.clone());
            }
        }
        if self.entries.len() != count {
            self.write()?;
        }
        Ok(())
    }

    pub(super) fn grant(
        &mut self,
        adapter: &dyn Adapter,
        env: &AgentEnv,
        scope: &ScopeId,
        wanted: &Desired,
        local: &mut LocalTrust,
        report: &mut Report,
    ) -> Result<bool, AdapterError> {
        let Some(hooks) = adapter.hook_trust() else {
            return Ok(false);
        };
        if !wanted
            .packages
            .iter()
            .any(|package| !package.parts.hooks.is_empty())
        {
            return Ok(false);
        }
        if let Some(owner) = adapter.owned(env, scope)? {
            self.clear_committed(&owner)?;
        }
        let mut changed = false;
        for item in hooks.pending(env, scope)? {
            let entry = GrantEvidence {
                scope: scope.key().into(),
                plugin: item.plugin_key.clone(),
                hook: item.hook.id.clone(),
                checksum: item.store_checksum.clone(),
            };
            let package = wanted.packages.iter().find(|package| {
                package.checksum == entry.checksum
                    && scope
                        .plugin_key(&package.name)
                        .is_ok_and(|key| key == entry.plugin)
            });
            if let Some(package) = package
                && self.entries.contains(&entry)
            {
                let approved = ApprovedTrust::new(scope, package, item)?;
                if report
                    .needed
                    .iter()
                    .any(|part| part.grant.as_ref() == Some(&entry))
                {
                    local.confirm_hook(&approved)?;
                } else {
                    local.resume_hook(&approved)?;
                }
                hooks.grant(env, scope, &[approved])?;
                self.entries.retain(|saved| saved != &entry);
                self.write()?;
                changed = true;
            } else {
                let warning = Diagnostic::warning(format!(
                    "Codex hook {:?} has no pending approval",
                    item.hook.id
                ))
                .cause(item.plugin_key);
                if !report.warnings.contains(&warning) {
                    report.warnings.push(warning);
                }
            }
        }
        Ok(changed)
    }
}

pub(super) fn blocked(case: Answer) -> Diagnostic {
    match case {
        Answer::Declined => Diagnostic::new("installation declined", ExitCode::Failure)
            .help("leave a part out with `without = [...]` in ks.toml"),
        Answer::Unavailable => {
            Diagnostic::new("executable parts need confirmation", ExitCode::Failure)
                .help("run `ks sync` in a terminal, or pass `--trust`")
        }
        Answer::Accepted => unreachable!("accepted prompts do not block"),
    }
}
