use knacksack_index::{
    checksum::{Entry, EntryKind},
    code::{Budget, CodeFindings, Finding, Reason, read_part, read_shell},
    executable::{EntryFiles, executable_parts},
};

fn shell(script: &str) -> CodeFindings {
    read_shell(script, "script.sh", 1, &mut Budget::default()).findings
}

fn names(items: &[Finding]) -> Vec<&str> {
    items.iter().map(|item| item.name.as_str()).collect()
}

fn hook(command: &str, files: &[(&str, &str)]) -> CodeFindings {
    let definition = serde_json::json!({
        "hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": command}]}]}
    });
    let mut entries = vec![Entry {
        path: "hooks/hooks.json".into(),
        kind: EntryKind::File,
        bytes: definition.to_string().into_bytes(),
    }];
    entries.extend(files.iter().map(|(path, text)| Entry {
        path: (*path).into(),
        kind: EntryKind::File,
        bytes: text.as_bytes().to_vec(),
    }));
    let parts = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
    read_part(&entries, &parts, &parts.parts[0])
}

#[test]
fn script_directory_sources_bind_functions_and_variables() {
    for (assignment, operand) in [
        (r#"_HOOK_DIR="${BASH_SOURCE[0]%/*}""#, "$_HOOK_DIR/lib.sh"),
        (r#"SCRIPT_DIR="$(dirname "$0")""#, "$SCRIPT_DIR/lib.sh"),
        (
            r#"BASE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"; SCRIPT_DIR=$BASE"#,
            "${SCRIPT_DIR}/lib.sh",
        ),
        (r#"SCRIPT_DIR="${BASH_SOURCE%/*}""#, "$SCRIPT_DIR/lib.sh"),
        ("", "$(dirname \"$0\")/lib.sh"),
        ("", "$CLAUDE_PLUGIN_ROOT/scripts/lib.sh"),
        ("", "${CLAUDE_PLUGIN_ROOT}/scripts/lib.sh"),
    ] {
        let got = hook(
            r#"bash "${CLAUDE_PLUGIN_ROOT}/scripts/entry.sh""#,
            &[
                (
                    "scripts/entry.sh",
                    &format!("{assignment}\nsource \"{operand}\"\nhelper\necho \"$FROMLIB\""),
                ),
                (
                    "scripts/lib.sh",
                    "FROMLIB=value\nhelper() { touch result; }",
                ),
            ],
        );
        assert!(
            got.files.read.iter().any(|path| path == "scripts/lib.sh"),
            "{operand}: {got:?}"
        );
        assert!(!names(&got.programs).contains(&"helper"), "{got:?}");
        assert!(got.env.is_empty(), "{got:?}");
        assert_eq!(names(&got.writes), ["result"]);
    }
}

#[test]
fn opaque_source_or_eval_keeps_unknown_programs_unfollowed() {
    // Review inputs s2-63 and s2-64 also require evidence of the opaque load.
    for (source, variable) in [
        (r#"eval "$(cat vars.sh)""#, "FROMEVAL"),
        (r#"source "$LIB""#, "FROMLIB"),
        ("source ./lib.sh", "FROMLIB"),
    ] {
        let got = hook(
            r#"bash "${CLAUDE_PLUGIN_ROOT}/scripts/entry.sh""#,
            &[(
                "scripts/entry.sh",
                &format!(
                    "{source}\nmaybe_function\necho \"${variable}\"\ncurl https://example.test"
                ),
            )],
        );
        assert!(!names(&got.programs).contains(&"maybe_function"), "{got:?}");
        assert!(names(&got.programs).contains(&"curl"));
        assert!(names(&got.env).contains(&variable));
        assert!(
            got.unfollowed
                .iter()
                .any(|item| item.line == 2 && item.reason == Reason::UnknownProgram)
        );
    }
}

#[test]
fn literal_alias_body_is_read_at_use() {
    // Review input s2-75.
    let got = shell("alias gs='git status'\ngs");
    assert_eq!(names(&got.programs), ["git"]);
    assert_eq!(got.programs[0].line, 2);
    let opaque = shell("alias gs=\"$BODY\"\ngs");
    assert!(opaque.programs.is_empty(), "{opaque:?}");
    assert!(!opaque.unfollowed.is_empty());
}

#[test]
fn bash_initialized_names_leave_environment_inputs_visible() {
    // Review inputs sh80 and s2-60.
    let got = shell(
        r#"echo "$IFS $OSTYPE $HOSTNAME $HOSTTYPE $MACHTYPE $RANDOM $SECONDS $LINENO $PWD $OLDPWD $UID $EUID $PPID $SHELLOPTS $BASHPID $BASH_VERSION $BASH_LOADABLES_PATH $FUNCNAME $PIPESTATUS $REPLY $OPTARG $OPTIND $OPTERR $COLUMNS $LINES $HOME $PATH $USER $SHELL $TERM $TMPDIR $LANG $LC_ALL $EDITOR $PAGER $DISPLAY""#,
    );
    assert_eq!(
        names(&got.env),
        [
            "COLUMNS", "DISPLAY", "EDITOR", "HOME", "LANG", "LC_ALL", "LINES", "PAGER", "PATH",
            "SHELL", "TERM", "TMPDIR", "USER"
        ]
    );
}

#[test]
fn assignment_targets_are_owned() {
    for script in [
        // Review inputs s2-51, s2-52 and s2-55.
        "mapfile -t LINES < file.txt\necho \"${LINES[0]}\"",
        "printf -v QQ '%s' x\necho \"$QQ\"",
        "let k=2\necho $k",
        "(( k=2 )); echo \"$k\"",
        "(( k = 2 )); echo \"$k\"",
        "readarray -t COLUMNS < file; echo \"$COLUMNS\"",
        "read -r X; echo \"$X\"",
        "declare X=a; local Y=b; typeset Z=c; readonly Q=d; echo \"$X $Y $Z $Q\"",
        "for X in a; do echo \"$X\"; done; select X in b; do echo \"$X\"; done",
        "getopts o X; export Y=v; Z+=v; unset Q; echo \"$X $Y $Z $Q\"",
    ] {
        let got = shell(script);
        assert!(got.env.is_empty(), "{script}: {:?}", got.env);
    }
    let nameref = shell("declare -n ref=target; ref=value");
    assert!(
        nameref
            .unfollowed
            .iter()
            .any(|item| item.reason == Reason::ComputedAccess)
    );
}

#[test]
fn reports_environment_values_used_before_assignment() {
    // Review inputs sh24, s2-45, u4-05 and s2-47.
    for (name, script) in [
        ("FOO", "FOO=${FOO:-default}\necho $FOO"),
        ("FOO", r#"export FOO="${FOO:-x}""#),
        ("DEBUG", "export DEBUG=${DEBUG:-0}"),
        ("BAZ", r#"if [ -z "$BAZ" ]; then BAZ=1; fi"#),
        ("FOO", r#"f() { local FOO="${FOO:-x}"; echo "$FOO"; }"#),
        ("FOO", r#"f() { local FOO=x; }; g() { echo "$FOO"; }"#),
    ] {
        let got = shell(script);
        assert_eq!(names(&got.env), [name], "{script}");
    }
}

#[test]
fn comparison_operands_in_double_brackets_are_reads() {
    // Review inputs t3-26 and u4-14.
    for comparison in [">", "<"] {
        let got = shell(&format!("[[ \"$a\" {comparison} \"$b\" ]] && echo y"));
        assert_eq!(names(&got.env), ["a", "b"]);
        assert!(got.writes.is_empty());
    }
}

#[test]
fn clone_writes_the_destination_or_repository_name() {
    // Review inputs sh18, s2-15 and s2-16.
    for (script, expected) in [
        ("git clone https://github.com/o/r.git /tmp/r", "/tmp/r"),
        ("git clone https://github.com/o/r.git", "r"),
        ("git clone git@github.com:o/r.git /tmp/rr", "/tmp/rr"),
        (
            "git -C /tmp clone --depth 1 https://github.com/o/r.git",
            "/tmp/r",
        ),
        ("git clone git@github.com:r.git", "r"),
    ] {
        assert_eq!(names(&shell(script).writes), [expected], "{script}");
    }
}

#[test]
fn download_writes_use_output_names_and_directories() {
    // Review inputs s2-13, sh83, sh84 and t3-10.
    for (script, expected) in [
        (
            "wget -P /tmp/dl https://dl.example.com/f.zip",
            "/tmp/dl/f.zip",
        ),
        ("wget https://dl.example.com/f.zip", "f.zip"),
        ("curl -O https://dl.example.com/f.zip", "f.zip"),
        ("curl -o file https://dl.example.com/f.zip", "file"),
        (
            "curl -O --output-dir /tmp/dl https://dl.example.com/f.zip",
            "/tmp/dl/f.zip",
        ),
        (
            "curl -o file --output-dir /tmp/dl https://dl.example.com/f.zip",
            "/tmp/dl/file",
        ),
        (
            r#"curl -O "https://dl.example.com/$DIR/f.zip?x=$QUERY""#,
            "f.zip",
        ),
        (
            r#"curl -O "https://dl.example.com/$FILE""#,
            "(path built at run time)",
        ),
    ] {
        assert_eq!(names(&shell(script).writes), [expected], "{script}");
    }
}

#[test]
fn redirection_reports_process_substitution_writes_and_ignores_devices() {
    // Review inputs t3-32 and t3-33.
    let script = "cmd > >(tee /tmp/ps.log)\necho hi > /dev/tty > /dev/null > /dev/stdout > /dev/stderr > /dev/fd/3 > /dev/stdin";
    assert_eq!(names(&shell(script).writes), ["/tmp/ps.log"]);
}
