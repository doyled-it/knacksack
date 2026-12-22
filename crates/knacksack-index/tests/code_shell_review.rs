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
    hook_with_shell(command, None, files)
}

fn hook_with_shell(command: &str, shell: Option<&str>, files: &[(&str, &str)]) -> CodeFindings {
    let mut launch = serde_json::json!({"type": "command", "command": command});
    if let Some(shell) = shell {
        launch["shell"] = shell.into();
    }
    let definition = serde_json::json!({
        "hooks": {"SessionStart": [{"hooks": [launch]}]}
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
fn zsh_builtins_and_special_parameters_are_not_external_inputs() {
    // Review inputs z01, z03, z05, z07, z09, z10, z11 and z12.
    for (script, env) in [
        (r#"print -r -- "$ZDOTDIR""#, &["ZDOTDIR"][..]),
        ("autoload -Uz compinit\ncompinit", &[]),
        (
            r#"setopt err_exit; cd "${XDG_CONFIG_HOME:-$HOME/.config}""#,
            &["HOME", "XDG_CONFIG_HOME"],
        ),
        ("unsetopt nomatch; zstyle ':completion:*' menu select", &[]),
        ("zmodload zsh/datetime\necho $EPOCHSECONDS", &[]),
        (
            "echo $ZSH_VERSION $ZSH_NAME $0 $funcstack ${commands[curl]}",
            &[],
        ),
        (
            "echo $aliases $functions $path $fpath $options $argv $pipestatus $status",
            &[],
        ),
        ("whence -p git >/dev/null; where git; emulate zsh", &[]),
        ("bindkey -v; vared name; zcompile file; noglob :", &[]),
    ] {
        let got = shell(&format!("#!/usr/bin/env -S zsh -f\n{script}"));
        assert!(got.programs.is_empty(), "{script}: {got:?}");
        assert_eq!(names(&got.env), env, "{script}");
    }
    let got = shell("#!/bin/sh\nprint hi\necho $status");
    assert_eq!(names(&got.programs), ["print"]);
    assert_eq!(names(&got.env), ["status"]);
}

#[test]
fn zsh_glob_qualifiers_are_part_of_the_pattern() {
    // Review input z06.
    for qualifier in ["(N)", "(.)", "(/)", "(om[1])"] {
        let got = shell(&format!(
            "#!/bin/zsh\nfor f in **/*.log{qualifier}; do rm -f $f; done"
        ));
        assert_eq!(names(&got.programs), ["rm"], "{got:?}");
        assert_eq!(names(&got.writes), ["(path built at run time)"], "{got:?}");
    }
}

#[test]
fn zsh_launch_and_shebang_select_zsh_syntax() {
    let script = r#"print -n x > /tmp/zp; echo "$ZSH_VERSION""#;
    for got in [
        hook_with_shell(script, Some("zsh"), &[]),
        hook(
            r#"zsh "${CLAUDE_PLUGIN_ROOT}/entry.sh""#,
            &[("entry.sh", script)],
        ),
        hook(
            r#""${CLAUDE_PLUGIN_ROOT}/entry.sh""#,
            &[("entry.sh", &format!("#!/bin/zsh\n{script}"))],
        ),
        hook(r#"zsh -c 'print -n x > /tmp/zp; echo "$ZSH_VERSION"'"#, &[]),
        hook(
            r#"zsh "${CLAUDE_PLUGIN_ROOT}/entry.sh""#,
            &[
                ("entry.sh", r#". "${CLAUDE_PLUGIN_ROOT}/lib.sh""#),
                ("lib.sh", script),
            ],
        ),
    ] {
        assert!(!names(&got.programs).contains(&"print"), "{got:?}");
        assert!(got.env.is_empty(), "{got:?}");
        assert_eq!(names(&got.writes), ["/tmp/zp"], "{got:?}");
    }
}

#[test]
fn coproc_starts_its_operand_and_owns_the_default_array() {
    // Review input b16.
    for hashbang in ["#!/bin/bash", "#!/bin/zsh"] {
        let got = shell(&format!("{hashbang}\ncoproc cat\necho hi >&${{COPROC[1]}}"));
        assert_eq!(names(&got.programs), ["cat"], "{got:?}");
        assert!(got.env.is_empty(), "{got:?}");
    }
    let got = shell("#!/bin/zsh\nnoglob git status");
    assert_eq!(names(&got.programs), ["git"], "{got:?}");
}

#[test]
fn literal_trap_actions_are_read_as_shell_code_at_registration() {
    // Review inputs b07 and sh77.
    for (script, path) in [
        ("echo before\ntrap 'rm -f /tmp/x' EXIT", "/tmp/x"),
        ("echo before\ntrap 'rm -f /tmp/tr.$$' EXIT", "/tmp/tr.$$"),
        ("echo before\nbuiltin trap -- 'rm -f /tmp/x' EXIT", "/tmp/x"),
    ] {
        let got = shell(script);
        assert_eq!(names(&got.programs), ["rm"], "{got:?}");
        assert_eq!(names(&got.writes), [path], "{got:?}");
        assert_eq!(got.writes[0].line, 2);
        assert!(
            !got.unfollowed
                .iter()
                .any(|site| site.reason == Reason::RunsCodeBuiltAtRunTime)
        );
    }
    let got = shell("trap cleanup EXIT\ncleanup() { rm -rf \"$WORK\"; }\nWORK=$(mktemp -d)");
    assert_eq!(names(&got.programs), ["mktemp", "rm"]);
    assert!(got.env.is_empty(), "{got:?}");
}

#[test]
fn computed_trap_actions_are_unfollowed() {
    for script in [
        r#"trap "$PAYLOAD" EXIT"#,
        r#"PAYLOAD='rm -f /tmp/x'; trap "$PAYLOAD" EXIT"#,
        r#"trap "rm -f ${TMPDIR:-/tmp}/x" EXIT"#,
    ] {
        let got = shell(script);
        assert!(got.writes.is_empty(), "{got:?}");
        assert!(
            got.unfollowed
                .iter()
                .any(|site| site.reason == Reason::RunsCodeBuiltAtRunTime && site.line == 1)
        );
    }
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

    let got = hook(
        r#"bash "${CLAUDE_PLUGIN_ROOT}/scripts/entry.sh""#,
        &[("scripts/entry.sh", "alias gs='git status'\ngs")],
    );
    assert_eq!(names(&got.programs), ["bash", "git"]);
    assert_eq!(got.programs[0].file, "hooks/hooks.json");
    assert_eq!(got.programs[0].line, 1);
    assert_eq!(got.programs[1].file, "scripts/entry.sh");
    assert_eq!(got.programs[1].line, 2);
}

#[test]
fn sources_share_function_definitions_across_files_and_branches() {
    let got = hook(
        r#"bash "${CLAUDE_PLUGIN_ROOT}/scripts/entry.sh""#,
        &[
            (
                "scripts/entry.sh",
                r#"
source "$(dirname "$0")/consumer.sh"
source "$(dirname "$0")/definitions.sh"
PLUGIN_ROOT="$PIPELINE_DIR"
source "$PLUGIN_ROOT/scripts/log.sh"
consumer"#,
            ),
            (
                "scripts/consumer.sh",
                r#"
consumer() {
    declare -f _remember_python >/dev/null && _remember_python
    p=$(_remember_forward_slash "$HOME")
    log "$p"
}"#,
            ),
            (
                "scripts/definitions.sh",
                r#"
if [ -n "$LAZY" ]; then
    _remember_python() { :; }
fi
case "$STYLE" in
    path) _remember_forward_slash() { :; };;
esac"#,
            ),
            ("scripts/log.sh", "log() { touch log; }"),
        ],
    );
    assert!(
        got.files.read.iter().any(|path| path == "scripts/log.sh"),
        "{got:?}"
    );
    assert_eq!(
        names(&got.programs),
        ["bash", "dirname", "dirname", "touch"]
    );
    let launcher = &got.programs[0];
    assert_eq!(
        (launcher.file.as_str(), launcher.line),
        ("hooks/hooks.json", 1)
    );
    assert_eq!(names(&got.writes), ["log"]);
    assert!(
        !got.unfollowed
            .iter()
            .any(|site| site.reason == Reason::UnknownProgram),
        "{got:?}"
    );
    assert!(
        got.unfollowed
            .iter()
            .any(|site| site.reason == Reason::LoadsCodeAtRunTime
                && site.file == "scripts/entry.sh"
                && site.line == 5)
    );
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
    ] {
        let got = shell(script);
        assert_eq!(names(&got.env), [name], "{script}");
    }
}

#[test]
fn ownership_includes_assignments_in_any_function() {
    // Review inputs s2-66 and b08.
    for script in [
        "main() { echo $LATE; }\nLATE=1\nmain",
        "trap cleanup EXIT\ncleanup() { rm -rf \"$WORK\"; }\nWORK=$(mktemp -d)",
        r#"gate() { echo "$INPUT $SCRIPT_DIR $TARGET_ORG"; }
INPUT=$(cat)
SCRIPT_DIR=$(dirname "$0")
resolve_target_org() { TARGET_ORG=default; }
resolve_target_org
gate"#,
        r#"report() { echo "$sg_exe_kept $sg_keep $sg_line $sg_memo $sg_now $v"; }
collect() { local sg_exe_kept sg_keep; read -r sg_line; mapfile -t sg_memo; }
sg_clock() { printf -v sg_now '%s' 1; }
choose() { for v in a; do :; done; select k in b; do :; done; }
collect; sg_clock; choose; report"#,
        r#"resolve() { RESOLVED_SKILL_NAME=x; RESOLVED_SKILL_PATH=y; }
report() { echo "$RESOLVED_SKILL_NAME $RESOLVED_SKILL_PATH $INHERITED"; }
resolve; report"#,
        r#"report() { echo "$X $Y $Z $Q"; }
set_values() { declare X=a; getopts o Y; Z+=v; (( Q=2 )); }
set_values; report"#,
        r#"f() { local FOO="${FOO:-x}"; echo "$FOO"; }; g() { echo "$FOO"; }"#,
    ] {
        let expected = if script.contains("INHERITED") {
            &["INHERITED"][..]
        } else {
            &[]
        };
        assert_eq!(names(&shell(script).env), expected, "{script}");
    }
}

#[test]
fn followed_files_own_variables_and_keep_real_settings() {
    let got = hook(
        r#"bash "${CLAUDE_PLUGIN_ROOT}/scripts/entry.sh""#,
        &[
            (
                "scripts/entry.sh",
                r#"
echo "$PIPELINE_DIR $PROJECT_DIR $REMEMBER_DIR $PYTHON $JQ"
source "${CLAUDE_PLUGIN_ROOT}/scripts/helpers.sh"
controls() { echo "$REMEMBER_DEFER $REMEMBER_TRACE $REMEMBER_NESTED_SUMMARIZER $REMEMBER_TZ $REMEMBER_UTF8_STRICT $CLAUDE_CONFIG_DIR $HOME $PATH $TMPDIR"; }
read_values() {
    _stdin_json_string_into STDIN_SESSION_ID session_id "$HOOK_STDIN"
    _remember_date_into _PT_NOW_TS +%s
    _stdin_json_string_into PREV_ID prev_id "$HOOK_STDIN"
    echo "$STDIN_SESSION_ID $_PT_NOW_TS $PREV_ID $REMEMBER_CASE_STATUS"
    echo "$_HELPERS_LOADED $_HELPERS_SOURCED $_HELPERS_INCLUDED $_HELPERS_GUARD"
}
HOOK_STDIN=value
controls; read_values"#,
            ),
            (
                "scripts/helpers.sh",
                r#"
[ -n "${_HELPERS_LOADED:-}" ] && return 0
[ -n "${_HELPERS_SOURCED:-}" ] && return
[ -n "${_HELPERS_INCLUDED:-}" ] && return
[ -n "${_HELPERS_GUARD:-}" ] && return
_HELPERS_LOADED=1
resolve_paths() { PIPELINE_DIR=a; PROJECT_DIR=b; REMEMBER_DIR=c; }
detect_tools() { PYTHON=python3; JQ=jq; }
_stdin_json_string_into() { :; }
_remember_date_into() { :; }
case_status() { REMEMBER_CASE_STATUS=ok; }
resolve_paths; detect_tools; case_status"#,
            ),
        ],
    );
    assert_eq!(
        names(&got.env),
        [
            "CLAUDE_CONFIG_DIR",
            "HOME",
            "PATH",
            "REMEMBER_DEFER",
            "REMEMBER_NESTED_SUMMARIZER",
            "REMEMBER_TRACE",
            "REMEMBER_TZ",
            "REMEMBER_UTF8_STRICT",
            "TMPDIR"
        ]
    );
}

#[test]
fn only_later_reads_of_literal_helper_arguments_are_owned() {
    let got = shell(
        r#"
echo "$BEFORE"
helper() { :; }
helper BEFORE AFTER
echo "$AFTER"
AFTER=checked
printf '%s\n' PAYLOAD
echo "$PAYLOAD"
echo "${_UNRELATED_LOADED:-}"
helper "${CHOICE}"
echo "$CHOICE"
"#,
    );
    assert_eq!(
        names(&got.env),
        ["BEFORE", "CHOICE", "CHOICE", "PAYLOAD", "_UNRELATED_LOADED"]
    );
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

#[test]
fn remote_copy_uses_only_remote_operands() {
    // Review inputs sh45, s2-01, s2-03, t3-01, t3-02 and t3-04.
    for (script, expected) in [
        (
            "scp f.txt user@host.example.com:/tmp",
            vec!["host.example.com"],
        ),
        (
            "scp ./a.txt deploy@srv.example.com:/srv/a.txt",
            vec!["srv.example.com"],
        ),
        (
            "rsync -az build/ user@host.example.org:/var/www/",
            vec!["host.example.org"],
        ),
        ("scp a.txt host.example.com:/x", vec!["host.example.com"]),
        ("scp -r dir user@h3.example.com:/d", vec!["h3.example.com"]),
        ("scp a.txt b.txt c.example.com:/", vec!["c.example.com"]),
        (
            "sftp -P 22 user@host.example.com:/dir",
            vec!["host.example.com"],
        ),
        (
            "ssh -p 22 user@host.example.com true",
            vec!["host.example.com"],
        ),
        ("scp ./a:b /tmp/c:d ~/a:b", vec![]),
    ] {
        assert_eq!(names(&shell(script).hosts), expected, "{script}");
    }
}

#[test]
fn only_url_operands_contribute_download_hosts() {
    // Review inputs s2-05, s2-10 and t3-10.
    for (script, expected) in [
        ("curl -s example.com/api", "example.com"),
        ("wget example.com/api", "example.com"),
        (
            "curl 'https://q.example.com/r?next=https://other.example.net/'",
            "q.example.com",
        ),
        (
            "wget --header='Referer: https://r.example.com' https://real5.example.com/f",
            "real5.example.com",
        ),
        (
            "wget --referer https://other.example.net https://real5.example.com/f",
            "real5.example.com",
        ),
        (
            "curl -H 'Referer: https://other.example.net' -e https://also.example.net https://real5.example.com/f",
            "real5.example.com",
        ),
        ("curl --url=https://q.example.com/f", "q.example.com"),
        ("git clone https://github.com/o/r.git", "github.com"),
        ("git clone git@github.com:o/r.git /tmp/rr", "github.com"),
    ] {
        assert_eq!(names(&shell(script).hosts), [expected], "{script}");
    }
}

#[test]
fn reports_literal_default_hosts_and_records_the_override() {
    for script in [
        r#"curl "${API_URL:-https://api.example.com}/x""#,
        r#"API="${API_URL:-https://api.example.com}"; curl "$API/x""#,
        r#"API="${API_URL:-${DEV_URL:-https://api.example.com}}"; curl "$API/x""#,
        r#"API="${API_URL:-https://api.example.com}"; RESPONSE=$(curl -s "$API/x")"#,
        r#"API="${API_URL:-${DEV_URL:-https://api.example.com}}"
args=(--silent --header "X-Client: $CLIENT")
args+=(--data "$BODY" "$API")
(curl "${args[@]}" >/dev/null || true) &"#,
    ] {
        let got = shell(script);
        assert_eq!(names(&got.hosts), ["api.example.com"], "{script}");
        assert!(!got.unfollowed.is_empty());
        assert!(names(&got.env).contains(&"API_URL"));
    }
}

#[test]
fn direct_hook_launch_lists_the_script_with_either_quoting_style() {
    for command in [
        r#""${CLAUDE_PLUGIN_ROOT}"/scripts/x"#,
        r#""${CLAUDE_PLUGIN_ROOT}/scripts/x""#,
    ] {
        let got = hook(command, &[("scripts/x", "#!/bin/bash\n:")]);
        assert_eq!(names(&got.programs), ["scripts/x"], "{command}");
        assert_eq!(got.programs[0].file, "hooks/hooks.json");
        assert_eq!(got.files.read, ["scripts/x"]);
    }
}

#[test]
fn dotenv_templates_do_not_count_as_secret_files() {
    // Review input t3-40.
    let got = shell(
        "cat .env.example .env.sample .env.template .env.dist .env.defaults .env .env.local .env.production",
    );
    assert_eq!(names(&got.reads), [".env", ".env.local", ".env.production"]);
    assert_eq!(
        names(&shell("cat ~/.ssh/.env.example").reads),
        ["~/.ssh/.env.example"]
    );
}
