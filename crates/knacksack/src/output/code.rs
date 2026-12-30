//! Render advisory findings in the executable review.

use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, Write},
};

use knacksack_index::code::{CodeFindings, Finding, Reason, Unfollowed, gaps};
use serde::Serialize;
use unicode_width::UnicodeWidthChar;

use crate::{
    agents::PackageKind,
    checksum::{Entry, fold_package_path},
    executable::{ExecPart, PartKind},
};

pub(crate) use gaps::MarkdownShell;

use super::{
    capabilities::{self, Download},
    diagnostic::Diagnostic,
    sanitize,
    theme::Theme,
    width::wrap,
};

const UNVERIFIED: &str = "ks cannot verify this code.";
const EMPTY: &str = "ks found none of these in the code it read.";
const UNREAD: &str = "ks did not read this code.";
const CONTACTS: &str = "contacts:";
const STARTS: &str = "starts:";
const WRITES: &str = "writes or deletes:";
const VARIABLES: &str = "reads variables:";
const SENSITIVE: &str = "reads sensitive places:";
const RUNTIME_HOST: &str = "(host given at run time)";
const LISTENS: &str = "(listens for connections)";
const MORE_PREFIX: &str = "and";
const MORE_SUFFIX: &str = "more, run again with -v";
const UNFOLLOWED_PREFIX: &str = "ks could not follow";
const UNFOLLOWED_SUFFIX_ONE: &str = "place:";
const UNFOLLOWED_SUFFIX_MANY: &str = "places:";
const MUTABLE_DOWNLOAD: &str = " The publisher can change what it runs without a new release.";
const TRUNCATED: &str = "...";

pub(crate) fn markdown_shell(
    entries: &[Entry],
    kind: PackageKind,
    claude: bool,
    without: &[String],
) -> Vec<MarkdownShell> {
    if !claude {
        return Vec::new();
    }
    let mut files = gaps::markdown_shell(entries);
    files.retain(|file| {
        let path = fold_package_path(&file.path);
        if kind == PackageKind::BareSkill {
            return path == "skill.md";
        }
        !without.iter().any(|selector| {
            let selector = fold_package_path(selector);
            match selector.split_once('/') {
                Some(("skills", _)) => path
                    .strip_prefix(&selector)
                    .is_some_and(|rest| rest.starts_with('/')),
                Some(("commands", _)) => path.strip_suffix(".md") == Some(&selector),
                _ => selector == "commands" && path.starts_with("commands/"),
            }
        })
    });
    files
}

pub(crate) fn write_markdown_shell(
    out: &mut impl Write,
    theme: &Theme,
    files: &[MarkdownShell],
    verbose: bool,
    indent: &str,
    package: Option<&str>,
) -> io::Result<()> {
    if files.is_empty() {
        return Ok(());
    }
    let prefix = package.map_or_else(String::new, |name| {
        format!("note: {}: ", sanitize::text(name))
    });
    let count = files
        .iter()
        .map(|file| file.inline_lines + file.fenced_lines)
        .sum::<usize>();
    let lines = if count == 1 { "line" } else { "lines" };
    let pronoun = if count == 1 { "it" } else { "them" };
    let noun = if files.len() == 1 { "file" } else { "files" };
    let summary = format!(
        "{prefix}{count} shell command {lines} in {} {noun}. Claude Code runs {pronoun} when loading the skill or command. ks does not review or sandbox {pronoun}.",
        files.len(),
    );
    let continuation = format!("{indent}  ");
    write_line(out, theme, &summary, indent, &continuation)?;
    if verbose {
        for file in files {
            let detail = format!(
                "`{}` ({} inline, {} fenced)",
                sanitize::entry(&file.path),
                file.inline_lines,
                file.fenced_lines
            );
            write_line(out, theme, &detail, &continuation, &continuation)?;
        }
    }
    Ok(())
}

