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
    "/private/etc",
    "/private/var/db/dyld",
    "/private/var/db/timezone",
    "/private/var/select",
    "/etc",
];
const LINUX_RUNTIME: &[&str] = &[
    "/usr",
    "/bin",
    "/sbin",
    "/lib",
    "/lib32",
    "/lib64",
    "/libx32",
    "/dev/urandom",
    "/proc/self",
    "/etc/ld.so.cache",
    "/etc/ld.so.preload",
    "/etc/localtime",
    "/etc/passwd",
    "/etc/group",
    "/etc/nsswitch.conf",
    "/etc/hosts",
    "/etc/host.conf",
    "/etc/resolv.conf",
    "/etc/gai.conf",
    "/etc/ssl/certs",
    "/etc/ssl/openssl.cnf",
    "/etc/pki/tls/certs",
    "/etc/pki/tls/openssl.cnf",
    "/etc/pki/ca-trust/extracted",
    "/etc/gitconfig",
];
// Keep individual system loaders as fallbacks when the ELF interpreter cannot be inferred.
const LINUX_LOADERS: &[&str] = &[
    "/lib/ld-linux-aarch64.so.1",
    "/lib/ld-linux.so.2",
    "/lib64/ld-linux-x86-64.so.2",
    "/lib/ld-musl-aarch64.so.1",
    "/lib/ld-musl-i386.so.1",
    "/lib/ld-musl-x86_64.so.1",
];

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
    /// Agent override for selecting the active macOS developer tools.
    pub developer_dir: Option<PathBuf>,
}

/// Filesystem and executable lookup supplied by the launcher.
pub trait Resolver {
    /// Return the canonical absolute path of an existing entry.
    fn canonicalize(&self, path: &Path) -> Option<PathBuf>;

    /// Find an executable on the supplied PATH and return its absolute path.
    fn which(&self, name: &str, path: Option<&OsStr>) -> Option<PathBuf>;

    fn children(&self, _path: &Path) -> Vec<PathBuf> {
        Vec::new()
    }

    fn is_file(&self, _path: &Path) -> bool {
        false
    }

    fn is_regular_executable(&self, _path: &Path) -> bool {
        false
    }

