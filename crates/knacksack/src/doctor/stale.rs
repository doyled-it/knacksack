use std::{collections::BTreeSet, fs, io, path::Path};

use crate::{
    ExitCode,
    agents::{
        Adapter, Agent, AgentEnv, Desired, OwnerIdentity, Plan, ScopeId,
        marker::Owner,
        state::{missing_project_with_parent, owner_path, scope_dir},
    },
    output::diagnostic::Diagnostic,
    scope::ScopePaths,
    sync::session::Session,
};

use super::{Doctor, Finding, Machine, Severity};

/// A recorded project whose disappearance can be checked again under lock.
pub(crate) struct StaleProject {
    pub agent: Agent,
    pub scope: ScopeId,
}

impl StaleProject {
    /// The path recorded in the ownership marker.
    pub(crate) fn project(&self) -> &Path {
        self.scope
            .root()
            .expect("stale project has a recorded path")
    }

    /// Remove generated state only while the project is absent and its parent is available.
    pub(crate) fn remove(&self, env: &AgentEnv, adapter: &dyn Adapter) -> Result<(), Diagnostic> {
        let state = &env.state_dir;
        let dir = scope_dir(state, self.agent, &self.scope);
        let marker = owner_path(state, self.agent, &self.scope);
        let failure = |cause: String| {
            Diagnostic::new("could not remove stale project state", ExitCode::Failure)
                .cause(format!("`{}` {cause}", dir.display()))
                .help("`ks doctor --fix` after reviewing the project and state paths")
        };
        let session = Session::new(
            ScopePaths {
                manifest: self.project().join("ks.toml"),
                lock: self.project().join("ks.lock"),
            },
            self.scope.clone(),
            state,
        );
        let _command = session.acquire()?;
        match fs::symlink_metadata(&dir) {
            Ok(metadata) if metadata.is_dir() => (),
            Ok(_) => return Err(failure("state path is not a directory".into())),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(failure(error.to_string())),
        }
        let Some(owner) = Owner::read(&marker, &OwnerIdentity::new(self.agent, &self.scope))?
        else {
            return Ok(());
        };
        if owner.project_root.as_deref() != Some(self.project())
            || !missing_project_with_parent(self.project())
        {
            return Err(failure("the recorded project or its parent changed".into()));
        }
        adapter.apply(
            env,
            &self.scope,
            &Desired::new(Vec::new())?,
            &Plan {
                stale_cleanup: true,
                ..Plan::default()
            },
        ).map_err(|error| {
            let mut diagnostic = Diagnostic::from(error);
            let remaining: BTreeSet<_> = owner.external.iter()
                .chain(owner.pending.iter().flat_map(|pending| &pending.external))
                .filter(|entry| entry.path.len() >= 2 && entry.file.is_file())
                .map(|entry| format!("`{}` in `{}`", entry.path.join("."), entry.file.display()))
                .collect();
            if !remaining.is_empty() {
                diagnostic.causes.extend(remaining);
                diagnostic.help.clear();
                diagnostic.help.push("review the recorded keys, remove any remaining owned entries by hand, then run `ks doctor --fix`".into());
            }
            diagnostic
        })?;
        if !missing(&marker) {
            return Err(failure(
                "the agent still owns settings for this project".into(),
            ));
        }
        let finish = || -> io::Result<()> {
            remove_file(&dir.join("scope.lock"))?;
            match fs::remove_dir(&dir) {
                Ok(()) => (),
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::DirectoryNotEmpty
                    ) => {}
                Err(error) => return Err(error),
            }
            let last_owner = [Agent::Claude, Agent::Codex]
                .into_iter()
                .filter(|agent| *agent != self.agent)
                .all(|agent| missing(&owner_path(state, agent, &self.scope)));
            if last_owner {
                for path in [session.stamp_path(), session.grant_evidence_path()] {
                    remove_file(&path)?;
                }
            }
            Ok(())
        };
        finish().map_err(|error| failure(error.to_string()))
    }
}

fn remove_file(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn missing(project: &Path) -> bool {
    fs::symlink_metadata(project).is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
}

pub(super) fn collect(doctor: &Doctor<'_>, result: &mut Machine) {
    for adapter in doctor.adapters {
        let agent = adapter.agent();
        let scopes = match adapter.scopes(doctor.env) {
            Ok(scopes) => scopes,
            Err(error) => {
                result.findings.push(Finding::new(
                    "scopes_unchecked",
                    Severity::Warning,
                    Some(agent),
                    None,
                    error.into(),
                ));
                continue;
            }
        };
        let mut unavailable = Vec::new();
        let mut removable = Vec::new();
        for scope in scopes {
            let Some(project) = scope.root() else {
                continue;
            };
            if !missing(project) {
                continue;
            }
            let path = project.display().to_string();
            if missing_project_with_parent(project) {
                removable.push(path);
                result.stale.push(StaleProject { agent, scope });
            } else {
                unavailable.push(path);
            }
        }
        for (paths, can_fix) in [(removable, true), (unavailable, false)] {
            if paths.is_empty() {
                continue;
            }
            let mut diagnostic = Diagnostic::warning(format!(
                "{} has ks state for {} missing {}",
                agent.display_name(),
                paths.len(),
                if paths.len() == 1 {
                    "project"
                } else {
                    "projects"
                }
            ))
            .help(if can_fix {
                "`ks doctor --fix`"
            } else {
                "make the parent folder available and run `ks doctor` again"
            });
            if doctor.verbose {
                diagnostic.causes.extend(paths);
            }
            result.findings.push(Finding::new(
                "stale_project",
                Severity::Note,
                Some(agent),
                None,
                diagnostic,
            ));
        }
    }
}
