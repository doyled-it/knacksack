use super::{
    Finding, Reader, Reason, UNKNOWN_HOST, UNKNOWN_PATH, Value, WriteOperands,
    tables::{ProgramWrites, QueryWrites},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Effect {
    Skip,
    Write,
    Read,
    Config,
    Unknown,
    WriteDefault,
    CurlDestination,
    CurlRemoteNameAll,
    OutputDirectory,
    Url,
    Proxy,
    Operand,
    Netrc,
    CurlData,
    CurlForm,
    CurlUrlencode,
    CurlCookie,
    WgetDestination,
    WgetSpider,
    SshNoCommand,
    SshSetting,
    HistoryWrite,
}

use Effect::*;

#[derive(Clone, Copy)]
struct OptionSpec {
    short: char,
    long: &'static str,
    effect: Effect,
    takes_value: bool,
}

const fn value(short: char, long: &'static str, effect: Effect) -> OptionSpec {
    OptionSpec {
        short,
        long,
        effect,
        takes_value: true,
    }
}

const fn flag(short: char, long: &'static str, effect: Effect) -> OptionSpec {
    OptionSpec {
        short,
        long,
        effect,
        takes_value: false,
    }
}

const CURL: &[OptionSpec] = &[
    value('o', "output", CurlDestination),
    flag('O', "remote-name", WriteDefault),
    flag('\0', "remote-name-all", CurlRemoteNameAll),
    value('\0', "output-dir", OutputDirectory),
    value('c', "cookie-jar", Write),
    value('D', "dump-header", Write),
    value('\0', "trace", Write),
    value('\0', "trace-ascii", Write),
    value('\0', "stderr", Write),
    value('\0', "libcurl", Write),
    value('\0', "etag-save", Write),
    value('\0', "alt-svc", Write),
    value('\0', "hsts", Write),
    flag('n', "netrc", Netrc),
    flag('\0', "netrc-optional", Netrc),
    value('\0', "netrc-file", Read),
    value('d', "data", CurlData),
    value('\0', "data-ascii", CurlData),
    value('\0', "data-binary", CurlData),
    value('\0', "json", CurlData),
    value('\0', "data-raw", Skip),
    value('\0', "data-urlencode", CurlUrlencode),
    value('F', "form", CurlForm),
    value('\0', "form-string", Skip),
    value('T', "upload-file", Read),
    value('H', "header", CurlData),
    value('b', "cookie", CurlCookie),
    value('e', "referer", Skip),
    value('K', "config", Config),
    value('x', "proxy", Proxy),
    value('X', "request", Skip),
    value('A', "user-agent", Skip),
    value('m', "max-time", Skip),
    value('u', "user", Skip),
    value('U', "proxy-user", Skip),
    value('w', "write-out", CurlData),
    value('C', "continue-at", Skip),
    value('E', "cert", Read),
    value('\0', "key", Read),
    value('\0', "cacert", Read),
    value('\0', "capath", Read),
    value('\0', "proxy-cert", Read),
    value('\0', "proxy-key", Read),
    value('\0', "proxy-cacert", Read),
    value('\0', "proxy-capath", Read),
    value('Q', "quote", Skip),
    value('r', "range", Skip),
    value('t', "telnet-option", Skip),
    value('Y', "speed-limit", Skip),
    value('y', "speed-time", Skip),
    value('\0', "url", Url),
    value('\0', "connect-timeout", Skip),
    value('\0', "retry", Skip),
    value('\0', "retry-delay", Skip),
    value('\0', "retry-max-time", Skip),
    value('\0', "resolve", Skip),
    value('\0', "connect-to", Skip),
    value('\0', "proto", Skip),
    value('\0', "proto-redir", Skip),
];

const WGET: &[OptionSpec] = &[
    value('O', "output-document", WgetDestination),
    flag('\0', "spider", WgetSpider),
    value('o', "output-file", Write),
    value('a', "append-output", Write),
    value('\0', "save-cookies", Write),
    value('\0', "warc-file", Write),
    value('\0', "post-data", Skip),
    value('\0', "header", Skip),
    value('\0', "referer", Skip),
    value('\0', "body-data", Skip),
    value('\0', "post-file", Read),
    value('\0', "body-file", Read),
    value('\0', "load-cookies", Read),
    value('i', "input-file", Read),
    value('\0', "config", Config),
    value('\0', "certificate", Read),
    value('\0', "private-key", Read),
    value('\0', "ca-certificate", Read),
    value('\0', "ca-directory", Read),
    value('e', "execute", Unknown),
    value('P', "directory-prefix", OutputDirectory),
    value('U', "user-agent", Skip),
    value('T', "timeout", Skip),
    value('t', "tries", Skip),
    value('w', "wait", Skip),
    value('l', "level", Skip),
    value('A', "accept", Skip),
    value('R', "reject", Skip),
    value('D', "domains", Skip),
    value('I', "include-directories", Skip),
    value('X', "exclude-directories", Skip),
    value('B', "base", Skip),
];

const SSH: &[OptionSpec] = &[
    value('E', "", Write),
    value('L', "", Unknown),
    value('R', "", Unknown),
    value('D', "", Unknown),
    value('w', "", Unknown),
    value('F', "", Config),
    value('S', "", Unknown),
    value('O', "", Unknown),
    value('o', "", SshSetting),
    flag('N', "", SshNoCommand),
    flag('f', "", Unknown),
    value('B', "", Skip),
    value('b', "", Skip),
    value('c', "", Skip),
    value('e', "", Skip),
    value('I', "", Skip),
    value('i', "", Read),
    value('J', "", Skip),
    value('l', "", Skip),
    value('m', "", Skip),
    value('p', "", Skip),
    value('Q', "", Skip),
    value('W', "", Skip),
];

const GIT_CLONE: &[OptionSpec] = &[
    value('b', "branch", Skip),
    value('c', "config", Skip),
    value('j', "jobs", Skip),
    value('o', "origin", Skip),
    value('u', "upload-pack", Skip),
    value('\0', "depth", Skip),
    value('\0', "filter", Skip),
    value('\0', "reference", Skip),
    value('\0', "reference-if-able", Skip),
    value('\0', "revision", Skip),
    value('\0', "separate-git-dir", Write),
    value('\0', "shallow-exclude", Skip),
    value('\0', "shallow-since", Skip),
    value('\0', "template", Skip),
];

const REMOTE_COPY: &[OptionSpec] = &[
    value('B', "", Skip),
    value('F', "", Skip),
    value('i', "", Skip),
    value('J', "", Skip),
    value('l', "", Skip),
    value('o', "", Skip),
    value('P', "", Skip),
    value('S', "", Skip),
];

const RSYNC: &[OptionSpec] = &[
    value('e', "rsh", Skip),
    value('f', "filter", Skip),
    value('\0', "exclude", Skip),
    value('\0', "exclude-from", Skip),
    value('\0', "include", Skip),
    value('\0', "include-from", Skip),
    value('\0', "files-from", Skip),
    value('\0', "password-file", Skip),
    value('\0', "port", Skip),
    value('\0', "rsync-path", Skip),
];

fn url_name(value: &Value, repository: bool) -> Option<&str> {
    let [text] = value.texts.as_slice() else {
        return None;
    };
    let text = if value.dynamic {
        &value.spelling.as_ref()?.text
    } else {
        text
    };
    let text = text.split(['?', '#']).next()?;
    let path = if let Some((_, tail)) = text.split_once("://") {
        tail.split_once('/')?.1
    } else if repository {
        text.split_once(':')
            .filter(|(host, _)| !host.contains('/'))
            .map_or(text, |(_, path)| path)
            .trim_end_matches('/')
    } else {
        text.split_once('/')?.1
    };
    let name = path.rsplit('/').next()?;
    (!name.is_empty() && (!value.dynamic || !name.contains(['$', '`', '\'', '"', '*', '[', ')'])))
        .then_some(name)
}

const SORT: &[OptionSpec] = &[
    value('o', "output", Write),
    value('k', "key", Skip),
    value('t', "field-separator", Skip),
    value('S', "buffer-size", Skip),
    value('T', "temporary-directory", Unknown),
    value('\0', "files0-from", Read),
    value('\0', "batch-size", Skip),
    value('\0', "parallel", Skip),
];

const UNIQ: &[OptionSpec] = &[
    value('f', "skip-fields", Skip),
    value('s', "skip-chars", Skip),
    value('w', "check-chars", Skip),
];

const SPLIT: &[OptionSpec] = &[
    value('a', "suffix-length", Skip),
    value('b', "bytes", Skip),
    value('C', "line-bytes", Skip),
    value('l', "lines", Skip),
    value('n', "number", Skip),
    value('t', "separator", Skip),
    value('\0', "filter", Unknown),
];

const HISTORY: &[OptionSpec] = &[flag('w', "", HistoryWrite), flag('a', "", HistoryWrite)];

type KnownSwitches = (&'static str, &'static [&'static str]);

const CURL_SWITCHES: KnownSwitches = (
    "046BfgGhiIjkLlNpqRsSvVZ#",
    &[
        "compressed",
        "disable",
        "fail",
        "fail-early",
        "fail-with-body",
        "get",
        "globoff",
        "head",
        "help",
        "http0.9",
        "http1.0",
        "http1.1",
        "http2",
        "http3",
        "include",
        "insecure",
        "ipv4",
        "ipv6",
        "location",
        "location-trusted",
        "next",
        "no-buffer",
        "no-progress-meter",
        "parallel",
        "progress-bar",
        "raw",
        "retry-all-errors",
        "show-error",
        "silent",
        "verbose",
        "version",
    ],
);
const WGET_SWITCHES: KnownSwitches = (
    "46bcHhkKmqNnprSvVx",
    &[
        "adjust-extension",
        "background",
        "continue",
        "debug",
        "https-only",
        "inet4-only",
        "inet6-only",
        "mirror",
        "no-check-certificate",
        "no-clobber",
        "no-parent",
        "no-verbose",
        "quiet",
        "recursive",
        "server-response",
        "timestamping",
        "verbose",
        "version",
    ],
);
const SSH_SWITCHES: KnownSwitches = ("46aACGgKknqstTvVXxYy", &[]);
const UNPARSED_SWITCH: OptionSpec = flag('\0', "", Unknown);

/// Scan option clusters up to their first value-taking letter. Any remaining
/// characters belong to that option's value, including letters that are flags.
fn scan<'a>(
    args: &'a [Value],
    specs: &[OptionSpec],
    stop_at_operand: bool,
    known_switches: Option<KnownSwitches>,
    mut apply: impl FnMut(Effect, &Value),
) -> Vec<&'a Value> {
    let mut operands = Vec::new();
    let mut options = true;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if !options {
            apply(Operand, arg);
            operands.push(arg);
            continue;
        }
        let [text] = arg.texts.as_slice() else {
            apply(Unknown, arg);
            apply(Operand, arg);
            continue;
        };
        if arg.dynamic && !text.starts_with('-') {
            apply(Unknown, arg);
        }
        let mut option = |spec: &OptionSpec, attached: Option<&str>| {
            if !spec.takes_value {
                apply(spec.effect, arg);
            } else if let Some(attached) = attached {
                let prefix = &text[..text.len() - attached.len()];
                apply(spec.effect, &arg.stripping(prefix));
            } else if let Some(operand) = args.next() {
                apply(spec.effect, operand);
            } else {
                apply(Unknown, arg);
            }
        };
        if text == "--" {
            options = false;
        } else if let Some(long) = text.strip_prefix("--") {
            let (name, attached) = long
                .split_once('=')
                .map_or((long, None), |(name, value)| (name, Some(value)));
            if let Some(spec) = specs.iter().find(|spec| spec.long == name) {
                option(spec, attached);
            } else if known_switches.is_some_and(|(_, long)| !long.contains(&name)) {
                option(&UNPARSED_SWITCH, None);
            }
        } else if let Some(short) = text.strip_prefix('-').filter(|short| !short.is_empty()) {
            for (index, letter) in short.char_indices() {
                if let Some(spec) = specs.iter().find(|spec| spec.short == letter) {
                    let suffix = &short[index + letter.len_utf8()..];
                    option(
                        spec,
                        (spec.takes_value && !suffix.is_empty()).then_some(suffix),
                    );
                    if spec.takes_value {
                        break;
                    }
                } else if known_switches.is_some_and(|(short, _)| !short.contains(letter)) {
                    option(&UNPARSED_SWITCH, None);
                }
            }
        } else {
            apply(Operand, arg);
            operands.push(arg);
            options &= !stop_at_operand;
        }
    }
    operands
}

