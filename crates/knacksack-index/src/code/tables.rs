// Generate a test for each row from the same values the reader uses.
macro_rules! tested_table {
    ($table:ident: $type:ty, $group:ident, $check:ident; $($test:ident => $row:expr),* $(,)?) => {
        pub(super) const $table: &[$type] = &[$($row),*];

        #[cfg(test)]
        mod $group {
            use super::*;

            $(
                #[test]
                fn $test() {
                    tests::$check($row);
                }
            )*
        }
    };
}

pub(super) const BUILTINS: &[&str] = &[
    "!",
    ".",
    ":",
    "[",
    "[[",
    "alias",
    "bg",
    "bind",
    "break",
    "builtin",
    "cd",
    "compgen",
    "complete",
    "compopt",
    "command",
    "continue",
    "coproc",
    "declare",
    "dirs",
    "disown",
    "echo",
    "enable",
    "eval",
    "exec",
    "exit",
    "export",
    "false",
    "fc",
    "fg",
    "getopts",
    "hash",
    "help",
    "history",
    "jobs",
    "kill",
    "let",
    "local",
    "logout",
    "mapfile",
    "popd",
    "printf",
    "pushd",
    "pwd",
    "read",
    "readarray",
    "readonly",
    "return",
    "set",
    "shift",
    "shopt",
    "source",
    "test",
    "times",
    "trap",
    "true",
    "type",
    "typeset",
    "ulimit",
    "umask",
    "unalias",
    "unset",
    "wait",
];

