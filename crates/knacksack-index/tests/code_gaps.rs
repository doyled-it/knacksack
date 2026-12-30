mod common;

use common::{file, hook_command, symlink};
use knacksack_index::code::{
    MAX_INPUT_BYTES, Reason,
    gaps::{UnreadReason, allowed_tools, markdown_shell, read_only_scripts, unread_bin_files},
};
use knacksack_index::{
    checksum::Entry,
    executable::{EntryFiles, ExecutableParts, executable_parts},
};

fn index(entries: &[Entry]) -> ExecutableParts {
    executable_parts(entries, &EntryFiles::new(entries)).unwrap()
}

#[test]
fn reads_workflows_and_bin_scripts_in_path_order() {
    let mut entries = vec![
        file("workflows/nested/ignored.js", ""),
        file("WorkFlowS/task.JS", "import './helper.mjs';"),
        file("WorkFlowS/helper.mjs", "fetch('https://example.test');"),
        file(
            "BIN/nested/types.ts",
            "const v: string = process.env.API_KEY;",
        ),
        file(
            "bIn/python-tool",
            "#!/usr/bin/env python3\nimport os\nos.getenv('HOME')\n",
        ),
        file("bin/shell.SH", "custom-unknown-program\n"),
    ];
    let scripts = read_only_scripts(&entries, &index(&entries));
    entries.reverse();
    assert_eq!(scripts, read_only_scripts(&entries, &index(&entries)));
    assert_eq!(
        scripts
            .iter()
            .map(|script| script.path.as_str())
            .collect::<Vec<_>>(),
        [
            "BIN/nested/types.ts",
            "WorkFlowS/task.JS",
            "bIn/python-tool",
            "bin/shell.SH"
        ]
    );
    assert_eq!(scripts[0].findings.env[0].name, "API_KEY");
    assert_eq!(scripts[1].findings.hosts[0].name, "example.test");
    assert_eq!(scripts[2].findings.env[0].name, "HOME");
    assert!(
        scripts[3]
            .findings
            .unfollowed
            .iter()
            .any(|item| item.reason == Reason::UnknownProgram)
            || scripts[3]
                .findings
                .programs
                .iter()
                .any(|item| item.name == "unknown-program")
    );
}

#[test]
fn omits_bin_scripts_already_followed_from_runnable_hooks() {
    let entries = hook_command(
        "sh \"${CLAUDE_PLUGIN_ROOT}/BIN/run.sh\"",
        vec![
            file("bin/run.sh", ". \"${CLAUDE_PLUGIN_ROOT}/bin/helper.sh\"\n"),
            file("bin/helper.sh", "printf '%s' hi\n"),
            file("bin/unused.sh", ""),
        ],
    );
    let scripts = read_only_scripts(&entries, &index(&entries));
    assert_eq!(scripts.len(), 1);
    assert_eq!(scripts[0].path, "bin/unused.sh");
}

#[test]
fn reports_binary_and_unknown_bin_files_as_unread() {
    let entries = [
        file("BIN/bin.dat", [0xff, 0xfe, 0]),
        file("bin/binary.sh", [0, 1, 2]),
        file("bin/ruby", "#!/usr/bin/env ruby\nputs 'hi'"),
        file("bin/tool", "#!/bin/sh\nprintf hi\n"),
        file("bin-other/file", "binary"),
        file("docs/bin/file", "binary"),
    ];
    let results = unread_bin_files(&entries);
    assert_eq!(
        results
            .iter()
            .map(|file| file.path.as_str())
            .collect::<Vec<_>>(),
        ["BIN/bin.dat", "bin/binary.sh", "bin/ruby"]
    );
    assert!(
        results
            .iter()
            .all(|file| file.reason == UnreadReason::NotScript)
    );
}

#[test]
fn reports_symlinks_without_reading_targets_and_ignores_invalid_paths() {
    let extent = index(&[]);
    let entries = [
        symlink("bin/link.sh", "#!/bin/sh\ncurl https://example.test"),
        symlink("workflows/link.js", "outside.js"),
        file("bin/../outside.sh", "curl https://example.test"),
        file("bin\\outside.sh", "curl https://example.test"),
        file("workflows//extra.js", "fetch('https://example.test')"),
        symlink("bin/linked", "elsewhere"),
        file("bin/linked/run.sh", "curl https://example.test"),
    ];
    let scripts = read_only_scripts(&entries, &extent);
    assert_eq!(scripts.len(), 2);
    for script in scripts {
        assert!(script.findings.files.read.is_empty());
        assert_eq!(script.findings.unfollowed[0].reason, Reason::FileNotRead);
        assert_eq!(
            script.findings.files.skipped,
            [(script.path, "file is a symlink".into())]
        );
    }
}

#[test]
fn uses_a_file_limit_and_one_package_budget() {
    let entries = hook_command(
        "sh \"${CLAUDE_PLUGIN_ROOT}/hooks/start.sh\"",
        vec![
            file("hooks/start.sh", "printf '%s' ready\n"),
            file("bin/00-huge.sh", vec![b' '; MAX_INPUT_BYTES + 1]),
            file("bin/a.sh", vec![b' '; MAX_INPUT_BYTES]),
            file("bin/b.sh", vec![b' '; MAX_INPUT_BYTES]),
            file("bin/c.sh", vec![b' '; MAX_INPUT_BYTES]),
            file("bin/d.sh", vec![b' '; MAX_INPUT_BYTES]),
            file("workflows/after.js", "fetch('https://example.test')"),
        ],
    );
    let scripts = read_only_scripts(&entries, &index(&entries));
    assert_eq!(scripts.len(), 6);
    let huge = &scripts[0].findings;
    assert!(huge.files.read.is_empty());
    assert!(
        huge.unfollowed
            .iter()
            .any(|item| item.reason == Reason::LimitReached)
    );
    assert_eq!(scripts[3].findings.files.read, ["bin/c.sh"]);
    assert!(scripts[4].findings.files.package_limit_reached);
    let after = &scripts[5].findings;
    assert!(after.files.read.is_empty());
    assert!(after.files.package_limit_reached);
}

