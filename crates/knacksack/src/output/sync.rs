//! Shared rendering for sync and offline package queries.

pub(crate) mod summary;

use std::{
    borrow::Cow,
    io::{self, BufRead, IsTerminal, Read, Write},
};

use anstream::AutoStream;
use serde_json::{Map, Value, json};

use super::{diagnostic::Diagnostic, powers::DECLARATION_REMOVED, sanitize, theme::Theme};
use crate::{
    ExitCode, Globals,
    executable::PartSource,
    lock::{ApprovalKind, Lock, LockedPackage},
    sync::trust::{
        Answer, Needed, PartKey, Prompter, hooks_or_mcp_only, write_prompt_lines,
        write_review_lines,
    },
};

/// Prompt on stderr only when the input and output are terminals.
pub struct TerminalPrompter<'a> {
    globals: &'a Globals,
}

impl<'a> TerminalPrompter<'a> {
    /// Bind terminal checks and output to the current command.
    pub fn new(globals: &'a Globals) -> Self {
        Self { globals }
    }
}

impl Prompter for TerminalPrompter<'_> {
    fn confirm(&self, needed: &[Needed], skippable: &[PartKey]) -> Answer {
        if self.globals.json || !io::stdin().is_terminal() || !io::stderr().is_terminal() {
            return Answer::Unavailable;
        }
        let _progress = crate::progress::pause();
        let (theme, colour) = Theme::stderr_with_stream_colour(self.globals);
        confirm_from(
            &mut io::stdin().lock(),
            &mut AutoStream::new(io::stderr().lock(), colour),
            &theme,
            needed,
            skippable,
            self.globals.verbose > 0,
        )
    }
}

fn confirm_from(
    input: &mut impl BufRead,
    output: &mut impl Write,
    theme: &Theme,
    needed: &[Needed],
    skippable: &[PartKey],
    verbose: bool,
) -> Answer {
    if write_prompt_lines(output, theme, needed, skippable, verbose).is_err() {
        return Answer::Declined;
    }
    let question = if skippable.is_empty() {
        "Install these? [y/N] "
    } else if hooks_or_mcp_only(needed) {
        "Enter s to skip selected hooks or MCP servers.\nInstall these? [y/N/s] "
    } else {
        "Enter s to skip selected parts.\nInstall these? [y/N/s] "
    };
    if write!(output, "{question}")
        .and_then(|()| output.flush())
        .is_err()
    {
        return Answer::Declined;
    }
    let mut answer = String::new();
    let limit = 64;
    if !input
        .take(limit + 1)
        .read_line(&mut answer)
        .is_ok_and(|size| size <= limit as usize)
    {
        return Answer::Declined;
    }
    match answer.trim() {
        "y" => Answer::Accepted,
        "s" if !skippable.is_empty() => read_skips(input, output, skippable),
        _ => Answer::Declined,
    }
}

fn read_skips(input: &mut impl BufRead, output: &mut impl Write, skippable: &[PartKey]) -> Answer {
    let limit = 64.max(skippable.len() * (skippable.len().to_string().len() + 1) + 1);
    if writeln!(output, "\nSkipping removes a part for every agent.").is_err() {
        return Answer::Declined;
    }
    for attempt in 0..3 {
        let separator = if attempt == 0 { "" } else { "\n" };
        if write!(output, "{separator}Skip which? (numbers, for example 1,3) ")
            .and_then(|()| output.flush())
            .is_err()
        {
            break;
        }
        let mut line = Vec::new();
        match input.take((limit + 1) as u64).read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(size) if size > limit => {
                if !line.ends_with(b"\n") && input.skip_until(b'\n').is_err() {
                    break;
                }
                continue;
            }
            Ok(_) => {}
        }
        if let Ok(text) = std::str::from_utf8(&line)
            && let Some(choices) = text
                .trim()
                .split(',')
                .map(|entry| {
                    let entry = entry.trim();
                    if !entry.bytes().all(|byte| byte.is_ascii_digit()) {
                        return None;
                    }
                    let index = entry.parse::<usize>().ok()?.checked_sub(1)?;
                    skippable.get(index).cloned()
                })
                .collect::<Option<std::collections::BTreeSet<_>>>()
        {
            return Answer::Skip(choices.into_iter().collect());
        }
    }
    Answer::Declined
}

pub(crate) fn review(globals: &Globals, needed: &[Needed]) {
    let theme = Theme::for_stdout(globals);
    let _ = write_review_lines(
        &mut io::stdout().lock(),
        &theme,
        needed,
        globals.verbose > 0,
    );
}

