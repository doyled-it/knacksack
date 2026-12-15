use std::{fs, io, path::Path, time::Duration};

use crate::{
    ExitCode,
    agents::{
        Agent, OwnerIdentity, ScopeId,
        marker::Owner,
        state::{ScopeLock, owner_path, scope_dir},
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
    pub(crate) fn remove(&self, state: &Path) -> Result<(), Diagnostic> {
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
        let _scope = ScopeLock::acquire(&dir, Duration::from_secs(10))?;
        let owner = Owner::read(&marker, &OwnerIdentity::new(self.agent, &self.scope))?;
        if owner.is_none() {
            return Ok(());
        }
        if owner.and_then(|owner| owner.project_root).as_deref() != Some(self.project())
            || !can_remove(self.project())
        {
            return Err(failure("the recorded project or its parent changed".into()));
        }
        let remove_generated = || -> io::Result<()> {
            for entry in fs::read_dir(&dir)? {
                let entry = entry?;
                let file = entry.file_name();
                let generation = file
                    .to_str()
                    .and_then(|name| name.strip_prefix("marketplace-"));
                if generation.is_some_and(|suffix| {
                    suffix.trim_end_matches(".staging").parse::<u64>().is_ok()
                }) && entry.file_type()?.is_dir()
                {
                    fs::remove_dir_all(entry.path())?;
                }
            }
            let last_owner = [Agent::Claude, Agent::Codex]
                .into_iter()
                .filter(|agent| *agent != self.agent)
                .all(|agent| missing(&owner_path(state, agent, &self.scope)));
            if last_owner {
                for path in [session.stamp_path(), session.grant_evidence_path()] {
                    match fs::remove_file(path) {
                        Ok(()) => (),
                        Err(error) if error.kind() == io::ErrorKind::NotFound => (),
                        Err(error) => return Err(error),
                    }
                }
            }
            fs::remove_file(&marker)
        };
        remove_generated().map_err(|error| failure(error.to_string()))
    }
}

fn missing(project: &Path) -> bool {
    fs::symlink_metadata(project).is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
}

fn can_remove(project: &Path) -> bool {
    project.parent().is_some_and(Path::is_dir) && missing(project)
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
            if can_remove(project) {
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
