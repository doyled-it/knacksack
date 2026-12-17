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
    "command",
    "compgen",
    "complete",
    "compopt",
    "continue",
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
    "LINENO",
    "OPTARG",
    "OPTIND",
    "PIPESTATUS",
    "PPID",
    "RANDOM",
    "SECONDS",
    "SHELLOPTS",
    "SHLVL",
    "SRANDOM",
    "UID",
    "_",
];

tested_table! {
    NETWORK_PROGRAMS: &str, network, network;
    curl => "curl",
    wget => "wget",
    ssh => "ssh",
    scp => "scp",
    sftp => "sftp",
    ftp => "ftp",
    telnet => "telnet",
    nc => "nc",
    ncat => "ncat",
    netcat => "netcat",
    ping => "ping",
    dig => "dig",
    host => "host",
    nslookup => "nslookup",
}

#[derive(Clone, Copy, Debug)]
pub(super) enum WriteOperands {
    All,
    Destination,
    Move,
    Sed,
    Dd,
}

tested_table! {
    WRITE_PROGRAMS: (&str, WriteOperands, &[&str]), writes, writes;
    tee => ("tee", WriteOperands::All, &[]),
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
    First(&'static str),
    Include(&'static [&'static str]),
    Prefix(&'static [&'static str]),
    SshCommand,
}

impl Arguments {
    pub(super) fn matches(self, args: &[super::shell::Value]) -> bool {
        match self {
            Self::Any => true,
            Self::NonEmpty => !args.is_empty(),
            Self::First(word) => args.first().is_some_and(|arg| arg.is(word)),
            Self::Include(words) => args.iter().any(|arg| words.iter().any(|word| arg.is(word))),
            Self::Prefix(prefixes) => args.iter().any(|arg| arg.has_prefix(prefixes)),
            Self::SshCommand => ssh_destination(args).is_some_and(|index| index + 1 < args.len()),
        }
    }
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
    awk => ("awk", Arguments::Any),
    gawk => ("gawk", Arguments::Any),
    mawk => ("mawk", Arguments::Any),
    perl => ("perl", Arguments::Include(&["-e", "-E"])),
    git => ("git", Arguments::Prefix(&["-c", "--config-env"])),
    ssh => ("ssh", Arguments::SshCommand),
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

pub(super) const CURL_DATA_OPTIONS: &[&str] = &[
    "-d",
    "--data",
    "--data-ascii",
    "--data-binary",
    "--data-raw",
    "--data-urlencode",
    "--json",
    "-F",
    "--form",
    "--form-string",
    "-H",
    "--header",
    "-A",
    "--user-agent",
    "-e",
    "--referer",
    "-b",
    "--cookie",
];

tested_table! {
    DOWNLOADERS: (&str, Arguments), downloads, download;
    npx => ("npx", Arguments::Any),
    uvx => ("uvx", Arguments::Any),
    pip => ("pip", Arguments::First("install")),
    pip3 => ("pip3", Arguments::First("install")),
    npm => ("npm", Arguments::First("install")),
}

#[derive(Clone, Copy)]
pub(super) enum Environment {
    Names,
    Whole,
    Export,
}

tested_table! {
    ENVIRONMENT_READERS: (&str, Environment), environment_readers, environment;
    printenv => ("printenv", Environment::Names),
    env => ("env", Environment::Whole),
    export => ("export", Environment::Export),
}

tested_table! {
    SENSITIVE_PATHS: &str, sensitive_places, sensitive;
    ssh => "~/.ssh",
    aws => "~/.aws",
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
    codex => "~/.codex",
    claude_config => "~/.config/claude",
    env_file => ".env",
}

pub(super) fn sensitive_path(path: &str) -> bool {
    let path = path
        .strip_prefix("${HOME}")
        .or_else(|| path.strip_prefix("$HOME"))
        .filter(|rest| rest.starts_with('/'))
        .map_or_else(
            || std::borrow::Cow::Borrowed(path),
            |rest| format!("~{rest}").into(),
        );
    let basename = path.rsplit('/').next().unwrap_or_default();
    SENSITIVE_PATHS.iter().any(|place| {
        if *place == ".env" {
            basename == ".env" || basename.starts_with(".env.")
        } else {
            path.strip_prefix(place)
                .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with('/'))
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

    pub(super) fn network(program: &str) {
        let got = read(&format!("{program} https://host.example/path"));
        assert_eq!(got.findings.hosts[0].name, "host.example");
    }

    pub(super) fn writes((program, operands, _): (&str, WriteOperands, &[&str])) {
        let args = match operands {
            WriteOperands::All => "dest",
            WriteOperands::Destination | WriteOperands::Move => "src dest",
            WriteOperands::Sed => "-i 's/a/b/' dest",
            WriteOperands::Dd => "if=src of=dest",
        };
        let got = read(&format!("{program} {args}"));
        assert!(got.findings.writes.iter().any(|item| item.name == "dest"));
    }

    fn example(arguments: Arguments) -> &'static str {
        match arguments {
            Arguments::Any => "",
            Arguments::NonEmpty => "example",
            Arguments::First(word) => word,
            Arguments::Include(words) => words[0],
            Arguments::Prefix(words) => words[0],
            Arguments::SshCommand => "example command",
        }
    }

    pub(super) fn wrapper((program, arguments): (&str, Arguments)) {
        let got = read(&format!("{program} {}", example(arguments)));
        assert_eq!(got.findings.programs[0].name, program);
        assert!(
            got.findings
                .unfollowed
                .iter()
                .any(|item| item.reason == Reason::RunsThroughAWrapper)
        );
    }

    pub(super) fn download((program, arguments): (&str, Arguments)) {
        let got = read(&format!("{program} {}", example(arguments)));
        assert_eq!(got.findings.programs[0].name, program);
        assert!(!got.findings.hosts.is_empty());
        assert!(
            got.findings
                .unfollowed
                .iter()
                .any(|item| item.reason == Reason::DownloadsAndRuns)
        );
    }

    pub(super) fn environment((program, kind): (&str, Environment)) {
        match kind {
            Environment::Whole => assert!(
                read(program)
                    .findings
                    .unfollowed
                    .iter()
                    .any(|item| item.reason == Reason::ReadsWholeEnvironment)
            ),
            Environment::Export => assert_eq!(
                read(&format!("{program} NEW=$TOKEN")).findings.env[0].name,
                "TOKEN"
            ),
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