/// Name a part from its lock or index record, which does not carry loader paths.
pub(crate) fn executable_label(kind: ApprovalKind, id: &str) -> String {
    part_label(kind, id, None, false)
}

/// Name a part with its discovered loader when available.
pub(crate) fn part_label(
    kind: ApprovalKind,
    id: &str,
    definition: Option<(PartSource, &str)>,
    verbose: bool,
) -> String {
    let (name, path) = match kind {
        ApprovalKind::Hook => {
            let label = || {
                let (file, event) = id.rsplitn(3, ':').nth(2)?.rsplit_once(':')?;
                if file.is_empty() || event.is_empty() {
                    return None;
                }
                let container = match definition {
                    Some((source, _)) => frontmatter_container(source, file),
                    None => frontmatter_container(PartSource::from_approval(kind, id), file),
                };
                Some(match container {
                    Some(container) => format!("hook: {event} in {container} ({file})"),
                    None => format!("hook: {event} ({file})"),
                })
            };
            return if verbose {
                format!("hook: {id}")
            } else {
                label().unwrap_or_else(|| format!("hook: {id}"))
            };
        }
        ApprovalKind::Mcp => ("MCP server", None),
        ApprovalKind::Lsp => ("language server", definition),
        ApprovalKind::Monitor => ("monitor", definition),
        ApprovalKind::Module => ("module", None),
        ApprovalKind::Setting => ("status line", definition),
    };
    match path {
        Some((_, path)) => format!("{name}: {id} ({path})"),
        None => format!("{name}: {id}"),
    }
}

/// The container label for a frontmatter hook, based on its package path.
fn frontmatter_container(source: PartSource, path: &str) -> Option<String> {
    let root = path.split_once('/').map(|(root, _)| root);
    let (_, filename) = path.rsplit_once('/').unwrap_or(("", path));
    let stem = filename.rsplit_once('.').map_or(filename, |(stem, _)| stem);
    match source {
        PartSource::SkillFrontmatterHook => {
            let name = root
                .filter(|root| knacksack_index::checksum::fold_package_path(root) == "skills")
                .and_then(|_| path.split('/').nth(1))
                .filter(|name| *name != filename);
            Some(name.map_or_else(
                || "skill frontmatter".into(),
                |name| format!("skill {name}"),
            ))
        }
        PartSource::CommandFrontmatterHook => Some(format!("command {stem}")),
        PartSource::AgentFrontmatterHook => Some(format!("agent {stem}")),
        _ => None,
    }
}

pub(crate) fn review_field(raw: &str) -> String {
    let clean = sanitize::entry(raw);
    let Some((end, _)) = clean.char_indices().nth(256) else {
        return clean;
    };
    format!(
        "{} ({} more characters)",
        &clean[..end],
        clean[end..].chars().count()
    )
}

/// Render a success document for a data command.
pub fn data(globals: &Globals, fields: Value) -> ExitCode {
    if globals.json {
        let document = super::json::success_document(fields.as_object().cloned());
        let _ = writeln!(io::stdout().lock(), "{document}");
    }
    ExitCode::Success
}

/// Emit human-readable data on stdout.
pub fn lines<T: AsRef<str>>(lines: impl IntoIterator<Item = T>) {
    let mut out = io::stdout().lock();
    for line in lines {
        let _ = writeln!(out, "{}", sanitize::text(line.as_ref()));
    }
}

pub(crate) fn diff(globals: &Globals, lines: &[String]) {
    let theme = Theme::for_stdout(globals);
    let mut out = io::stdout().lock();
    for line in lines {
        let _ = writeln!(out, "{}", diff_line(&theme, line));
    }
}

fn diff_line<'a>(theme: &Theme, line: &'a str) -> Cow<'a, str> {
    if line.strip_prefix("  ") == Some(DECLARATION_REMOVED) {
        Cow::Owned(format!(
            "  {}",
            theme.paint(Theme::warning(), DECLARATION_REMOVED)
        ))
    } else {
        sanitize::text(line)
    }
}

/// Render warnings and notes on stderr.
pub fn notices(globals: &Globals, warnings: &[Diagnostic], notes: &[String]) {
    let (theme, colour) = Theme::stderr_with_stream_colour(globals);
    let mut stderr = AutoStream::new(io::stderr().lock(), colour);
    let _ = write_notices(&mut stderr, &theme, warnings, notes);
}

