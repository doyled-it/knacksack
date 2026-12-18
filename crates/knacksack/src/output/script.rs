#[derive(Debug, PartialEq, Eq)]
pub enum Launch {
    /// A recognised wrapper: the script path, arguments, and whether failures are ignored.
    Script {
        path: String,
        args: Vec<String>,
        errors_ignored: bool,
    },
    /// Anything else: show the whole command, sanitized, as its own group.
    Other,
}

pub fn parse(command: &str) -> Launch {
    parse_script(command).unwrap_or(Launch::Other)
}

pub fn group_key(command: &str) -> String {
    match parse(command) {
        Launch::Script { path, .. } => path,
        Launch::Other => command.to_owned(),
    }
}

fn parse_script(command: &str) -> Option<Launch> {
    if !command.is_ascii() {
        return None;
    }

    let (shell, rest) = command.trim_matches(is_blank).split_once(is_blank)?;
    if !matches!(shell, "sh" | "bash") {
        return None;
    }
    let (word, mut rest) = quoted_word(rest.trim_start_matches(is_blank), '"')?;
    let path = word
        .strip_prefix("${PLUGIN_ROOT}/")
        .or_else(|| word.strip_prefix("${CLAUDE_PLUGIN_ROOT}/"))?;
    if !path
        .split('/')
        .all(|segment| !matches!(segment, "" | "." | "..") && segment.bytes().all(is_path_char))
    {
        return None;
    }

    let mut args = Vec::new();
    let errors_ignored = loop {
        if rest.is_empty() {
            break false;
        }
        if rest.starts_with('\'') {
            let (argument, tail) = quoted_word(rest, '\'')?;
            if !argument
                .bytes()
                .all(|byte| byte == b' ' || is_arg_char(byte))
            {
                return None;
            }
            args.push(argument.to_owned());
            rest = tail;
        } else {
            let (word, tail) = rest.split_once(is_blank).unwrap_or((rest, ""));
            rest = tail.trim_start_matches(is_blank);
            if word == "||" && rest == "true" {
                break true;
            }
            if !word.bytes().all(is_arg_char) {
                return None;
            }
            args.push(word.to_owned());
        }
    };

    Some(Launch::Script {
        path: path.to_owned(),
        args,
        errors_ignored,
    })
}

fn quoted_word(input: &str, quote: char) -> Option<(&str, &str)> {
    let (word, rest) = input.strip_prefix(quote)?.split_once(quote)?;
    if !rest.is_empty() && !rest.starts_with(is_blank) {
        return None;
    }
    Some((word, rest.trim_start_matches(is_blank)))
}

fn is_blank(character: char) -> bool {
    matches!(character, ' ' | '\t')
}

fn is_path_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-')
}

fn is_arg_char(byte: u8) -> bool {
    is_path_char(byte) || matches!(byte, b':' | b'/' | b'=' | b'+' | b'@' | b'%')
}

#[cfg(test)]
mod tests {
    use super::{Launch, group_key, parse};

