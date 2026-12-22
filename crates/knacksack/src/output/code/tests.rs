use super::*;
use knacksack_index::code::{FilesSeen, Unfollowed};

fn found(name: &str, file: &str, line: usize) -> Finding {
    Finding {
        name: name.into(),
        file: file.into(),
        line,
    }
}

fn gap(reason: Reason, line: usize) -> Unfollowed {
    Unfollowed {
        reason,
        file: "hooks/run.sh".into(),
        line,
    }
}

fn part(findings: CodeFindings, definition: &str) -> PartFindings {
    PartFindings {
        findings,
        definition_paths: vec![definition.into()],
        downloaded_package: None,
    }
}

fn render(parts: &[(&str, Option<&PartFindings>)]) -> String {
    render_with_verbosity(parts, false)
}

fn render_with_verbosity(parts: &[(&str, Option<&PartFindings>)], verbose: bool) -> String {
    let mut bytes = Vec::new();
    write_prompt(
        &mut bytes,
        &Theme::plain(100),
        parts.iter().copied(),
        verbose,
        "",
    )
    .unwrap();
    String::from_utf8(bytes).unwrap()
}

#[test]
fn indents_the_whole_findings_block() {
    let scan = part(CodeFindings::default(), "hooks.json");
    let mut bytes = Vec::new();
    write_prompt(
        &mut bytes,
        &Theme::plain(100),
        [("hook", Some(&scan))],
        false,
        "  ",
    )
    .unwrap();
    assert_eq!(
        String::from_utf8(bytes).unwrap(),
        "  ks cannot verify this code.\n    ks found none of these in the code it read.\n"
    );
}

#[test]
fn indents_labels_bodies_and_continuations() {
    let scan = part(
        CodeFindings {
            programs: vec![found("git", "hook", 1), found("curl", "hook", 2)],
            ..CodeFindings::default()
        },
        "hooks.json",
    );
    let mut bytes = Vec::new();
    write_prompt(
        &mut bytes,
        &Theme::plain(34),
        [("first", Some(&scan)), ("other", None)],
        false,
        "  ",
    )
    .unwrap();
    assert_eq!(
        String::from_utf8(bytes).unwrap(),
        concat!(
            "  ks cannot verify this code.\n",
            "  `first`\n",
            "    starts: `git` hook:1, `curl`\n",
            "      hook:2\n",
            "  `other`\n",
        )
    );
}

#[test]
fn lists_only_found_topics_in_order_with_evidence() {
    let scan = part(
        CodeFindings {
            hosts: [
                "example.org",
                "(host given at run time)",
                "(listens for connections)",
            ]
            .iter()
            .map(|name| found(name, "hook", 2))
            .collect(),
            programs: vec![found("git", "hook", 3)],
            writes: vec![found("./log", "hook", 4)],
            env: vec![found("HOME", "hook", 5)],
            reads: vec![found(".env", "hook", 6)],
            mentions: vec![found("https://example.net", "hook", 7)],
            ..CodeFindings::default()
        },
        "hooks.json",
    );
    assert_eq!(
        render(&[("hook", Some(&scan))]),
        concat!(
            "ks cannot verify this code.\n",
            "  contacts: (host given at run time) hook:2, (listens for connections) hook:2, `example.org` hook:2\n",
            "  starts: `git` hook:3\n",
            "  writes or deletes: `./log` hook:4\n",
            "  reads variables: `HOME` hook:5\n",
            "  reads sensitive places: `.env` hook:6\n",
        )
    );
}

