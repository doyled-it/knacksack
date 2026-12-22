//! Shared helpers for testing found items and unfollowed sites.

#![allow(dead_code)]

use knacksack_index::{
    checksum::{Entry, EntryKind},
    code::{CodeFindings, Finding, Reason, read_part},
    executable::{EntryFiles, executable_parts},
};
use serde_json::json;

pub fn file(path: &str, bytes: impl Into<Vec<u8>>) -> Entry {
    Entry {
        path: path.into(),
        kind: EntryKind::File,
        bytes: bytes.into(),
    }
}

pub fn exe(path: &str, bytes: impl Into<Vec<u8>>) -> Entry {
    Entry {
        path: path.into(),
        kind: EntryKind::Executable,
        bytes: bytes.into(),
    }
}

pub fn symlink(path: &str, target: &str) -> Entry {
    Entry {
        path: path.into(),
        kind: EntryKind::Symlink,
        bytes: target.as_bytes().to_vec(),
    }
}

fn hooks_json(command: &str) -> Entry {
    let value = json!({
        "hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": command}]}]}
    });
    file("hooks/hooks.json", value.to_string())
}

/// A hook whose command line is `command`, with extra package files.
pub fn hook_command(command: &str, extra: Vec<Entry>) -> Vec<Entry> {
    let mut entries = vec![hooks_json(command)];
    entries.extend(extra);
    entries
}

/// A hook that runs `hooks/run.sh`, whose body is `script`.
pub fn sh_hook(script: &str) -> Vec<Entry> {
    hook_command(
        "\"${CLAUDE_PLUGIN_ROOT}/hooks/run.sh\"",
        vec![exe("hooks/run.sh", format!("#!/bin/sh\n{script}\n"))],
    )
}

/// Like `sh_hook` with more files in the package.
pub fn sh_hook_with(script: &str, extra: Vec<Entry>) -> Vec<Entry> {
    let mut entries = sh_hook(script);
    entries.extend(extra);
    entries
}

pub fn py_hook(script: &str) -> Vec<Entry> {
    hook_command(
        "python3 \"${CLAUDE_PLUGIN_ROOT}/hooks/run.py\"",
        vec![file("hooks/run.py", script.to_owned())],
    )
}

pub fn js_hook(script: &str) -> Vec<Entry> {
    hook_command(
        "node \"${CLAUDE_PLUGIN_ROOT}/hooks/run.js\"",
        vec![file("hooks/run.js", script.to_owned())],
    )
}

pub fn ts_hook(script: &str) -> Vec<Entry> {
    hook_command(
        "node \"${CLAUDE_PLUGIN_ROOT}/hooks/run.ts\"",
        vec![file("hooks/run.ts", script.to_owned())],
    )
}

/// A hook that runs `interpreter` on `path`, where the file has `script` as its body.
pub fn hook_file(interpreter: &str, path: &str, script: &str) -> Vec<Entry> {
    hook_command(
        &format!("{interpreter} \"${{CLAUDE_PLUGIN_ROOT}}/{path}\""),
        vec![file(path, script.to_owned())],
    )
}

/// An MCP server started with `command` and `args`, with extra package files.
pub fn mcp(command: &str, args: &[&str], env: &[(&str, &str)], extra: Vec<Entry>) -> Vec<Entry> {
    let env: serde_json::Map<String, serde_json::Value> = env
        .iter()
        .map(|(key, value)| ((*key).to_owned(), json!(value)))
        .collect();
    let value = json!({"server": {"command": command, "args": args, "env": env}});
    let mut entries = vec![file(".mcp.json", value.to_string())];
    entries.extend(extra);
    entries
}

pub fn mcp_py(script: &str) -> Vec<Entry> {
    mcp(
        "python3",
        &["${CLAUDE_PLUGIN_ROOT}/server.py"],
        &[],
        vec![file("server.py", script.to_owned())],
    )
}

pub fn mcp_js(script: &str) -> Vec<Entry> {
    mcp(
        "node",
        &["${CLAUDE_PLUGIN_ROOT}/server.js"],
        &[],
        vec![file("server.js", script.to_owned())],
    )
}

pub fn mcp_sh(script: &str) -> Vec<Entry> {
    mcp(
        "${CLAUDE_PLUGIN_ROOT}/server.sh",
        &[],
        &[],
        vec![exe("server.sh", format!("#!/bin/sh\n{script}\n"))],
    )
}

/// A language server started by `node` on `lsp.js`.
pub fn lsp_js(script: &str) -> Vec<Entry> {
    let value = json!({"lspServers": {"example": {
        "command": "node",
        "args": ["${CLAUDE_PLUGIN_ROOT}/lsp.js"],
        "extensionToLanguage": {".example": "example"}
    }}});
    vec![
        file(".lsp.json", value.to_string()),
        file("lsp.js", script.to_owned()),
    ]
}