fn reason_label(reason: Reason) -> (&'static str, &'static str) {
    match reason {
        Reason::CommandBuiltAtRunTime => {
            ("command built at run time", "commands built at run time")
        }
        Reason::ProgramFromVariable => {
            ("program named by a variable", "programs named by variables")
        }
        Reason::RunsCodeBuiltAtRunTime => (
            "run of code built at run time",
            "runs of code built at run time",
        ),
        Reason::LoadsCodeAtRunTime => (
            "load of code chosen at run time",
            "loads of code chosen at run time",
        ),
        Reason::DownloadsAndRuns => ("download and run", "downloads and runs"),
        Reason::RunsThroughAWrapper => (
            "command run through a wrapper",
            "commands run through wrappers",
        ),
        Reason::UnknownProgram => (
            "program it has no reading for",
            "programs it has no reading for",
        ),
        Reason::UnknownPackage => (
            "package it has no reading for",
            "packages it has no reading for",
        ),
        Reason::ComputedAccess => (
            "access computed at run time",
            "accesses computed at run time",
        ),
        Reason::ReadsWholeEnvironment => (
            "read of the whole environment",
            "reads of the whole environment",
        ),
        Reason::EnvNameAtRunTime => (
            "variable name chosen at run time",
            "variable names chosen at run time",
        ),
        Reason::EnvironmentPassedIn => ("environment passed in", "environments passed in"),
        Reason::WritesAtRunTime => (
            "write path chosen at run time",
            "write paths chosen at run time",
        ),
        Reason::WorkingDirectoryOutsidePackage => (
            "working directory outside the package",
            "working directories outside the package",
        ),
        Reason::RemoteHostUnresolved => (
            "remote host it could not resolve",
            "remote hosts it could not resolve",
        ),
        Reason::FileNotRead => ("file it did not read", "files it did not read"),
        Reason::LimitReached => ("reading limit reached", "reading limits reached"),
    }
}

const ITEM_LIMIT: usize = 5;
const FIELD_LIMIT: usize = 48;
const DOWNLOAD_FIELD_LIMIT: usize = 2_000;

#[derive(Clone, Debug)]
pub(crate) struct PartFindings {
    pub findings: CodeFindings,
    pub definition_paths: Vec<String>,
    pub downloaded_package: Option<Download>,
}

#[derive(Serialize)]
pub(crate) struct CodeView<'a> {
    hosts: &'a [Finding],
    programs: &'a [Finding],
    writes: &'a [Finding],
    env: &'a [Finding],
    reads: &'a [Finding],
    unfollowed: &'a [Unfollowed],
    download: Option<&'a Download>,
    files: FilesView<'a>,
    reader_version: u32,
}

#[derive(Serialize)]
struct FilesView<'a> {
    read: &'a [String],
    skipped: &'a [(String, String)],
    package_limit_reached: bool,
}

impl<'a> From<&'a PartFindings> for CodeView<'a> {
    fn from(part: &'a PartFindings) -> Self {
        let findings = &part.findings;
        Self {
            hosts: &findings.hosts,
            programs: &findings.programs,
            writes: &findings.writes,
            env: &findings.env,
            reads: &findings.reads,
            unfollowed: &findings.unfollowed,
            download: part.downloaded_package.as_ref(),
            files: FilesView {
                read: &findings.files.read,
                skipped: &findings.files.skipped,
                package_limit_reached: findings.files.package_limit_reached,
            },
            reader_version: findings.reader_version,
        }
    }
}

pub(crate) fn part_findings(part: &ExecPart, findings: CodeFindings) -> PartFindings {
    let downloaded_package = downloaded_package(part, &findings);
    PartFindings {
        findings,
        definition_paths: part.definition_paths.clone(),
        downloaded_package,
    }
}

fn downloaded_package(part: &ExecPart, findings: &CodeFindings) -> Option<Download> {
    let [launcher] = findings.programs.as_slice() else {
        return None;
    };
    if !findings.files.read.is_empty()
        || !findings.files.skipped.is_empty()
        || !findings.files.remote.is_empty()
        || !findings.writes.is_empty()
        || !findings.env.is_empty()
        || !findings.reads.is_empty()
        || findings.unfollowed.iter().any(|gap| {
            gap.reason != Reason::DownloadsAndRuns
                && !(gap.reason == Reason::UnknownProgram
                    && gap.file == launcher.file
                    && gap.line == launcher.line)
        })
    {
        return None;
    }
    let mut packages = part.definitions.iter().map(|(_, definition)| {
        let definition = if part.kind == PartKind::Hook {
            definition.get("hook")?
        } else {
            definition
        };
        let command = definition.get("command")?.as_str()?;
        let args = match definition.get("args") {
            Some(args) => Some(
                args.as_array()?
                    .iter()
                    .map(serde_json::Value::as_str)
                    .collect::<Option<Vec<_>>>()?,
            ),
            None => None,
        };
        let args = match part.kind {
            PartKind::Hook => args.as_deref(),
            PartKind::Monitor | PartKind::Setting => None,
            _ => Some(args.as_deref().unwrap_or_default()),
        };
        capabilities::downloaded_package(command, args)
    });
    let package = packages.next()??;
    packages
        .all(|other| other.as_ref() == Some(&package))
        .then_some(package)
}

