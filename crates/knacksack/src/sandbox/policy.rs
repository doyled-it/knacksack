use std::ffi::{OsStr, OsString};
use std::fmt;
use std::path::{Component, Path, PathBuf};

use crate::powers::PowerTable;

use super::capability::Os;

const MACOS_RUNTIME: &[&str] = &[
    "/usr",
    "/bin",
    "/sbin",
    "/opt/homebrew/bin",
    "/opt/homebrew/lib",
    "/opt/homebrew/opt",
    "/opt/homebrew/Cellar",
    "/System",
    "/Library/Apple",
    "/Library/Preferences/Logging",
    "/Library/Developer/CommandLineTools",
    "/private/etc",
    "/private/var/db/dyld",
    "/private/var/db/timezone",
    "/private/var/select",
    "/etc",
];
const LINUX_RUNTIME: &[&str] = &["/usr", "/bin", "/sbin", "/lib", "/lib64", "/opt", "/etc"];

/// Launch-time paths supplied by the agent and launcher.
#[derive(Debug)]
pub struct Context {
    /// Home directory used to expand a leading tilde.
    pub home: PathBuf,
    /// Agent working directory used to expand a leading dot.
    pub cwd: PathBuf,
    /// Installed plugin directory.
    pub plugin_dir: Option<PathBuf>,
    /// Private per-part temporary directory under the launcher state directory.
    pub state_tmp: PathBuf,
    /// Agent PATH used to find executable names.
    pub path: Option<OsString>,
}

/// Filesystem and executable lookup supplied by the launcher.
pub trait Resolver {
    /// Return the canonical absolute path of an existing entry.
    fn canonicalize(&self, path: &Path) -> Option<PathBuf>;

    /// Find an executable on the supplied PATH and return its absolute path.
    fn which(&self, name: &str, path: Option<&OsStr>) -> Option<PathBuf>;
}

/// Why a declared policy could not be resolved.
#[derive(Debug, Eq, PartialEq)]
pub enum PolicyError {
    /// A path is unrooted, cannot be represented, or contains a parent component.
    InvalidPath(String),
    /// A launch command contains a parent component or has an invalid executable lookup.
    InvalidCommand(String),
    /// A named executable or explicitly rooted executable path does not exist.
    MissingExecutable(String),
}

impl fmt::Display for PolicyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPath(path) => write!(f, "invalid sandbox path {path:?}"),
            Self::InvalidCommand(command) => write!(f, "invalid sandbox command {command:?}"),
            Self::MissingExecutable(program) => {
                write!(f, "sandbox executable {program:?} was not found")
            }
        }
    }
}

impl std::error::Error for PolicyError {}

/// Resolved filesystem, execution, network and environment permissions.
#[derive(Debug, Eq, PartialEq)]
pub struct Policy {
    /// Paths the part may read.
    pub read: Vec<PathBuf>,
    /// Paths the part may write.
    pub write: Vec<PathBuf>,
    /// Executable files the part may start.
    pub exec: Vec<PathBuf>,
    /// Declared network entries for the proxy.
    pub hosts: Vec<String>,
    /// Declared environment names beyond the base set.
    pub env: Vec<String>,
    /// Whether the policy needs a proxy.
    pub proxy: bool,
}

impl Policy {
    /// Resolve declared powers using the current operating system's runtime paths.
    pub fn resolve(
        table: &PowerTable,
        original_program: &str,
        ctx: &Context,
        resolver: &dyn Resolver,
        extra_exec: Vec<PathBuf>,
    ) -> Result<Self, PolicyError> {
        Self::resolve_for_os(
            table,
            original_program,
            ctx,
            resolver,
            extra_exec,
            Os::current(),
        )
    }

    /// Resolve declared powers against an explicitly selected operating system.
    pub fn resolve_for_os(
        table: &PowerTable,
        original_program: &str,
        ctx: &Context,
        resolver: &dyn Resolver,
        extra_exec: Vec<PathBuf>,
        os: Os,
    ) -> Result<Self, PolicyError> {
        for path in [&ctx.home, &ctx.cwd, &ctx.state_tmp] {
            validate_rooted_path(path)?;
        }
        let mut read = runtime_paths(os)
            .iter()
            .map(PathBuf::from)
            .collect::<Vec<_>>();
        if let Some(path) = &ctx.plugin_dir {
            validate_rooted_path(path)?;
            read.push(resolve_path(lexical_path(path), resolver)?);
        }
        for entry in &table.fs.read {
            read.push(resolve_path(expand_path(entry, ctx)?, resolver)?);
        }

        let mut write = Vec::new();
        for entry in &table.fs.write {
            let path = resolve_path(expand_path(entry, ctx)?, resolver)?;
            read.push(path.clone());
            write.push(path);
        }
        let state_tmp = resolve_path(lexical_path(&ctx.state_tmp), resolver)?;
        read.push(state_tmp.clone());
        write.push(state_tmp);

        let home = lexical_path(&ctx.home);
        let canonical_home = resolve_path(home.clone(), resolver)?;
        let original_path = original_command_path(original_program, ctx)?;
        let mut exec = vec![resolve_program(
            original_program,
            original_path,
            ctx,
            resolver,
        )?];
        for program in &table.exec {
            let path = program
                .contains('/')
                .then(|| expand_path(program, ctx))
                .transpose()?;
            exec.push(resolve_program(program, path, ctx, resolver)?);
        }
        for path in extra_exec {
            validate_rooted_path(&path)?;
            let path = lexical_path(&path);
            let path = resolver.canonicalize(&path).unwrap_or(path);
            validate_rooted_path(&path)?;
            exec.push(path);
        }
        if os == Os::Macos
            && (std::iter::once(original_program)
                .chain(table.exec.iter().map(String::as_str))
                .any(|program| matches!(program, "sh" | "bash" | "/bin/sh" | "/bin/bash"))
                || exec
                    .iter()
                    .any(|path| path == Path::new("/bin/sh") || path == Path::new("/bin/bash")))
        {
            exec.extend(["/bin/sh", "/bin/bash"].map(PathBuf::from));
        }
        for path in &exec {
            if let Some(prefix) = install_prefix(path)
                && prefix.parent().is_some()
                && !home.starts_with(prefix)
                && !canonical_home.starts_with(prefix)
            {
                read.push(prefix.to_owned());
            }
        }

        Ok(Self {
            read: sorted_unique(read),
            write: sorted_unique(write),
            exec: sorted_unique(exec),
            hosts: sorted_unique(table.net.clone()),
            env: sorted_unique(table.env.clone()),
            proxy: !table.net.is_empty(),
        })
    }
}