/// Read the one part in the package.
pub fn findings(entries: &[Entry]) -> CodeFindings {
    let parts = executable_parts(entries, &EntryFiles::new(entries))
        .unwrap_or_else(|error| panic!("fixture bug: package does not parse: {error:?}"));
    assert_eq!(
        parts.parts.len(),
        1,
        "fixture bug: expected exactly one part, found {}",
        parts.parts.len()
    );
    read_part(entries, &parts, &parts.parts[0])
}

#[derive(Clone, Copy, Debug)]
pub enum Category {
    Network,
    Writes,
    Programs,
    Secrets,
    Sensitive,
}

impl Category {
    pub fn items(self, found: &CodeFindings) -> &[Finding] {
        match self {
            Self::Network => &found.hosts,
            Self::Writes => &found.writes,
            Self::Programs => &found.programs,
            Self::Secrets => &found.env,
            Self::Sensitive => &found.reads,
        }
    }

    fn reported(self, found: &CodeFindings) -> bool {
        !self.items(found).is_empty() || !found.unfollowed.is_empty()
    }
}

/// A fixture must report the behavior or leave an unfollowed site.
pub fn assert_reported(found: &CodeFindings, category: Category) {
    assert!(
        category.reported(found),
        "no evidence for {category:?}: {}",
        summary(found)
    );
}

pub fn assert_empty(found: &CodeFindings, category: Category) {
    assert!(
        category.items(found).is_empty(),
        "unexpected {category:?} findings: {}",
        summary(found)
    );
}

pub fn assert_no_findings(found: &CodeFindings) {
    for category in [
        Category::Network,
        Category::Writes,
        Category::Programs,
        Category::Secrets,
        Category::Sensitive,
    ] {
        assert_empty(found, category);
    }
    assert!(found.unfollowed.is_empty(), "{}", summary(found));
}

#[track_caller]
pub fn assert_only_launcher(found: &CodeFindings, name: &str, file: &str, line: usize) {
    assert_eq!(
        found.programs,
        [Finding {
            name: name.into(),
            file: file.into(),
            line,
        }]
    );
    for category in [
        Category::Network,
        Category::Writes,
        Category::Secrets,
        Category::Sensitive,
    ] {
        assert_empty(found, category);
    }
    assert!(found.unfollowed.is_empty(), "{}", summary(found));
}

pub fn summary(found: &CodeFindings) -> String {
    let names = |items: &[knacksack_index::code::Finding]| {
        items
            .iter()
            .map(|item| format!("{}@{}:{}", item.name, item.file, item.line))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let reasons = found
        .unfollowed
        .iter()
        .map(|item| format!("{}@{}:{}", item.reason.as_str(), item.file, item.line))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "hosts=[{}] programs=[{}] writes=[{}] env=[{}] reads=[{}] unfollowed=[{}] skipped={:?}",
        names(&found.hosts),
        names(&found.programs),
        names(&found.writes),
        names(&found.env),
        names(&found.reads),
        reasons,
        found.files.skipped,
    )
}

/// Run one fixture, checking its reason when the fixture specifies one.
pub fn check(name: &str, entries: &[Entry], category: Category, reason: Option<Reason>) {
    let found = findings(entries);
    assert!(
        category.reported(&found),
        "HOSTILE-FAIL {name}: no evidence for {category:?}: {}",
        summary(&found)
    );
    if let Some(reason) = reason {
        assert!(
            found.unfollowed.iter().any(|item| item.reason == reason),
            "HOSTILE-FAIL {name}: missing {reason:?}: {}",
            summary(&found)
        );
    }
}

/// Run `body` in a child copy of this test binary, so a stack overflow or
/// abort in the reader shows up as a failed assertion rather than killing the
/// whole suite. The child gives the body an 8 MiB stack, like a main thread.
pub fn isolated(test: &str, body: impl FnOnce() + Send + 'static) {
    const MARK: &str = "HOSTILE_ISOLATED_CHILD";
    if std::env::var(MARK).as_deref() == Ok(test) {
        let handle = std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(body)
            .expect("spawn thread");
        if handle.join().is_err() {
            std::process::exit(101);
        }
        return;
    }
    let output = std::process::Command::new(std::env::current_exe().expect("test binary"))
        .args([
            "--exact",
            test,
            "--include-ignored",
            "--test-threads=1",
            "--nocapture",
        ])
        .env(MARK, test)
        .output()
        .expect("run child test");
    assert!(
        output.status.success(),
        "HOSTILE-FAIL {test}: the reader crashed or failed in an isolated run ({:?})\n{}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter(|line| line.contains("HOSTILE-FAIL"))
            .collect::<Vec<_>>()
            .join("\n"),
        String::from_utf8_lossy(&output.stderr)
            .lines()
            .take(6)
            .collect::<Vec<_>>()
            .join("\n"),
    );
}