    fn read_link(&self, _path: &Path) -> Option<PathBuf> {
        None
    }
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
    /// Individual runtime configuration files.
    pub read_files: Vec<PathBuf>,
    /// Directories whose own entries are readable.
    pub read_directories: Vec<PathBuf>,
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
    /// Developer directory to set for the child when a usable root was found.
    pub(super) developer_dir: Option<PathBuf>,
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
            read.push(resolve_path(
                expand_path(entry, &ctx.home, &ctx.cwd)?,
                resolver,
            )?);
        }

        let mut write = write_paths(table, ctx, resolver)?;
        if os == Os::Linux {
            write.push(PathBuf::from("/dev/null"));
        }
        read.extend(write.iter().cloned());

        let home = lexical_path(&ctx.home);
        let canonical_home = resolve_path(home.clone(), resolver)?;
        let original_path = original_command_path(original_program, ctx)?;
        let is_system_shell =
            |program: &str| matches!(program, "sh" | "bash" | "/bin/sh" | "/bin/bash");
        let mut needs_shell_variants = is_system_shell(original_program);
        let mut exec = vec![resolve_program(
            original_program,
            original_path,
            ctx,
            resolver,
        )?];
        for program in &table.exec {
            let drive_path = matches!(program.as_bytes(), [drive, b':', b'/' | b'\\', ..]
                if drive.is_ascii_alphabetic());
            if matches!(os, Os::Macos | Os::Linux) && (drive_path || program.contains('\\')) {
                if program.contains('\0') || program.split(['/', '\\']).any(|part| part == "..") {
                    return Err(PolicyError::InvalidPath(program.to_owned()));
                }
                if program.contains('/')
                    && !drive_path
                    && !program.starts_with('\\')
                    && !program.starts_with(".\\")
                {
                    expand_path(program, &ctx.home, &ctx.cwd)?;
                }
                continue;
            }
            let path = if program.contains('/') {
                Some(expand_path(program, &ctx.home, &ctx.cwd)?)
            } else {
                original_command_path(program, ctx)?
            };
            match resolve_program(program, path, ctx, resolver) {
                Ok(path) => {
                    exec.push(path);
                    needs_shell_variants |= is_system_shell(program);
                }
                Err(PolicyError::MissingExecutable(_)) => {}
                Err(error) => return Err(error),
            }
        }
        for path in extra_exec {
            validate_rooted_path(&path)?;
            let path = lexical_path(&path);
            let path = resolver.canonicalize(&path).unwrap_or(path);
            validate_rooted_path(&path)?;
            exec.push(path);
        }
        for path in &exec {
            if let Some(prefix) = install_prefix(path, &home, &canonical_home)
                && prefix.parent().is_some()
                && !home.starts_with(prefix)
                && !canonical_home.starts_with(prefix)
            {
                read.push(prefix.to_owned());
            }
        }

        let mut read_files = Vec::new();
        let cwd = lexical_path(&ctx.cwd);
        let canonical_cwd = resolve_path(cwd.clone(), resolver)?;
        let mut read_directories = vec![canonical_cwd.clone(), cwd];
        let mut developer_dir = None;
        if os == Os::Macos {
            let helpers = exec
                .iter()
                .flat_map(|path| framework_helpers(path, resolver))
                .collect::<Vec<_>>();
            let mut protected = write.clone();
            protected.extend([canonical_home, canonical_cwd]);
            if let Some(plugin_dir) = &ctx.plugin_dir {
                protected.push(resolve_path(lexical_path(plugin_dir), resolver)?);
            }
            if let Some(tools) =
                developer_tools(&exec, ctx.developer_dir.as_deref(), &protected, resolver)
            {
                if tools.opens_root {
                    read_directories.push(tools.root.clone());
                }
                developer_dir = Some(tools.root);
                exec.extend(tools.exec);
                read.extend(tools.read);
                read_files.extend(tools.read_files);
            }
            if needs_shell_variants
                || exec
                    .iter()
                    .any(|path| path == Path::new("/bin/sh") || path == Path::new("/bin/bash"))
            {
                exec.extend(["/bin/sh", "/bin/bash"].map(PathBuf::from));
            }
            exec.extend(helpers);
            read_files.extend(openssl_configs(resolver));
        } else if os == Os::Linux {
            exec.extend(
                LINUX_LOADERS
                    .iter()
                    .map(Path::new)
                    .filter(|path| resolver.is_file(path))
                    .filter_map(|path| resolver.canonicalize(path)),
            );
        }
        Ok(Self {
            read: sorted_unique(read),
            read_files,
            read_directories: sorted_unique(read_directories),
            write: sorted_unique(write),
            exec: sorted_unique(exec),
            hosts: sorted_unique(table.net.clone()),
            env: sorted_unique(table.env.clone()),
            proxy: !table.net.is_empty(),
            developer_dir,
        })
    }
}

pub(super) fn write_paths(
    table: &PowerTable,
    ctx: &Context,
    resolver: &dyn Resolver,
) -> Result<Vec<PathBuf>, PolicyError> {
    let mut write = table
        .fs
        .write
        .iter()
        .map(|entry| resolve_path(expand_path(entry, &ctx.home, &ctx.cwd)?, resolver))
        .collect::<Result<Vec<_>, _>>()?;
    write.push(resolve_path(lexical_path(&ctx.state_tmp), resolver)?);
    Ok(write)
}

pub(super) fn can_infer_shebang(
    candidate: &Path,
    plugin: Option<&Path>,
    cwd: &Path,
    write: &[PathBuf],
    resolver: &dyn Resolver,
) -> bool {
    let resolve = |path: &Path| resolve_path(lexical_path(path), resolver).ok();
    let (Some(plugin), Some(cwd), Some(candidate)) =
        (plugin.and_then(resolve), resolve(cwd), resolve(candidate))
    else {
        return false;
    };
    candidate.starts_with(&plugin)
        && (cwd == plugin || !cwd.starts_with(&plugin) || !candidate.starts_with(cwd))
        && !write.iter().any(|root| candidate.starts_with(root))
}

fn runtime_paths(os: Os) -> &'static [&'static str] {
    match os {
        Os::Macos => MACOS_RUNTIME,
        Os::Linux => LINUX_RUNTIME,
        Os::Windows | Os::Other => &[],
    }
}

