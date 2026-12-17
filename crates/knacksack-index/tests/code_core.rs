use knacksack_index::{
    checksum::{Entry, EntryKind},
    code::{
        Answer::{CannotTell, NoSign, Yes},
        Budget, CodeFindings, Finding, MAX_INPUT_BYTES, Question, READER_VERSION, Reason,
        Unfollowed, read_part,
    },
    executable::{EntryFiles, executable_parts},
};

macro_rules! reason_cases {
    ($($test:ident, $reason:ident, $name:literal, $affected:expr, $answer:expr;)*) => {
        $(
            #[test]
            fn $test() {
                let reason = Reason::$reason;
                assert_eq!(reason.as_str(), $name);
                assert_eq!(Question::ALL.map(|question| reason.affects(question)), $affected);
                let mut findings = CodeFindings::default();
                findings.unfollowed.push(Unfollowed { reason, file: "script.sh".into(), line: 1 });
                findings.finish();
                assert_eq!(findings.answers, $answer);

                let fact = Finding { name: "example".into(), file: "script.sh".into(), line: 1 };
                findings.hosts.push(fact.clone());
                findings.writes.push(fact.clone());
                findings.programs.push(fact.clone());
                findings.env.push(fact.clone());
                findings.reads.push(fact);
                findings.finish();
                assert_eq!(findings.answers, [Yes; 5]);
            }
        )*
    };
}

reason_cases! {
    built_command, CommandBuiltAtRunTime, "command-built-at-run-time", [true; 5], [CannotTell; 5];
    variable_program, ProgramFromVariable, "program-from-variable", [true; 5], [CannotTell; 5];
    wrapper, RunsThroughAWrapper, "runs-through-a-wrapper", [true; 5], [CannotTell; 5];
    unknown_program, UnknownProgram, "unknown-program", [true; 5], [CannotTell; 5];
    unknown_package, UnknownPackage, "unknown-package", [true; 5], [CannotTell; 5];
    uncertain_write, WritesAtRunTime, "writes-at-run-time", [false, true, false, false, false],
        [NoSign, CannotTell, NoSign, NoSign, NoSign];
    external_cwd, WorkingDirectoryOutsidePackage, "working-directory-outside-package",
        [false, false, false, false, true], [NoSign, NoSign, NoSign, NoSign, CannotTell];
    unresolved_host, RemoteHostUnresolved, "remote-host-unresolved",
        [true, false, false, false, false], [CannotTell, NoSign, NoSign, NoSign, NoSign];
    runtime_code, RunsCodeBuiltAtRunTime, "runs-code-built-at-run-time", [true; 5], [CannotTell; 5];
    runtime_load, LoadsCodeAtRunTime, "loads-code-at-run-time", [true; 5], [CannotTell; 5];
    download, DownloadsAndRuns, "downloads-and-runs", [true; 5], [CannotTell; 5];
    computed, ComputedAccess, "computed-access", [true; 5], [CannotTell; 5];
    unread, FileNotRead, "file-not-read", [true; 5], [CannotTell; 5];
    limit, LimitReached, "limit-reached", [true; 5], [CannotTell; 5];
    runtime_env, EnvNameAtRunTime, "env-name-at-run-time", [false, false, false, true, false],
        [NoSign, NoSign, NoSign, CannotTell, NoSign];
    passed_env, EnvironmentPassedIn, "environment-passed-in", [false, false, false, true, false],
        [NoSign, NoSign, NoSign, CannotTell, NoSign];
    whole_env, ReadsWholeEnvironment, "reads-whole-environment", [false; 5],
        [NoSign, NoSign, NoSign, Yes, NoSign];
}

#[test]
fn budget_counts_steps_and_aggregate_input() {
    let mut budget = Budget::default();
    budget.add_input(2).unwrap();
    budget.spend(127).unwrap();
    assert!(budget.spend(2).is_err());
    budget.spend(1).unwrap();
    assert!(budget.spend(1).is_err());
    budget.add_input(MAX_INPUT_BYTES - 2).unwrap();
    assert!(budget.add_input(1).is_err());
}

fn file(path: &str, bytes: impl Into<Vec<u8>>) -> Entry {
    Entry {
        path: path.into(),
        kind: EntryKind::File,
        bytes: bytes.into(),
    }
}