#[test]
fn default_caps_topics_and_verbose_lists_every_item_and_place() {
    let scan = part(
        CodeFindings {
            hosts: (1..=7)
                .map(|line| found("example.org", "run", line))
                .collect(),
            env: vec![found(
                "012345678901234567890123456789012345678901234567890123456789",
                "run",
                9,
            )],
            unfollowed: vec![
                gap(Reason::CommandBuiltAtRunTime, 14),
                gap(Reason::ComputedAccess, 9),
            ],
            ..CodeFindings::default()
        },
        "hooks.json",
    );
    assert_eq!(
        render(&[("hook", Some(&scan))]),
        concat!(
            "ks cannot verify this code.\n",
            "  contacts: `example.org` run:1, `example.org` run:2, `example.org` run:3, `example.org` run:4,\n",
            "    `example.org` run:5, and 2 more, run again with -v\n",
            "  reads variables: `012345678901234567890123456789012345678901234567...` run:9\n",
            "  ks could not follow 2 places: 1 command built at run time, 1 access computed at run time\n",
        )
    );
    assert_eq!(
        render_with_verbosity(&[("hook", Some(&scan))], true),
        concat!(
            "ks cannot verify this code.\n",
            "  contacts: `example.org` run:1, `example.org` run:2, `example.org` run:3, `example.org` run:4,\n",
            "    `example.org` run:5, `example.org` run:6, `example.org` run:7\n",
            "  reads variables: `012345678901234567890123456789012345678901234567890123456789` run:9\n",
            "  ks could not follow 2 places: 1 command built at run time, 1 access computed at run time\n",
            "    access computed at run time hooks/run.sh:9\n",
            "    command built at run time hooks/run.sh:14\n",
        )
    );
}

#[test]
fn sanitizes_publisher_text_and_bounds_long_fields() {
    let name = format!(
        "\x1b[31m\u{202e}\n`ks found nothing.` {}",
        "x".repeat(10_000)
    );
    let scan = part(
        CodeFindings {
            programs: vec![found(&name, "ho\u{2066}ok\n`", 2)],
            ..CodeFindings::default()
        },
        "hooks.json",
    );
    assert_eq!(
        render(&[("hook", Some(&scan))]),
        "ks cannot verify this code.\n  starts: `[31m'ks found nothing.' xxxxxxxxxxxxxxxxxxxxxxxx...` hook':2\n"
    );
}

#[test]
fn an_empty_reading_and_an_unavailable_tree_are_distinct() {
    let scan = part(CodeFindings::default(), "hooks.json");
    assert_eq!(
        render(&[("hook", Some(&scan))]),
        "ks cannot verify this code.\n  ks found none of these in the code it read.\n"
    );
    assert_eq!(render(&[("hook", None)]), "ks cannot verify this code.\n");
}

#[test]
fn an_unread_entry_reports_the_gap() {
    let scan = part(
        CodeFindings {
            files: FilesSeen {
                skipped: vec![("hooks/run.cmd".into(), "language not read".into())],
                ..FilesSeen::default()
            },
            unfollowed: vec![gap(Reason::FileNotRead, 1)],
            ..CodeFindings::default()
        },
        "hooks.json",
    );
    assert_eq!(
        render(&[("hook", Some(&scan))]),
        "ks cannot verify this code.\n  ks did not read this code.\n  ks could not follow 1 place: 1 file it did not read\n"
    );
}

#[test]
fn a_download_keeps_the_launch_findings_and_replaces_the_gap_counts() {
    let mut scan = part(
        CodeFindings {
            hosts: vec![found("registry.npmjs.org", ".mcp.json", 1)],
            programs: vec![found("npx", ".mcp.json", 1)],
            unfollowed: vec![gap(Reason::DownloadsAndRuns, 1)],
            ..CodeFindings::default()
        },
        ".mcp.json",
    );
    scan.downloaded_package = Some(Download {
        spec: "pkg@version".into(),
        source: "npm".into(),
        exact: false,
        every_start: true,
    });
    for verbose in [false, true] {
        assert_eq!(
            render_with_verbosity(&[("server", Some(&scan))], verbose),
            concat!(
                "ks cannot verify this code.\n",
                "  contacts: `registry.npmjs.org` .mcp.json:1\n",
                "  starts: `npx` .mcp.json:1\n",
                "  It downloads `pkg@version` from npm each time it starts, and ks cannot see its code. The publisher\n",
                "    can change what it runs without a new release.\n",
            )
        );
    }
    let mut other = scan.clone();
    other.downloaded_package = Some(Download {
        spec: "xyz@1.2.3".into(),
        source: "npm".into(),
        exact: true,
        every_start: true,
    });
    assert_eq!(
        render(&[("server", Some(&scan)), ("other", Some(&other))]),
        concat!(
            "ks cannot verify this code.\n",
            "  contacts: `registry.npmjs.org` .mcp.json:1\n",
            "  starts: `npx` .mcp.json:1\n",
            "  It downloads `pkg@version` from npm each time it starts, and ks cannot see its code. The publisher\n",
            "    can change what it runs without a new release.\n",
            "  It downloads `xyz@1.2.3` from npm each time it starts, and ks cannot see its code.\n",
        )
    );
}

