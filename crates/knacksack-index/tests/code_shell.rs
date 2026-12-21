mod common;

use knacksack_index::code::{Budget, Reason, read_shell};

macro_rules! shell_programs {
    ($test:ident, $script:expr, $expected:expr) => {
        #[test]
        fn $test() {
            let got = read_shell($script, "hook.sh", 1, &mut Budget::default()).findings;
            let names: Vec<_> = got.programs.iter().map(|item| item.name.as_str()).collect();
            assert_eq!(names, $expected, "{got:?}");
        }
    };
}

shell_programs!(
    exec_lists_its_literal_operand,
    "exec python3 -V",
    ["python3"]
);
shell_programs!(
    assignment_lists_only_its_substitution,
    "py=$(uname -s)",
    ["uname"]
);
shell_programs!(
    command_lookup_starts_no_program,
    "command -v x",
    [] as [&str; 0]
);
shell_programs!(type_lookup_starts_no_program, "type x", [] as [&str; 0]);
shell_programs!(
    builtin_does_not_start_external_command,
    "builtin x",
    [] as [&str; 0]
);
shell_programs!(
    eval_is_not_a_program,
    "eval 'some command'",
    [] as [&str; 0]
);
shell_programs!(
    source_is_not_a_program,
    "source ./helper.sh",
    [] as [&str; 0]
);
shell_programs!(function_is_not_a_program, "f() { :; }; f", [] as [&str; 0]);

#[test]
fn unresolved_exec_operand_is_a_program_from_variable() {
    let got = read_shell(
        r#"py=$(printf '%s' python3)
exec "$py""#,
        "hook.sh",
        1,
        &mut Budget::default(),
    )
    .findings;
    assert!(got.programs.is_empty(), "{got:?}");
    assert!(got.unfollowed.iter().any(|item| {
        item.reason == Reason::ProgramFromVariable && item.file == "hook.sh" && item.line == 2
    }));
}

#[test]
fn package_root_variables_are_not_environment_findings_in_shell() {
    let got = read_shell(
        r#"printf '%s\n' "${CLAUDE_PLUGIN_ROOT}" "$PLUGIN_ROOT"
printenv CLAUDE_PLUGIN_ROOT PLUGIN_ROOT"#,
        "hook.sh",
        1,
        &mut Budget::default(),
    )
    .findings;
    assert!(got.env.is_empty(), "{got:?}");
    assert!(got.unfollowed.is_empty(), "{got:?}");
}

#[test]
fn similarly_named_environment_variables_are_still_listed() {
    let got = read_shell(
        r#"printf '%s\n' "$MY_PLUGIN_ROOT" "$CLAUDE_PROJECT_DIR" "$CLAUDE_PLUGIN_DATA""#,
        "hook.sh",
        1,
        &mut Budget::default(),
    )
    .findings;
    let mut names: Vec<_> = got.env.iter().map(|item| item.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        ["CLAUDE_PLUGIN_DATA", "CLAUDE_PROJECT_DIR", "MY_PLUGIN_ROOT"]
    );
}

#[test]
fn reads_ansi_c_escapes_and_one_level_of_command_braces() {
    for script in [
        r"$'\x63\165\u0072\U0000006c' https://example.test",
        "{curl,https://example.test}",
    ] {
        let got = read_shell(script, "script.sh", 5, &mut Budget::default());
        assert_eq!(got.findings.hosts[0].name, "example.test");
        assert_eq!(got.findings.hosts[0].line, 5);
        assert!(got.findings.unfollowed.is_empty());
    }
    for script in [r"$'\uD800' operand", "{curl,{wget,nc}} example.test"] {
        let got = read_shell(script, "script.sh", 5, &mut Budget::default());
        assert!(
            got.findings
                .unfollowed
                .iter()
                .any(|item| { item.reason == Reason::CommandBuiltAtRunTime && item.line == 5 })
        );
    }
}

#[test]
fn ordinary_filters_stay_readable_but_unlisted_programs_are_unfollowed() {
    let got = read_shell(
        "cat input | sed 's/a/b/' | awk '{print $1}' | grep example\ncommand -v tool\nunlisted-program",
        "script.sh",
        3,
        &mut Budget::default(),
    );
    assert_eq!(got.findings.unfollowed.len(), 1);
    assert_eq!(
        got.findings.unfollowed[0].reason.as_str(),
        "unknown-program"
    );
    assert_eq!(got.findings.unfollowed[0].line, 5);
    assert!(
        got.findings
            .programs
            .iter()
            .any(|item| item.name == "unlisted-program")
    );
}

