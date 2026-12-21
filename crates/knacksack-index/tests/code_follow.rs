mod common;

use knacksack_index::{
    checksum::{Entry, EntryKind},
    code::{CodeFindings, Finding, Reason, Unfollowed, read_part},
    executable::{EntryFiles, PartSource, executable_parts},
};

fn file(path: &str, text: &str) -> Entry {
    Entry {
        path: path.into(),
        kind: EntryKind::File,
        bytes: text.as_bytes().to_vec(),
    }
}

fn hook(command: &str) -> Entry {
    let definition = serde_json::json!({
        "hooks": {"Stop": [{"hooks": [{"type": "command", "command": command}]}]}
    });
    file("hooks/hooks.json", &definition.to_string())
}

fn read(entries: &[Entry]) -> CodeFindings {
    let parts = executable_parts(entries, &EntryFiles::new(entries)).unwrap();
    assert_eq!(parts.parts.len(), 1);
    read_part(entries, &parts, &parts.parts[0])
}

fn skipped(got: &CodeFindings, path: &str, why: &str, caller: &str, line: usize) {
    assert_eq!(got.files.skipped, [(path.into(), why.into())]);
    assert_eq!(
        got.unfollowed,
        [Unfollowed {
            reason: Reason::FileNotRead,
            file: caller.into(),
            line,
        }]
    );
    common::assert_reported(got, common::Category::Network);
}

#[test]
fn follows_shell_python_and_shell_without_reading_unrelated_shared_code() {
    let mut entries = [
        hook("bash -c 'sh ${CLAUDE_PLUGIN_ROOT}/scripts/start.sh'"),
        file(
            "scripts/start.sh",
            "curl https://start.test\npython3 ./worker.py",
        ),
        file(
            "scripts/worker.py",
            "import os, subprocess\nos.getenv('TOKEN')\nsubprocess.run(['sh', './last'])",
        ),
        file("scripts/last", "touch log"),
        file("unrelated.sh", "curl https://unrelated.test"),
    ];
    let got = read(&entries);
    assert_eq!(
        got.files.read,
        ["scripts/last", "scripts/start.sh", "scripts/worker.py"]
    );
    assert!(got.files.skipped.is_empty());
    assert_eq!(got.hosts, [finding("start.test", "scripts/start.sh", 1)]);
    assert_eq!(got.writes, [finding("log", "scripts/last", 1)]);
    assert_eq!(got.env, [finding("TOKEN", "scripts/worker.py", 2)]);
    entries.reverse();
    assert_eq!(read(&entries), got);
}

fn finding(name: &str, file: &str, line: usize) -> Finding {
    Finding {
        name: name.into(),
        file: file.into(),
        line,
    }
}

#[test]
fn cuts_a_cycle_and_distinguishes_the_package_root_from_the_callers_directory() {
    let got = read(&[
        hook("${CLAUDE_PLUGIN_ROOT}/scripts/a.sh"),
        file("scripts/a.sh", "source './b.sh'"),
        file(
            "scripts/b.sh",
            "source './a.sh'\nsource \"${PLUGIN_ROOT}/root.sh\"\nsource '../other.sh'",
        ),
        file("root.sh", "touch root"),
        file("other.sh", "touch other"),
        file("scripts/root.sh", "touch wrong"),
    ]);
    assert_eq!(
        got.files.read,
        ["other.sh", "root.sh", "scripts/a.sh", "scripts/b.sh"]
    );
    assert!(got.unfollowed.is_empty());
    assert_eq!(
        got.writes,
        [
            finding("other", "other.sh", 1),
            finding("root", "root.sh", 1)
        ]
    );
}

#[test]
fn an_edge_can_name_a_package_file_outside_the_digest_reach() {
    let got = read(&[
        hook("${CLAUDE_PLUGIN_ROOT}/run.sh"),
        file("run.sh", "true\nsource './README.md'"),
        file("README.md", "curl https://unread.test"),
    ]);
    skipped(
        &got,
        "README.md",
        "file is outside the part's reach",
        "run.sh",
        2,
    );
    assert!(got.hosts.is_empty());
}

#[test]
fn records_a_missing_callee_at_the_source_line() {
    let got = read(&[
        hook("${CLAUDE_PLUGIN_ROOT}/run.sh"),
        file("run.sh", "\n\nsource './gone.sh'"),
    ]);
    skipped(
        &got,
        "gone.sh",
        "runs a file that is not in the package",
        "run.sh",
        3,
    );
}

#[test]
fn a_parent_reference_cannot_leave_the_package() {
    let got = read(&[
        hook("${CLAUDE_PLUGIN_ROOT}/run.sh"),
        file("run.sh", "source '../other.sh'"),
    ]);
    skipped(
        &got,
        "../other.sh",
        "runs a file that is not in the package",
        "run.sh",
        1,
    );
}