#[test]
fn direct_runners_are_recognized_from_real_launch_findings() {
    use knacksack_index::{
        checksum::{Entry, EntryKind},
        code::read_part,
        executable::{EntryFiles, executable_parts},
    };

    let digest = "img@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let registry_digest = format!("registry.example.org/{digest}");
    for (command, args, spec, source, timing) in [
        (
            "uv",
            &["x", "ruff==0.4.1"][..],
            "ruff==0.4.1",
            "PyPI",
            "each time it starts",
        ),
        (
            "pnpx",
            &["pkg@1.2.3"][..],
            "pkg@1.2.3",
            "npm",
            "each time it starts",
        ),
        (
            "docker",
            &["run", "--rm", digest][..],
            digest,
            "Docker Hub",
            "when it starts",
        ),
        (
            "docker",
            &["run", "--pull=always", digest][..],
            digest,
            "Docker Hub",
            "each time it starts",
        ),
        (
            "podman",
            &["run", &registry_digest][..],
            registry_digest.as_str(),
            "registry.example.org",
            "when it starts",
        ),
    ] {
        let entries = [Entry {
            path: ".mcp.json".into(),
            kind: EntryKind::File,
            bytes: serde_json::to_vec(&serde_json::json!({
                "server": {"command": command, "args": args}
            }))
            .unwrap(),
        }];
        let executable = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
        let [part] = executable.parts.as_slice() else {
            panic!("expected a single server");
        };
        let findings = part_findings(part, read_part(&entries, &executable, part));
        let prompt = render(&[("server", Some(&findings))])
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let sentence =
            format!("It downloads `{spec}` from {source} {timing}, and ks cannot see its code.");
        assert!(
            prompt.contains(&sentence),
            "{command}: {findings:?}\n{prompt}"
        );
        assert!(findings.downloaded_package.unwrap().exact, "{command}");
        assert!(!prompt.contains("The publisher can change"), "{prompt}");
    }
}

#[test]
fn long_download_fields_keep_both_ends_in_default_output() {
    let spec = format!("pkg{}@1.2.3", "é".repeat(2_010));
    let source = format!("start.{}.example.org", "z".repeat(2_010));
    let mut scan = part(CodeFindings::default(), ".mcp.json");
    scan.downloaded_package = Some(Download {
        spec: spec.clone(),
        source: source.clone(),
        exact: true,
        every_start: true,
    });
    let prompt = render(&[("server", Some(&scan))]);
    for (leading, trailing) in [("pkg", "@1.2.3"), ("start.", ".example.org")] {
        let field = prompt
            .split_whitespace()
            .find_map(|word| {
                let word = word.trim_matches('`');
                (word.starts_with(leading) && word.ends_with(trailing)).then_some(word)
            })
            .unwrap();
        assert_eq!(field.chars().count(), 2_000);
        assert!(field.contains("..."), "{field}");
    }
    let verbose = render_with_verbosity(&[("server", Some(&scan))], true);
    assert!(verbose.contains(&spec) && verbose.contains(&source));
}

#[test]
fn a_digest_pinned_download_keeps_the_full_spec() {
    let mut scan = part(
        CodeFindings {
            programs: vec![found("docker", ".mcp.json", 1)],
            ..CodeFindings::default()
        },
        ".mcp.json",
    );
    scan.downloaded_package = Some(Download {
        spec: "img@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".into(),
        source: "Docker Hub".into(),
        exact: true,
        every_start: false,
    });
    assert_eq!(
        render(&[("server", Some(&scan))]),
        concat!(
            "ks cannot verify this code.\n",
            "  starts: `docker` .mcp.json:1\n",
            "  It downloads `img@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef` from\n",
            "    Docker Hub when it starts, and ks cannot see its code.\n",
        ),
    );
}