pub(super) fn write_notices(
    out: &mut impl Write,
    theme: &Theme,
    warnings: &[Diagnostic],
    notes: &[String],
) -> io::Result<()> {
    for warning in warnings {
        sanitize::diagnostic(warning).render(out, theme)?;
    }
    for note in notes {
        writeln!(out, "note: {}", diff_line(theme, note))?;
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn summary_notices_keep_restart_causes_and_unfinished_checks() {
    let warnings = [
        Diagnostic::warning("restart Claude Code to load the changes")
            .cause("the previous version of a hook or MCP server may run once more")
            .help("two restarts may be needed to load the new version"),
        Diagnostic::note("3 hooks in demo do not run on Codex (-v lists them)"),
        Diagnostic::warning("cannot check Codex")
            .cause("codex plugin list --json: command timed out after 30 seconds"),
        Diagnostic::warning("restart Codex to load the changes"),
        Diagnostic::warning("restart Codex to stop the removed plugins"),
    ];
    let notes = ["1 agent definition in demo is Claude Code only".into()];
    for theme in [Theme::plain(80), Theme::coloured(80)] {
        let mut out = Vec::new();
        summary::write_notices(&mut out, &theme, &warnings, &notes, false).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            format!(
                "\n{next}  restart Claude Code and Codex to load the changes\n\
                   {indent}{help}: the previous version of a hook or MCP server may run once more\n\
                   {indent}{help}: two restarts may be needed to load the new version\n\
                 {next}  restart Codex to stop the removed plugins\n\n\
                 {problem}  Codex was not checked: `codex plugin list` timed out (30s)\n\
                 {indent}{help}: `ks doctor -v`\n\n\
                 {}\n",
                theme.paint(
                    Theme::dim(),
                    "2 notes (agent definitions and hooks Codex cannot use). -v shows them."
                ),
                next = theme.paint(Theme::warning(), "Next"),
                problem = theme.paint(Theme::error_label(), "Problem"),
                help = theme.paint(Theme::help_label(), "help"),
                indent = "         ",
            )
        );
    }
}

/// Print an error and its optional JSON result details.
pub fn failure(globals: &Globals, error: &Diagnostic, fields: Map<String, Value>) -> ExitCode {
    let (theme, colour) = Theme::stderr_with_stream_colour(globals);
    let _ = sanitize::diagnostic(error)
        .render(&mut AutoStream::new(io::stderr().lock(), colour), &theme);
    if globals.json {
        let mut document = super::json::error_document(error);
        if let Some(object) = document.as_object_mut() {
            object.extend(fields);
            object
                .entry("failed")
                .or_insert_with(|| json!([diagnostic(error)]));
        }
        let _ = writeln!(io::stdout().lock(), "{document}");
    }
    error.code
}

/// Convert a diagnostic to a nested result field.
pub fn diagnostic(diagnostic: &Diagnostic) -> Value {
    json!({"headline": diagnostic.headline, "cause": diagnostic.causes, "help": diagnostic.help})
}

/// Convert one locked package to an output row.
pub fn package(package: &LockedPackage) -> Value {
    json!({
        "name": package.name, "version": package.version.as_ref().map(ToString::to_string),
        "source": package.source.as_str(), "commit": package.commit,
        "checksum": package.checksum.to_string(),
        "approvals": package.approvals.iter().map(|part| json!({
            "kind": part.kind.as_str(), "id": part.id, "digest": part.digest, "powers": part.powers,
        })).collect::<Vec<_>>(),
    })
}

/// Return stable package rows for a lock.
pub fn packages(lock: &Lock) -> Vec<Value> {
    let mut packages: Vec<_> = lock.packages.iter().collect();
    packages.sort_by_key(|package| (&package.name, &package.source));
    packages.into_iter().map(package).collect()
}

#[cfg(test)]
mod prompt_tests {
    use super::*;
    use crate::output::powers::DECLARED_NOTE;

    #[test]
    fn prompt_accepts_only_a_bounded_yes_from_its_reader() {
        for (raw, accepted) in [("y\n", true), ("N\n", false), ("\n", false), ("", false)] {
            let mut out = Vec::new();
            let answer = confirm_from(
                &mut raw.as_bytes(),
                &mut out,
                &Theme::plain(80),
                &[],
                &[],
                false,
            );
            assert_eq!(matches!(answer, Answer::Accepted), accepted);
            assert_eq!(out, b"Install these? [y/N] ");
        }
        let long = format!("{}y\n", " ".repeat(1_000_000));
        assert!(matches!(
            confirm_from(
                &mut long.as_bytes(),
                &mut Vec::new(),
                &Theme::plain(80),
                &[],
                &[],
                false
            ),
            Answer::Declined
        ));
    }

    #[test]
    fn lock_only_labels_keep_folded_command_containers_and_omit_unknown_loader_paths() {
        assert_eq!(
            executable_label(ApprovalKind::Hook, "commandſ/check.md:pre_tool_use:0:0"),
            "hook: pre_tool_use in command check (commandſ/check.md)",
        );
        assert_eq!(
            executable_label(ApprovalKind::Lsp, "pyright-lsp"),
            "language server: pyright-lsp"
        );
    }

    #[test]
    fn prompt_skips_numbered_groups_and_retries_invalid_numbers() {
        use crate::sync::trust::Case;
        let needed = [
            (ApprovalKind::Hook, "hooks/hooks.json:session_start:0:0"),
            (ApprovalKind::Hook, "extra.json:session_start:0:0"),
            (ApprovalKind::Mcp, "keep"),
            (ApprovalKind::Mcp, "omit"),
        ]
        .map(|(kind, id)| {
            Needed::fixture(
                "demo",
                None,
                &["claude"],
                kind,
                id,
                "echo fixture",
                Case::New,
            )
        });
        let mut out = Vec::new();
        let options = [needed[0].key(), needed[2].key(), needed[3].key()];
        let answer = confirm_from(
            &mut b"s\n4\n1,3\n".as_slice(),
            &mut out,
            &Theme::plain(80),
            &needed,
            &options,
            false,
        );
        assert_eq!(
            answer,
            Answer::Skip(vec![options[0].clone(), options[2].clone()])
        );
        let output = String::from_utf8(out).unwrap();
        assert!(output.ends_with(
            "Enter s to skip selected hooks or MCP servers.\nInstall these? [y/N/s] \nSkipping removes a part for every agent.\nSkip which? (numbers, for example 1,3) \nSkip which? (numbers, for example 1,3) "
        ));
        assert_eq!(output.matches("1. hook: session_start").count(), 1);
        let attempt = |raw: &[u8], options: &[PartKey]| {
            let mut output = Vec::new();
            let answer = confirm_from(
                &mut &raw[..],
                &mut output,
                &Theme::plain(80),
                &needed,
                options,
                false,
            );
            (answer, String::from_utf8(output).unwrap())
        };
        assert_eq!(attempt(b"y\n", &options).0, Answer::Accepted);
        assert_eq!(attempt(b"N\n", &options).0, Answer::Declined);
        let (answer, output) = attempt(b"s\n0\n1,\nwrong\n1\n", &options);
        assert_eq!(answer, Answer::Declined);
        assert_eq!(
            output
                .matches("Skip which? (numbers, for example 1,3)")
                .count(),
            3
        );
        let (answer, output) = attempt(b"s\n1\n", &[]);
        assert_eq!(answer, Answer::Declined);
        assert!(output.ends_with("Install these? [y/N] "));
        assert!(!output.contains("Skip which?"));
    }

    #[test]
    fn the_prompt_shows_the_grouped_review_then_asks_once() {
        use crate::sync::trust::Case;
        let parts = [
            Needed::fixture(
                "hooky",
                Some("1.0.0"),
                &["claude", "codex"],
                ApprovalKind::Hook,
                "hooks/hooks.json:session_start:0:0",
                "${PLUGIN_ROOT}/bin/demo-hook.sh",
                Case::New,
            )
            .with_powers(knacksack_index::powers::PowerTable::canonical(
                &["~/.claude/projects".into(), "./".into()],
                &[],
                &[],
                &[],
                &["git".into()],
            )),
            Needed::fixture(
                "hooky",
                Some("1.0.0"),
                &["claude", "codex"],
                ApprovalKind::Mcp,
                "demo-mcp",
                "python3 server.py",
                Case::New,
            ),
        ];
        let mut out = Vec::new();
        confirm_from(
            &mut "n\n".as_bytes(),
            &mut out,
            &Theme::plain(80),
            &parts,
            &[],
            false,
        );
        assert_eq!(
            String::from_utf8(out).unwrap(),
            format!(
                "hooky 1.0.0, for Claude Code and Codex:\n\
             \x20 hook: session_start (hooks/hooks.json) runs `${{PLUGIN_ROOT}}/bin/demo-hook.sh`\n\
             \x20   new\n\
             \x20   The publisher says it only reads `./` (broad) and `~/.claude/projects` and runs `git`. {DECLARED_NOTE}\n\
             \x20 MCP server: demo-mcp runs `python3 server.py`\n\
             \x20   new\n\
             \x20   does not say what it may do: assume it can read and write anything and reach any server\n\
             Install these? [y/N] "
            )
        );
    }

    #[test]
    fn review_fields_strip_invisible_separators_and_bound_large_commands() {
        assert_eq!(review_field("raw\u{a0}name\u{2800}"), "rawname");
        let display = review_field(&"x".repeat(1_000_000));
        assert!(display.ends_with("(999744 more characters)"));
        assert!(display.len() < 300);
    }
}