#[test]
fn refuses_to_follow_a_symlink() {
    let got = read(&[
        hook("${CLAUDE_PLUGIN_ROOT}/run.sh"),
        file("run.sh", "source './link.sh'"),
        Entry {
            kind: EntryKind::Symlink,
            ..file("link.sh", "target.sh")
        },
        file("target.sh", "curl https://unread.test"),
    ]);
    skipped(&got, "link.sh", "file is a symlink", "run.sh", 1);
    assert_eq!(got.files.read, ["run.sh"]);
}

#[test]
fn refuses_an_ambiguous_folded_name_even_with_an_exact_match() {
    let mut entries = vec![
        hook("${CLAUDE_PLUGIN_ROOT}/run.sh"),
        file("run.sh", "source './Lib.sh'"),
        file("Lib.sh", "curl https://unread.test"),
    ];
    let parts = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
    entries.push(file("lib.SH", "curl https://also-unread.test"));
    let got = read_part(&entries, &parts, &parts.parts[0]);
    skipped(&got, "Lib.sh", "file name is ambiguous", "run.sh", 1);
    assert!(got.hosts.is_empty());
}

#[test]
fn reports_batch_files_and_unsupported_interpreters() {
    for (launch, path) in [
        ("${CLAUDE_PLUGIN_ROOT}/other.cmd", "other.cmd"),
        ("${CLAUDE_PLUGIN_ROOT}/other.bat", "other.bat"),
        ("ruby ${CLAUDE_PLUGIN_ROOT}/other.rb", "other.rb"),
        ("pwsh -File ${CLAUDE_PLUGIN_ROOT}/other.ps1", "other.ps1"),
        (
            "powershell -File ${CLAUDE_PLUGIN_ROOT}/other.ps1",
            "other.ps1",
        ),
        ("perl ${CLAUDE_PLUGIN_ROOT}/other.pl", "other.pl"),
        ("lua ${CLAUDE_PLUGIN_ROOT}/other.lua", "other.lua"),
        ("php ${CLAUDE_PLUGIN_ROOT}/other.php", "other.php"),
        ("Rscript ${CLAUDE_PLUGIN_ROOT}/other.R", "other.R"),
        ("tclsh ${CLAUDE_PLUGIN_ROOT}/other.tcl", "other.tcl"),
        ("ruby ${CLAUDE_PLUGIN_ROOT}/other.sh", "other.sh"),
    ] {
        let got = read(&[hook(launch), file(path, "curl https://unread.test")]);
        skipped(&got, path, "language not read", "hooks/hooks.json", 1);
        assert!(got.files.read.is_empty());
        assert!(got.hosts.is_empty());
    }
}

#[test]
fn a_native_binary_named_at_launch_is_unread() {
    let got = read(&[
        hook("${CLAUDE_PLUGIN_ROOT}/native"),
        file("native", "MZ\0\0"),
    ]);
    skipped(&got, "native", "not a script", "hooks/hooks.json", 1);
}

#[test]
fn follows_an_mcp_launch_and_resolves_js_extensions_before_indexes() {
    let got = read(&[
        file(
            ".mcp.json",
            r#"{"server":{"command":"node","args":["server.js"]}}"#,
        ),
        file(
            "server.js",
            "require('./lib/net.js')\nimport './lib/first'\nimport('./folder')",
        ),
        file("lib/net.js", "fetch('https://net.test')"),
        file("lib/first.js", "fetch('https://first.test')"),
        file("lib/first.ts", "fetch('https://unread.test')"),
        file("lib/first/index.js", "fetch('https://unread.test')"),
        file("folder/index.mts", "fetch('https://index.test')"),
    ]);
    assert_eq!(
        got.files.read,
        [
            "folder/index.mts",
            "lib/first.js",
            "lib/net.js",
            "server.js"
        ]
    );
    assert_eq!(
        got.hosts,
        [
            finding("first.test", "lib/first.js", 1),
            finding("index.test", "folder/index.mts", 1),
            finding("net.test", "lib/net.js", 1),
        ]
    );
    assert!(got.unfollowed.is_empty());
}

#[test]
fn follows_python_local_imports_at_the_importer_and_at_the_package_root() {
    let got = read(&[
        hook("python3 ${CLAUDE_PLUGIN_ROOT}/scripts/main.py"),
        file(
            "scripts/main.py",
            "from . import sibling\nfrom .pkg import child\nimport root_helper\nimport os",
        ),
        file("scripts/sibling.py", "open('sibling', 'w')"),
        file("scripts/pkg/__init__.py", "open('init', 'w')"),
        file("scripts/pkg/child.py", "open('child', 'w')"),
        file("root_helper.py", "open('root', 'w')"),
    ]);
    assert_eq!(
        got.files.read,
        [
            "root_helper.py",
            "scripts/main.py",
            "scripts/pkg/__init__.py",
            "scripts/pkg/child.py",
            "scripts/sibling.py",
        ]
    );
    assert!(got.unfollowed.is_empty());
    assert_eq!(got.writes.len(), 4);
}