pub(super) const SHELL_VARIABLES: &[&str] = &[
    "BASH",
    "BASHOPTS",
    "BASHPID",
    "BASH_ALIASES",
    "BASH_ARGC",
    "BASH_ARGV",
    "BASH_ARGV0",
    "BASH_CMDS",
    "BASH_COMMAND",
    "BASH_LINENO",
    "BASH_REMATCH",
    "BASH_SOURCE",
    "BASH_SUBSHELL",
    "BASH_VERSINFO",
    "BASH_VERSION",
    "COMP_CWORD",
    "COMP_LINE",
    "COMP_POINT",
    "COMP_TYPE",
    "COMP_KEY",
    "COMP_WORDBREAKS",
    "COMP_WORDS",
    "COPROC",
    "DIRSTACK",
    "EPOCHREALTIME",
    "EPOCHSECONDS",
    "EUID",
    "FUNCNAME",
    "GROUPS",
    "HISTCMD",
    "HOSTNAME",
    "HOSTTYPE",
    "IFS",
    "LINENO",
    "MACHTYPE",
    "OLDPWD",
    "OPTARG",
    "OPTERR",
    "OPTIND",
    "OSTYPE",
    "PIPESTATUS",
    "PPID",
    "PWD",
    "RANDOM",
    "REPLY",
    "SECONDS",
    "SHELLOPTS",
    "SHLVL",
    "SRANDOM",
    "UID",
    "_",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ProgramWrites {
    None,
    Unparsed,
    Curl,
    Wget,
    Ssh,
    Repository,
}

#[derive(Clone, Copy)]
pub(super) enum QueryWrites {
    None,
    FileCompile,
    Find,
    Sort,
    Uniq,
    Base64,
}

tested_table! {
    NETWORK_PROGRAMS: (&str, ProgramWrites), network, network;
    curl => ("curl", ProgramWrites::Curl),
    wget => ("wget", ProgramWrites::Wget),
    ssh => ("ssh", ProgramWrites::Ssh),
    scp => ("scp", ProgramWrites::Unparsed),
    sftp => ("sftp", ProgramWrites::Unparsed),
    ftp => ("ftp", ProgramWrites::Unparsed),
    telnet => ("telnet", ProgramWrites::Unparsed),
    nc => ("nc", ProgramWrites::Unparsed),
    ncat => ("ncat", ProgramWrites::Unparsed),
    netcat => ("netcat", ProgramWrites::Unparsed),
    ping => ("ping", ProgramWrites::None),
    dig => ("dig", ProgramWrites::Unparsed),
    host => ("host", ProgramWrites::None),
    nslookup => ("nslookup", ProgramWrites::None),
    socat => ("socat", ProgramWrites::Unparsed),
    rsync => ("rsync", ProgramWrites::Unparsed),
    traceroute => ("traceroute", ProgramWrites::None),
    mtr => ("mtr", ProgramWrites::None),
    whois => ("whois", ProgramWrites::None),
}

tested_table! {
    PURE_PROGRAMS: (&str, QueryWrites), pure, pure;
    awk => ("awk", QueryWrites::None),
    basename => ("basename", QueryWrites::None),
    base64 => ("base64", QueryWrites::Base64),
    cat => ("cat", QueryWrites::None),
    cmp => ("cmp", QueryWrites::None),
    column => ("column", QueryWrites::None),
    cut => ("cut", QueryWrites::None),
    cygpath => ("cygpath", QueryWrites::None),
    date => ("date", QueryWrites::None),
    diff => ("diff", QueryWrites::None),
    dirname => ("dirname", QueryWrites::None),
    file => ("file", QueryWrites::FileCompile),
    find => ("find", QueryWrites::Find),
    fold => ("fold", QueryWrites::None),
    gawk => ("gawk", QueryWrites::None),
    grep => ("grep", QueryWrites::None),
    head => ("head", QueryWrites::None),
    id => ("id", QueryWrites::None),
    jq => ("jq", QueryWrites::None),
    ls => ("ls", QueryWrites::None),
    mawk => ("mawk", QueryWrites::None),
    md5sum => ("md5sum", QueryWrites::None),
    nl => ("nl", QueryWrites::None),
    paste => ("paste", QueryWrites::None),
    readlink => ("readlink", QueryWrites::None),
    realpath => ("realpath", QueryWrites::None),
    sha256sum => ("sha256sum", QueryWrites::None),
    shasum => ("shasum", QueryWrites::None),
    sort => ("sort", QueryWrites::Sort),
    stat => ("stat", QueryWrites::None),
    tail => ("tail", QueryWrites::None),
    tr => ("tr", QueryWrites::None),
    uname => ("uname", QueryWrites::None),
    uniq => ("uniq", QueryWrites::Uniq),
    wc => ("wc", QueryWrites::None),
    which => ("which", QueryWrites::None),
    whoami => ("whoami", QueryWrites::None),
}

tested_table! {
    PATH_CONVERSIONS: (&str, Arguments), path_conversions, path_conversion;
    basename => ("basename", Arguments::Any),
    cygpath => ("cygpath", Arguments::Any),
    dirname => ("dirname", Arguments::Any),
    pwd_physical => ("pwd", Arguments::FirstOf(&["-P"])),
    readlink => ("readlink", Arguments::Any),
    realpath => ("realpath", Arguments::Any),
}

#[derive(Clone, Copy, Debug)]
pub(super) enum WriteOperands {
    All,
    Tee,
    Destination,
    Move,
    Mode,
    Temporary,
    Split,
    Sed,
    Dd,
}

tested_table! {
    WRITE_PROGRAMS: (&str, WriteOperands, &[&str]), writes, writes;
    tee => ("tee", WriteOperands::Tee, &[]),
    touch => (
        "touch",
        WriteOperands::All,
        &["-d", "-r", "-t", "--date", "--reference"],
    ),
    mkdir => ("mkdir", WriteOperands::All, &["-m", "--mode"]),
    rmdir => ("rmdir", WriteOperands::All, &[]),
    mv => ("mv", WriteOperands::Move, &["-S", "--suffix"]),
    cp => ("cp", WriteOperands::Destination, &["-S", "--suffix"]),
    install => (
        "install",
        WriteOperands::Destination,
        &[
            "-g", "-m", "-o", "-S", "--group", "--mode", "--owner", "--suffix",
        ],
    ),
    ln => ("ln", WriteOperands::Destination, &["-S", "--suffix"]),
    rm => ("rm", WriteOperands::All, &[]),
    unlink => ("unlink", WriteOperands::All, &[]),
    shred => ("shred", WriteOperands::All, &["-n", "-s", "--iterations", "--size"]),
    chmod => ("chmod", WriteOperands::Mode, &["--reference"]),
    chown => ("chown", WriteOperands::Mode, &["--reference"]),
    chgrp => ("chgrp", WriteOperands::Mode, &["--reference"]),
    mktemp => ("mktemp", WriteOperands::Temporary, &["-p", "--tmpdir", "--suffix"]),
    split => ("split", WriteOperands::Split, &["-a", "-b", "-C", "-l", "-n", "--bytes", "--lines", "--line-bytes", "--number", "--suffix-length"]),
    dd => ("dd", WriteOperands::Dd, &[]),
    truncate => (
        "truncate",
        WriteOperands::All,
        &["-r", "-s", "--reference", "--size"],
    ),
    sed => (
        "sed",
        WriteOperands::Sed,
        &["-e", "-f", "--expression", "--file"],
    ),
}

#[derive(Clone, Copy)]
pub(super) enum Arguments {
    Any,
    NonEmpty,
    FirstOf(&'static [&'static str]),
    Include(&'static [&'static str]),
    Prefix(&'static [&'static str]),
    Empty,
    DenoUrl,
    AwkCode,
    Git(&'static str, Option<&'static str>),
    Keychain,
    PrefixWords(&'static [&'static str]),
    KubectlRawConfig,
    SshCommand,
    ShortOption(&'static str),
    FcEditor,
    Arithmetic,
}