fn curl_form_paths(text: &str, mut read: impl FnMut(&str)) {
    let Some((_, body)) = text.split_once('=') else {
        return;
    };
    let Some(body) = body.strip_prefix(['@', '<']) else {
        return;
    };
    let mut field_start = 0;
    let mut path_end = None;
    let mut quoted = false;
    let mut escaped = false;
    for (index, ch) in body.char_indices() {
        if escaped {
            escaped = false;
        } else {
            match ch {
                '\\' if quoted => escaped = true,
                '"' => quoted = !quoted,
                ';' if !quoted => {
                    path_end.get_or_insert(index);
                }
                ',' if !quoted => {
                    read(
                        body[field_start..path_end.unwrap_or(index)]
                            .trim()
                            .trim_matches('"'),
                    );
                    field_start = index + 1;
                    path_end = None;
                }
                _ => {}
            }
        }
    }
    read(
        body[field_start..path_end.unwrap_or(body.len())]
            .trim()
            .trim_matches('"'),
    );
}

impl Reader<'_, '_> {
    pub(super) fn network_writes(&mut self, stance: ProgramWrites, args: &[Value], line: usize) {
        let (specs, switches) = match stance {
            ProgramWrites::None => return,
            ProgramWrites::Unparsed => return self.uncertain(Reason::ComputedAccess, line),
            ProgramWrites::Repository => return self.git_write(args, line),
            ProgramWrites::Curl => (CURL, CURL_SWITCHES),
            ProgramWrites::Wget => (WGET, WGET_SWITCHES),
            ProgramWrites::Ssh => (SSH, SSH_SWITCHES),
        };
        let mut wget_destination = None;
        let mut wget_spider = false;
        let mut ssh_no_command = false;
        let mut output_directory = None;
        let mut curl_destinations = Vec::new();
        let mut curl_remote_all = false;
        let mut downloads = Vec::new();
        scan(
            args,
            specs,
            stance == ProgramWrites::Ssh,
            Some(switches),
            |effect, arg| match effect {
                WgetDestination => wget_destination = Some(arg.clone()),
                WgetSpider => wget_spider = true,
                OutputDirectory => output_directory = Some(arg.clone()),
                CurlDestination => curl_destinations.push(Some(arg.clone())),
                WriteDefault => curl_destinations.push(None),
                CurlRemoteNameAll => curl_remote_all = true,
                Operand | Url if stance != ProgramWrites::Ssh => downloads.push(arg.clone()),
                Proxy => self.url_operand(arg, false),
                SshNoCommand => ssh_no_command = true,
                SshSetting
                    if arg.texts.iter().any(|text| {
                        text.split(['=', ' ', '\t']).next().is_some_and(|key| {
                            [
                                "Port",
                                "User",
                                "ConnectTimeout",
                                "BatchMode",
                                "StrictHostKeyChecking",
                                "LogLevel",
                            ]
                            .iter()
                            .any(|fixed| key.eq_ignore_ascii_case(fixed))
                        })
                    }) && !arg.dynamic => {}
                SshSetting => self.uncertain(Reason::ComputedAccess, arg.line),
                _ => {
                    if stance != ProgramWrites::Ssh && effect != Operand {
                        self.mention_urls(arg);
                    }
                    self.option_effect(effect, arg);
                }
            },
        );
        if matches!(stance, ProgramWrites::Curl | ProgramWrites::Wget) {
            for url in &downloads {
                self.url_operand(url, true);
            }
            if downloads.is_empty() {
                self.host(UNKNOWN_HOST, line);
            }
        }
        if stance == ProgramWrites::Curl {
            let mut destinations = curl_destinations.into_iter();
            for url in &downloads {
                match destinations.next() {
                    Some(Some(path)) => self.write_under(output_directory.as_ref(), &path),
                    Some(None) => self.write_download(output_directory.as_ref(), url),
                    None if curl_remote_all => self.write_download(output_directory.as_ref(), url),
                    None => {}
                }
            }
            for path in destinations {
                self.write_under(
                    output_directory.as_ref(),
                    &path.unwrap_or_else(|| Value::literal(UNKNOWN_PATH, line)),
                );
            }
        } else if stance == ProgramWrites::Wget && !wget_spider {
            if let Some(path) = wget_destination {
                self.write(&path);
            } else if downloads.is_empty() {
                self.write_path(UNKNOWN_PATH, line);
            } else {
                for url in &downloads {
                    self.write_download(output_directory.as_ref(), url);
                }
            }
        } else if stance == ProgramWrites::Ssh && !ssh_no_command {
            self.uncertain(Reason::ComputedAccess, line);
        }
    }

