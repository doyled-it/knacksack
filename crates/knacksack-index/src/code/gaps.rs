//! Advisory package records for scripts, unread bin files, shell lines in
//! Markdown bodies, and frontmatter tool patterns. Each function returns rows
//! in package path order with original paths and publisher text. Callers handle
//! presentation and sanitization.

use std::collections::BTreeSet;

use serde::Serialize;
use serde_json::Value;

use super::{CodeFindings, MAX_INPUT_BYTES, follow};
use crate::{
    Agent,
    checksum::{Entry, EntryKind, fold_package_path},
    executable::{
        ExecutableParts, PartSource,
        applicability::{Runs, runs},
        frontmatter,
    },
};

#[derive(Debug, Eq, PartialEq)]
pub struct ReadOnlyScript {
    pub path: String,
    pub findings: CodeFindings,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UnreadReason {
    NotScript,
}

#[derive(Debug, Eq, PartialEq)]
pub struct UnreadBinFile {
    pub path: String,
    pub reason: UnreadReason,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct MarkdownShell {
    pub path: String,
    pub inline_lines: usize,
    pub fenced_lines: usize,
}

#[derive(Debug, Eq, PartialEq)]
pub struct AllowedTools {
    pub path: String,
    pub patterns: Vec<String>,
}

/// Read workflows and bin scripts that a runnable part did not already cover.
/// Runnable parts and these scripts share one package reading budget.
pub fn read_only_scripts(entries: &[Entry], parts: &ExecutableParts) -> Vec<ReadOnlyScript> {
    let scripts = script_locations(entries)
        .into_iter()
        .filter_map(|(entry, location)| match location {
            Location::Workflow => Some(entry),
            Location::Bin => follow::is_bin_script(entry).then_some(entry),
        })
        .collect();
    follow::read_scripts(entries, parts, scripts)
}

/// List bin paths where there is no supported script to read.
pub fn unread_bin_files(entries: &[Entry]) -> Vec<UnreadBinFile> {
    script_locations(entries)
        .into_iter()
        .filter(|(entry, location)| *location == Location::Bin && !follow::is_bin_script(entry))
        .map(|(entry, _)| UnreadBinFile {
            path: entry.path.clone(),
            reason: UnreadReason::NotScript,
        })
        .collect()
}

#[derive(PartialEq)]
enum Location {
    Workflow,
    Bin,
}

fn script_locations(entries: &[Entry]) -> Vec<(&Entry, Location)> {
    let links: BTreeSet<_> = entries
        .iter()
        .filter(|entry| entry.kind == EntryKind::Symlink)
        .map(|entry| fold_package_path(&entry.path))
        .collect();
    let mut locations: Vec<_> = entries
        .iter()
        .filter_map(|entry| {
            let path = fold_package_path(&entry.path);
            let (root, relative) = path.split_once('/')?;
            let location = match root {
                "workflows" if !relative.contains('/') && relative.ends_with(".js") => {
                    Location::Workflow
                }
                "bin" => Location::Bin,
                _ => return None,
            };
            if relative.contains(['\\', '\0'])
                || relative
                    .split('/')
                    .any(|part| matches!(part, "" | "." | ".."))
                || path
                    .match_indices('/')
                    .any(|(end, _)| links.contains(&path[..end]))
            {
                return None;
            }
            Some((entry, location))
        })
        .collect();
    locations.sort_unstable_by(|(a, _), (b, _)| a.path.cmp(&b.path));
    locations
}

/// Count Claude Code inline shell commands and fenced shell body lines in skill and command Markdown.
/// Omit files with no matching lines and bodies over the per-file reading limit.
pub fn markdown_shell(entries: &[Entry]) -> Vec<MarkdownShell> {
    frontmatter::instruction_entries(entries, Some(Agent::Claude))
        .into_iter()
        .filter_map(|(entry, source)| {
            let path = fold_package_path(&entry.path);
            let basename = path.rsplit('/').next()?;
            if runs(Agent::Claude, source) != Runs::Yes
                || (source == PartSource::SkillFrontmatterHook && basename != "skill.md")
                || !basename.ends_with(".md")
            {
                return None;
            }
            let body = match frontmatter::split(&entry.bytes) {
                Some((_, body)) => body?,
                None => &entry.bytes,
            };
            if body.len() > MAX_INPUT_BYTES {
                return None;
            }
            let text = std::str::from_utf8(body)
                .ok()?
                .trim_start_matches('\u{feff}');
            let (inline_lines, fenced_lines) = shell_lines(text);
            (inline_lines != 0 || fenced_lines != 0).then(|| MarkdownShell {
                path: entry.path.clone(),
                inline_lines,
                fenced_lines,
            })
        })
        .collect()
}

fn shell_lines(text: &str) -> (usize, usize) {
    let mut inline = 0;
    let mut fenced = 0;
    let mut open = None;
    for line in text.lines() {
        let marker = fence(line);
        if let Some((delimiter, width, shell)) = open {
            if marker.is_some_and(|(ch, count, rest)| {
                ch == delimiter && count >= width && rest.is_empty()
            }) {
                open = None;
            } else if shell {
                fenced += 1;
            }
        } else if let Some((ch, width, info)) = marker
            && (ch != b'`' || !info.contains('`'))
        {
            open = Some((ch, width, ch == b'`' && info == "!"));
        } else if has_inline_shell(line) {
            inline += 1;
        }
    }
    (inline, fenced)
}

fn fence(line: &str) -> Option<(u8, usize, &str)> {
    let text = line.trim_start_matches(' ');
    if line.len() - text.len() > 3 {
        return None;
    }
    let ch = *text.as_bytes().first()?;
    if !matches!(ch, b'`' | b'~') {
        return None;
    }
    let width = text.bytes().take_while(|&byte| byte == ch).count();
    (width >= 3).then(|| (ch, width, text[width..].trim()))
}

fn has_inline_shell(line: &str) -> bool {
    let mut openings = BTreeSet::new();
    let mut offset = 0;
    for run in line
        .as_bytes()
        .chunk_by(|a, b| (*a == b'`') == (*b == b'`'))
    {
        let start = offset;
        offset += run.len();
        if run[0] != b'`' {
            continue;
        }
        if openings.contains(&run.len()) {
            return true;
        }
        if let Some(prefix) = line[..start].strip_suffix('!')
            && (prefix.is_empty() || prefix.ends_with(char::is_whitespace))
        {
            openings.insert(run.len());
        }
    }
    false
}

/// Return literal tool patterns in publisher order, including repeated patterns.
/// Malformed or oversized frontmatter is omitted.
pub fn allowed_tools(entries: &[Entry]) -> Vec<AllowedTools> {
    frontmatter::instruction_entries(entries, None)
        .into_iter()
        .filter_map(|(entry, _)| {
            let (block, body) = frontmatter::split(&entry.bytes)?;
            body?;
            let document = frontmatter::parse(block).ok()?;
            let patterns = match document.get("allowed-tools")? {
                Value::String(text) => split_patterns(text).map(str::to_owned).collect(),
                Value::Array(items) => items
                    .iter()
                    .map(|item| item.as_str().map(str::to_owned))
                    .collect::<Option<Vec<_>>>()?,
                _ => return None,
            };
            (!patterns.is_empty()).then(|| AllowedTools {
                path: entry.path.clone(),
                patterns,
            })
        })
        .collect()
}

fn split_patterns(text: &str) -> impl Iterator<Item = &str> {
    let mut depth = 0usize;
    text.split(move |ch: char| match ch {
        '(' => {
            depth += 1;
            false
        }
        ')' => {
            depth = depth.saturating_sub(1);
            false
        }
        _ => depth == 0 && (ch == ',' || ch.is_ascii_whitespace()),
    })
    .filter(|pattern| !pattern.is_empty())
}