impl PartFindings {
    /// Parts share one block when they agree apart from their definition locations.
    /// Launch evidence and mentions do not split a group.
    fn same_group(&self, other: &Self) -> bool {
        self.shown() == other.shown()
    }

    fn shown(&self) -> CodeFindings {
        let mut findings = self.without_definition_paths();
        findings.files.launch.clear();
        findings.mentions.clear();
        findings
    }

    fn without_definition_paths(&self) -> CodeFindings {
        let mut findings = self.findings.clone();
        // Evidence inside a part's own definition (a launcher, for example) says
        // where the part is declared. Two parts that differ only there print the same text.
        let remove_path = |path: &mut String| {
            if self.definition_paths.contains(path) {
                path.clear();
            }
        };
        for list in [
            &mut findings.hosts,
            &mut findings.programs,
            &mut findings.writes,
            &mut findings.env,
            &mut findings.reads,
            &mut findings.mentions,
            &mut findings.files.launch,
            &mut findings.files.remote,
        ] {
            for finding in list.iter_mut() {
                if self.definition_paths.contains(&finding.file) {
                    finding.line = 0;
                }
                remove_path(&mut finding.file);
            }
            list.sort_unstable();
        }
        for gap in &mut findings.unfollowed {
            if self.definition_paths.contains(&gap.file) {
                gap.line = 0;
            }
            remove_path(&mut gap.file);
        }
        findings.unfollowed.sort_unstable();
        for path in &mut findings.files.read {
            remove_path(path);
        }
        findings.files.read.sort_unstable();
        for (path, _) in &mut findings.files.skipped {
            remove_path(path);
        }
        findings.files.skipped.sort_unstable();
        findings
    }
}

struct Group<'a> {
    names: Vec<&'a str>,
    parts: Vec<&'a PartFindings>,
}

impl Group<'_> {
    fn names_line(&self, theme: &Theme, verbose: bool) -> String {
        self.names
            .iter()
            .map(|name| format!("`{}`", field(name, theme, verbose).0))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

pub(crate) fn write_prompt<'a>(
    out: &mut impl Write,
    theme: &Theme,
    parts: impl IntoIterator<Item = (&'a str, Option<&'a PartFindings>)>,
    verbose: bool,
    indent: &str,
) -> io::Result<bool> {
    let groups = group_parts(parts);
    if groups.is_empty() {
        return Ok(false);
    }
    write_line(out, theme, UNVERIFIED, indent, indent)?;
    let body_indent = format!("{indent}  ");
    let continuation = format!("{indent}    ");
    let label_groups = groups.len() > 1;
    let mut capped = false;
    for group in groups {
        if label_groups {
            write_line(
                out,
                theme,
                &group.names_line(theme, verbose),
                indent,
                &body_indent,
            )?;
        }
        let text = group_text(theme, group, verbose);
        capped |= text.capped;
        for line in text.topics {
            write_line(out, theme, &line, &body_indent, &continuation)?;
        }
        for line in text.details {
            write_line(out, theme, &line, &continuation, &continuation)?;
        }
    }
    Ok(capped)
}