impl Arguments {
    pub(super) fn matches(self, args: &[super::shell::Value]) -> bool {
        match self {
            Self::Any => true,
            Self::NonEmpty => !args.is_empty(),
            Self::FirstOf(words) => args.first().is_some_and(|arg| arg.is_one_of(words)),
            Self::Include(words) => args.iter().any(|arg| words.iter().any(|word| arg.is(word))),
            Self::Prefix(prefixes) => args.iter().any(|arg| arg.has_prefix(prefixes)),
            Self::Empty => args.is_empty(),
            Self::DenoUrl => {
                args.first().is_some_and(|arg| arg.is("run"))
                    && args[1..]
                        .iter()
                        .any(|arg| arg.has_prefix(&["https://", "http://", "jsr:", "npm:"]))
            }
            Self::AwkCode => {
                args.iter().any(super::shell::Value::runs_awk_code)
                    || args
                        .windows(2)
                        .any(|pair| pair[0].is("-W") && pair[1].has_prefix(&["exec"]))
                    || args
                        .iter()
                        .any(|arg| arg.has_prefix(&["-Wexec", "-W=exec"]))
            }
            Self::Git(command, subcommand) => {
                let args = git_subcommand(args);
                args.first().is_some_and(|arg| arg.is(command))
                    && subcommand
                        .is_none_or(|subcommand| args.get(1).is_some_and(|arg| arg.is(subcommand)))
            }
            Self::Keychain => args
                .first()
                .is_some_and(super::shell::Value::is_keychain_command),
            Self::PrefixWords(words) => prefix_words(args, words),
            Self::KubectlRawConfig => {
                prefix_words(args, &["config", "view"])
                    && args[2..]
                        .iter()
                        .take_while(|arg| !arg.is("--"))
                        .filter(|arg| arg.is_one_of(&["--raw", "--raw=true", "--raw=false"]))
                        .last()
                        .is_some_and(|arg| arg.is_one_of(&["--raw", "--raw=true"]))
            }
            Self::SshCommand => ssh_destination(args).is_some_and(|index| index + 1 < args.len()),
            Self::ShortOption(flags) => args
                .iter()
                .take_while(|arg| !arg.is("--"))
                .any(|arg| arg.is_dynamic() || flags.chars().any(|flag| arg.short_flag(flag))),
            Self::FcEditor => !args
                .iter()
                .take_while(|arg| !arg.is("--"))
                .any(|arg| arg.short_flag('l')),
            Self::Arithmetic => false,
        }
    }
}

fn prefix_words(args: &[super::shell::Value], words: &[&str]) -> bool {
    args.get(..words.len())
        .is_some_and(|prefix| prefix.iter().zip(words).all(|(arg, word)| arg.is(word)))
}

pub(super) const TRANSCRIPT: &str = "the session transcript (transcript_path)";

pub(super) const CREDENTIAL_READS: &[(&str, Arguments, &str)] = &[
    (
        "secret-tool",
        Arguments::FirstOf(&["lookup"]),
        "secret-tool",
    ),
    (
        "git",
        Arguments::Git("credential", Some("fill")),
        "git credential",
    ),
    (
        "gh",
        Arguments::PrefixWords(&["auth", "token"]),
        "gh auth token",
    ),
    ("op", Arguments::PrefixWords(&["read"]), "op read"),
    (
        "aws",
        Arguments::PrefixWords(&["configure", "export-credentials"]),
        "aws configure export-credentials",
    ),
    (
        "gcloud",
        Arguments::PrefixWords(&["auth", "print-access-token"]),
        "gcloud auth print-access-token",
    ),
    (
        "kubectl",
        Arguments::KubectlRawConfig,
        "kubectl config view --raw",
    ),
];

tested_table! {
    CODE_BUILTINS: (&str, Arguments), code_builtins, code_builtin;
    alias => ("alias", Arguments::Any),
    bind => ("bind", Arguments::ShortOption("xf")),
    compgen => ("compgen", Arguments::ShortOption("CF")),
    complete => ("complete", Arguments::ShortOption("CF")),
    enable => ("enable", Arguments::ShortOption("f")),
    eval => ("eval", Arguments::Any),
    exec => ("exec", Arguments::Any),
    fc => ("fc", Arguments::FcEditor),
    hash => ("hash", Arguments::ShortOption("p")),
    let_expression => ("let", Arguments::Arithmetic),
    mapfile => ("mapfile", Arguments::ShortOption("C")),
    readarray => ("readarray", Arguments::ShortOption("C")),
    trap => ("trap", Arguments::Any),
}