    pub(super) fn remote_copy_hosts(&mut self, name: &str, args: &[Value]) {
        let options = if name == "rsync" { RSYNC } else { REMOTE_COPY };
        for operand in scan(args, options, false, None, |_, _| {}) {
            self.remote_operand(operand, false);
        }
    }

    fn option_effect(&mut self, effect: Effect, arg: &Value) {
        match effect {
            Write => self.write(arg),
            Read => self.read_path(arg),
            Config => {
                self.read_path(arg);
                self.uncertain(Reason::ComputedAccess, arg.line);
            }
            Unknown => self.uncertain(Reason::ComputedAccess, arg.line),
            Netrc => self.read_path(&Value::literal("~/.netrc", arg.line)),
            CurlData | CurlForm | CurlUrlencode | CurlCookie => {
                for text in &arg.texts {
                    if matches!(effect, CurlForm) {
                        curl_form_paths(text, |path| {
                            self.read_path(&Value::literal(path, arg.line))
                        });
                        continue;
                    }
                    let path = match effect {
                        CurlData => text.strip_prefix('@'),
                        CurlUrlencode => text
                            .split_once('@')
                            .and_then(|(name, path)| (!name.contains('=')).then_some(path)),
                        CurlCookie => (!text.contains('=')).then_some(text.as_str()),
                        _ => None,
                    };
                    if let Some(path) = path.filter(|path| !path.is_empty()) {
                        self.read_path(&Value::literal(path.trim_matches('"'), arg.line));
                    }
                }
                if arg.dynamic {
                    self.uncertain(Reason::ComputedAccess, arg.line);
                }
            }
            _ => {}
        }
    }