fn runtime_paths(os: Os) -> &'static [&'static str] {
    match os {
        Os::Macos => MACOS_RUNTIME,
        Os::Linux => LINUX_RUNTIME,
        Os::Windows | Os::Other => &[],
    }
}

fn expand_path(entry: &str, ctx: &Context) -> Result<PathBuf, PolicyError> {
    let path = match entry {
        "~" => ctx.home.clone(),
        "." => ctx.cwd.clone(),
        _ if entry.starts_with("~/") => ctx.home.join(entry[2..].trim_start_matches('/')),
        _ if entry.starts_with("./") => ctx.cwd.join(entry[2..].trim_start_matches('/')),
        _ => PathBuf::from(entry),
    };
    if !valid_rooted_path(&path) {
        return Err(PolicyError::InvalidPath(entry.to_owned()));
    }
    Ok(lexical_path(&path))
}

fn valid_rooted_path(path: &Path) -> bool {
    path.has_root()
        && path.to_str().is_some()
        && !path.as_os_str().as_encoded_bytes().contains(&0)
        && !path.components().any(|piece| piece == Component::ParentDir)
}

fn validate_rooted_path(path: &Path) -> Result<(), PolicyError> {
    if valid_rooted_path(path) {
        Ok(())
    } else {
        Err(PolicyError::InvalidPath(
            path.to_string_lossy().into_owned(),
        ))
    }
}

fn lexical_path(path: &Path) -> PathBuf {
    path.components().collect()
}

fn resolve_path(path: PathBuf, resolver: &dyn Resolver) -> Result<PathBuf, PolicyError> {
    if let Some(canonical) = resolver.canonicalize(&path) {
        validate_rooted_path(&canonical)?;
        return Ok(canonical);
    }
    for ancestor in path.ancestors().skip(1) {
        if let Some(canonical) = resolver.canonicalize(ancestor) {
            let rest = path
                .strip_prefix(ancestor)
                .expect("path starts with its ancestor");
            let resolved = canonical.join(rest);
            validate_rooted_path(&resolved)?;
            return Ok(resolved);
        }
    }
    Ok(path)
}

fn original_command_path(program: &str, ctx: &Context) -> Result<Option<PathBuf>, PolicyError> {
    let path = Path::new(program);
    if program.is_empty()
        || program.contains('\0')
        || path.components().any(|piece| piece == Component::ParentDir)
    {
        return Err(PolicyError::InvalidCommand(program.to_owned()));
    }
    if !program.contains('/') {
        return Ok(None);
    }
    let path = if path.has_root() {
        path.to_path_buf()
    } else {
        ctx.cwd.join(path)
    };
    Ok(Some(lexical_path(&path)))
}

fn resolve_program(
    program: &str,
    path: Option<PathBuf>,
    ctx: &Context,
    resolver: &dyn Resolver,
) -> Result<PathBuf, PolicyError> {
    let found = match path {
        Some(path) => resolver.canonicalize(&path),
        None => match resolver.which(program, ctx.path.as_deref()) {
            Some(path) => {
                if !path.has_root() {
                    return Err(PolicyError::InvalidCommand(program.to_owned()));
                }
                validate_rooted_path(&path)?;
                Some(resolver.canonicalize(&path).unwrap_or(path))
            }
            None => None,
        },
    };
    let path = found.ok_or_else(|| PolicyError::MissingExecutable(program.to_owned()))?;
    validate_rooted_path(&path)?;
    Ok(path)
}

fn install_prefix(path: &Path) -> Option<&Path> {
    let parent = path.parent()?;
    if parent.file_name() == Some(OsStr::new("bin")) {
        parent.parent()
    } else {
        Some(parent)
    }
}

fn sorted_unique<T: Ord>(mut values: Vec<T>) -> Vec<T> {
    values.sort_unstable();
    values.dedup();
    values
}