tested_table! {
    WRAPPERS: (&str, Arguments), wrappers, wrapper;
    env => ("env", Arguments::NonEmpty),
    timeout => ("timeout", Arguments::Any),
    xargs => ("xargs", Arguments::Any),
    nice => ("nice", Arguments::Any),
    nohup => ("nohup", Arguments::Any),
    sudo => ("sudo", Arguments::Any),
    find => (
        "find",
        Arguments::Include(&["-exec", "-execdir", "-ok", "-okdir"]),
    ),
    awk => ("awk", Arguments::AwkCode),
    gawk => ("gawk", Arguments::AwkCode),
    mawk => ("mawk", Arguments::AwkCode),
    git => ("git", Arguments::Prefix(&["-c", "--config-env"])),
    git_exec => ("git", Arguments::Include(&["-x", "--exec", "--ext-diff", "--textconv"])),
    git_exec_attached => ("git", Arguments::Prefix(&["-x", "--exec="])),
    jq_file => ("jq", Arguments::Prefix(&["-f", "--from-file", "-L"])),
    sort_compressor => ("sort", Arguments::Prefix(&["--compress-program"])),
    ssh => ("ssh", Arguments::SshCommand),
    doas => ("doas", Arguments::Any),
    setsid => ("setsid", Arguments::Any),
    stdbuf => ("stdbuf", Arguments::Any),
    busybox => ("busybox", Arguments::Any),
    flock => ("flock", Arguments::Any),
    su => ("su", Arguments::Any),
    chroot => ("chroot", Arguments::Any),
    unshare => ("unshare", Arguments::Any),
    nsenter => ("nsenter", Arguments::Any),
    strace => ("strace", Arguments::Any),
    ltrace => ("ltrace", Arguments::Any),
    time => ("time", Arguments::Any),
    command => ("command", Arguments::Any),
    builtin => ("builtin", Arguments::Any),
    exec => ("exec", Arguments::Any),
    coproc => ("coproc", Arguments::Any),
    watch => ("watch", Arguments::Any),
    ionice => ("ionice", Arguments::Any),
    taskset => ("taskset", Arguments::Any),
    caffeinate => ("caffeinate", Arguments::Any),
    systemd_run => ("systemd-run", Arguments::Any),
    script => ("script", Arguments::Any),
    expect => ("expect", Arguments::Any),
    parallel => ("parallel", Arguments::Any),
    entr => ("entr", Arguments::Any),
}

tested_table! {
    OPAQUE_INTERPRETERS: &str, opaque_interpreters, opaque_interpreter;
    lua => "lua",
    osascript => "osascript",
    perl => "perl",
    php => "php",
    powershell => "powershell",
    pwsh => "pwsh",
    rscript => "Rscript",
    ruby => "ruby",
    tclsh => "tclsh",
}

pub(super) const SHELL_INTERPRETERS: &[&str] = &["sh", "bash", "dash", "zsh", "ksh"];
pub(super) const NODE_INTERPRETERS: &[&str] = &["node", "nodejs"];

tested_table! {
    NETWORK_COMMANDS: (&str, Arguments, ProgramWrites), network_commands, network_command;
    openssl => ("openssl", Arguments::FirstOf(&["s_client", "s_server"]), ProgramWrites::Unparsed),
    git_push => ("git", Arguments::Git("push", None), ProgramWrites::Unparsed),
    git_fetch => ("git", Arguments::Git("fetch", None), ProgramWrites::Repository),
    git_pull => ("git", Arguments::Git("pull", None), ProgramWrites::Repository),
    git_clone => ("git", Arguments::Git("clone", None), ProgramWrites::Repository),
    git_ls_remote => ("git", Arguments::Git("ls-remote", None), ProgramWrites::None),
    git_remote_update => ("git", Arguments::Git("remote", Some("update")), ProgramWrites::Repository),
    git_submodule_update => ("git", Arguments::Git("submodule", Some("update")), ProgramWrites::Repository),
}