#[test]
fn distinguishes_sed_program_operands_from_in_place_flags() {
    let got = read_shell(
        "sed -e's/a/i/' input\nsed -n -e '/^x/w addressed.txt' -e 's/x/y/w substituted.txt' input\nsed -ni 's/x/y/' edited.txt",
        "script.sh",
        10,
        &mut Budget::default(),
    );
    assert_eq!(
        got.findings
            .writes
            .iter()
            .map(|item| (item.name.as_str(), item.line))
            .collect::<Vec<_>>(),
        [
            ("addressed.txt", 11),
            ("edited.txt", 12),
            ("substituted.txt", 11)
        ]
    );
}

#[test]
fn resolves_an_anchored_package_command_from_the_part_reach() {
    use knacksack_index::{
        checksum::{Entry, EntryKind},
        code::read_part,
        executable::{EntryFiles, executable_parts},
    };
    let entries = [
        Entry {
            path: "hooks/hooks.json".into(),
            kind: EntryKind::File,
            bytes: br#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"${CLAUDE_PLUGIN_ROOT}/helper"}]}]}}"#
                .to_vec(),
        },
        Entry {
            path: "helper".into(),
            kind: EntryKind::Executable,
            bytes: b"#!/bin/sh\ncurl https://example.test\n".to_vec(),
        },
    ];
    let parts = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
    let got = read_part(&entries, &parts, &parts.parts[0]);
    assert_eq!(got.files.read, ["helper"]);
    assert_eq!(got.hosts[0].name, "example.test");
    assert!(got.unfollowed.is_empty());
}

#[test]
fn reads_quotes_comments_tests_substitutions_case_and_continuations() {
    let script = r#"
# curl https://comment.example
say() { printf '%s' "https://mention.example"; }
say
[[ -r "$HOME/.ssh/id" ]] && echo "$(curl https://contact.example/p)"
echo "`touch from-backticks`"
case "$MODE" in
    (one|two) cat "${HOME}/.aws/config" ;;
    *) printf '%s' "literal \\" ;;
esac
tou\
ch from-continuation
"#;
    let got = read_shell(script, "script.sh", 1, &mut Budget::default());
    let names = |facts: Vec<knacksack_index::code::Finding>| {
        facts
            .into_iter()
            .map(|fact| (fact.name, fact.line))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        names(got.findings.programs),
        [
            ("cat".into(), 8),
            ("curl".into(), 5),
            ("touch".into(), 6),
            ("touch".into(), 11)
        ]
    );
    assert_eq!(names(got.findings.hosts), [("contact.example".into(), 5)]);
    assert_eq!(
        names(got.findings.mentions),
        [("https://mention.example".into(), 3)]
    );
    assert_eq!(
        names(got.findings.reads),
        [
            ("$HOME/.ssh/id".into(), 5),
            ("${HOME}/.aws/config".into(), 8)
        ]
    );
    assert_eq!(
        names(got.findings.writes),
        [
            ("from-backticks".into(), 6),
            ("from-continuation".into(), 12)
        ]
    );
}

#[test]
fn propagates_literal_commands_and_loop_lists() {
    let got = read_shell(
        "echo \"$PATH $PPID $RANDOM ${BASH_SOURCE[0]}\"\nPATH=local\necho \"$PATH\"\ntool=curl\n\"$tool\" https://example.test\nfor tool in touch mkdir; do \"$tool\" target; done",
        "script.sh",
        1,
        &mut Budget::default(),
    );
    assert_eq!(got.findings.env[0].name, "PATH");
    assert_eq!(got.findings.env.len(), 1);
    assert_eq!(
        got.findings
            .programs
            .iter()
            .map(|fact| fact.name.as_str())
            .collect::<Vec<_>>(),
        ["curl", "mkdir", "touch"]
    );
    assert_eq!(got.findings.writes[0].name, "target");
    assert_eq!(got.findings.writes.len(), 1);
}

