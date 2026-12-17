//! Deterministic, offline readings of package code.

mod budget;
mod js;
mod launch;
mod python;
mod shell;
mod tables;
mod types;

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    checksum::{Entry, EntryKind, fold_package_path},
    executable::{ExecPart, ExecutableParts},
};

use launch::{Launch, launches, url_host};

pub use budget::{Budget, LimitReached, MAX_INPUT_BYTES};
pub use js::read_js;
pub use python::read_python;
pub use shell::{Edge, EmbeddedCode, Language, ReadOutput, read_shell};
pub use types::{Answer, Answers, CodeFindings, FilesSeen, Finding, Question, Reason, Unfollowed};

pub const READER_VERSION: u32 = 1;

/// Read a part from its verified definitions and the files in its digest reach.
pub fn read_part(entries: &[Entry], parts: &ExecutableParts, part: &ExecPart) -> CodeFindings {
    let mut findings = CodeFindings::default();
    let mut budget = Budget::default();
    let mut files = BTreeMap::<_, Option<&Entry>>::new();
    let candidates: Vec<_> = launches(part).collect();
    for (file, launch) in &candidates {
        match launch {
            Launch::Remote(url) => findings.hosts.push(Finding::new(
                url_host(url).unwrap_or("(host given at run time)"),
                file,
                1,
            )),
            Launch::Argv { program, args } => {
                findings.extend(shell::read_argv(program, args, file, &mut budget).findings);
            }
            Launch::Shell { command, shell } => {
                if shell.is_none_or(shell_name) {
                    findings.extend(read_shell(command, file, 1, &mut budget).findings);
                } else {
                    findings.skip(file, "language not read");
                }
            }
            Launch::Module(_) => {}
            Launch::Unread => findings.skip(file, "no launch found"),
        }
    }
    if candidates.is_empty() {
        findings.skip(&part.definition_path, "no launch found");
    }
    if candidates
        .iter()
        .all(|(_, launch)| matches!(launch, Launch::Remote(_) | Launch::Unread))
    {
        findings.finish();
        return findings;
    }

    let metadata: BTreeSet<_> = parts
        .loaders
        .iter()
        .chain(
            parts
                .shared
                .iter()
                .filter(|entry| part.definition_paths.contains(&entry.path)),
        )
        .map(|entry| fold_package_path(&entry.path))
        .collect();
    for entry in entries {
        files
            .entry(fold_package_path(&entry.path))
            .and_modify(|entry| *entry = None)
            .or_insert(Some(entry));
    }
    for path in parts.reach(part) {
        let folded = fold_package_path(&path);
        let entry = match files.get(&folded) {
            Some(Some(entry)) => *entry,
            Some(None) => {
                findings.skip(&path, "file name is ambiguous");
                continue;
            }
            None => {
                findings.skip(&path, "file is missing");
                continue;
            }
        };
        let path = &entry.path;
        if entry.kind == EntryKind::Symlink {
            findings.skip(path, "file is a symlink");
        } else if entry.bytes.len() > MAX_INPUT_BYTES {
            findings.skip(path, "input exceeds 32 MiB per part");
        } else if budget.add_input(entry.bytes.len()).is_err() {
            findings.skip(path, "input exceeds 32 MiB per part");
            findings.uncertain(Reason::LimitReached, path, 1);
        } else if let Ok(content) = std::str::from_utf8(&entry.bytes) {
            if !metadata.contains(&folded) {
                read_file(&mut findings, &mut budget, path, content);
            }
        } else {
            findings.skip(path, "file is not UTF-8");
        }
    }
    findings.finish();
    findings
}

fn shell_name(name: &str) -> bool {
    matches!(
        name.rsplit('/').next().unwrap_or(name),
        "sh" | "bash" | "dash" | "zsh" | "ksh"
    )
}

fn shell_file(path: &str, text: &str) -> bool {
    let extension = path
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase());
    if extension.as_deref().is_some_and(shell_name) {
        return true;
    }
    let Some(shebang) = text.lines().next().and_then(|line| line.strip_prefix("#!")) else {
        return false;
    };
    let mut words = shebang.split_whitespace();
    let Some(engine) = words.next() else {
        return false;
    };
    shell_name(engine)
        || (engine.rsplit('/').next() == Some("env")
            && words
                .find(|word| !word.starts_with('-'))
                .is_some_and(shell_name))
}

fn read_file(findings: &mut CodeFindings, budget: &mut Budget, path: &str, content: &str) {
    if python::is_python_file(path, content) && !content.as_bytes().contains(&0) {
        return python::read_package_file(findings, budget, path, content);
    }
    if !content.as_bytes().contains(&0) && js::js_file(path, content) {
        return js::read_js_file(findings, budget, path, content);
    }
    if content.as_bytes().contains(&0) || !shell_file(path, content) {
        findings.skip(path, "language not read");
        return;
    }
    let read = shell::read_admitted_shell(content, path, 1, budget).findings;
    if read
        .unfollowed
        .iter()
        .any(|item| item.reason == Reason::LimitReached)
    {
        findings.skip(path, "shell input or step limit reached");
    } else if read
        .unfollowed
        .iter()
        .any(|item| item.reason == Reason::FileNotRead)
    {
        findings.skip(path, "shell contains unread code");
    } else {
        findings.files.read.push(path.into());
    }
    findings.extend(read);
}
