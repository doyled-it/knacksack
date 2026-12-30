//! Advisory package records for scripts, unread bin files, shell lines in
//! Markdown bodies, and frontmatter tool patterns. Each function returns rows
//! in package path order with original paths and publisher text. Callers handle
//! presentation and sanitization.

use std::{collections::BTreeSet, iter::Peekable, ops::Range};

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
    let mut blocks = shell_blocks(text).peekable();
    let mut commands = inline_shell_commands(text).peekable();
    let mut inline = 0;
    let mut fenced = 0;
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        let end = start + line.len();
        if intersects_line(&mut blocks, start..end) {
            fenced += 1;
        } else if intersects_line(&mut commands, start..end) {
            inline += 1;
        }
        start = end;
    }
    (inline, fenced)
}

fn intersects_line(
    spans: &mut Peekable<impl Iterator<Item = Range<usize>>>,
    line: Range<usize>,
) -> bool {
    while spans.peek().is_some_and(|span| span.end <= line.start) {
        spans.next();
    }
    spans.peek().is_some_and(|span| span.start < line.end)
}

// Claude Code matches shell markers across the raw body, including inside other fences.
fn shell_blocks(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut next = 0;
    std::iter::from_fn(move || {
        let opening = next + text[next..].find("```!")? + 4;
        let body = text[opening..].trim_start_matches(claude_whitespace);
        let start = text.len() - body.len();
        let close = body.find("```")?;
        next = start + close + 3;
        let payload = &body[..close];
        let end = start + payload.strip_suffix('\n').unwrap_or(payload).len();
        Some(start..end)
    })
    .filter(|span| !span.is_empty())
}

fn inline_shell_commands(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut next = 0;
    std::iter::from_fn(move || {
        loop {
            let start = next + text[next..].find("!`")?;
            next = start + 2;
            if start != 0 && !text[..start].ends_with(claude_whitespace) {
                continue;
            }
            let close = text[next..].find('`')?;
            if close != 0 {
                next += close + 1;
                return Some(start..next);
            }
        }
    })
}

fn claude_whitespace(ch: char) -> bool {
    // Match JavaScript's whitespace class, which includes the BOM but excludes NEL.
    (ch.is_whitespace() && ch != '\u{85}') || ch == '\u{feff}'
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
