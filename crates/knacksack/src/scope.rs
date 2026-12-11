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

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ScopeError {
    NoProject,
    NoHome,
    BrokenManifest { path: PathBuf, message: String },
}

impl fmt::Display for ScopeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoProject => f.write_str("no knacksack project found"),
            Self::NoHome => f.write_str("no global knacksack config directory found"),
            Self::BrokenManifest { path, message } => write!(f, "{}: {message}", path.display()),
        }
    }
}

impl std::error::Error for ScopeError {}

impl From<ScopeError> for Diagnostic {
    fn from(error: ScopeError) -> Self {
        match error {
            ScopeError::NoProject => Self::new(error.to_string(), ExitCode::Failure)
                .cause("no project manifest was found before the repository or home boundary")
                .help("run `ks init`"),
            ScopeError::NoHome => Self::new(error.to_string(), ExitCode::Failure)
                .cause("the config directory must have an absolute path")
                .help("set KNACKSACK_CONFIG_DIR"),
            ScopeError::BrokenManifest { ref path, .. } => {
                Self::new("invalid project manifest", ExitCode::Failure)
                    .cause(error.to_string())
                    .help(format!("fix the manifest at `{}`", path.display()))
            }
        }
    }
}

/// Resolve the global config directory using the supplied environment.
pub fn global_dir(env: &ScopeEnv) -> Result<PathBuf, ScopeError> {
    let dir = if let Some(dir) = env
        .knacksack_config_dir
        .as_ref()
        .filter(|dir| !dir.as_os_str().is_empty())
    {
        dir.clone()
    } else if env.is_windows {
        env.appdata
            .as_ref()
            .ok_or(ScopeError::NoHome)?
            .join("knacksack")
    } else {
        env.home
            .as_ref()
            .ok_or(ScopeError::NoHome)?
            .join(".config")
            .join("knacksack")
    };
    if dir.is_absolute() {
        Ok(dir)
    } else {
        Err(ScopeError::NoHome)
    }
}

/// Find the nearest project at or below the first repository or home boundary.
pub fn find_project_root(start: &Path, home: Option<&Path>) -> Result<PathBuf, ScopeError> {
    let canonical = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_owned());
    let canonical_start = start.canonicalize().ok();
    let home = home.map(canonical);
    for dir in canonical_start.as_deref().unwrap_or(start).ancestors() {
        let fallback = canonical_start.is_none().then(|| canonical(dir));
        let dir = fallback.as_deref().unwrap_or(dir);
        let manifest = dir.join(MANIFEST);
        if manifest.is_file() && (has_dependencies(&manifest)? || dir.join(LOCK).is_file()) {
            return Ok(dir.to_owned());
        }
        if Some(dir) == home.as_deref() || dir.join(".git").symlink_metadata().is_ok() {
            break;
        }
    }
    Err(ScopeError::NoProject)
}

fn has_dependencies(manifest: &Path) -> Result<bool, ScopeError> {
    let broken = |message| ScopeError::BrokenManifest {
        path: manifest.to_owned(),
        message,
    };
    let text = fs::read_to_string(manifest).map_err(|error| broken(error.to_string()))?;
    let table = text
        .parse::<toml::Table>()
        .map_err(|error| broken(error.message().to_owned()))?;
    Ok(table.get("dependencies").is_some_and(toml::Value::is_table))
}

