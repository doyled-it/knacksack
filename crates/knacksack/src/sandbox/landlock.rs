use std::{
    collections::BTreeSet,
    ffi::OsStr,
    fs::{File, Metadata},
    io::{self, Read},
    os::{
        fd::{AsFd, AsRawFd},
        unix::{ffi::OsStrExt, fs::PermissionsExt},
    },
    path::{Path, PathBuf},
};

use landlock::{
    ABI, Access, AccessFs, AccessNet, CompatLevel, Compatible, PathBeneath, PathFd, PathFdError,
    Ruleset, RulesetAttr, RulesetCreated, RulesetCreatedAttr, RulesetStatus, Scope,
};
use rustix::{
    fs::{CWD, Mode, OFlags, ResolveFlags, openat2},
    process::{Pid, Signal, getppid, set_parent_process_death_signal},
};

use super::{elf, policy::Policy};

#[cfg(test)]
mod tests;

/// Restrict the launcher before it replaces itself. An ordinary exec preserves the
/// parent-death signal, so the launched part receives SIGTERM when its parent dies.
/// The part's children start without that setting.
///
/// A declared host list leaves TCP unrestricted because Landlock matches ports
/// without matching hosts. An empty list blocks TCP bind and connect on ABI 4+.
/// UDP and pathname Unix sockets remain outside this policy.
pub(super) fn apply(
    policy: &Policy,
    level: u8,
    parent: Option<Pid>,
    original: Option<&Path>,
) -> Result<Option<PathBuf>, String> {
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
    let add = |rules: RulesetCreated, path: &Path, access| {
        let fd = match PathFd::new(path) {
            Ok(fd) => fd,
            // Landlock cannot grant individual paths before they exist. An
            // existing declared directory can cover creation inside it.
            Err(PathFdError::OpenCall { source, .. })
                if source.kind() == io::ErrorKind::NotFound =>
            {
                return Ok(rules);
            }
            Err(error) => return Err(error.to_string()),
        };
        let access = if metadata(&fd)?.is_dir() {
            access
        } else {
            access & AccessFs::from_file(abi)
        };
        rules
            .add_rule(PathBeneath::new(fd, access))
            .map_err(apply_error)
    };
    for path in policy.read.iter().chain(&policy.read_files) {
        rules = add(rules, path, read)?;
    }
    for path in &policy.write {
        rules = add(rules, path, write)?;
    }
    let mut interpreters = BTreeSet::new();
    let mut original_interpreter = None;
    for path in &policy.exec {
        let fd = open_executable(path)?;
        if let Some(interpreter) = elf_interpreter(&fd) {
            if Some(path.as_path()) == original {
                original_interpreter = Some(interpreter.clone());
            }
            interpreters.insert(interpreter);
        }
        rules = rules
            .add_rule(PathBeneath::new(fd, exec))
            .map_err(apply_error)?;
    }
    for path in interpreters {
        if let Some(file) = open_interpreter(&path, &policy.write) {
            rules = rules
                .add_rule(PathBeneath::new(file, exec))
                .map_err(|error| {
                    format!(
                        "cannot grant ELF interpreter {path:?}: {}",
                        apply_error(error)
                    )
                })?;
        }
    }

    // The crate sets no_new_privs immediately before restricting the current thread.
    let status = rules.restrict_self().map_err(apply_error)?;
    if !status.no_new_privs || status.ruleset != RulesetStatus::FullyEnforced {
        return Err(format!(
            "Landlock ABI {abi} did not enforce the launch policy"
        ));
    }
    Ok(original_interpreter)
}

fn metadata(fd: &PathFd) -> Result<Metadata, String> {
    fd.as_fd()
        .try_clone_to_owned()
        .and_then(|fd| File::from(fd).metadata())
        .map_err(|error| format!("cannot inspect a Landlock rule path: {error}"))
}

fn open_executable(path: &Path) -> Result<PathFd, String> {
    let fd = PathFd::new(path).map_err(|error| error.to_string())?;
    if !metadata(&fd)?.is_file() {
        return Err(format!(
            "a sandbox executable is not a regular file: {path:?}"
        ));
    }
    Ok(fd)
}

fn elf_interpreter(fd: &PathFd) -> Option<PathBuf> {
    // Read the same regular file that will receive the rule, even if its name changes.
    let file = File::open(format!("/proc/self/fd/{}", fd.as_fd().as_raw_fd())).ok()?;
    let mut prefix = Vec::new();
    file.take(elf::HEADER_LIMIT as u64)
        .read_to_end(&mut prefix)
        .ok()?;
    Some(PathBuf::from(OsStr::from_bytes(elf::interpreter(&prefix)?)))
}

fn open_interpreter(path: &Path, write: &[PathBuf]) -> Option<File> {
    let is_writable = |path: &Path| write.iter().any(|root| path.starts_with(root));
    if !path.is_absolute() || is_writable(path) {
        return None;
    }
    let canonical = path.canonicalize().ok()?;
    if is_writable(&canonical) {
        return None;
    }
    // Open the canonical path without following any replacement symlinks.
    // Inspect and grant the same descriptor, even if the path later changes.
    let file = File::from(
        openat2(
            CWD,
            &canonical,
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOCTTY,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS,
        )
        .ok()?,
    );
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.permissions().mode() & 0o111 == 0 {
        return None;
    }
    let mut prefix = Vec::new();
    (&file)
        .take(elf::HEADER_LIMIT as u64)
        .read_to_end(&mut prefix)
        .ok()?;
    elf::is_loader(&prefix).then_some(file)
}