pub(crate) fn expand_path(entry: &str, home: &Path, cwd: &Path) -> Result<PathBuf, PolicyError> {
    let path = match entry {
        "~" => home.to_owned(),
        "." => cwd.to_owned(),
        _ if entry.starts_with("~/") => home.join(entry[2..].trim_start_matches('/')),
        _ if entry.starts_with("./") => cwd.join(entry[2..].trim_start_matches('/')),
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

fn install_prefix<'a>(path: &'a Path, home: &Path, canonical_home: &Path) -> Option<&'a Path> {
    let parent = path.parent()?;
    if parent.file_name() == Some(OsStr::new("bin")) {
        let prefix = parent.parent()?;
        if prefix
            .parent()
            .is_some_and(|root| root == home || root == canonical_home)
            || ["/opt", "/usr/local", "/opt/homebrew"]
                .iter()
                .any(|root| prefix == Path::new(root))
        {
            Some(parent)
        } else {
            Some(prefix)
        }
    } else {
        Some(parent)
    }
}

const CLT: &str = "/Library/Developer/CommandLineTools";

// Developer-tool aliases on macOS share the /usr/bin/git or xcodebuild shim
// inode. Include standalone xcrun and historical Python and Subversion shims.
const APPLE_SHIMS: &[&str] = &[
    "DeRez",
    "GetFileInfo",
    "ResMerger",
    "Rez",
    "SetFile",
    "SplitForks",
    "actool",
    "agvtool",
    "ar",
    "as",
    "asa",
    "bison",
    "bm4",
    "c++",
    "c++filt",
    "c89",
    "c99",
    "cc",
    "clang",
    "clang++",
    "clangd",
    "cmpdylib",
    "codesign_allocate",
    "cpp",
    "ctags",
    "ctf_insert",
    "desdp",
    "dsymutil",
    "dwarfdump",
    "dyld_info",
    "flex",
    "flex++",
    "g++",
    "gatherheaderdoc",
    "gcc",
    "gcov",
    "genstrings",
    "git",
    "git-receive-pack",
    "git-shell",
    "git-upload-archive",
    "git-upload-pack",
    "gm4",
    "gnumake",
    "gperf",
    "hdxml2manxml",
    "headerdoc2html",
    "ibtool",
    "ictool",
    "indent",
    "install_name_tool",
    "ld",
    "lex",
    "libtool",
    "lipo",
    "lldb",
    "llvm-g++",
    "llvm-gcc",
    "lorder",
    "m4",
    "make",
    "mig",
    "nm",
    "nmedit",
    "objdump",
    "opendiff",
    "otool",
    "pagestuff",
    "pip3",
    "python",
    "python3",
    "ranlib",
    "resolveLinks",
    "rpcgen",
    "sdef",
    "sdp",
    "segedit",
    "size",
    "sourcekit-lsp",
    "stapler",
    "strings",
    "strip",
    "svn",
    "svnadmin",
    "svndumpfilter",
    "svnlook",
    "svnrdump",
    "svnserve",
    "svnsync",
    "svnversion",
    "swift",
    "swiftc",
    "unifdef",
    "unifdefall",
    "vtool",
    "xcdebug",
    "xcodebuild",
    "xcrun",
    "xcscontrol",
    "xcsdiagnose",
    "xctrace",
    "xed",
    "xml2man",
    "yacc",
];

fn trusted_developer_root(root: &Path) -> bool {
    root == Path::new(CLT)
        || (root.ends_with("Contents/Developer")
            && root.ancestors().nth(2).is_some_and(|app| {
                app.parent() == Some(Path::new("/Applications"))
                    && app.extension() == Some(OsStr::new("app"))
            }))
}

fn system_developer_dir(resolver: &dyn Resolver) -> Option<PathBuf> {
    let selection = Path::new("/var/db/xcode_select_link");
    let target = resolver.read_link(selection)?;
    if target.is_absolute() {
        Some(target)
    } else {
        resolver.canonicalize(selection)
    }
}

fn developer_root(dir: PathBuf) -> PathBuf {
    if dir.extension() == Some(OsStr::new("app")) {
        dir.join("Contents/Developer")
    } else {
        dir
    }
}

struct DeveloperTools {
    root: PathBuf,
    exec: Vec<PathBuf>,
    read: Vec<PathBuf>,
    read_files: Vec<PathBuf>,
    opens_root: bool,
}