pub(crate) fn check_note<'a>(
    theme: &Theme,
    folder: &str,
    parts: impl IntoIterator<Item = (PartKind, &'a str, &'a PartFindings)>,
    verbose: bool,
) -> Diagnostic {
    let mut counts = BTreeMap::new();
    let parts = parts.into_iter().map(|(kind, name, findings)| {
        *counts.entry(kind).or_insert(0) += 1;
        (name, Some(findings))
    });
    let mut body = Vec::new();
    let capped = write_prompt(&mut body, theme, parts, verbose, "  ")
        .expect("writing to a byte buffer cannot fail");
    let counts = counts
        .into_iter()
        .map(|(kind, count)| {
            let noun = match kind {
                PartKind::Hook => "hook",
                PartKind::Mcp => "MCP server",
                PartKind::Lsp => "language server",
                PartKind::Monitor => "monitor",
                PartKind::Module => "module",
                PartKind::Setting => "status line",
            };
            let plural = if count == 1 { "" } else { "s" };
            format!("{count} {noun}{plural}")
        })
        .collect::<Vec<_>>()
        .join(", ");
    let folder = sanitize::entry(folder);
    let mut note = Diagnostic::note(format!("what ks finds in the code of {folder} ({counts})"));
    note.body = String::from_utf8(body)
        .expect("the code review writes UTF-8")
        .lines()
        .map(str::to_owned)
        .collect();
    if capped {
        note = note.help("run `ks check -v` to list every item");
    }
    note
}

fn group_parts<'a>(
    parts: impl IntoIterator<Item = (&'a str, Option<&'a PartFindings>)>,
) -> Vec<Group<'a>> {
    let mut groups: Vec<Group<'_>> = Vec::new();
    for (name, findings) in parts {
        let group = groups
            .iter_mut()
            .find(|group| match (group.parts.first(), findings) {
                (Some(previous), Some(findings)) => previous.same_group(findings),
                (None, None) => true,
                _ => false,
            });
        if let Some(group) = group {
            if !group.names.contains(&name) {
                group.names.push(name);
            }
            group.parts.extend(findings);
        } else {
            groups.push(Group {
                names: vec![name],
                parts: findings.into_iter().collect(),
            });
        }
    }
    groups
}

#[derive(Default)]
struct GroupText {
    topics: Vec<String>,
    details: Vec<String>,
    capped: bool,
}

fn group_text(theme: &Theme, group: Group<'_>, verbose: bool) -> GroupText {
    let mut text = GroupText::default();
    let Some(part) = group.parts.first() else {
        return text;
    };
    let findings = || group.parts.iter().map(|part| &part.findings);
    let topics = [
        (CONTACTS, distinct(findings().flat_map(|item| &item.hosts))),
        (STARTS, distinct(findings().flat_map(|item| &item.programs))),
        (WRITES, distinct(findings().flat_map(|item| &item.writes))),
        (VARIABLES, distinct(findings().flat_map(|item| &item.env))),
        (SENSITIVE, distinct(findings().flat_map(|item| &item.reads))),
    ];
    let no_items = topics.iter().all(|(_, items)| items.is_empty());
    let findings = &part.findings;
    let downloads: BTreeSet<_> = group
        .parts
        .iter()
        .filter_map(|part| part.downloaded_package.as_ref())
        .collect();
    let mut gaps = distinct(group.parts.iter().flat_map(|part| {
        part.findings.unfollowed.iter().filter(|gap| {
            part.downloaded_package.is_none() || gap.reason != Reason::DownloadsAndRuns
        })
    }));
    let unread = no_items
        && findings.files.read.is_empty()
        && (!findings.files.skipped.is_empty() || findings.files.package_limit_reached)
        && gaps
            .iter()
            .all(|gap| matches!(gap.reason, Reason::FileNotRead | Reason::LimitReached));
    if unread {
        text.topics.push(UNREAD.into());
    } else if no_items && gaps.is_empty() && downloads.is_empty() {
        text.topics.push(EMPTY.into());
        return text;
    }
    let definition_paths: BTreeSet<_> = if verbose {
        BTreeSet::new()
    } else {
        group
            .parts
            .iter()
            .flat_map(|part| &part.definition_paths)
            .map(String::as_str)
            .collect()
    };
    for (label, mut items) in topics {
        if items.is_empty() {
            continue;
        }
        // Filter in part order before sorting the visible evidence by location.
        let mut definition_names = BTreeSet::new();
        items.retain(|item| {
            !definition_paths.contains(item.file.as_str())
                || definition_names.insert(item.name.as_str())
        });
        items.sort_unstable_by_key(|item| (&item.file, item.line, &item.name));
        let shown = if verbose {
            items.as_slice()
        } else {
            &items[..items.len().min(ITEM_LIMIT)]
        };
        let mut entries: Vec<_> = shown
            .iter()
            .map(|item| {
                let (entry, capped) = format_finding(item, theme, label == CONTACTS, verbose);
                text.capped |= capped;
                entry
            })
            .collect();
        let more = items.len() - shown.len();
        if more > 0 {
            entries.push(format!("{MORE_PREFIX} {more} {MORE_SUFFIX}"));
            text.capped = true;
        }
        text.topics.push(format!("{label} {}", entries.join(", ")));
    }
    for download in downloads {
        let (spec, spec_capped) = download_field(&download.spec, verbose);
        let (source, source_capped) = download_field(&download.source, verbose);
        text.capped |= spec_capped || source_capped;
        let timing = if download.every_start {
            "each time it starts"
        } else {
            "when it starts"
        };
        let mut line =
            format!("It downloads `{spec}` from {source} {timing}, and ks cannot see its code.");
        if !download.exact {
            line.push_str(MUTABLE_DOWNLOAD);
        }
        text.topics.push(line);
    }
    if !gaps.is_empty() {
        let mut counts = BTreeMap::new();
        for gap in &gaps {
            *counts.entry(gap.reason).or_insert(0) += 1;
        }
        let counts = counts
            .into_iter()
            .map(|(reason, count)| {
                let (one, many) = reason_label(reason);
                let label = if count == 1 { one } else { many };
                format!("{count} {label}")
            })
            .collect::<Vec<_>>()
            .join(", ");
        let total = gaps.len();
        let suffix = if total == 1 {
            UNFOLLOWED_SUFFIX_ONE
        } else {
            UNFOLLOWED_SUFFIX_MANY
        };
        let line = format!("{UNFOLLOWED_PREFIX} {total} {suffix} {counts}");
        text.topics.push(line);
        if verbose {
            gaps.sort_unstable_by_key(|gap| (&gap.file, gap.line, gap.reason));
            for gap in gaps {
                let (reason, _) = reason_label(gap.reason);
                let file = sanitize::entry(&gap.file);
                let line = format!("{reason} {file}:{}", gap.line);
                text.details.push(line);
            }
        }
    }
    text
}

