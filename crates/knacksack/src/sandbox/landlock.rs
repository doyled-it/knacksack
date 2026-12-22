use std::{fs::File, io, os::fd::AsFd, path::Path};

use landlock::{
    ABI, Access, AccessFs, AccessNet, CompatLevel, Compatible, PathBeneath, PathFd, PathFdError,
    Ruleset, RulesetAttr, RulesetCreated, RulesetCreatedAttr, RulesetStatus, Scope,
};
use rustix::process::{Pid, Signal, getppid, set_parent_process_death_signal};

use super::policy::Policy;

/// Restrict the launcher before it replaces itself. An ordinary exec preserves the
/// parent-death signal, so the launched part receives SIGTERM when its parent dies.
///
/// A declared host list leaves TCP unrestricted because Landlock matches ports
/// without matching hosts. An empty list blocks TCP bind and connect on ABI 4+.
/// UDP and pathname Unix sockets remain outside this policy.
pub(super) fn apply(policy: &Policy, level: u8, parent: Option<Pid>) -> Result<(), String> {
    set_parent_process_death_signal(Some(Signal::TERM))
        .map_err(|error| format!("cannot set the parent-death signal: {error}"))?;
    if getppid() != parent {
        return Err("the parent exited before the sandbox could start".into());
    }

    // ABI 8 is the newest set of filesystem rights this policy uses. Later
    // ABIs add pathname Unix socket mediation, which this policy leaves open.
    // Build against the detected level so older kernels get every supported
    // right and a failure to apply any selected right still aborts the launch.
    let abi = ABI::from(i32::from(level)).min(ABI::V8);
    let apply_error = |error| format!("cannot apply Landlock ABI {abi}: {error}");
    let mut rules = Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessFs::from_all(abi))
        .map_err(apply_error)?;
    if abi >= ABI::V4 && policy.hosts.is_empty() {
        rules = rules
            .handle_access(AccessNet::from_all(ABI::V4))
            .map_err(apply_error)?;
    }
    if abi >= ABI::V6 {
        rules = rules.scope(Scope::from_all(ABI::V6)).map_err(apply_error)?;
    }
    let mut rules = rules.create().map_err(apply_error)?;

    let read = AccessFs::ReadFile | AccessFs::ReadDir;
    let write = read | AccessFs::from_write(abi);
    let exec = AccessFs::ReadFile | AccessFs::Execute;
    let add = |rules: RulesetCreated, path: &Path, access, executable: bool| {
        let fd = match PathFd::new(path) {
            Ok(fd) => fd,
            // Landlock cannot grant individual paths before they exist. An
            // existing declared directory can cover creation inside it.
            Err(PathFdError::OpenCall { source, .. })
                if !executable && source.kind() == io::ErrorKind::NotFound =>
            {
                return Ok(rules);
            }
            Err(error) => return Err(error.to_string()),
        };
        let metadata = fd
            .as_fd()
            .try_clone_to_owned()
            .and_then(|fd| File::from(fd).metadata())
            .map_err(|error| format!("cannot inspect a Landlock rule path: {error}"))?;
        if executable && !metadata.is_file() {
            return Err("a sandbox executable is not a regular file".into());
        }
        let access = if metadata.is_dir() {
            access
        } else {
            access & AccessFs::from_file(abi)
        };
        rules
            .add_rule(PathBeneath::new(fd, access))
            .map_err(apply_error)
    };
    for path in policy.read.iter().chain(&policy.read_files) {
        rules = add(rules, path, read, false)?;
    }
    for path in &policy.write {
        rules = add(rules, path, write, false)?;
    }
    for path in &policy.exec {
        rules = add(rules, path, exec, true)?;
    }

    // The crate sets no_new_privs immediately before restricting the current thread.
    let status = rules.restrict_self().map_err(apply_error)?;
    if !status.no_new_privs || status.ruleset != RulesetStatus::FullyEnforced {
        return Err(format!(
            "Landlock ABI {abi} did not enforce the launch policy"
        ));
    }
    Ok(())
}
