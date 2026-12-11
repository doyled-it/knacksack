//! Project and global scope paths.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use crate::{ExitCode, output::diagnostic::Diagnostic};

const MANIFEST: &str = "ks.toml";
const LOCK: &str = "ks.lock";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Scope {
    Project,
    Global,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScopePaths {
    pub manifest: PathBuf,
    pub lock: PathBuf,
}

/// Process settings that affect where scope files are stored.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ScopeEnv {
    pub knacksack_config_dir: Option<PathBuf>,
    pub home: Option<PathBuf>,
    pub appdata: Option<PathBuf>,
    pub is_windows: bool,
}

impl ScopeEnv {
    pub fn from_process() -> Self {
        Self {
            knacksack_config_dir: std::env::var_os("KNACKSACK_CONFIG_DIR").map(PathBuf::from),
            home: std::env::home_dir(),
            appdata: std::env::var_os("APPDATA").map(PathBuf::from),
            is_windows: cfg!(windows),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScopeError {
    NoProject,
}

impl fmt::Display for ScopeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("no knacksack project found")
    }
}

impl std::error::Error for ScopeError {}

impl From<ScopeError> for Diagnostic {
    fn from(error: ScopeError) -> Self {
        Self::new(error.to_string(), ExitCode::Failure)
            .cause("no project manifest was found before the repository or home boundary")
            .help("run `ks init`")
    }
}

/// Resolve the global config directory using the supplied environment.
pub fn global_dir(env: &ScopeEnv) -> PathBuf {
    if let Some(dir) = &env.knacksack_config_dir {
        return dir.clone();
    }
    let home = env.home.as_deref().unwrap_or_else(|| Path::new(""));
    if env.is_windows {
        env.appdata.as_ref().map_or_else(
            || home.join("AppData").join("Roaming").join("knacksack"),
            |appdata| appdata.join("knacksack"),
        )
    } else {
        home.join(".config").join("knacksack")
    }
}

/// Find the nearest project at or below the first repository or home boundary.
pub fn find_project_root(start: &Path, home: Option<&Path>) -> Result<PathBuf, ScopeError> {
    for dir in start.ancestors() {
        let manifest = dir.join(MANIFEST);
        if manifest.is_file() && (dir.join(LOCK).is_file() || has_dependencies(&manifest)) {
            return Ok(dir.to_owned());
        }
        if Some(dir) == home || dir.join(".git").symlink_metadata().is_ok() {
            break;
        }
    }
    Err(ScopeError::NoProject)
}

fn has_dependencies(manifest: &Path) -> bool {
    fs::read_to_string(manifest)
        .ok()
        .and_then(|text| text.parse::<toml::Table>().ok())
        .is_some_and(|table| table.get("dependencies").is_some_and(toml::Value::is_table))
}

/// Locate the manifest and lock for the selected scope.
pub fn paths_for(scope: Scope, cwd: &Path, env: &ScopeEnv) -> Result<ScopePaths, ScopeError> {
    let dir = match scope {
        Scope::Project => find_project_root(cwd, env.home.as_deref())?,
        Scope::Global => global_dir(env),
    };
    Ok(ScopePaths {
        manifest: dir.join(MANIFEST),
        lock: dir.join(LOCK),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn global_paths_follow_the_override_or_platform_default() {
        let home = PathBuf::from("home");
        let appdata = PathBuf::from("appdata");
        let custom = PathBuf::from("custom");
        for (is_windows, override_dir, expected) in [
            (false, None, home.join(".config/knacksack")),
            (true, None, appdata.join("knacksack")),
            (false, Some(custom.clone()), custom.clone()),
            (true, Some(custom.clone()), custom),
        ] {
            let env = ScopeEnv {
                knacksack_config_dir: override_dir,
                home: Some(home.clone()),
                appdata: Some(appdata.clone()),
                is_windows,
            };
            assert_eq!(global_dir(&env), expected);
            assert_eq!(
                paths_for(Scope::Global, Path::new("unused"), &env).unwrap(),
                ScopePaths {
                    manifest: expected.join("ks.toml"),
                    lock: expected.join("ks.lock"),
                }
            );
        }
    }

    #[test]
    fn skips_package_only_manifests_and_uses_the_nearest_project() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let project = home.join("project");
        let package = project.join("package");
        let cwd = package.join("nested");
        fs::create_dir_all(&cwd).unwrap();
        fs::write(home.join("ks.toml"), "[dependencies]\n").unwrap();
        fs::write(project.join("ks.toml"), "[dependencies]\n").unwrap();
        fs::write(package.join("ks.toml"), "[package]\n").unwrap();

        let env = ScopeEnv {
            knacksack_config_dir: None,
            home: Some(home.to_owned()),
            appdata: None,
            is_windows: false,
        };
        assert_eq!(
            paths_for(Scope::Project, &cwd, &env).unwrap(),
            ScopePaths {
                manifest: project.join("ks.toml"),
                lock: project.join("ks.lock"),
            }
        );

        fs::write(package.join("ks.lock"), "").unwrap();
        assert_eq!(find_project_root(&cwd, Some(home)).unwrap(), package);
    }

    #[test]
    fn includes_each_boundary_and_never_walks_above_it() {
        for git_marker in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let boundary = temp.path().join("boundary");
            let cwd = boundary.join("nested");
            fs::create_dir_all(&cwd).unwrap();
            fs::write(temp.path().join("ks.toml"), "[dependencies]\n").unwrap();
            let home = if git_marker {
                fs::write(boundary.join(".git"), "gitdir: elsewhere\n").unwrap();
                None
            } else {
                Some(boundary.as_path())
            };

            let error = find_project_root(&cwd, home).unwrap_err();
            assert!(matches!(error, ScopeError::NoProject));
            assert_eq!(Diagnostic::from(error).help, ["run `ks init`"]);

            fs::write(boundary.join("ks.toml"), "[dependencies]\n").unwrap();
            assert_eq!(find_project_root(&cwd, home).unwrap(), boundary);
        }
    }

    #[test]
    fn skips_orphaned_locks_and_manifests_without_a_dependencies_table() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let cwd = root.join("nested");
        fs::create_dir(&cwd).unwrap();
        fs::write(root.join("ks.toml"), "[dependencies]\n").unwrap();
        let lock = cwd.join("ks.lock");
        fs::write(&lock, "").unwrap();
        assert_eq!(find_project_root(&cwd, Some(root)).unwrap(), root);

        fs::remove_file(lock).unwrap();
        for manifest in ["dependencies = false\n", "[dependencies\n"] {
            fs::write(cwd.join("ks.toml"), manifest).unwrap();
            assert_eq!(find_project_root(&cwd, Some(root)).unwrap(), root);
        }
    }
}
