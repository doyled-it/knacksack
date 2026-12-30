//! Keeps docs/commands.md and docs/planned.md honest about the command tree.
//!
//! Every visible command needs a `## ks <path>` section in `docs/commands.md` that
//! lists each of its long flags as a Markdown definition term, or a section in `docs/planned.md`. A command
//! listed in `planned.md` must still be a stub, so finishing one forces its page to
//! move. The check compares names, not descriptions: it cannot tell whether the
//! prose beside a flag is right.
//!
//! The documentation folder is not part of the published crate, so the test returns
//! early when it is absent outside a workspace checkout.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use assert_cmd::cargo::cargo_bin_cmd;

/// Options every command accepts. `commands.md` lists them once, under global options.
const GLOBAL_FLAGS: &[&str] = &[
    "--global",
    "--quiet",
    "--verbose",
    "--json",
    "--locked",
    "--no-sandbox",
    "--color",
    "--help",
    "--version",
];

fn docs_dir() -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let docs = root.join("docs");
    let in_workspace = fs::read_to_string(root.join("Cargo.toml"))
        .is_ok_and(|manifest| manifest.contains("[workspace]"));
    if in_workspace {
        // In a checkout the documentation is part of the product: a missing page is a failure.
        assert!(
            docs.join("commands.md").is_file(),
            "docs/commands.md is missing from the workspace checkout"
        );
        Some(docs)
    } else {
        eprintln!(
            "docs/commands.md is not available here (a packaged crate); skipping the docs check"
        );
        None
    }
}

/// The text of each `## ks <path>` section, keyed by the command path.
fn sections(markdown: &str) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = Vec::new();
    let mut in_fence = false;
    for line in markdown.lines() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
        }
        if !in_fence && line.starts_with("## ") {
            let heading = line[3..].trim().trim_matches('`');
            if let Some(path) = heading.strip_prefix("ks ") {
                found.push((path.trim().to_owned(), String::new()));
                continue;
            }
            found.push((String::new(), String::new()));
            continue;
        }
        if let Some((_, body)) = found.last_mut() {
            body.push_str(line);
            body.push('\n');
        }
    }
    found.retain(|(path, _)| !path.is_empty());
    found
}

/// Long flags in the options part of `ks <path> --help`.
fn long_flags(path: &str) -> BTreeSet<String> {
    let mut command = cargo_bin_cmd!("ks");
    command.env_clear();
    #[cfg(windows)]
    if let Some(system_root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", system_root);
    }
    let output = command
        .args(path.split(' '))
        .arg("--help")
        .output()
        .expect("run ks --help");
    assert!(output.status.success(), "ks {path} --help failed");
    let help = String::from_utf8(output.stdout).expect("utf-8 help");
    let mut flags = BTreeSet::new();
    let mut in_options = false;
    for line in help.lines() {
        if line == "Options:" {
            in_options = true;
            continue;
        }
        if !in_options {
            continue;
        }
        if !line.is_empty() && !line.starts_with(' ') {
            in_options = false;
            continue;
        }
        let trimmed = line.trim_start();
        if !trimmed.starts_with('-') {
            continue;
        }
        if let Some(start) = trimmed.find("--") {
            let flag: String = trimmed[start..]
                .chars()
                .take_while(|c| *c == '-' || c.is_ascii_lowercase() || c.is_ascii_digit())
                .collect();
            flags.insert(flag);
        }
    }
    flags
}

fn probe_args(path: &str) -> Vec<String> {
    let mut args: Vec<String> = path.split(' ').map(str::to_owned).collect();
    if path == "completions" {
        args.push("bash".to_owned());
    }
    args
}

/// Long flags listed as code spans on definition-list term lines.
fn documented_flags(body: &str) -> BTreeSet<String> {
    let mut flags = BTreeSet::new();
    let mut lines = body.lines().peekable();
    let mut in_fence = false;
    while let Some(line) = lines.next() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
        }
        if in_fence
            || !line.starts_with('`')
            || !lines.peek().is_some_and(|next| next.starts_with(": "))
        {
            continue;
        }
        flags.extend(
            line.split('`')
                .skip(1)
                .step_by(2)
                .filter_map(|span| span.split_whitespace().next())
                .filter(|word| word.starts_with("--"))
                .map(str::to_owned),
        );
    }
    flags
}

