//! Deterministic, offline readings of package code.

mod budget;
mod launch;
mod types;

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    checksum::{Entry, EntryKind, fold_package_path},
    executable::{ExecPart, ExecutableParts},
};

use launch::{Launch, launches, package_path, url_host};

pub use budget::{Budget, LimitReached, MAX_INPUT_BYTES};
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
            Launch::Argv { program, .. } => {
                findings
                    .programs
                    .push(Finding::new(package_path(program), file, 1))
            }
            Launch::Shell { .. } => findings.skip(file, "language not read"),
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
        } else if std::str::from_utf8(&entry.bytes).is_err() {
            findings.skip(path, "file is not UTF-8");
        } else if !metadata.contains(&folded) {
            if budget.add_input(entry.bytes.len()).is_err() {
                findings.skip(path, "input exceeds 32 MiB per part");
                findings.uncertain(Reason::LimitReached, path, 1);
            } else {
                findings.skip(path, "language not read");
            }
        }
    }
    findings.finish();
    findings
}
