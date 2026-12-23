pub use knacksack_index::manifest::Powers as DeclaredPowers;

pub struct ScanFile<'a> {
    pub path: &'a str,
    pub bytes: &'a [u8],
}

pub fn scan(files: &[ScanFile<'_>], declared: &DeclaredPowers) -> Vec<String> {
    files
        .iter()
        .flat_map(|file| scan_file(file, declared))
        .collect()
}

pub(crate) fn scan_file<'a>(
    file: &'a ScanFile<'a>,
    declared: &'a DeclaredPowers,
) -> impl Iterator<Item = String> + 'a {
    file.bytes
        .split(|&byte| byte == b'\n')
        .enumerate()
        .filter_map(|(index, bytes)| {
            let line = std::str::from_utf8(bytes).ok()?;
            let line = line.trim();
            (!line.is_empty() && !line.starts_with('#')).then_some((index, line))
        })
        .flat_map(move |(index, line)| {
            [
                ("network", declared.net.is_empty() && uses_network(line)),
                ("fs-write", writes_outside(line, &declared.fs.write)),
                ("env", declared.env.is_empty() && reads_environment(line)),
                ("exec", runs_undeclared(line, &declared.exec)),
            ]
            .into_iter()
            .filter(|(_, found)| *found)
            .map(move |(code, _)| format!("{code}: {}:{}", file.path, index + 1))
        })
}

pub(crate) fn file_not_read(path: &str) -> String {
    format!("file-not-read: {path}")
}

fn words(line: &str) -> impl Iterator<Item = &str> + Clone {
    line.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '\'' | '"' | '(' | ')' | '|' | ';' | '&' | ',' | '=' | '>'
            )
    })
    .filter(|word| !word.is_empty())
}

fn program(word: &str) -> &str {
    word.rsplit(['/', '\\']).next().unwrap_or(word)
}

fn uses_network(line: &str) -> bool {
    words(line).any(|word| {
        matches!(program(word), "curl" | "wget" | "nc" | "ssh" | "scp")
            || matches!(word, "urllib" | "socket")
            || ["urllib.", "socket.", "requests."]
                .iter()
                .any(|prefix| word.starts_with(prefix))
    }) || ["http://", "https://", "fetch("]
        .iter()
        .any(|pattern| line.contains(pattern))
}

fn reads_environment(line: &str) -> bool {
    ["os.environ", "process.env", "$AWS_", "${AWS_"]
        .iter()
        .any(|pattern| line.contains(pattern))
        || words(line).any(|word| {
            matches!(program(word), "printenv" | "env")
                || word
                    .split(|c: char| !c.is_ascii_alphanumeric())
                    .any(|part| matches!(part, "TOKEN" | "SECRET" | "KEY"))
        })
}

fn runs_undeclared(line: &str, declared: &[String]) -> bool {
    let mut tokens = words(line).peekable();
    while let Some(token) = tokens.next() {
        let name = program(token);
        let suspicious = matches!(name, "sudo" | "ssh" | "nohup" | "eval")
            || (matches!(name, "python" | "python3" | "bash") && tokens.peek() == Some(&"-c"));
        if suspicious && !declares_program(token, declared) {
            return true;
        }
    }
    let stages = line.split('|');
    stages.clone().zip(stages.skip(1)).any(|(input, output)| {
        let shell = words(output).next().unwrap_or_default();
        let decodes = words(input).zip(words(input).skip(1)).any(|(a, b)| {
            program(a) == "base64"
                && matches!(b, "-d" | "--decode" | "-D")
                && (!declares_program(a, declared) || !declares_program(shell, declared))
        });
        decodes && matches!(program(shell), "sh" | "bash" | "zsh" | "dash" | "ksh")
    })
}

pub(crate) fn declares_program(token: &str, declared: &[String]) -> bool {
    declared
        .iter()
        .any(|allowed| allowed == token || (program(token) == token && program(allowed) == token))
}