/// Locate the manifest and lock for the selected scope.
pub fn paths_for(scope: Scope, cwd: &Path, env: &ScopeEnv) -> Result<ScopePaths, ScopeError> {
    let dir = match scope {
        Scope::Project => find_project_root(cwd, env.home.as_deref())?,
        Scope::Global => global_dir(env)?,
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
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let appdata = temp.path().join("appdata");
        let custom = temp.path().join("custom");
        for (is_windows, override_dir, expected) in [
            (false, None, home.join(".config/knacksack")),
            (false, Some(PathBuf::new()), home.join(".config/knacksack")),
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
            assert_eq!(global_dir(&env).unwrap(), expected);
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
        let home = temp.path().canonicalize().unwrap();
        let home = home.as_path();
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
            let boundary = temp.path().canonicalize().unwrap().join("boundary");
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
        let root = temp.path().canonicalize().unwrap();
        let root = root.as_path();
        let cwd = root.join("nested");
        fs::create_dir(&cwd).unwrap();
        fs::write(root.join("ks.toml"), "[dependencies]\n").unwrap();
        let lock = cwd.join("ks.lock");
        fs::write(&lock, "").unwrap();
        assert_eq!(find_project_root(&cwd, Some(root)).unwrap(), root);

        fs::remove_file(lock).unwrap();
        fs::write(cwd.join("ks.toml"), "dependencies = false\n").unwrap();
        assert_eq!(find_project_root(&cwd, Some(root)).unwrap(), root);
    }
    #[test]
    fn global_dir_requires_an_absolute_platform_base_or_override() {
        let temp = tempfile::tempdir().unwrap();
        for env in [
            ScopeEnv::default(),
            ScopeEnv {
                is_windows: true,
                home: Some(temp.path().to_owned()),
                ..ScopeEnv::default()
            },
            ScopeEnv {
                home: Some(PathBuf::from("relative")),
                ..ScopeEnv::default()
            },
            ScopeEnv {
                knacksack_config_dir: Some(PathBuf::from("relative")),
                ..ScopeEnv::default()
            },
        ] {
            let error = global_dir(&env).unwrap_err();
            assert_eq!(error, ScopeError::NoHome);
            assert_eq!(Diagnostic::from(error).help, ["set KNACKSACK_CONFIG_DIR"]);
        }
    }

    #[test]
    fn process_scope_reads_the_platform_environment() {
        assert_eq!(
            ScopeEnv::from_process(),
            ScopeEnv {
                knacksack_config_dir: std::env::var_os("KNACKSACK_CONFIG_DIR").map(PathBuf::from),
                home: std::env::home_dir(),
                appdata: std::env::var_os("APPDATA").map(PathBuf::from),
                is_windows: cfg!(windows),
            }
        );
    }

    #[test]
    fn relative_start_returns_the_canonical_project_root() {
        let temp = tempfile::tempdir_in(".").unwrap();
        let root = temp.path().canonicalize().unwrap();
        let name = root.file_name().unwrap();
        fs::write(root.join("ks.toml"), "[dependencies]\n").unwrap();
        fs::create_dir(root.join("nested")).unwrap();
        assert_eq!(
            find_project_root(&Path::new(name).join("nested"), None).unwrap(),
            root
        );
        assert_eq!(
            find_project_root(&Path::new(name).join("missing"), None).unwrap(),
            root
        );
        assert_eq!(
            find_project_root(
                &Path::new(name).join("nested").join("missing"),
                Some(&root.join("nested"))
            ),
            Err(ScopeError::NoProject)
        );
    }

    #[test]
    fn noncanonical_home_stops_the_walk() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let home = root.join("home");
        let start = home.join("nested");
        fs::create_dir_all(&start).unwrap();
        fs::write(root.join("ks.toml"), "[dependencies]\n").unwrap();
        let alias = home.join("nested").join("..");
        #[cfg(unix)]
        let alias = {
            let link = root.join("home-link");
            std::os::unix::fs::symlink(&alias, &link).unwrap();
            link
        };
        assert_eq!(
            find_project_root(&start, Some(&alias)),
            Err(ScopeError::NoProject)
        );
    }

    #[test]
    fn reports_the_nearest_broken_manifest_even_when_a_lock_is_present() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let start = root.join("nested");
        fs::create_dir(&start).unwrap();
        fs::write(root.join("ks.toml"), "[dependencies]\n").unwrap();
        let path = start.join("ks.toml");
        fs::write(&path, "[dependencies\n").unwrap();
        fs::write(start.join("ks.lock"), "").unwrap();
        let error = find_project_root(&start, None).unwrap_err();
        let ScopeError::BrokenManifest {
            path: actual,
            message,
        } = &error
        else {
            panic!("expected a broken manifest, got {error:?}");
        };
        assert_eq!(actual, &path);
        assert!(message.contains("expected"), "{message}");
        let diagnostic = Diagnostic::from(error);
        assert!(diagnostic.causes[0].contains(&path.display().to_string()));
    }
}