#[test]
fn counts_only_shell_lines_in_skill_and_command_bodies() {
    let entries = [
        file(
            "SKILL.md",
            "\u{feff}---\r\nnotes: |\r\n  !`metadata`\r\n---\r\n  !``echo `text` `` tail\r\n- Context: !`other` !`also on this line`\r\nKEY=!`literal`\r\n```!\r\nfirst\r\n\r\n```\r\n```text\r\n!`literal`\r\n```\r\n",
        ),
        file(
            "commands/check.md",
            "```sh\nexample\n```\n~~~!\nexample\n~~~\n````!\nfirst\nsecond\nthird\n````\n",
        ),
        file("skills/nested/SKILL.md", "!`inline`\n"),
        file("skills/nested/reference.md", "!`not loaded as a skill`\n"),
        file("agents/ignored.md", "!`inline`\n"),
        file("README.md", "!`inline`\n"),
    ];
    let results = markdown_shell(&entries);
    assert_eq!(
        results
            .iter()
            .map(|item| (item.path.as_str(), item.inline_lines, item.fenced_lines))
            .collect::<Vec<_>>(),
        [
            ("SKILL.md", 2, 2),
            ("commands/check.md", 0, 3),
            ("skills/nested/SKILL.md", 1, 0)
        ]
    );
}

#[test]
fn markdown_shell_matches_claude_across_the_body() {
    for (body, inline, fenced) in [
        ("```text\n!`a`\n```\n", 1, 0),
        ("````md\n```!\necho hi\n```\n````\n", 0, 1),
        ("    ```!\necho hi\n```\n", 0, 1),
        ("> ```!\necho hi\n```\n", 0, 1),
        ("Run ```!\necho hi\n```\n", 0, 1),
        ("```! echo hi\n```\n", 0, 1),
        ("```!echo```", 0, 1),
        ("!`echo\nhi`", 2, 0),
        ("```! echo``` and ```! echo```\n!`a` !`b`", 1, 1),
        ("```!\n!`inside`\n```\n", 0, 1),
        ("```!\nunclosed\n", 0, 0),
        ("!``double`` KEY=!`literal`", 0, 0),
    ] {
        let entry = file("SKILL.md", body);
        let results = markdown_shell(&[entry]);
        let counts = results
            .first()
            .map_or((0, 0), |file| (file.inline_lines, file.fenced_lines));
        assert_eq!(counts, (inline, fenced), "{body:?}");
    }
}

#[test]
fn markdown_shell_respects_claude_component_locations() {
    let entries = [
        file(
            ".claude-plugin/plugin.json",
            r#"{"name":"sample","commands":"./custom"}"#,
        ),
        file("SKILL.md", "!`root skill`\n"),
        file("commands/default.md", "!`ignored default`\n"),
        file("custom/extra.md", "!`loaded command`\n"),
    ];
    let paths: Vec<_> = markdown_shell(&entries)
        .into_iter()
        .map(|file| file.path)
        .collect();
    assert_eq!(paths, ["SKILL.md", "custom/extra.md"]);
}

#[test]
fn reads_allowed_tools_as_written_in_skill_and_command_frontmatter() {
    let entries = [
        file(
            ".claude-plugin/plugin.json",
            r#"{"name":"sample","commands":"./custom"}"#,
        ),
        file(
            "Commands/check.md",
            "\u{feff}---\r\nallowed-tools: [Read, 'Bash(git diff *)', Read]\r\n---\r\n",
        ),
        file(
            "custom/extra.md",
            "---\nallowed-tools:\n  - 'Grep(**/*)'\n  - WebFetch\n---\n!`inline`\n",
        ),
        file(
            "skills/one/SKILL.md",
            "---\nallowed-tools: Read, Bash(echo a,b), Grep\n---\n",
        ),
        file("docs/ignored.md", "---\nallowed-tools: Read\n---\n"),
    ];
    let results = allowed_tools(&entries);
    assert_eq!(results.len(), 3);
    assert_eq!(results[0].path, "Commands/check.md");
    assert_eq!(results[0].patterns, ["Read", "Bash(git diff *)", "Read"]);
    assert_eq!(results[1].path, "custom/extra.md");
    assert_eq!(results[1].patterns, ["Grep(**/*)", "WebFetch"]);
    assert_eq!(results[2].patterns, ["Read", "Bash(echo a,b)", "Grep"]);
    assert_eq!(markdown_shell(&entries)[0].path, "custom/extra.md");
}

#[test]
fn rejects_duplicate_and_over_limit_frontmatter_without_losing_the_body() {
    let many = "  - Read\n".repeat(140_000);
    let entries = [
        file(
            "commands/duplicate.md",
            "---\nallowed-tools: Read\nallowed-tools: Write\n---\n!`inline`\n",
        ),
        file(
            "commands/huge.md",
            format!("---\nallowed-tools:\n{many}---\n!`inline`\n"),
        ),
        file("commands/open.md", "---\nallowed-tools: Read\n!`inline`\n"),
        symlink(
            "commands/linked.md",
            "---\nallowed-tools: Read\n---\n!`inline`",
        ),
    ];
    assert!(allowed_tools(&entries).is_empty());
    let shell = markdown_shell(&entries);
    assert_eq!(shell.len(), 2);
    assert!(shell.iter().all(|item| item.inline_lines == 1));
}