fn distinct<'a, T: Ord + 'a>(items: impl Iterator<Item = &'a T>) -> Vec<&'a T> {
    let mut seen = BTreeSet::new();
    items.filter(|item| seen.insert(*item)).collect()
}

fn download_field(raw: &str, verbose: bool) -> (String, bool) {
    let clean = sanitize::entry(raw);
    if verbose || clean.chars().count() <= DOWNLOAD_FIELD_LIMIT {
        return (clean, false);
    }
    let kept = DOWNLOAD_FIELD_LIMIT - TRUNCATED.len();
    let head = clean.char_indices().nth(kept / 2).unwrap().0;
    let tail = clean
        .char_indices()
        .rev()
        .nth(kept - kept / 2 - 1)
        .unwrap()
        .0;
    (
        format!("{}{TRUNCATED}{}", &clean[..head], &clean[tail..]),
        true,
    )
}

fn format_finding(item: &Finding, theme: &Theme, host: bool, verbose: bool) -> (String, bool) {
    let (name, name_capped) = if host && matches!(item.name.as_str(), RUNTIME_HOST | LISTENS) {
        (item.name.clone(), false)
    } else {
        let (name, capped) = field(&item.name, theme, verbose);
        (format!("`{name}`"), capped)
    };
    let (file, file_capped) = field(&item.file, theme, verbose);
    (
        format!("{name} {file}:{}", item.line),
        name_capped || file_capped,
    )
}

fn field(raw: &str, theme: &Theme, verbose: bool) -> (String, bool) {
    let clean = sanitize::entry(raw);
    if verbose {
        return (clean, false);
    }
    let limit = FIELD_LIMIT.min(theme.width.saturating_sub(10));
    let mut columns = 0;
    for (count, (end, ch)) in clean.char_indices().enumerate() {
        columns += ch.width().unwrap_or(0);
        if count == limit || columns > limit {
            return (format!("{}{TRUNCATED}", &clean[..end]), true);
        }
    }
    (clean, false)
}

fn write_line(
    out: &mut impl Write,
    theme: &Theme,
    text: &str,
    indent: &str,
    continuation: &str,
) -> io::Result<()> {
    for line in wrap(text, theme.width, indent, continuation) {
        writeln!(out, "{line}")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