#[test]
fn option_coverage_requires_an_exact_definition_list_term() {
    let flags = BTreeSet::from(["--git".to_owned(), "--agent".to_owned()]);
    let body = "\
`--git <url>`, `--unknown`
: Read from a repository.

`--agent-mode <mode>`
: Choose a mode.

See `--agent` in the guide.

```text
`--agent`
: This is an example.
```
";
    let documented = documented_flags(body);
    assert_eq!(
        flags
            .difference(&documented)
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["--agent"]
    );
    assert_eq!(
        documented
            .difference(&flags)
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["--agent-mode", "--unknown"]
    );
}

#[test]
fn every_visible_command_is_documented_or_planned_and_flags_are_listed() {
    let Some(docs) = docs_dir() else {
        return;
    };
    let commands = fs::read_to_string(docs.join("commands.md")).expect("docs/commands.md exists");
    let planned = fs::read_to_string(docs.join("planned.md")).expect("docs/planned.md exists");
    let documented = sections(&commands);
    let planned_sections = sections(&planned);

    let documented_paths: BTreeSet<_> = documented.iter().map(|(p, _)| p.clone()).collect();
    let planned_paths: BTreeSet<_> = planned_sections.iter().map(|(p, _)| p.clone()).collect();
    assert_eq!(
        documented.len(),
        documented_paths.len(),
        "docs/commands.md has two sections for one command"
    );
    assert_eq!(
        planned_sections.len(),
        planned_paths.len(),
        "docs/planned.md has two sections for one command"
    );
    assert!(
        documented_paths.is_disjoint(&planned_paths),
        "a command is in both commands.md and planned.md: {:?}",
        documented_paths
            .intersection(&planned_paths)
            .collect::<Vec<_>>()
    );

    let actual: BTreeSet<_> = knacksack::command_paths().into_iter().collect();
    let covered: BTreeSet<_> = documented_paths.union(&planned_paths).cloned().collect();
    assert_eq!(
        actual, covered,
        "every visible command needs a `## ks <path>` section in docs/commands.md or docs/planned.md"
    );

    for (path, body) in &documented {
        let flags = long_flags(path);
        let listed = documented_flags(body);
        for flag in flags.difference(&listed) {
            assert!(
                GLOBAL_FLAGS.contains(&flag.as_str()),
                "docs/commands.md: the section for `ks {path}` does not list {flag} as a definition term"
            );
        }
        for flag in listed.difference(&flags) {
            assert!(
                GLOBAL_FLAGS.contains(&flag.as_str()),
                "docs/commands.md: the section for `ks {path}` lists {flag}, which `ks {path} --help` does not show"
            );
        }
    }

    let (intro, _) = commands
        .split_once("\n## ks ")
        .expect("first command section");
    let globals = documented_flags(intro);
    for flag in GLOBAL_FLAGS {
        assert!(
            globals.contains(*flag),
            "docs/commands.md does not list the global option {flag} as a definition term"
        );
    }
}

#[test]
fn planned_commands_are_still_stubs() {
    let Some(docs) = docs_dir() else {
        return;
    };
    let planned = fs::read_to_string(docs.join("planned.md")).expect("docs/planned.md exists");
    // planned.md may list no commands: every command in the tree is built.
    for (path, _) in sections(&planned) {
        // Run in an empty folder: the day a command is implemented it must not write here.
        let scratch = tempfile::tempdir().expect("scratch folder");
        let mut command = cargo_bin_cmd!("ks");
        command.env_clear().current_dir(scratch.path());
        #[cfg(windows)]
        if let Some(system_root) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", system_root);
        }
        let status = command
            .args(probe_args(&path))
            .output()
            .expect("run ks")
            .status;
        assert_eq!(
            status.code(),
            Some(3),
            "`ks {path}` is listed in docs/planned.md but no longer exits 3 (not implemented); \
             move its section to docs/commands.md"
        );
    }
}