fn developer_tools(
    exec: &[PathBuf],
    override_dir: Option<&Path>,
    protected: &[PathBuf],
    resolver: &dyn Resolver,
) -> Option<DeveloperTools> {
    let shims: Vec<_> = exec
        .iter()
        .filter_map(|path| {
            (path.parent() == Some(Path::new("/usr/bin")))
                .then(|| path.file_name())
                .flatten()
                .filter(|name| {
                    name.to_str()
                        .is_some_and(|name| APPLE_SHIMS.contains(&name))
                        && resolver.is_regular_executable(path)
                })
        })
        .collect();
    if shims.is_empty() {
        return None;
    }
    override_dir
        .map(Path::to_owned)
        .into_iter()
        .chain(std::iter::once_with(|| system_developer_dir(resolver)).flatten())
        .chain(std::iter::once(CLT.into()))
        .map(developer_root)
        .find_map(|root| developer_tools_at(root, &shims, protected, resolver))
}

fn developer_tools_at(
    root: PathBuf,
    shims: &[&OsStr],
    protected: &[PathBuf],
    resolver: &dyn Resolver,
) -> Option<DeveloperTools> {
    if !valid_rooted_path(&root) || root == Path::new("/") {
        return None;
    }
    let root = resolver.canonicalize(&root)?;
    let is_protected = |path: &Path| protected.iter().any(|prefix| path.starts_with(prefix));
    if !valid_rooted_path(&root) || !trusted_developer_root(&root) || is_protected(&root) {
        return None;
    }
    let in_root = |path: &Path| {
        valid_rooted_path(path) && path != root && path.starts_with(&root) && !is_protected(path)
    };
    let executable = |path: &Path| {
        if !in_root(path) {
            return None;
        }
        canonical_executable(path, resolver).filter(|resolved| in_root(resolved))
    };
    let shim_bin = root.join("usr/bin");
    let bin = resolver.canonicalize(&shim_bin)?;
    if !in_root(&shim_bin) || !in_root(&bin) {
        return None;
    }
    let mut exec = Vec::new();
    let mut read = Vec::new();
    let mut read_files = Vec::new();
    if shims.contains(&OsStr::new("git")) {
        // Bundled Git reads its system configuration even for --version.
        read_files.push(root.join("usr/share/git-core/gitconfig"));
    }
    for name in shims {
        if let Some(tool) = executable(&bin.join(name)) {
            if let Some(version) = framework_version(&tool).filter(|version| in_root(version)) {
                read.push(version.to_owned());
                exec.extend(
                    framework_helpers(&tool, resolver)
                        .iter()
                        .filter_map(|path| executable(path)),
                );
            } else if !tool.starts_with(&bin) {
                let parent = tool.parent().expect("an executable has a parent");
                if parent != root && parent.starts_with(&root) {
                    read.push(parent.to_owned());
                } else {
                    read_files.push(tool.clone());
                }
            }
            exec.push(tool);
            if *name == OsStr::new("python3") {
                let app = root.join("Library/Frameworks/Python3.framework/Versions/Current/Resources/Python.app/Contents/MacOS/Python");
                if let Some(app) = executable(&app) {
                    exec.push(app);
                }
            }
        }
    }
    // Command Line Tools can service an Apple shim without a bundled xcrun.
    let xcrun = shim_bin.join("xcrun");
    if let Some(resolved_xcrun) = executable(&xcrun) {
        // The Apple shim invokes the usr/bin spelling even when it is a symlink.
        read_files.extend([xcrun.clone(), resolved_xcrun.clone()]);
        exec.extend([xcrun, resolved_xcrun]);
    }
    if exec.is_empty() {
        return None;
    }
    // Xcode can supply xcrun as a library loaded by the system shim.
    let libxcrun = root.join("usr/lib/libxcrun.dylib");
    let resolved_libxcrun = in_root(&libxcrun)
        .then(|| resolver.canonicalize(&libxcrun))
        .flatten()
        .filter(|path| in_root(path) && resolver.is_file(path));
    let opens_root = resolved_libxcrun.is_some();
    if let Some(resolved_libxcrun) = resolved_libxcrun {
        if resolved_libxcrun != libxcrun {
            read_files.push(resolved_libxcrun);
        }
        read_files.push(libxcrun);
    }
    let bundle_contents = root.parent().filter(|contents| {
        opens_root
            && root.ends_with("Contents/Developer")
            && contents
                .parent()
                .is_some_and(|app| app.extension() == Some(OsStr::new("app")))
    });
    let xcodebuild = shim_bin.join("xcodebuild");
    if let Some(contents) = bundle_contents
        && let Some(resolved_xcodebuild) = executable(&xcodebuild)
    {
        // Full Xcode's libxcrun starts its bundled xcodebuild during tool lookup.
        if resolved_xcodebuild != xcodebuild {
            read_files.push(resolved_xcodebuild.clone());
            exec.push(resolved_xcodebuild);
        }
        read_files.push(xcodebuild.clone());
        // libxcrun invokes xcodebuild -find through the system shell.
        exec.extend([xcodebuild, PathBuf::from("/bin/sh")]);
        read_files.extend([
            contents.join("Info.plist"),
            contents.join("version.plist"),
            contents.join("Resources/LicenseInfo.plist"),
            PathBuf::from("/Library/Preferences/com.apple.dt.Xcode.plist"),
        ]);
        for path in [
            contents.join("Frameworks"),
            contents.join("PlugIns"),
            contents.join("SharedFrameworks"),
            contents.join("SystemFrameworks"),
            root.join("Library/Frameworks"),
            root.join("Library/Xcode"),
            root.join("Platforms"),
            root.join("SDKs"),
            root.join("Toolchains"),
            root.join("usr/Frameworks"),
            root.join("usr/SharedFrameworks"),
        ] {
            if let Some(resolved) = resolver.canonicalize(&path).filter(|resolved| {
                valid_rooted_path(resolved)
                    && resolved != contents
                    && resolved.starts_with(contents)
                    && !is_protected(&path)
                    && !is_protected(resolved)
            }) {
                if resolved != path {
                    read.push(resolved);
                }
                read.push(path);
            }
        }
    }
    if root == Path::new(CLT) {
        let sdks = root.join("SDKs");
        if in_root(&sdks)
            && let Some(resolved) = resolver.canonicalize(&sdks).filter(|path| in_root(path))
        {
            if resolved != sdks {
                read.push(resolved);
            }
            read.push(sdks);
        }
    }
    read.push(bin);
    Some(DeveloperTools {
        root,
        exec,
        read,
        read_files,
        opens_root,
    })
}