#[test]
fn a_remote_mcp_reads_no_files_and_reports_only_its_host() {
    let entries = [
        file(
            ".mcp.json",
            r#"{"remote":{"url":"https://example.test:443/mcp"}}"#,
        ),
        file("unrelated.bat", "start something"),
    ];
    let parts = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
    let got = read_part(&entries, &parts, &parts.parts[0]);
    assert_eq!(got.answers, [Yes, NoSign, NoSign, NoSign, NoSign]);
    assert_eq!(
        got.hosts,
        [Finding {
            name: "example.test".into(),
            file: ".mcp.json".into(),
            line: 1
        }]
    );
    assert!(got.files.read.is_empty());
    assert!(got.files.skipped.is_empty());
    assert_eq!(
        got.files.remote,
        [Finding {
            name: "example.test".into(),
            file: ".mcp.json".into(),
            line: 1,
        }]
    );
    assert!(got.unfollowed.is_empty());
    assert_eq!(got.reader_version, READER_VERSION);
}

#[test]
fn a_monitor_reads_its_command_as_shell() {
    let entries = [file(
        "monitors/monitors.json",
        r#"[{"name":"mon","command":"echo ready; curl https://example.test"}]"#,
    )];
    let parts = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
    let got = read_part(&entries, &parts, &parts.parts[0]);
    assert_eq!(got.answers, [Yes, NoSign, Yes, NoSign, NoSign]);
    assert_eq!(got.hosts[0].name, "example.test");
    assert_eq!(got.programs[0].name, "curl");
    assert!(got.unfollowed.is_empty());
}

#[test]
fn a_hook_without_a_launch_is_unread() {
    let entries = [file(
        "hooks/hooks.json",
        r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"prompt","prompt":"hello"}]}]}}"#,
    )];
    let parts = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
    let got = read_part(&entries, &parts, &parts.parts[0]);
    assert_eq!(got.answers, [CannotTell; 5]);
    assert_eq!(
        got.unfollowed,
        [Unfollowed {
            reason: Reason::FileNotRead,
            file: "hooks/hooks.json".into(),
            line: 1
        }]
    );
}

#[test]
fn unread_files_are_reported_with_specific_details() {
    let mut entries = vec![
        file(
            ".mcp.json",
            r#"{"server":{"command":"sh","args":["-c","./bytes.sh\n./gone.sh\n./link.sh\n./other.bat\n./oversize.sh"]}}"#,
        ),
        file("bytes.sh", [0xff]),
        file("gone.sh", ""),
        file("other.bat", "exit"),
        file("oversize.sh", vec![b' '; MAX_INPUT_BYTES + 1]),
        Entry {
            kind: EntryKind::Symlink,
            ..file("link.sh", "bytes.sh")
        },
    ];
    let parts = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
    entries.retain(|entry| entry.path != "gone.sh");
    let got = read_part(&entries, &parts, &parts.parts[0]);
    assert_eq!(
        got.files.skipped,
        [
            ("bytes.sh".into(), "file is not UTF-8".into()),
            (
                "gone.sh".into(),
                "runs a file that is not in the package".into()
            ),
            ("link.sh".into(), "file is a symlink".into()),
            ("other.bat".into(), "language not read".into()),
            ("oversize.sh".into(), "file exceeds 4 MiB".into()),
        ]
    );
    assert_eq!(
        got.answers,
        [CannotTell, CannotTell, Yes, CannotTell, CannotTell]
    );
    assert_eq!(
        got.unfollowed,
        [1, 2, 3, 4, 5]
            .into_iter()
            .map(|line| Unfollowed {
                reason: Reason::FileNotRead,
                file: ".mcp.json".into(),
                line,
            })
            .chain([Unfollowed {
                reason: Reason::LimitReached,
                file: "oversize.sh".into(),
                line: 1,
            }])
            .collect::<Vec<_>>()
    );
}

#[test]
fn facts_are_sorted_and_deduplicated_without_counting_mentions_as_contacts() {
    let mut got = CodeFindings::default();
    let a = Finding {
        name: "a.test".into(),
        file: "x.sh".into(),
        line: 3,
    };
    let b = Finding {
        name: "b.test".into(),
        file: "x.sh".into(),
        line: 1,
    };
    got.mentions = vec![b.clone(), a.clone(), b.clone()];
    got.finish();
    assert_eq!(got.answers, [NoSign; 5]);
    assert_eq!(got.mentions, [a, b]);
}