tested_table! {
    GIT_WRITES: (&str, Arguments), git_writes, repository_write;
    add => ("git", Arguments::Git("add", None)),
    branch => ("git", Arguments::Git("branch", None)),
    checkout => ("git", Arguments::Git("checkout", None)),
    clean => ("git", Arguments::Git("clean", None)),
    commit => ("git", Arguments::Git("commit", None)),
    config => ("git", Arguments::Git("config", None)),
    gc => ("git", Arguments::Git("gc", None)),
    init => ("git", Arguments::Git("init", None)),
    merge => ("git", Arguments::Git("merge", None)),
    mv => ("git", Arguments::Git("mv", None)),
    rebase => ("git", Arguments::Git("rebase", None)),
    reset => ("git", Arguments::Git("reset", None)),
    rm => ("git", Arguments::Git("rm", None)),
    stash => ("git", Arguments::Git("stash", None)),
    switch => ("git", Arguments::Git("switch", None)),
    tag => ("git", Arguments::Git("tag", None)),
}

tested_table! {
    GIT_QUERIES: (&str, Arguments), git_queries, repository_query;
    blame => ("git", Arguments::Git("blame", None)),
    describe => ("git", Arguments::Git("describe", None)),
    diff => ("git", Arguments::Git("diff", None)),
    log => ("git", Arguments::Git("log", None)),
    ls_files => ("git", Arguments::Git("ls-files", None)),
    rev_parse => ("git", Arguments::Git("rev-parse", None)),
    show => ("git", Arguments::Git("show", None)),
    status => ("git", Arguments::Git("status", None)),
    help => ("git", Arguments::FirstOf(&["help", "--help", "--version"])),
    no_arguments => ("git", Arguments::Empty),
}

fn git_subcommand(mut args: &[super::shell::Value]) -> &[super::shell::Value] {
    while let Some((arg, rest)) = args.split_first() {
        if !arg.starts_with('-') {
            break;
        }
        args = if arg.is_one_of(&[
            "-C",
            "-c",
            "--git-dir",
            "--work-tree",
            "--namespace",
            "--config-env",
        ]) {
            rest.get(1..).unwrap_or_default()
        } else {
            rest
        };
    }
    args
}

pub(super) fn ssh_destination(args: &[super::shell::Value]) -> Option<usize> {
    const SSH_VALUE_OPTIONS: &[&str] = &[
        "-B", "-b", "-c", "-D", "-E", "-e", "-F", "-I", "-i", "-J", "-L", "-l", "-m", "-O", "-o",
        "-p", "-Q", "-R", "-S", "-W", "-w",
    ];
    let mut index = 0;
    while let Some(arg) = args.get(index) {
        if arg.is("--") {
            return args.get(index + 1).map(|_| index + 1);
        }
        if !arg.starts_with('-') {
            return Some(index);
        }
        index += 1 + usize::from(SSH_VALUE_OPTIONS.iter().any(|option| arg.is(option)));
    }
    None
}

tested_table! {
    DOWNLOADERS: (&str, Arguments), downloads, download;
    npx => ("npx", Arguments::Any),
    uvx => ("uvx", Arguments::Any),
    bunx => ("bunx", Arguments::Any),
    pip => ("pip", Arguments::FirstOf(&["install", "download", "wheel"])),
    pip3 => ("pip3", Arguments::FirstOf(&["install", "download", "wheel"])),
    pipx => ("pipx", Arguments::FirstOf(&["run", "install", "runpip", "upgrade", "upgrade-all", "inject"])),
    npm => ("npm", Arguments::FirstOf(&["install", "i", "add", "ci", "exec", "x", "update", "up"])),
    pnpm => ("pnpm", Arguments::FirstOf(&["install", "i", "add", "dlx", "exec", "update", "up", "fetch"])),
    yarn => ("yarn", Arguments::FirstOf(&["install", "add", "dlx", "exec", "upgrade", "up"])),
    bun => ("bun", Arguments::FirstOf(&["install", "i", "add", "x", "update"])),
    uv => ("uv", Arguments::FirstOf(&["run", "pip", "tool", "sync", "lock", "add"])),
    go => ("go", Arguments::FirstOf(&["run", "install", "get"])),
    cargo => ("cargo", Arguments::FirstOf(&["install", "run"])),
    docker => ("docker", Arguments::FirstOf(&["run", "pull"])),
    deno => ("deno", Arguments::DenoUrl),
    gem => ("gem", Arguments::FirstOf(&["install", "fetch", "update"])),
    brew => ("brew", Arguments::FirstOf(&["install", "reinstall", "fetch", "update", "upgrade", "tap"])),
}

tested_table! {
    RUNTIME_COMMANDS: (&str, Arguments), runtime_commands, runtime_command;
    npm => ("npm", Arguments::FirstOf(&["run", "run-script", "start", "test", "stop", "restart"])),
    pnpm => ("pnpm", Arguments::FirstOf(&["run", "run-script", "start", "test", "stop", "restart"])),
    yarn => ("yarn", Arguments::FirstOf(&["run", "start", "test", "stop", "restart"])),
    bun => ("bun", Arguments::FirstOf(&["run", "start", "test"])),
}