    fn write_download(&mut self, directory: Option<&Value>, url: &Value) {
        let name = url_name(url, false).unwrap_or(UNKNOWN_PATH);
        self.write_under(directory, &Value::literal(name, url.line));
    }

    pub(super) fn write_under(&mut self, directory: Option<&Value>, path: &Value) {
        if let Some(directory) = directory
            && !path.is(UNKNOWN_PATH)
            && !path.is("-")
            && !path.starts_with('/')
        {
            // These values are already resolved. Preserve any useful spelling
            // when the destination includes a shell expansion.
            let name = |value: &Value| {
                value
                    .spelling
                    .as_ref()
                    .map(|spelling| spelling.text.clone())
                    .or_else(|| {
                        let [text] = value.texts.as_slice() else {
                            return None;
                        };
                        (!value.dynamic).then(|| text.clone())
                    })
            };
            if let (Some(dir), Some(file)) = (name(directory), name(path)) {
                let separator = if dir.is_empty() || dir.ends_with('/') {
                    ""
                } else {
                    "/"
                };
                self.write_path(&format!("{dir}{separator}{file}"), path.line);
            } else {
                self.write_path(UNKNOWN_PATH, path.line);
            }
        } else {
            self.write(path);
        }
    }

    pub(super) fn clone_destination(
        &mut self,
        args: &[Value],
        directory: Option<&Value>,
        line: usize,
    ) {
        let operands = scan(args, GIT_CLONE, false, None, |effect, arg| {
            if effect == Write {
                self.write_under(directory, arg);
            }
        });
        if let Some(repository) = operands.first() {
            self.remote_operand(repository, false);
        } else {
            self.host(UNKNOWN_HOST, line);
        }
        if let Some(destination) = operands.get(1) {
            self.write_under(directory, destination);
        } else if let Some(repository) = operands.first() {
            let name = url_name(repository, true).unwrap_or(UNKNOWN_PATH);
            let name = name.strip_suffix(".git").unwrap_or(name);
            self.write_under(directory, &Value::literal(name, repository.line));
        } else {
            self.write_path(UNKNOWN_PATH, line);
        }
    }

