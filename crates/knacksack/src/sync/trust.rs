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
        codex::supports_hook_command, local_trust::LocalTrust, state::atomic_write,
    },
    checksum::Checksum,
    lock::{Approval, Lock},
    output::{diagnostic::Diagnostic, sync::review_field},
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
            Self::Codex => "this hook has not been confirmed for Codex on this machine",
        }
    }
}

/// An executable part shown to the user before any installation.
#[derive(Debug, Serialize)]
pub struct Needed {
    pub(crate) package: String,
    version: Option<String>,
    agents: Vec<&'static str>,
    kind: &'static str,
    id: String,
    event: Option<String>,
    command: String,
    powers_declared: bool,
    pub(crate) case: Case,
    earlier_checksum_confirmed: bool,
    #[serde(skip)]
    approval: Approval,
    #[serde(skip)]
    grant: Option<GrantEvidence>,
}

impl Needed {
    /// Render one prompt line with the exact command or URL.
    pub fn description(&self) -> String {
        let version = review_field(self.version.as_deref().unwrap_or("untagged"));
        let event = self
            .event
            .as_ref()
            .map_or_else(String::new, |event| format!(" ({})", review_field(event)));
        let powers = if self.powers_declared {
            "powers declared"
        } else {
            "powers not declared"
        };
        format!(
            "{} {} [{}] {} {}{}: {} ({}, {})",
            review_field(&self.package),
            version,
            self.agents.join(", "),
            self.kind,
            review_field(&self.id),
            event,
            review_field(&self.command),
            if self.earlier_checksum_confirmed {
                "content changed since you confirmed it"
            } else {
                self.case.description()
            },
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
            let grant = if agent == Agent::Codex && source.is_some_and(supports_hook_command) {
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
                let earlier_checksum_confirmed = case == Case::Codex
                    && local.confirmed_earlier_hook(
                        &package.name,
                        &package.source,
                        &approval,
                        &package.checksum,
                    );
                let command = match source.and_then(|source| source.handler.as_deref()) {
                    Some(handler) if handler != "command" => {
                        format!("hook type not a command: {handler}")
                    }
                    _ => command.into(),
                };
                let entry = Needed {
                    package: package.name.clone(),
                    version: package.version.as_ref().map(ToString::to_string),
                    agents: vec![agent.as_str()],
                    kind: approval.kind.as_str(),
                    id: approval.id.clone(),
                    event: source.and_then(|source| source.event.clone()),
                    command,
                    powers_declared,
                    case,
                    earlier_checksum_confirmed,
                    approval: approval.clone(),
                    grant,
                };
                if let Some(previous) = needed.iter_mut().find(|previous| {
                    previous.package == entry.package && previous.approval == entry.approval
                }) {
                    previous.agents.extend(entry.agents);
                    if entry.grant.is_some() {
                        previous.grant = entry.grant;
                    }
                } else {
                    needed.push(entry);
                }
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
    foreign: bool,
}

impl Evidence {
    pub(super) fn read(path: &Path, scope: &ScopeId) -> Result<Self, Diagnostic> {
        let entries: Vec<GrantEvidence> = match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| {
                Diagnostic::new("cannot read pending Codex grants", ExitCode::Failure)
                    .cause(error.to_string())
                    .help(format!("delete `{}`", path.display()))
            })?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(AdapterError::io(path, error).into()),
        };
        let foreign = entries.iter().any(|entry| entry.scope != scope.key());
        Ok(Self {
            path: path.into(),
            foreign,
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
            !owner
                .trusted
                .iter()
                .chain(&owner.user_trusted)
                .any(|record| {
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
        if self.entries.len() != count || self.foreign {
            self.foreign = false;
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
        let count = self.entries.len();
        let owned = adapter.owned(env, scope)?;
        self.entries.retain(|entry| {
            wanted.packages.iter().any(|package| {
                package.checksum == entry.checksum
                    && scope
                        .plugin_key(&package.name)
                        .is_ok_and(|key| key == entry.plugin)
                    && package.parts.hooks.iter().any(|hook| hook.id == entry.hook)
            }) && owned.as_ref().is_none_or(|owner| {
                owner
                    .packages
                    .iter()
                    .find(|p| p.plugin_key == entry.plugin && p.store_checksum == entry.checksum)
                    .is_none_or(|package| package.codex_hook_ids.contains(&entry.hook))
            })
        });
        if self.entries.len() != count {
            self.write()?;
        }
        if !wanted
            .packages
            .iter()
            .any(|package| !package.parts.hooks.is_empty())
        {
            return Ok(false);
        }
        if let Some(owner) = &owned {
            self.clear_committed(owner)?;
        }
        let observed = hooks.observe(env, scope)?;
        let user_trusted: Vec<_> = observed
            .trusted
            .into_iter()
            .filter(|record| {
                self.entries.iter().any(|entry| {
                    record.plugin_key == entry.plugin
                        && record.store_checksum == entry.checksum
                        && record
                            .keys
                            .contains(&format!("{}:{}", entry.plugin, entry.hook))
                })
            })
            .collect();
        hooks.remember_user_trust(env, scope, &user_trusted)?;
        if !user_trusted.is_empty()
            && let Some(owner) = adapter.owned(env, scope)?
        {
            self.clear_committed(&owner)?;
        }
        let mut changed = false;
        for item in observed.pending {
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

pub(super) fn blocked(case: Answer, command: &str) -> Diagnostic {
    match case {
        Answer::Declined => Diagnostic::new("installation declined", ExitCode::Failure)
            .help("leave a part out with `without = [...]` in ks.toml"),
        Answer::Unavailable => {
            Diagnostic::new("executable parts need confirmation", ExitCode::Failure).help(format!(
                "run `{command}` in a terminal, or run `{command} --trust`"
            ))
        }
        Answer::Accepted => unreachable!("accepted prompts do not block"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copied_grant_file_never_authorizes_the_same_package_in_another_project() {
        let dir = tempfile::tempdir().unwrap();
        let first = ScopeId::project(dir.path()).unwrap();
        let project = dir.path().join("second");
        fs::create_dir(&project).unwrap();
        let second = ScopeId::project(&project).unwrap();
        let path = project.join("pending-hook-grants.json");
        let entry = GrantEvidence {
            scope: first.key().into(),
            plugin: first.plugin_key("demo").unwrap(),
            hook: "hooks/hooks.json:session_start:0:0".into(),
            checksum: format!("sha256:{}", "1".repeat(64)).parse().unwrap(),
        };
        fs::write(
            &path,
            serde_json::to_vec(std::slice::from_ref(&entry)).unwrap(),
        )
        .unwrap();
        assert_eq!(Evidence::read(&path, &first).unwrap().entries, [entry]);
        let mut evidence = Evidence::read(&path, &second).unwrap();
        assert!(evidence.entries.is_empty());
        evidence.prune(&second, &Lock::new(Vec::new())).unwrap();
        assert!(!path.exists());
        fs::write(&path, "{").unwrap();
        let error = Evidence::read(&path, &second).err().unwrap();
        assert_eq!(error.help, [format!("delete `{}`", path.display())]);
    }
}