#[test]
fn emits_edges_and_records_embedded_python_and_js() {
    let script = "source \"${CLAUDE_PLUGIN_ROOT}/hooks/helper.sh\"\n./sibling.sh\nnode -e 'embedded js'\npython3 - <<'PY'\nembedded python\nPY\nsh <<-SH\n\ttouch nested\n\tSH\nsh -c 'curl https://shell.example'\n";
    let got = read_shell(script, "hooks/entry.sh", 1, &mut Budget::default());
    assert_eq!(
        got.edges
            .iter()
            .map(|item| item.path.as_str())
            .collect::<Vec<_>>(),
        ["hooks/helper.sh", "sibling.sh"]
    );
    assert_eq!(
        got.embedded
            .iter()
            .map(|item| (item.language.as_str(), item.text.as_str(), item.line))
            .collect::<Vec<_>>(),
        [
            ("javascript", "embedded js", 3),
            ("python", "embedded python\n", 5),
        ]
    );
    assert_eq!(got.findings.hosts[0].name, "shell.example");
    assert_eq!(got.findings.writes[0].name, "nested");
}

#[test]
fn records_redirects_and_dynamic_operands_conservatively() {
    let got = read_shell(
        "echo >a 2>>b &>c <>d > /dev/null > /dev/stdout 2>&1\necho >\"$TARGET\"\n\"$TOOL\" hi\nsource \"$FILE\"",
        "script.sh",
        1,
        &mut Budget::default(),
    );
    assert_eq!(
        got.findings
            .writes
            .iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>(),
        ["(path built at run time)", "a", "b", "c", "d"]
    );
    assert!(
        got.findings
            .unfollowed
            .iter()
            .any(|item| item.reason == Reason::ProgramFromVariable)
    );
    assert!(
        got.findings
            .unfollowed
            .iter()
            .any(|item| item.reason == Reason::LoadsCodeAtRunTime)
    );
    assert!(!got.findings.unfollowed.is_empty());
    assert!(!got.findings.writes.is_empty());
    assert!(!got.findings.env.is_empty());
}

#[test]
fn nesting_is_bounded_by_the_reader() {
    let script = format!("{}echo hello{}", "echo $(".repeat(500), ")".repeat(500));
    let got = read_shell(&script, "deep.sh", 1, &mut Budget::default());
    common::assert_reported(&got.findings, common::Category::Network);
    assert!(
        got.findings
            .unfollowed
            .iter()
            .any(|item| item.reason == Reason::LimitReached)
    );
}

#[test]
fn reports_wrappers_downloads_and_indirect_environment_reads() {
    let got = read_shell(
        "git -c name=value log\nfind . -exec helper {} +\nawk 'BEGIN{}'\nperl -e 'pass'\nbash < file\nssh example.test command\nuvx package\nprintenv NAME\nprintenv \"$KEY\"\nenv",
        "script.sh",
        1,
        &mut Budget::default(),
    );
    let reasons = got
        .findings
        .unfollowed
        .iter()
        .map(|item| (item.line, item.reason))
        .collect::<Vec<_>>();
    for line in 1..=6 {
        assert!(reasons.contains(&(line, Reason::RunsThroughAWrapper)));
    }
    assert!(reasons.contains(&(7, Reason::DownloadsAndRuns)));
    assert!(reasons.contains(&(9, Reason::EnvNameAtRunTime)));
    assert!(reasons.contains(&(10, Reason::ReadsWholeEnvironment)));
    assert_eq!(got.findings.hosts[0].name, "(host given at run time)");
    assert_eq!(got.findings.hosts[1].name, "example.test");
    assert_eq!(
        got.findings
            .env
            .iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>(),
        ["KEY", "NAME"]
    );
}