    #[test]
    fn recognises_fixture_commands() {
        let cases: &[(&str, &[&str], bool)] = &[
            ("unanswered || true", &["unanswered"], true),
            ("guard || true", &["guard"], true),
            ("metrics || true", &["metrics"], true),
            ("tip push || true", &["tip", "push"], true),
            ("tip pr || true", &["tip", "pr"], true),
            ("banner", &["banner"], false),
            ("turn || true", &["turn"], true),
            ("bound || true", &["bound"], true),
        ];
        for &(tail, args, errors_ignored) in cases {
            let command = format!(r#"sh "${{CLAUDE_PLUGIN_ROOT}}/hooks/hooks.sh" {tail}"#);
            assert_script(&command, "hooks/hooks.sh", args, errors_ignored);
        }
    }

    #[test]
    fn accepts_both_shells_and_roots_and_unquotes_safe_arguments() {
        assert_script(r#"sh "${PLUGIN_ROOT}/a_b.c-d""#, "a_b.c-d", &[], false);
        assert_script(
            " \tbash\t\"${PLUGIN_ROOT}/hooks/hooks.sh\"  abc._:/=+@%- 'two  words' ''\t||\ttrue \t",
            "hooks/hooks.sh",
            &["abc._:/=+@%-", "two  words", ""],
            true,
        );
        assert_script(
            r#"bash "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" true"#,
            "hooks/hooks.sh",
            &["true"],
            false,
        );
    }

    fn assert_script(command: &str, path: &str, args: &[&str], errors_ignored: bool) {
        assert_eq!(
            parse(command),
            Launch::Script {
                path: path.to_owned(),
                args: args.iter().map(|arg| (*arg).to_owned()).collect(),
                errors_ignored,
            },
            "{command:?}"
        );
    }

    #[test]
    fn rejects_unknown_wrappers_and_unsafe_paths() {
        for command in [
            "",
            "sh",
            r#"zsh "${PLUGIN_ROOT}/hooks/hooks.sh""#,
            r#"'sh' "${PLUGIN_ROOT}/hooks/hooks.sh""#,
            r#"sh'${PLUGIN_ROOT}/hooks/hooks.sh'"#,
            r#"sh '${PLUGIN_ROOT}/hooks/hooks.sh'"#,
            r#"sh ${PLUGIN_ROOT}/hooks/hooks.sh"#,
            r#"sh "${PLUGIN_ROOT}/hooks/../hooks.sh""#,
            r#"sh "${PLUGIN_ROOT}/./hooks.sh""#,
            r#"sh "${PLUGIN_ROOT}/hooks//hooks.sh""#,
            r#"sh "${PLUGIN_ROOT}/""#,
            r#"sh "${PLUGIN_ROOT}/hooks/""#,
            r#"sh "${PLUGIN_ROOT}//hooks.sh""#,
            r#"sh "/hooks/hooks.sh""#,
            r#"sh "$HOME/hooks.sh""#,
            r#"sh "${PLUGIN_ROOT}/hooks/a b.sh""#,
            r#"sh "${PLUGIN_ROOT}/hooks/a\b.sh""#,
            r#"sh "${PLUGIN_ROOT}/hooks/hooks.sh"more"#,
        ] {
            assert_eq!(parse(command), Launch::Other, "{command:?}");
        }
    }

    #[test]
    fn rejects_unsafe_arguments_and_tails() {
        for tail in [
            "; next",
            "&& next",
            "| next",
            "|| true; rm -rf",
            "|| echo",
            "|| true    more",
            "||true",
            "|| TRUE",
            "|| 'true'",
            "'||' true",
            "`command`",
            "$(command)",
            "$HOME",
            "<file",
            ">file",
            "*.sh",
            "a?",
            "[ab]",
            "{a,b}",
            "~",
            "# comment",
            "\"arg\"",
            "'has; punctuation'",
            "'one'two",
            "one'two'",
            "'unclosed",
            "one\\ two",
            "caf\u{e9}",
            "arg\0",
            "arg\nnext",
            "arg\r",
            "arg\u{b}next",
            "'tab\tinside'",
        ] {
            let command = format!(r#"sh "${{PLUGIN_ROOT}}/hooks/hooks.sh" {tail}"#);
            assert_eq!(parse(&command), Launch::Other, "{command:?}");
        }
    }

    #[test]
    fn groups_only_byte_identical_script_paths() {
        let command = r#"sh "${PLUGIN_ROOT}/hooks/hooks.sh""#;
        assert_eq!(group_key(command), "hooks/hooks.sh");
        assert_eq!(
            group_key(command),
            group_key(r#"bash "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" more || true"#)
        );
        for path in ["hooks/hook.sh", "hooks/Hooks.sh"] {
            assert_ne!(
                group_key(command),
                group_key(&format!(r#"sh "${{PLUGIN_ROOT}}/{path}""#))
            );
        }
        let other = "  run arbitrary command  ";
        assert_eq!(group_key(other), other);
    }
}