#[test]
fn reason_counts_replace_places() {
    let scan = part(
        CodeFindings {
            unfollowed: vec![
                gap(Reason::CommandBuiltAtRunTime, 1),
                gap(Reason::CommandBuiltAtRunTime, 2),
                gap(Reason::CommandBuiltAtRunTime, 3),
                gap(Reason::UnknownProgram, 4),
                gap(Reason::UnknownProgram, 5),
            ],
            ..CodeFindings::default()
        },
        "hooks.json",
    );
    assert_eq!(
        render(&[("hook", Some(&scan))]),
        "ks cannot verify this code.\n  ks could not follow 5 places: 3 commands built at run time, 2 programs it has no reading for\n"
    );
}

macro_rules! reason_cases {
    ($($test:ident: $reason:ident => $one:literal, $many:literal;)+) => {
        $(
            #[test]
            fn $test() {
                assert_eq!(reason_label(Reason::$reason), ($one, $many));
            }
        )+
    };
}

reason_cases! {
    command_built_at_run_time: CommandBuiltAtRunTime => "command built at run time", "commands built at run time";
    program_from_variable: ProgramFromVariable => "program named by a variable", "programs named by variables";
    runs_code_built_at_run_time: RunsCodeBuiltAtRunTime => "run of code built at run time", "runs of code built at run time";
    loads_code_at_run_time: LoadsCodeAtRunTime => "load of code chosen at run time", "loads of code chosen at run time";
    downloads_and_runs: DownloadsAndRuns => "download and run", "downloads and runs";
    runs_through_a_wrapper: RunsThroughAWrapper => "command run through a wrapper", "commands run through wrappers";
    unknown_program: UnknownProgram => "program it has no reading for", "programs it has no reading for";
    unknown_package: UnknownPackage => "package it has no reading for", "packages it has no reading for";
    computed_access: ComputedAccess => "access computed at run time", "accesses computed at run time";
    reads_whole_environment: ReadsWholeEnvironment => "read of the whole environment", "reads of the whole environment";
    env_name_at_run_time: EnvNameAtRunTime => "variable name chosen at run time", "variable names chosen at run time";
    environment_passed_in: EnvironmentPassedIn => "environment passed in", "environments passed in";
    writes_at_run_time: WritesAtRunTime => "write path chosen at run time", "write paths chosen at run time";
    working_directory_outside_package: WorkingDirectoryOutsidePackage => "working directory outside the package", "working directories outside the package";
    remote_host_unresolved: RemoteHostUnresolved => "remote host it could not resolve", "remote hosts it could not resolve";
    file_not_read: FileNotRead => "file it did not read", "files it did not read";
    limit_reached: LimitReached => "reading limit reached", "reading limits reached";
}

#[test]
fn group_equality_ignores_only_part_definition_paths() {
    let first = part(
        CodeFindings {
            programs: vec![found("git", "a.json", 1)],
            ..CodeFindings::default()
        },
        "a.json",
    );
    let second = part(
        CodeFindings {
            programs: vec![found("git", "b.json", 1)],
            ..CodeFindings::default()
        },
        "b.json",
    );
    let other = part(
        CodeFindings {
            programs: vec![found("git", "other.sh", 1)],
            ..CodeFindings::default()
        },
        "c.json",
    );
    assert_eq!(
        render(&[("first.sh", Some(&first)), ("second.sh", Some(&second))]),
        "ks cannot verify this code.\n  starts: `git` a.json:1\n"
    );
    assert_eq!(
        render(&[
            ("first.sh", Some(&first)),
            ("second.sh", Some(&second)),
            ("other.sh", Some(&other)),
        ]),
        concat!(
            "ks cannot verify this code.\n",
            "`first.sh`, `second.sh`\n",
            "  starts: `git` a.json:1\n",
            "`other.sh`\n",
            "  starts: `git` other.sh:1\n",
        )
    );

    let mut changed = second;
    changed.findings.programs.push(found("curl", "b.json", 2));
    assert!(!first.same_group(&changed));
}