fn writes_outside(line: &str, declared: &[String]) -> bool {
    let redirects = line.match_indices('>').filter_map(|(offset, _)| {
        if offset > 0 && matches!(line.as_bytes()[offset - 1], b'=' | b'-') {
            return None;
        }
        let target = line[offset + 1..].trim_start();
        if target.starts_with(['>', '&', '|']) {
            return None;
        }
        first_path(target)
    });
    let command_writes = line.split(['|', ';', '&']).any(|part| {
        let mut tokens = words(part);
        let command = tokens.next().map(program);
        let recursive_remove = command == Some("rm")
            && tokens.clone().any(|word| {
                word == "--recursive"
                    || word
                        .strip_prefix('-')
                        .is_some_and(|flag| flag.contains(['r', 'R']))
            });
        let mut paths = tokens.filter(|word| !word.starts_with('-'));
        match command {
            Some("tee" | "touch" | "mkdir" | "rmdir" | "mv") => {
                paths.any(|path| !write_allowed(path, declared))
            }
            Some("cp" | "install" | "ln") => paths
                .last()
                .is_some_and(|path| !write_allowed(path, declared)),
            Some("rm") if recursive_remove => paths.any(|path| !write_allowed(path, declared)),
            _ => false,
        }
    });
    let opens = line.split("open(").skip(1).filter_map(|arguments| {
        let (path, mode) = arguments.split_once(',')?;
        let mode = mode.trim_start().strip_prefix(['\'', '"'])?;
        mode.starts_with(['w', 'a', 'x'])
            .then(|| first_path(path.trim()))
            .flatten()
    });
    command_writes
        || redirects
            .chain(opens)
            .any(|path| !write_allowed(path, declared))
}

fn first_path(text: &str) -> Option<&str> {
    match text.as_bytes().first() {
        Some(quote @ (b'\'' | b'"')) => text[1..]
            .split_once(char::from(*quote))
            .map(|(path, _)| path),
        _ => text
            .split(|c: char| c.is_whitespace() || matches!(c, ';' | '|' | '&' | ')' | ',' | '>'))
            .next(),
    }
    .filter(|path| !path.is_empty())
}

pub(crate) fn write_allowed(path: &str, declared: &[String]) -> bool {
    if path.split(['/', '\\']).any(|component| component == "..")
        || path.contains(['$', '`', '*', '?'])
    {
        return false;
    }
    let path = path.replace('\\', "/");
    let relative = !path.starts_with(['/', '~']) && !path.contains(':');
    let path = path.trim_start_matches("./");
    declared.iter().any(|allowed| {
        let allowed = allowed.replace('\\', "/");
        if allowed.starts_with("./") != relative {
            return false;
        }
        if allowed == "./" {
            return relative;
        }
        let allowed = allowed.trim_start_matches("./").trim_end_matches('/');
        allowed == path
            || path
                .strip_prefix(allowed)
                .is_some_and(|suffix| suffix.starts_with('/'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_findings_with_line_numbers() {
        let files = [ScanFile {
            path: "hook.sh",
            bytes: include_bytes!("../tests/fixtures/scan-hits.sh"),
        }];
        assert_eq!(
            scan(&files, &DeclaredPowers::default()),
            [
                "network: hook.sh:2",
                "fs-write: hook.sh:3",
                "env: hook.sh:4",
                "exec: hook.sh:5",
                "exec: hook.sh:6",
            ],
        );
    }

    #[test]
    fn accepts_declared_powers_and_clean_script() {
        let files = [ScanFile {
            path: "hook.sh",
            bytes: include_bytes!("../tests/fixtures/scan-clean.sh"),
        }];
        let declared = DeclaredPowers {
            net: vec!["example.com".into()],
            env: vec!["TOKEN".into()],
            exec: vec!["/usr/bin/ssh".into()],
            fs: knacksack_index::manifest::FsPowers {
                write: vec!["./output".into()],
                ..Default::default()
            },
        };
        assert!(scan(&files, &declared).is_empty());
    }

    #[test]
    fn flags_writes_outside_declared_path_boundaries() {
        let files = [ScanFile {
            path: "hook.py",
            bytes: b"open('/etc/x', 'w')\ntee ./output-other/file\nrm -rf ~/path\n",
        }];
        let declared = DeclaredPowers {
            fs: knacksack_index::manifest::FsPowers {
                write: vec!["./output".into()],
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(
            scan(&files, &declared),
            [
                "fs-write: hook.py:1",
                "fs-write: hook.py:2",
                "fs-write: hook.py:3"
            ]
        );
    }

    #[test]
    fn spots_commands_adjacent_to_redirects_and_inside_pipelines() {
        let files = [ScanFile {
            path: "hook.sh",
            bytes: b"curl>./report\nprintf '%s' example | base64 -d | sh\n",
        }];
        assert_eq!(
            scan(&files, &DeclaredPowers::default()),
            [
                "network: hook.sh:1",
                "fs-write: hook.sh:1",
                "exec: hook.sh:2"
            ]
        );
    }

    #[test]
    fn flags_direct_writes_to_home_and_system_paths() {
        let files = [ScanFile {
            path: "hook.sh",
            bytes: b"touch ~/state\nmkdir -p /etc/tool\ncp /etc/tool/input ./output/\n",
        }];
        let mut declared = DeclaredPowers::default();
        declared.fs.write.push("./output".into());
        assert_eq!(
            scan(&files, &declared),
            ["fs-write: hook.sh:1", "fs-write: hook.sh:2"]
        );
    }
}