#[test]
fn reads_shell_launches_and_files_using_folded_reach() {
    use knacksack_index::{
        checksum::{Entry, EntryKind},
        code::read_part,
        executable::{EntryFiles, executable_parts},
    };
    let mut entries = vec![
        Entry { path: "hooks/hooks.json".into(), kind: EntryKind::File, bytes: br#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"\"${CLAUDE_PLUGIN_ROOT}/hooks/START.sh\"","shell":"bash"}]}]}}"#.to_vec() },
        Entry { path: "hooks/START.sh".into(), kind: EntryKind::File, bytes: b"curl https://example.test".to_vec() },
    ];
    let parts = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
    entries[1].path = "hooks/start.sh".into();
    entries.push(Entry {
        path: "outside.sh".into(),
        kind: EntryKind::File,
        bytes: b"touch outside".to_vec(),
    });
    let got = read_part(&entries, &parts, &parts.parts[0]);
    assert_eq!(got.files.read, ["hooks/start.sh"]);
    assert_eq!(got.hosts[0].name, "example.test");
    assert_eq!(
        got.programs
            .iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>(),
        ["curl", "hooks/START.sh"]
    );
    assert!(!got.hosts.is_empty());
    assert!(got.writes.is_empty());
    assert!(!got.programs.is_empty());
    assert!(got.env.is_empty());
    assert!(got.reads.is_empty());
    assert!(
        got.files
            .launch
            .iter()
            .any(|fact| fact.name == "hooks/START.sh")
    );
}

#[test]
fn assignments_in_subshells_and_functions_do_not_bind_top_level_reads() {
    let got = read_shell(
        "(TOKEN=local)\nf() { PASSWORD=local; }\necho \"$TOKEN $PASSWORD\"",
        "script.sh",
        1,
        &mut Budget::default(),
    );
    assert_eq!(
        got.findings
            .env
            .iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>(),
        ["PASSWORD", "TOKEN"]
    );
}

#[test]
fn shell_execution_evasions_yield_findings_or_unfollowed_sites() {
    for script in [
        "touch* path",
        "helper=\"curl https://example.test\"; $helper",
        "name=words; $(cat \"$name\")",
        "command -p curl https://example.test",
        "git -ccore.pager='printf test' log",
        "alias seen='curl https://example.test'; seen",
    ] {
        let got = read_shell(script, "script.sh", 1, &mut Budget::default());
        common::assert_reported(&got.findings, common::Category::Programs);
        common::assert_reported(&got.findings, common::Category::Network);
    }
}

#[test]
fn transport_arguments_distinguish_contacts_from_data_and_options() {
    let script = "curl -d 'url=https://payload.example' https://curl.example\nssh -p 2222 me@ssh.example 'echo https://remote-text.example'";
    let got = read_shell(script, "script.sh", 1, &mut Budget::default());
    assert_eq!(
        got.findings
            .hosts
            .iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>(),
        ["curl.example", "ssh.example"]
    );
    assert_eq!(
        got.findings
            .mentions
            .iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>(),
        ["https://payload.example", "https://remote-text.example"]
    );
}

#[test]
fn records_attached_interpreter_code_options() {
    let got = read_shell(
        "python3 -c'first'\nnode --eval='second'",
        "script.sh",
        1,
        &mut Budget::default(),
    );
    assert_eq!(
        got.embedded
            .iter()
            .map(|item| (item.language.as_str(), item.text.as_str()))
            .collect::<Vec<_>>(),
        [("python", "first"), ("javascript", "second"),]
    );
}

#[test]
fn follows_no_files_during_shell_reading() {
    let got = read_shell("exec ./second.sh", "script.sh", 1, &mut Budget::default());
    assert_eq!(got.edges[0].path, "second.sh");
    assert_eq!(got.findings.programs[0].name, "second.sh");
    assert!(got.findings.files.read.is_empty());
}

#[test]
fn an_unread_language_still_counts_toward_the_part_input_cap() {
    use knacksack_index::{
        checksum::{Entry, EntryKind},
        code::{MAX_INPUT_BYTES, read_part},
        executable::{EntryFiles, executable_parts},
    };
    let mut entries = vec![
        Entry {
            path: ".mcp.json".into(),
            kind: EntryKind::File,
            bytes: br#"{"server":{"command":"sh","args":["-c","./a.txt; ./z.sh"]}}"#.to_vec(),
        },
        Entry {
            path: "a.txt".into(),
            kind: EntryKind::File,
            bytes: Vec::new(),
        },
        Entry {
            path: "z.sh".into(),
            kind: EntryKind::File,
            bytes: b"curl https://example.test".to_vec(),
        },
    ];
    let parts = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
    entries[1].bytes.resize(MAX_INPUT_BYTES - 1024, b' ');
    entries[2].bytes.resize(1025, b' ');
    let got = read_part(&entries, &parts, &parts.parts[0]);
    assert_eq!(
        got.files.skipped,
        [
            ("a.txt".into(), "language not read".into()),
            ("z.sh".into(), "input exceeds 4 MiB per part".into()),
        ]
    );
    assert!(got.hosts.is_empty());
    assert!(
        got.unfollowed
            .iter()
            .any(|item| item.reason == Reason::LimitReached && item.file == "z.sh")
    );
}

fn shell_findings(script: &str) -> knacksack_index::code::CodeFindings {
    read_shell(script, "script.sh", 1, &mut Budget::default()).findings
}

macro_rules! env_case {
    ($name:ident, $script:expr, $expected:expr) => {
        #[test]
        fn $name() {
            let got = shell_findings($script);
            assert_eq!(
                got.env
                    .iter()
                    .map(|item| item.name.as_str())
                    .collect::<Vec<_>>(),
                $expected
            );
        }
    };
}

env_case!(
    shell_env_reports_reads_before_assignment,
    "echo \"$OWN $EXTERNAL\"; OWN=local",
    ["EXTERNAL", "OWN"]
);
env_case!(
    shell_env_ignores_conditional_assignments,
    "if true; then OWN=local; fi; echo \"$OWN $EXTERNAL\"",
    ["EXTERNAL"]
);
env_case!(
    shell_env_ignores_declarations,
    "function f { local OWN; echo \"$OWN $1 $@ $EXTERNAL\"; }",
    ["EXTERNAL"]
);
env_case!(
    shell_env_ignores_declare_and_typeset,
    "declare OWN; typeset ALSO_OWN; echo \"$OWN $ALSO_OWN $EXTERNAL\"",
    ["EXTERNAL"]
);
env_case!(
    shell_env_reports_reads_before_assigned_exports,
    "echo \"$OWN $EXTERNAL\"; export OWN=local; export OWN",
    ["EXTERNAL", "OWN"]
);
env_case!(
    shell_env_ignores_loop_targets,
    "for OWN; do echo \"$OWN $EXTERNAL\"; done",
    ["EXTERNAL"]
);
env_case!(
    shell_env_reports_reads_before_read_targets,
    "echo \"$OWN $OTHER $EXTERNAL\"; IFS= read -r OWN OTHER",
    ["EXTERNAL", "OTHER", "OWN"]
);
env_case!(
    shell_env_keeps_read_option_operands,
    "read -p PROMPT OWN; echo \"$PROMPT $OWN\"",
    ["PROMPT"]
);
env_case!(
    shell_env_ignores_getopts_targets,
    "getopts ab OWN; echo \"$OWN $ab\"",
    ["ab"]
);
env_case!(
    shell_env_keeps_plain_and_defaulted_reads,
    "echo \"$PLAIN ${COLON:-default} ${DASH-default}\"",
    ["COLON", "DASH", "PLAIN"]
);
env_case!(
    shell_env_reads_nested_braced_defaults,
    "echo \"${A:-${B:-${C-default}}}\"",
    ["A", "B", "C"]
);
env_case!(
    shell_env_reads_nested_bare_defaults,
    "echo \"${A:-$B}\"",
    ["A", "B"]
);
env_case!(
    shell_env_reports_nested_defaults_before_assignment,
    "echo \"${A:-${B:-}}\"; B=local",
    ["A", "B"]
);
env_case!(
    shell_env_reads_references_in_arrays,
    "args=(\"$EXTERNAL\"); echo \"${args[@]}\"",
    ["EXTERNAL"]
);
env_case!(
    shell_env_reports_reads_before_assignment_in_substitution,
    "echo \"$OWN $EXTERNAL\"; echo \"$(OWN=local)\"",
    ["EXTERNAL", "OWN"]
);

macro_rules! function_case {
    ($name:ident, $script:expr) => {
        #[test]
        fn $name() {
            let got = shell_findings($script);
            assert_eq!(
                got.programs
                    .iter()
                    .map(|item| (item.name.as_str(), item.line))
                    .collect::<Vec<_>>(),
                [("/usr/bin/git", 4), ("git", 3)]
            );
        }
    };
}

function_case!(
    shell_function_parentheses,
    "echo \"$(git)\"\ngit() { :; }\ncommand git\n/usr/bin/git"
);
function_case!(
    shell_function_keyword,
    "git | :\nfunction git { :; }\ncommand git\n/usr/bin/git"
);
function_case!(
    shell_function_keyword_and_parentheses,
    "(git)\nfunction git() { :; }\ncommand git\n/usr/bin/git"
);

#[test]
fn shell_array_elements_are_data() {
    let got = shell_findings(
        "args=(\n --silent\n --data \"$PAYLOAD\"\n)\ncurl \"${args[@]}\" https://example.test",
    );
    assert_eq!(
        got.programs
            .iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>(),
        ["curl"]
    );
}

#[test]
fn shell_declaration_array_elements_are_data() {
    let got = shell_findings(
        "declare -a args=(--silent --data value); curl \"${args[@]}\" https://example.test",
    );
    assert_eq!(
        got.programs
            .iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>(),
        ["curl"]
    );
}

#[test]
fn shell_command_from_array_is_unfollowed() {
    let got = shell_findings("args=(--silent --data); \"${args[@]}\"");
    assert!(got.programs.is_empty(), "{:?}", got.programs);
    assert!(
        got.unfollowed
            .iter()
            .any(|item| item.reason == Reason::ProgramFromVariable)
    );
}

#[test]
fn shell_noop_with_continuation_is_a_builtin() {
    let got = shell_findings(":\\\n ignored\n: \\\n ignored\ntou\\\nch real.log");
    assert_eq!(
        got.programs
            .iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>(),
        ["touch"]
    );
}

#[test]
fn shell_writes_keep_the_spelling_of_paths_with_literals() {
    let got = shell_findings(
        "echo >\"$DIR/out.log\"\ntouch \"save-${DAY}-${TIME}.log\"\nDIR=local; rm \"$DIR/old.log\"\nmkdir logs",
    );
    assert_eq!(
        got.writes
            .iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>(),
        [
            "$DIR/old.log",
            "$DIR/out.log",
            "logs",
            "save-${DAY}-${TIME}.log"
        ]
    );
}

#[test]
fn shell_writes_use_one_placeholder_for_a_fully_computed_path() {
    let got = shell_findings("echo >\"$TARGET\"\nROOT=local; touch \"$ROOT${SUFFIX:-}\"");
    assert_eq!(
        got.writes
            .iter()
            .map(|item| (item.name.as_str(), item.line))
            .collect::<Vec<_>>(),
        [
            ("(path built at run time)", 1),
            ("(path built at run time)", 2)
        ]
    );
}

#[test]
fn shell_writes_preserve_paths_in_attached_options() {
    let got = shell_findings(
        r#"curl --output="$DIR/curl.log" example.test
wget -O"$DIR/wget.log" example.test
cp --target-directory="$DIR/target" input
dd of="$DIR/copy"
curl --output="$TARGET" example.test"#,
    );
    assert_eq!(
        got.writes
            .iter()
            .map(|item| (item.name.as_str(), item.line))
            .collect::<Vec<_>>(),
        [
            ("$DIR/copy", 4),
            ("$DIR/curl.log", 1),
            ("$DIR/target", 3),
            ("$DIR/wget.log", 2),
            ("(path built at run time)", 5),
        ]
    );
}

#[test]
fn shell_array_append_does_not_report_literal_fragments_as_commands() {
    let got = shell_findings(
        r#"args=()
args+=("${DRIVE^^}:\\${PATH_PART//\//\\}")
curl "${args[@]}" example.test"#,
    );
    assert_eq!(
        got.programs
            .iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>(),
        ["curl"]
    );
}

#[test]
fn shell_array_launch_reads_possible_effects_at_the_call_site() {
    let got = shell_findings(
        r#"if true; then
    runner=(curl --silent)
else
    runner=(wget --quiet)
fi
"${runner[@]}" https://example.test"#,
    );
    assert!(got.programs.is_empty(), "{:?}", got.programs);
    assert_eq!(
        got.hosts
            .iter()
            .map(|item| (item.name.as_str(), item.line))
            .collect::<Vec<_>>(),
        [("example.test", 6)]
    );
    assert!(
        got.unfollowed
            .iter()
            .any(|item| item.reason == Reason::ProgramFromVariable)
    );
}

#[test]
fn shell_array_launch_keeps_star_expansion_opaque() {
    let got = shell_findings(r#"runner=(curl --silent); "${runner[*]}" https://example.test"#);
    assert!(got.hosts.is_empty(), "{:?}", got.hosts);
    assert!(
        got.unfollowed
            .iter()
            .any(|item| item.reason == Reason::ProgramFromVariable)
    );
}

#[test]
fn shell_array_launch_respects_function_shadowing() {
    let got =
        shell_findings(r#"curl() { :; }; runner=(curl); "${runner[@]}" https://example.test"#);
    assert!(got.hosts.is_empty(), "{:?}", got.hosts);
    assert!(
        got.unfollowed
            .iter()
            .any(|item| item.reason == Reason::ProgramFromVariable)
    );
}

#[test]
fn shell_array_launch_stops_using_an_unset_array() {
    let got = shell_findings(r#"runner=(curl); unset runner; "${runner[@]}" https://example.test"#);
    assert!(got.hosts.is_empty(), "{:?}", got.hosts);
    assert!(
        got.unfollowed
            .iter()
            .any(|item| item.reason == Reason::ProgramFromVariable)
    );
}

#[test]
fn shell_env_reads_before_an_unset_but_not_after_it() {
    let got = shell_findings("echo \"$NAME\"\nunset NAME\necho \"$NAME\"");
    assert_eq!(
        got.env
            .iter()
            .map(|item| (item.name.as_str(), item.line))
            .collect::<Vec<_>>(),
        [("NAME", 1)]
    );
}