#[test]
fn a_javascript_import_uses_the_package_root_when_named_explicitly() {
    let got = read(&[
        hook("node ${CLAUDE_PLUGIN_ROOT}/src/main.js"),
        file("src/main.js", "import '${CLAUDE_PLUGIN_ROOT}/lib/helper'"),
        file("lib/helper.cts", "fetch('https://root.test')"),
        file("src/lib/helper.cts", "fetch('https://unread.test')"),
    ]);
    assert_eq!(got.files.read, ["lib/helper.cts", "src/main.js"]);
    assert_eq!(got.hosts, [finding("root.test", "lib/helper.cts", 1)]);
}

#[test]
fn follows_a_bare_skills_frontmatter_hook() {
    let entries = [
        file(
            "SKILL.md",
            "---\nhooks: {Stop: [{hooks: [{command: 'sh ${CLAUDE_PLUGIN_ROOT}/scripts/entry.sh'}]}]}\n---\n",
        ),
        file("scripts/entry.sh", "touch note"),
    ];
    let parts = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
    let part = &parts.parts[0];
    assert_eq!(part.source, PartSource::SkillFrontmatterHook);
    assert_eq!(part.id, "SKILL.md:stop:0:0");
    let got = read_part(&entries, &parts, part);
    assert_eq!(got.files.read, ["scripts/entry.sh"]);
    assert_eq!(got.writes, [finding("note", "scripts/entry.sh", 1)]);
}

#[test]
fn a_module_launch_starts_at_the_package_root() {
    let got = read(&[
        file("hooks/hooks.json", r#"{"modules":["./main.js"]}"#),
        file("hooks/main.js", "import './helper.js'"),
        file("hooks/helper.js", "fetch('https://module.test')"),
    ]);
    assert_eq!(got.files.read, ["hooks/helper.js", "hooks/main.js"]);
    assert_eq!(got.hosts, [finding("module.test", "hooks/helper.js", 1)]);
}

#[test]
fn a_module_launch_reads_the_file_the_hooks_directory_selects() {
    // Claude Code resolves a module entry from the folder of the hooks file, so
    // `./main.js` in hooks/hooks.json is hooks/main.js and never the root main.js.
    let got = read(&[
        file("hooks/hooks.json", r#"{"modules":["./main.js"]}"#),
        file("hooks/main.js", "fetch('https://loaded.test')"),
        file("main.js", "fetch('https://not-loaded.test')"),
    ]);
    assert_eq!(got.files.read, ["hooks/main.js"]);
    assert_eq!(got.hosts, [finding("loaded.test", "hooks/main.js", 1)]);
}

#[test]
fn shell_source_hides_only_later_environment_reads() {
    let got = read(&[
        hook("${CLAUDE_PLUGIN_ROOT}/entry.sh"),
        file(
            "entry.sh",
            "echo \"$OWN\"\nsource ./helper.sh\necho \"$OWN $EXTERNAL\"",
        ),
        file("helper.sh", "OWN=local"),
    ]);
    assert_eq!(
        got.env,
        [
            finding("EXTERNAL", "entry.sh", 3),
            finding("OWN", "entry.sh", 1)
        ]
    );
}

#[test]
fn shell_dot_follows_transitive_assignments() {
    let got = read(&[
        hook("${CLAUDE_PLUGIN_ROOT}/entry.sh"),
        file("entry.sh", ". ./helper.sh; echo \"$OWN $EXTERNAL\""),
        file("helper.sh", ". ./second.sh"),
        file("second.sh", "OWN=local"),
    ]);
    assert_eq!(got.env, [finding("EXTERNAL", "entry.sh", 1)]);
}

#[test]
fn shell_sourced_function_is_not_a_program() {
    let got = read(&[
        hook("${CLAUDE_PLUGIN_ROOT}/entry.sh"),
        file(
            "entry.sh",
            ". ./helper.sh; echo \"$(pick)\"\npick | git status\n(command git); /usr/bin/git status",
        ),
        file("helper.sh", "pick() { :; }; git() { :; }"),
    ]);
    assert_eq!(
        got.programs,
        [
            finding("/usr/bin/git", "entry.sh", 3),
            finding("entry.sh", "hooks/hooks.json", 1),
            finding("git", "entry.sh", 3)
        ]
    );
    assert!(
        !got.unfollowed
            .iter()
            .any(|site| site.reason == Reason::UnknownProgram)
    );
}

#[test]
fn shell_external_script_does_not_provide_bindings() {
    let got = read(&[
        hook("${CLAUDE_PLUGIN_ROOT}/entry.sh"),
        file("entry.sh", "sh ./helper.sh\necho \"$OWN\"\npick"),
        file("helper.sh", "OWN=local; pick() { :; }"),
    ]);
    assert_eq!(got.env, [finding("OWN", "entry.sh", 2)]);
    assert!(got.programs.contains(&finding("pick", "entry.sh", 3)));
}

#[test]
fn shell_source_honors_source_order_within_a_line() {
    let got = read(&[
        hook("${CLAUDE_PLUGIN_ROOT}/entry.sh"),
        file(
            "entry.sh",
            "echo \"$BEFORE\"; . ./helper.sh; echo \"$AFTER\"",
        ),
        file("helper.sh", "BEFORE=local; AFTER=local"),
    ]);
    assert_eq!(got.env, [finding("BEFORE", "entry.sh", 1)]);
}