    pub(super) fn query_writes(&mut self, writes: QueryWrites, args: &[Value], line: usize) {
        match writes {
            QueryWrites::FileCompile
                if args
                    .iter()
                    .any(|arg| arg.short_flag('C') || arg.is("--compile")) =>
            {
                self.output
                    .findings
                    .writes
                    .push(Finding::new(UNKNOWN_PATH, self.file, line));
            }
            QueryWrites::Find => {
                if args.iter().any(|arg| arg.is("-delete")) {
                    self.output
                        .findings
                        .writes
                        .push(Finding::new(UNKNOWN_PATH, self.file, line));
                }
                for pair in args.windows(2) {
                    if pair[0].is_one_of(&["-fprint", "-fprint0", "-fprintf", "-fls"]) {
                        self.write(&pair[1]);
                    }
                }
            }
            QueryWrites::Sort | QueryWrites::Uniq | QueryWrites::Base64 => {
                let specs = match writes {
                    QueryWrites::Sort => SORT,
                    QueryWrites::Uniq => UNIQ,
                    _ => &[
                        value('o', "output", Write),
                        value('i', "input", Read),
                        value('w', "wrap", Skip),
                    ],
                };
                let operands = scan(args, specs, false, None, |effect, arg| {
                    self.option_effect(effect, arg);
                });
                if matches!(writes, QueryWrites::Uniq)
                    && let Some(destination) = operands.get(1)
                {
                    self.write(destination);
                }
            }
            _ => {}
        }
    }