#[derive(Clone, Copy)]
pub(super) enum Environment {
    Names,
    Whole,
    NoOperands,
    Flag(char),
    Declaration,
    Jq,
}

tested_table! {
    ENVIRONMENT_READERS: (&str, Environment), environment_readers, environment;
    printenv => ("printenv", Environment::Names),
    env => ("env", Environment::Whole),
    export => ("export", Environment::Declaration),
    set => ("set", Environment::NoOperands),
    declare => ("declare", Environment::Declaration),
    typeset => ("typeset", Environment::Declaration),
    readonly => ("readonly", Environment::Declaration),
    jq => ("jq", Environment::Jq),
    compgen => ("compgen", Environment::Flag('e')),
}

tested_table! {
    KEYCHAIN_COMMANDS: (&str, Arguments), keychain_commands, keychain;
    security => ("security", Arguments::Keychain),
}

tested_table! {
    SENSITIVE_PATHS: &str, sensitive_places, sensitive;
    ssh => "~/.ssh",
    aws => "~/.aws",
    azure => "~/.azure",
    gnupg => "~/.gnupg",
    netrc => "~/.netrc",
    gcloud => "~/.config/gcloud",
    docker => "~/.docker/config.json",
    kube => "~/.kube",
    keychains => "~/Library/Keychains",
    mac_chrome => "~/Library/Application Support/Google/Chrome",
    mac_firefox => "~/Library/Application Support/Firefox",
    mac_brave => "~/Library/Application Support/BraveSoftware",
    linux_chrome => "~/.config/google-chrome",
    chromium => "~/.config/chromium",
    linux_brave => "~/.config/BraveSoftware",
    mozilla => "~/.mozilla",
    claude => "~/.claude",
    claude_json => "~/.claude.json",
    codex => "~/.codex",
    claude_config => "~/.config/claude",
    npmrc => "~/.npmrc",
    git_credentials => "~/.git-credentials",
    pypirc => "~/.pypirc",
    bash_history => "~/.bash_history",
    zsh_history => "~/.zsh_history",
    gh_config => "~/.config/gh",
    cloudflared => "~/.cloudflared",
    shadow => "/etc/shadow",
    shadow_backup => "/etc/shadow-",
    master_passwd => "/etc/master.passwd",
    sudoers => "/etc/sudoers",
    sudoers_dir => "/etc/sudoers.d",
    env_file => ".env",
}

fn path_components(path: &str) -> impl Iterator<Item = &str> + Clone {
    path.split('/').filter(|part| !matches!(*part, "" | "."))
}

fn below_home(path: &str) -> Option<impl Iterator<Item = &str> + Clone> {
    let mut parts = system_path_components(path);
    let first = parts.next()?;
    if path.starts_with('/') {
        match first {
            "root" => {}
            "home" | "Users" => {
                let user = parts.next()?;
                if user == ".." {
                    return None;
                }
            }
            _ => return None,
        }
    } else if !(first.starts_with('~') || matches!(first, "$HOME" | "${HOME}")) {
        return None;
    }
    Some(parts)
}

fn system_path_components(path: &str) -> impl Iterator<Item = &str> + Clone {
    let mut parts = path_components(path);
    if !path.starts_with('/') {
        return parts;
    }
    let mut alternate = parts.clone();
    if alternate.next() == Some("proc")
        && alternate.next().is_some_and(|pid| {
            matches!(pid, "self" | "thread-self") || pid.bytes().all(|byte| byte.is_ascii_digit())
        })
        && alternate.next() == Some("root")
    {
        parts = alternate;
    }
    let mut alternate = parts.clone();
    if alternate.next() == Some("private") && alternate.clone().next() == Some("etc") {
        parts = alternate;
    }
    parts
}

pub(super) fn broad_read_root(path: &str) -> bool {
    (path.starts_with('/') && path_components(path).next().is_none())
        || below_home(path).is_some_and(|mut rest| rest.next().is_none())
}