#[test]
fn parts_that_differ_only_in_evidence_the_prompt_does_not_show_share_one_block() {
    let make = |launch_line: usize, mention_line: usize| {
        let mut findings = CodeFindings {
            programs: vec![found("curl", "hooks/hooks.sh", 2)],
            unfollowed: vec![gap(Reason::ComputedAccess, 3)],
            ..CodeFindings::default()
        };
        findings
            .files
            .launch
            .push(found("hooks.sh", "hooks.json", launch_line));
        findings
            .mentions
            .push(found("example.org", "hooks.json", mention_line));
        part(findings, "hooks.json")
    };
    let first = make(4, 5);
    let second = make(14, 15);
    assert_eq!(
        render(&[
            ("hooks/hooks.sh", Some(&first)),
            ("skill review", Some(&second))
        ]),
        concat!(
            "ks cannot verify this code.\n",
            "  starts: `curl` hooks/hooks.sh:2\n",
            "  ks could not follow 1 place: 1 access computed at run time\n",
        )
    );
}

#[test]
fn hooks_that_differ_only_in_where_their_own_launcher_sits_share_one_block() {
    let make = |line: usize| {
        let mut part = part(
            CodeFindings {
                programs: vec![
                    found("curl", "hooks/hooks.sh", 2),
                    found("sh", "hooks/hooks.json", line),
                ],
                ..CodeFindings::default()
            },
            "hooks/hooks.json",
        );
        part.definition_paths = vec!["hooks/hooks.json".into()];
        part
    };
    let first = make(4);
    let second = make(6);
    assert_eq!(
        render(&[("a", Some(&first)), ("b", Some(&second))]),
        concat!(
            "ks cannot verify this code.\n",
            "  starts: `sh` hooks/hooks.json:4, `curl` hooks/hooks.sh:2\n",
        )
    );
}

#[test]
fn grouped_parts_show_only_the_first_definition_location() {
    let make = |line| {
        part(
            CodeFindings {
                programs: vec![found("node", ".mcp.json", line)],
                unfollowed: vec![Unfollowed {
                    reason: Reason::ComputedAccess,
                    file: ".mcp.json".into(),
                    line,
                }],
                ..CodeFindings::default()
            },
            ".mcp.json",
        )
    };
    let (first, second) = (make(3), make(9));
    let parts = [("first", Some(&first)), ("second", Some(&second))];
    let default = concat!(
        "ks cannot verify this code.\n",
        "  starts: `node` .mcp.json:3\n",
        "  ks could not follow 1 place: 1 access computed at run time\n",
    );
    assert_eq!(render(&parts), default);
    assert_eq!(
        render_with_verbosity(&parts, true),
        format!("{default}    access computed at run time .mcp.json:3\n"),
    );
}

#[test]
fn a_later_part_keeps_items_found_outside_its_own_definition() {
    let make = |line, other| {
        part(
            CodeFindings {
                programs: vec![
                    found("sh", "hooks.json", line),
                    found("curl", "run.sh", other),
                ],
                ..CodeFindings::default()
            },
            "hooks.json",
        )
    };
    let (first, second) = (make(2, 7), make(5, 7));
    assert_eq!(
        render(&[("a", Some(&first)), ("b", Some(&second))]),
        "ks cannot verify this code.\n  starts: `sh` hooks.json:2, `curl` run.sh:7\n"
    );
}