    pub(super) fn other_option_writes(&mut self, name: &str, args: &[Value], line: usize) {
        if name == "git" {
            scan(
                args,
                &[value('\0', "output", Write)],
                false,
                None,
                |effect, arg| self.option_effect(effect, arg),
            );
        } else if name == "history" {
            let mut writes = false;
            let operands = scan(args, HISTORY, false, None, |effect, arg| {
                writes |= matches!(effect, HistoryWrite);
                self.option_effect(effect, arg);
            });
            if writes {
                let default = Value::literal(UNKNOWN_PATH, line);
                self.write(operands.first().copied().unwrap_or(&default));
            }
        }
    }

    pub(super) fn clustered_write_operands(
        &mut self,
        kind: WriteOperands,
        args: &[Value],
        line: usize,
    ) {
        let split = matches!(kind, WriteOperands::Split);
        let specs = if split { SPLIT } else { &[] };
        let operands = scan(args, specs, false, None, |effect, arg| {
            self.option_effect(effect, arg)
        });
        if split {
            if let Some(input) = operands.first() {
                self.read_path(input);
            }
            let default = Value::literal(UNKNOWN_PATH, line);
            self.write(operands.get(1).copied().unwrap_or(&default));
        } else {
            for destination in operands {
                self.write(destination);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_option_row_consumes_its_operand_as_declared() {
        for specs in [
            CURL,
            WGET,
            SSH,
            GIT_CLONE,
            REMOTE_COPY,
            RSYNC,
            SORT,
            UNIQ,
            SPLIT,
            HISTORY,
        ] {
            for spec in specs {
                let mut spellings = Vec::new();
                if spec.short != '\0' {
                    spellings.push(format!("-{}", spec.short));
                }
                if !spec.long.is_empty() {
                    spellings.push(format!("--{}", spec.long));
                }
                assert!(!spellings.is_empty());
                for spelling in spellings {
                    let args = [Value::literal(&spelling, 1), Value::literal("operand", 1)];
                    let mut observed = Vec::new();
                    let operands = scan(&args, specs, false, None, |effect, value| {
                        observed.push((effect, value.texts[0].clone()));
                    });
                    if spec.takes_value {
                        assert_eq!(observed, [(spec.effect, "operand".into())], "{spelling}");
                        assert!(operands.is_empty(), "{spelling}");
                    } else {
                        assert_eq!(
                            observed,
                            [(spec.effect, spelling), (Operand, "operand".into())]
                        );
                        assert_eq!(operands.len(), 1);
                    }
                }
            }
        }
    }
}
