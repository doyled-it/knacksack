//! Check sandbox state and generated commands.

use std::{collections::BTreeSet, fs, io::ErrorKind, path::Path};

use crate::{
    agents::{Agent, Owned},
    output::{diagnostic::Diagnostic, sanitize},
    sandbox::generation::Launcher,
    sync::session::Session,
};

use super::{Doctor, Finding, Scoped, Selected, Severity, ks};

const LAUNCHER: &str = "sandbox_launcher";

fn launcher_issue(link: &Path, executable: &Path) -> Option<&'static str> {
    match fs::symlink_metadata(link) {
        Ok(metadata) if !metadata.is_symlink() => return Some("is not a symbolic link"),
        Ok(_) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => return Some("is missing"),
        Err(_) => return Some("could not be checked"),
    }
    match link.canonicalize() {
        Ok(target)
            if executable
                .canonicalize()
                .as_ref()
                .is_ok_and(|exe| *exe == target) =>
        {
            None
        }
        Ok(_) => Some("points to a different binary"),
        Err(error) if error.kind() == ErrorKind::NotFound => Some("has a missing target"),
        Err(_) => Some("could not be resolved"),
    }
}

pub(super) fn check_launcher(
    selected: &Selected<'_>,
    agent: Agent,
    owned: &Owned,
    result: &mut Scoped,
) {
    let links: BTreeSet<_> = owned
        .iter()
        .flat_map(|owner| &owner.packages)
        .filter_map(|package| package.launcher.as_deref())
        .collect();
    let Ok(executable) = std::env::current_exe() else {
        return;
    };
    for link in links {
        if let Some(issue) = launcher_issue(link, &executable) {
            let scope = &selected.session.scope;
            let path = sanitize::entry(&link.to_string_lossy());
            result.findings.push(Finding::new(
                LAUNCHER,
                Severity::Problem,
                Some(agent),
                Some(scope),
                Diagnostic::problem(format!("the sandbox launcher `{path}` {issue}"))
                    .help(format!("run {}", ks(scope, "sync", ""))),
            ));
            result.repair_launcher |= selected.lock.is_some();
        }
    }
}

pub(crate) fn repair_launcher(doctor: &Doctor<'_>, session: &Session) -> Result<(), Finding> {
    let finding = |diagnostic| Finding::failure(LAUNCHER, Some(&session.scope), diagnostic);
    let _guard = session.acquire().map_err(finding)?;
    for adapter in doctor.adapters {
        let owned = adapter
            .owned(doctor.env, &session.scope)
            .map_err(|error| finding(error.into()))?;
        if owned
            .iter()
            .flat_map(|owner| &owner.packages)
            .any(|package| package.launcher.is_some())
        {
            let executable = std::env::current_exe().map_err(|error| {
                finding(
                    Diagnostic::problem("could not locate the running binary")
                        .cause(error.to_string()),
                )
            })?;
            return Launcher::inspect(&doctor.env.state_dir, &executable)
                .and_then(|launcher| launcher.refresh())
                .map_err(|error| finding(error.into()));
        }
    }
    Ok(())
}

#[cfg(all(unix, test))]
mod tests {
    use std::{fs, os::unix::fs::symlink};

    use super::*;

    #[test]
    fn launcher_check_distinguishes_missing_dangling_wrong_and_current_links() {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().canonicalize().unwrap();
        let executable = root.join("launcher");
        fs::write(&executable, "").unwrap();
        let launcher = Launcher::inspect(&root.join("state"), &executable).unwrap();
        let link = &launcher.link;
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        assert_eq!(launcher_issue(link, &executable), Some("is missing"));
        symlink(root.join("gone"), link).unwrap();
        assert_eq!(
            launcher_issue(link, &executable),
            Some("has a missing target")
        );
        fs::remove_file(link).unwrap();
        let other = root.join("other");
        fs::write(&other, "").unwrap();
        symlink(&other, link).unwrap();
        assert_eq!(
            launcher_issue(link, &executable),
            Some("points to a different binary")
        );
        fs::remove_file(link).unwrap();
        symlink(&executable, link).unwrap();
        assert_eq!(launcher_issue(link, &executable), None);
    }
}