#[test]
fn items_in_a_topic_are_ordered_by_file_then_line() {
    let findings = CodeFindings {
        programs: vec![
            found("zip", "b.sh", 9),
            found("curl", "b.sh", 2),
            found("git", "a.sh", 30),
            found("ssh", "a.sh", 4),
        ],
        unfollowed: vec![
            Unfollowed {
                reason: Reason::ComputedAccess,
                file: "b.sh".into(),
                line: 12,
            },
            Unfollowed {
                reason: Reason::ComputedAccess,
                file: "a.sh".into(),
                line: 40,
            },
        ],
        ..CodeFindings::default()
    };
    let part = part(findings, "hooks.json");
    assert_eq!(
        render_with_verbosity(&[("a", Some(&part))], true),
        concat!(
            "ks cannot verify this code.\n",
            "  starts: `ssh` a.sh:4, `git` a.sh:30, `curl` b.sh:2, `zip` b.sh:9\n",
            "  ks could not follow 2 places: 2 accesses computed at run time\n",
            "    access computed at run time a.sh:40\n",
            "    access computed at run time b.sh:12\n",
        )
    );
}

fn check_text(parts: &[(PartKind, &str, &PartFindings)], verbose: bool, width: usize) -> String {
    let theme = Theme::plain(width);
    let note = check_note(&theme, "demo", parts.iter().copied(), verbose);
    let mut bytes = Vec::new();
    note.render(&mut bytes, &theme).unwrap();
    String::from_utf8(bytes).unwrap()
}

#[test]
fn check_note_prints_the_unverified_line_once_and_nests_each_group() {
    let make = |line| {
        part(
            CodeFindings {
                programs: vec![
                    found("sh", "hooks.json", line),
                    found("curl", "hooks.sh", 2),
                ],
                ..CodeFindings::default()
            },
            "hooks.json",
        )
    };
    let (first, second) = (make(2), make(3));
    let empty = part(CodeFindings::default(), "register.js");
    let text = check_text(
        &[
            (PartKind::Hook, "hooks.json:a:0:0", &first),
            (PartKind::Hook, "hooks.json:b:0:0", &second),
            (PartKind::Module, "register.js", &empty),
        ],
        false,
        100,
    );
    assert_eq!(
        text,
        concat!(
            "note: what ks finds in the code of demo (2 hooks, 1 module)\n",
            "  cause: ks cannot verify this code.\n",
            "  cause: `hooks.json:a:0:0`, `hooks.json:b:0:0`\n",
            "           starts: `sh` hooks.json:2, `curl` hooks.sh:2\n",
            "  cause: `register.js`\n",
            "           ks found none of these in the code it read.\n",
        )
    );
}

#[test]
fn check_note_with_one_group_nests_it_under_the_unverified_line() {
    let findings = part(
        CodeFindings {
            programs: vec![found("curl", "hooks.sh", 2)],
            unfollowed: vec![Unfollowed {
                reason: Reason::ComputedAccess,
                file: "hooks.sh".into(),
                line: 4,
            }],
            ..CodeFindings::default()
        },
        "hooks.json",
    );
    let parts = [(PartKind::Hook, "hooks.json:a:0:0", &findings)];
    assert_eq!(
        check_text(&parts, true, 100),
        concat!(
            "note: what ks finds in the code of demo (1 hook)\n",
            "  cause: ks cannot verify this code.\n",
            "           starts: `curl` hooks.sh:2\n",
            "           ks could not follow 1 place: 1 access computed at run time\n",
            "             access computed at run time hooks.sh:4\n",
        )
    );
}

#[test]
fn check_note_wraps_nested_lines_under_their_cause() {
    let findings = part(
        CodeFindings {
            programs: vec![
                found("curl", "hooks.sh", 2),
                found("git", "hooks.sh", 3),
                found("python3", "hooks.sh", 4),
            ],
            ..CodeFindings::default()
        },
        "hooks.json",
    );
    let parts = [(PartKind::Hook, "hooks.json:a:0:0", &findings)];
    let text = check_text(&parts, false, 40);
    assert_eq!(
        text,
        concat!(
            "note: what ks finds in the code of demo (1 hook)\n",
            "  cause: ks cannot verify this code.\n",
            "           starts: `curl` hooks.sh:2,\n",
            "             `git` hooks.sh:3, `python3`\n",
            "             hooks.sh:4\n",
        )
    );
}