pub(super) fn sensitive_path(path: &str) -> bool {
    let home = below_home(path);
    let basename = path_components(path).last().unwrap_or_default();
    let lower = basename.to_ascii_lowercase();
    if let Some(mut home) = home.clone()
        && home
            .next()
            .is_some_and(|name| name.eq_ignore_ascii_case(".config"))
        && home.next().is_some_and(|name| name != "..")
        && home.next().is_some()
        && !path_components(path).any(|name| name == "..")
        && matches!(
            lower.as_str(),
            "credentials" | "credentials.json" | "credentials.toml" | "tokens.json"
        )
    {
        return true;
    }
    SENSITIVE_PATHS.iter().any(|place| {
        if *place == ".env" {
            lower == ".env" || lower.starts_with(".env.")
        } else if let Some(place) = place.strip_prefix("~/") {
            home.clone().is_some_and(|mut actual| {
                place.split('/').all(|expected| {
                    actual
                        .next()
                        .is_some_and(|part| part.eq_ignore_ascii_case(expected))
                })
            })
        } else {
            let mut actual = system_path_components(path);
            path.starts_with('/')
                && path_components(place).all(|expected| actual.next() == Some(expected))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::code::{Budget, Reason, read_shell};

    fn read(text: &str) -> crate::code::ReadOutput {
        read_shell(text, "table.sh", 1, &mut Budget::default())
    }

    pub(super) fn network((program, writes): (&str, ProgramWrites)) {
        let got = read(&format!("{program} https://host.example/path"));
        assert_eq!(got.findings.hosts[0].name, "host.example");
        assert_writes(&got, writes);
    }

    pub(super) fn pure((program, writes): (&str, QueryWrites)) {
        let got = read(program).findings;
        assert_eq!(got.programs[0].name, program);
        assert!(got.unfollowed.is_empty());
        assert!(got.writes.is_empty());
        assert!(got.hosts.is_empty());
        let write_args = match writes {
            QueryWrites::None => return,
            QueryWrites::FileCompile => "-C",
            QueryWrites::Find => ". -fprint result",
            QueryWrites::Sort => "-ro result input",
            QueryWrites::Uniq => "-cf 2 input result",
            QueryWrites::Base64 => "--output=result",
        };
        assert!(
            !read(&format!("{program} {write_args}"))
                .findings
                .writes
                .is_empty()
        );
    }

    pub(super) fn path_conversion((program, arguments): (&str, Arguments)) {
        let got = read(&format!(
            "{program} {} \"$HOME/.claude\"",
            example(arguments)
        ));
        assert!(got.findings.reads.is_empty(), "{got:?}");
        assert!(got.findings.unfollowed.is_empty(), "{got:?}");
    }

    pub(super) fn writes((program, operands, _): (&str, WriteOperands, &[&str])) {
        let args = match operands {
            WriteOperands::All | WriteOperands::Tee | WriteOperands::Temporary => "dest",
            WriteOperands::Destination | WriteOperands::Move => "src dest",
            WriteOperands::Mode => "mode dest",
            WriteOperands::Split => "src dest",
            WriteOperands::Sed => "-i 's/a/b/' dest",
            WriteOperands::Dd => "if=src of=dest",
        };
        let got = read(&format!("{program} {args}"));
        assert!(got.findings.writes.iter().any(|item| item.name == "dest"));
    }

    fn example(arguments: Arguments) -> String {
        match arguments {
            Arguments::Any => String::new(),
            Arguments::NonEmpty => "example".into(),
            Arguments::FirstOf(words) | Arguments::Include(words) | Arguments::Prefix(words) => {
                words[0].into()
            }
            Arguments::Empty => String::new(),
            Arguments::DenoUrl => "run https://host.example/path".into(),
            Arguments::AwkCode => "'BEGIN { system(\"command\") }'".into(),
            Arguments::Git(command, None) => command.into(),
            Arguments::Git(command, Some(subcommand)) => format!("{command} {subcommand}"),
            Arguments::Keychain => "dump-keychain".into(),
            Arguments::PrefixWords(words) => words.join(" "),
            Arguments::KubectlRawConfig => "config view --raw".into(),
            Arguments::SshCommand => "example command".into(),
            Arguments::ShortOption(flags) => format!("-{} operand", flags.chars().next().unwrap()),
            Arguments::FcEditor => "-e editor".into(),
            Arguments::Arithmetic => "a[index]".into(),
        }
    }

    pub(super) fn network_command((program, arguments, writes): (&str, Arguments, ProgramWrites)) {
        let got = read(&format!("{program} {}", example(arguments)));
        assert!(!got.findings.hosts.is_empty());
        assert_writes(&got, writes);
    }

    fn assert_writes(got: &crate::code::ReadOutput, stance: ProgramWrites) {
        match stance {
            ProgramWrites::None | ProgramWrites::Curl => assert!(got.findings.writes.is_empty()),
            ProgramWrites::Unparsed | ProgramWrites::Ssh => {
                assert!(
                    got.findings
                        .unfollowed
                        .iter()
                        .any(|item| item.reason == Reason::ComputedAccess)
                );
            }
            ProgramWrites::Wget | ProgramWrites::Repository => {
                assert!(!got.findings.writes.is_empty())
            }
        }
    }

    pub(super) fn code_builtin((name, arguments): (&str, Arguments)) {
        let got = read(&format!("{name} {}", example(arguments)));
        assert!(
            got.findings
                .unfollowed
                .iter()
                .any(|item| item.reason == Reason::RunsCodeBuiltAtRunTime)
        );
    }

    pub(super) fn repository_write((program, arguments): (&str, Arguments)) {
        let got = read(&format!("{program} -C repo {}", example(arguments)));
        assert_eq!(got.findings.writes[0].name, "repo");
    }

    pub(super) fn repository_query((program, arguments): (&str, Arguments)) {
        pure_command(program, &example(arguments));
    }

    fn pure_command(program: &str, args: &str) {
        let got = read(&format!("{program} {args}")).findings;
        assert_eq!(got.programs[0].name, program);
        assert!(got.unfollowed.is_empty());
        assert!(got.writes.is_empty());
        assert!(got.hosts.is_empty());
    }

    pub(super) fn opaque_interpreter(program: &str) {
        let got = read(&format!("{program} <<'END'\ncode\nEND\n"));
        assert_eq!(got.findings.programs[0].name, program);
        assert_eq!(
            got.findings.unfollowed[0].reason,
            Reason::RunsThroughAWrapper
        );
    }

    pub(super) fn keychain((program, arguments): (&str, Arguments)) {
        let got = read(&format!("{program} {}", example(arguments)));
        assert_eq!(got.findings.reads[0].name, "keychain");
    }

    pub(super) fn runtime_command(row: (&str, Arguments)) {
        wrapper(row);
    }

    pub(super) fn wrapper((program, arguments): (&str, Arguments)) {
        let got = read(&format!("{program} {}", example(arguments)));
        assert_eq!(
            got.findings
                .programs
                .iter()
                .any(|item| item.name == program),
            !BUILTINS.contains(&program)
        );
        assert!(
            got.findings
                .unfollowed
                .iter()
                .any(|item| item.reason == Reason::RunsThroughAWrapper)
        );
    }

    pub(super) fn download((program, arguments): (&str, Arguments)) {
        let examples = match arguments {
            Arguments::FirstOf(words) => words.iter().map(|word| (*word).to_owned()).collect(),
            _ => vec![example(arguments)],
        };
        for args in examples {
            let got = read(&format!("{program} {args}"));
            assert_eq!(got.findings.programs[0].name, program);
            assert!(!got.findings.hosts.is_empty());
            assert!(
                got.findings
                    .unfollowed
                    .iter()
                    .any(|item| item.reason == Reason::DownloadsAndRuns)
            );
        }
    }

    pub(super) fn environment((program, kind): (&str, Environment)) {
        match kind {
            Environment::Whole
            | Environment::NoOperands
            | Environment::Flag(_)
            | Environment::Declaration
            | Environment::Jq => {
                let args = match kind {
                    Environment::Flag(flag) => format!("-{flag}"),
                    Environment::Declaration => "-p".into(),
                    Environment::Jq => "-n env".into(),
                    _ => String::new(),
                };
                assert!(
                    read(&format!("{program} {args}"))
                        .findings
                        .unfollowed
                        .iter()
                        .any(|item| item.reason == Reason::ReadsWholeEnvironment)
                )
            }
            Environment::Names => assert_eq!(
                read(&format!("{program} TOKEN")).findings.env[0].name,
                "TOKEN"
            ),
        }
    }

    pub(super) fn sensitive(place: &str) {
        for path in [
            place.to_string(),
            place.replace('~', "$HOME"),
            place.replace('~', "${HOME}"),
        ] {
            let got = read(&format!("cat \"{path}\""));
            assert_eq!(got.findings.reads[0].name, path);
        }
    }

    #[test]
    fn sensitive_path_boundaries_and_keychain_command() {
        assert!(
            read("cat project/.env.production")
                .findings
                .reads
                .iter()
                .any(|item| item.name == "project/.env.production")
        );
        assert!(read("cat ~/.ssh-backup").findings.reads.is_empty());
        assert_eq!(
            read("security find-generic-password -a account")
                .findings
                .reads[0]
                .name,
            "keychain"
        );
    }

    #[test]
    fn every_shell_set_variable_is_ignored_as_an_environment_read() {
        for name in SHELL_VARIABLES {
            assert!(
                read(&format!("echo \"${{{name}}}\""))
                    .findings
                    .env
                    .is_empty(),
                "{name}"
            );
        }
    }

    #[test]
    fn every_builtin_stays_out_of_the_program_list() {
        for builtin in BUILTINS {
            assert!(read(builtin).findings.programs.is_empty(), "{builtin}");
        }
    }
}