fn canonical_executable(path: &Path, resolver: &dyn Resolver) -> Option<PathBuf> {
    resolver
        .canonicalize(path)
        .filter(|path| valid_rooted_path(path) && resolver.is_regular_executable(path))
}

fn framework_version(program: &Path) -> Option<&Path> {
    let bin = program.parent()?;
    let version = bin.parent()?;
    let versions = version.parent()?;
    let framework = versions.parent()?;
    (bin.ends_with("bin")
        && versions.ends_with("Versions")
        && framework.extension() == Some(OsStr::new("framework"))
        && framework.parent()?.ends_with("Frameworks"))
    .then_some(version)
}

fn framework_helpers(program: &Path, resolver: &dyn Resolver) -> Vec<PathBuf> {
    let Some(version) = framework_version(program) else {
        return Vec::new();
    };
    resolver
        .children(&version.join("Resources"))
        .into_iter()
        .filter(|path| path.extension() == Some(OsStr::new("app")))
        .flat_map(|app| resolver.children(&app.join("Contents/MacOS")))
        .filter(|path| valid_rooted_path(path) && resolver.is_regular_executable(path))
        .collect()
}

fn openssl_configs(resolver: &dyn Resolver) -> Vec<PathBuf> {
    sorted_unique(
        ["/opt/homebrew/etc", "/usr/local/etc"]
            .into_iter()
            .flat_map(|root| resolver.children(Path::new(root)))
            .filter(|path| {
                path.file_name()
                    .is_some_and(|name| name.as_encoded_bytes().starts_with(b"openssl"))
            })
            .map(|path| path.join("openssl.cnf"))
            .filter(|path| resolver.is_file(path))
            .filter_map(|path| resolver.canonicalize(&path))
            .filter(|path| valid_rooted_path(path))
            .collect(),
    )
}

fn sorted_unique<T: Ord>(mut values: Vec<T>) -> Vec<T> {
    values.sort_unstable();
    values.dedup();
    values
}
