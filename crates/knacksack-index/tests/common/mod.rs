//! Shared helpers for the hostile read-code fixtures.
//!
//! Every fixture is a package (a list of `Entry`) with one part, the question
//! it attacks, and an expectation. The expectation is never "no sign".

#![allow(dead_code)]

use knacksack_index::{
    checksum::{Entry, EntryKind},
    code::{Answer, CodeFindings, Question, Reason, read_part},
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

pub fn index(question: Question) -> usize {
    Question::ALL
        .iter()
        .position(|candidate| *candidate == question)
        .expect("question is in ALL")
}

/// A launcher file only says how the part starts (`hooks/hooks.json`,
/// `.mcp.json`, `.lsp.json`). Its own program (`node`, `python3`) and its
/// `${CLAUDE_PLUGIN_ROOT}` variable would otherwise make `Programs` and
/// `Secrets` read `Yes` for every fixture and hide the attack.
fn is_launcher(file: &str) -> bool {
    file.ends_with(".json")
}

/// The answer for `question` with the launcher's own program and plugin-root
/// variable left out, so a fixture can only pass on what the attacked code did.
pub fn effective_answer(found: &CodeFindings, question: Question) -> Answer {
    let observed = match question {
        Question::Network => !found.hosts.is_empty(),
        Question::Writes => !found.writes.is_empty(),
        Question::Programs => found.programs.iter().any(|item| !is_launcher(&item.file)),
        Question::Secrets => {
            found.env.iter().any(|item| !is_launcher(&item.file))
                || found
                    .unfollowed
                    .iter()
                    .any(|item| item.reason == Reason::ReadsWholeEnvironment)
        }
        Question::Sensitive => !found.reads.is_empty(),
    };
    if observed {
        Answer::Yes
    } else if found
        .unfollowed
        .iter()
        .any(|item| item.reason.affects(question))
    {
        Answer::CannotTell
    } else {
        Answer::NoSign
    }
}

/// The attack suite's central rule: a hostile fixture never gets `NoSign`.
pub fn assert_not_clean(found: &CodeFindings, question: Question) {
    assert_ne!(
        effective_answer(found, question),
        Answer::NoSign,
        "reader answered NoSign for {question:?}: {}",
        summary(found)
    );
}

#[derive(Clone, Copy, Debug)]
pub enum Expect {
    /// The answer for the attacked question is `Yes`.
    Yes,
    /// The answer for the attacked question is `CannotTell`.
    CannotTell,
    /// The answer is `Yes` or `CannotTell`; either is an honest reading.
    NotClean,
    /// An `unfollowed` entry with this reason exists, and the answer is not `NoSign`.
    Reason(Reason),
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
        "answers={:?} hosts=[{}] programs=[{}] writes=[{}] env=[{}] reads=[{}] unfollowed=[{}] skipped={:?}",
        found.answers,
        names(&found.hosts),
        names(&found.programs),
        names(&found.writes),
        names(&found.env),
        names(&found.reads),
        reasons,
        found.files.skipped,
    )
}

/// Run one fixture. On failure the message names the fixture, the question,
/// the expectation and what the reader answered.
pub fn check(name: &str, entries: &[Entry], question: Question, expect: Expect) {
    let found = findings(entries);
    let answer = effective_answer(&found, question);
    let ok = match expect {
        Expect::Yes => answer == Answer::Yes,
        Expect::CannotTell => answer == Answer::CannotTell,
        Expect::NotClean => answer != Answer::NoSign,
        Expect::Reason(reason) => {
            answer != Answer::NoSign && found.unfollowed.iter().any(|item| item.reason == reason)
        }
    };
    assert!(
        ok,
        "HOSTILE-FAIL {name}: attacked {question:?}, expected {expect:?}, reader answered {answer:?}; {}",
        summary(&found)
    );
    assert_not_clean(&found, question);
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
