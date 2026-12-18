//! Shared rendering for sync and offline package queries.

pub(crate) mod summary;

use std::{
    borrow::Cow,
    cell::RefCell,
    collections::BTreeSet,
    io::{self, BufRead, IsTerminal, Write},
};

use anstream::AutoStream;
use serde_json::{Map, Value, json};

use super::{
    diagnostic::Diagnostic,
    powers::DECLARATION_REMOVED,
    prompt::{self, Choice, Question, Symbols},
    sanitize,
    selector::{CheckboxPicker, use_checkbox},
    theme::Theme,
};
use crate::{
    ExitCode, Globals,
    executable::PartSource,
    lock::{ApprovalKind, Lock, LockedPackage},
    sync::trust::{Answer, Needed, PartKey, Prompter, write_prompt_lines, write_review_lines},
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
        let (stdin, stderr) = (io::stdin(), io::stderr());
        let (stdin_terminal, stderr_terminal) = (stdin.is_terminal(), stderr.is_terminal());
        if self.globals.json || !stdin_terminal || !stderr_terminal {
            return Answer::Unavailable;
        }
        let _progress = crate::progress::pause();
        let (theme, colour) = Theme::stderr_with_stream_colour(self.globals);
        let io = RefCell::new((stdin.lock(), AutoStream::new(stderr.lock(), colour)));
        let checkbox = CheckboxPicker(theme);
        let line = LinePicker {
            io: &io,
            theme: &theme,
        };
        let picker: &dyn GroupPicker = if use_checkbox(stdin_terminal, stderr_terminal, &|name| {
            std::env::var(name).ok()
        }) {
            &checkbox
        } else {
            &line
        };
        confirm_from(
            &io,
            &theme,
            needed,
            skippable,
            self.globals.verbose > 0,
            picker,
        )
    }
}

/// One choice in the picker, corresponding to a single manifest exclusion.
pub(crate) struct PickRow {
    pub(crate) key: PartKey,
    pub(crate) name: String,
    pub(crate) is_path: bool,
    pub(crate) description: String,
    pub(crate) removes: String,
}

pub(crate) trait GroupPicker {
    /// Checked rows stay installed. Returning None cancels the selection.
    fn pick(&self, rows: &[PickRow], checked: &[bool]) -> Option<Vec<bool>>;

    fn returns_to_question_on_cancel(&self) -> bool {
        false
    }
}

struct LinePicker<'a, I, O> {
    io: &'a RefCell<(I, O)>,
    theme: &'a Theme,
}

impl<I: BufRead, O: Write> GroupPicker for LinePicker<'_, I, O> {
    fn pick(&self, rows: &[PickRow], checked: &[bool]) -> Option<Vec<bool>> {
        let (input, output) = &mut *self.io.borrow_mut();
        let multiple = rows
            .iter()
            .any(|row| row.key.package != rows[0].key.package);
        writeln!(output).ok()?;
        rows.iter()
            .zip(checked)
            .map(|(row, &checked)| {
                let name = if multiple {
                    format!("{}: {}", review_field(&row.key.package), row.name)
                } else {
                    row.name.clone()
                };
                let current = if checked { "" } else { " (currently left out)" };
                let line = if row.description.is_empty() {
                    format!("{name}{current}")
                } else {
                    format!("{name}{current}, {}", row.description)
                };
                write_wrapped_plain(output, self.theme, &line, "", "  ").ok()?;
                write_wrapped_plain(output, self.theme, &row.removes, "  ", "  ").ok()?;
                write!(output, "  Leave out? [y/N] ").ok()?;
                output.flush().ok()?;
                let choice = prompt::read_choice(input, false)?;
                writeln!(output).ok()?;
                Some(choice != Choice::Yes)
            })
            .collect()
    }
}

fn write_wrapped_plain(
    out: &mut impl Write,
    theme: &Theme,
    line: &str,
    indent: &str,
    hang: &str,
) -> io::Result<()> {
    for line in super::width::wrap(line, theme.width, indent, hang) {
        writeln!(out, "{line}")?;
    }
    Ok(())
}

#[cfg(test)]
fn confirm_lines(
    input: impl BufRead,
    output: impl Write,
    theme: &Theme,
    needed: &[Needed],
    skippable: &[PartKey],
    verbose: bool,
) -> Answer {
    let io = RefCell::new((input, output));
    let picker = LinePicker { io: &io, theme };
    confirm_from(&io, theme, needed, skippable, verbose, &picker)
}

fn confirm_from(
    io: &RefCell<(impl BufRead, impl Write)>,
    theme: &Theme,
    needed: &[Needed],
    skippable: &[PartKey],
    verbose: bool,
    picker: &dyn GroupPicker,
) -> Answer {
    if write_prompt_lines(&mut io.borrow_mut().1, theme, needed, skippable, verbose).is_err() {
        return Answer::Declined;
    }
    let names: BTreeSet<_> = needed.iter().map(|part| part.package.as_str()).collect();
    let subject = if names.len() == 1 {
        review_field(names.first().expect("one package"))
    } else {
        format!("these {} packages", names.len())
    };
    let rows = crate::sync::trust::pick_rows(needed, skippable);
    let can_choose = rows.len() > 1;
    let mut checked = vec![true; rows.len()];
    loop {
        let excluded: Vec<_> = rows
            .iter()
            .zip(&checked)
            .filter_map(|(row, &checked)| (!checked).then_some(row))
            .collect();
        let (text, yes, choose) = if excluded.is_empty() {
            (
                format!("Let {subject} run this code?"),
                "yes, install everything",
                "choose parts to leave out",
            )
        } else {
            let noun = if excluded.len() == 1 {
                crate::sync::trust::skip_noun(needed, &excluded[0].key)
            } else {
                "parts"
            };
            (
                format!(
                    "Let {subject} run this code, without {} {noun}?",
                    excluded.len()
                ),
                "yes, install the rest",
                "change what is left out",
            )
        };
        let question = Question {
            text: &text,
            yes,
            no: "no, install nothing",
            choose: can_choose.then_some(choose),
        };
        let choice = {
            let (input, out) = &mut *io.borrow_mut();
            if writeln!(out)
                .and_then(|()| {
                    if excluded.is_empty() {
                        prompt::write_question(out, theme, &question)?;
                    } else {
                        prompt::write_question_with_context(out, theme, &question, |out| {
                            let labels = excluded
                                .iter()
                                .map(|row| {
                                    if names.len() == 1 {
                                        row.name.clone()
                                    } else {
                                        format!("{}: {}", review_field(&row.key.package), row.name)
                                    }
                                })
                                .collect::<Vec<_>>();
                            write_wrapped_plain(
                                out,
                                theme,
                                &format!("Left out: {}", labels.join(", ")),
                                "  ",
                                "    ",
                            )
                        })?;
                    }
                    out.flush()
                })
                .is_err()
            {
                return Answer::Declined;
            }
            prompt::read_choice(input, can_choose)
        };
        match choice {
            Some(Choice::Choose) => {
                let Some(next) = picker
                    .pick(&rows, &checked)
                    .filter(|next| next.len() == rows.len())
                else {
                    if picker.returns_to_question_on_cancel() {
                        continue;
                    }
                    let _ = prompt::write_answered(
                        &mut io.borrow_mut().1,
                        theme,
                        &text,
                        "no",
                        Symbols::from_process(),
                    );
                    return Answer::Declined;
                };
                if next.iter().all(|checked| !checked)
                    || needed.iter().all(|part| {
                        rows.iter()
                            .zip(&next)
                            .any(|(row, &checked)| !checked && part.excluded_by(&row.key))
                    })
                {
                    let mut io = io.borrow_mut();
                    let out = &mut io.1;
                    let _ = writeln!(out, "Nothing selected.").and_then(|()| {
                        prompt::write_answered(out, theme, &text, "no", Symbols::from_process())
                    });
                    return Answer::Declined;
                }
                checked = next;
            }
            choice => {
                let accepted = choice == Some(Choice::Yes);
                let mut io = io.borrow_mut();
                let out = &mut io.1;
                if prompt::write_answered(
                    out,
                    theme,
                    &text,
                    if accepted { "yes" } else { "no" },
                    Symbols::from_process(),
                )
                .and_then(|()| out.flush())
                .is_err()
                    || !accepted
                {
                    return Answer::Declined;
                }
                return if excluded.is_empty() {
                    Answer::Accepted
                } else {
                    Answer::Skip(excluded.into_iter().map(|row| row.key.clone()).collect())
                };
            }
        }
    }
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
pub(crate) fn frontmatter_container(source: PartSource, path: &str) -> Option<String> {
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
    use std::cell::Cell;

    #[test]
    fn backing_out_of_the_checkbox_picker_keeps_the_previous_choices() {
        struct ScriptedPicker(Cell<usize>);
        impl GroupPicker for ScriptedPicker {
            fn pick(&self, _: &[PickRow], checked: &[bool]) -> Option<Vec<bool>> {
                let call = self.0.get();
                self.0.set(call + 1);
                if call == 0 {
                    assert_eq!(checked, [true, true]);
                    Some(vec![true, false])
                } else {
                    assert_eq!(checked, [true, false]);
                    None
                }
            }

            fn returns_to_question_on_cancel(&self) -> bool {
                true
            }
        }
        let parts = [mcp_part("keep"), mcp_part("omit")];
        let keys = parts.each_ref().map(Needed::key);
        let io = RefCell::new((b"c\nc\ny\n".as_slice(), Vec::new()));
        let answer = confirm_from(
            &io,
            &Theme::plain(80),
            &parts,
            &keys,
            false,
            &ScriptedPicker(Cell::new(0)),
        );
        assert_eq!(answer, Answer::Skip(vec![keys[1].clone()]));
    }

    #[test]
    fn a_single_group_does_not_offer_selection() {
        let parts = [mcp_part("keep"), mcp_part("omit")];
        let mut out = Vec::new();
        let answer = confirm_lines(
            b"c\ny\n".as_slice(),
            &mut out,
            &Theme::plain(80),
            &parts,
            &[parts[1].key()],
            false,
        );
        assert_eq!(answer, Answer::Declined);
        assert!(
            !String::from_utf8(out)
                .unwrap()
                .contains("choose parts to leave out")
        );
    }

    fn mcp_part(id: &str) -> Needed {
        Needed::fixture(
            "demo",
            None,
            &["claude"],
            ApprovalKind::Mcp,
            id,
            "serve",
            crate::sync::trust::Case::New,
        )
    }

    #[test]
    fn choosing_parts_requires_confirmation_of_the_remaining_install() {
        let parts = ["keep", "omit"].map(|id| {
            Needed::fixture(
                "demo",
                None,
                &["claude"],
                ApprovalKind::Mcp,
                id,
                "serve",
                crate::sync::trust::Case::New,
            )
        });
        let keys = parts.each_ref().map(Needed::key);
        let mut out = Vec::new();
        let answer = confirm_lines(
            &mut b"c\nn\ny\ny\n".as_slice(),
            &mut out,
            &Theme::plain(80),
            &parts,
            &keys,
            false,
        );
        assert_eq!(answer, Answer::Skip(vec![keys[1].clone()]));
        let out = String::from_utf8(out).unwrap();
        assert!(out.contains("Let demo run this code, without 1 MCP server?"));
        assert!(out.contains("  Left out: omit"));
    }

    #[test]
    fn prompt_accepts_only_a_bounded_yes_from_its_reader() {
        let part = Needed::fixture(
            "demo",
            None,
            &["claude"],
            ApprovalKind::Mcp,
            "a",
            "serve",
            crate::sync::trust::Case::New,
        );
        for (raw, accepted) in [("y\n", true), ("N\n", false), ("\n", false), ("", false)] {
            let mut out = Vec::new();
            let answer = confirm_lines(
                raw.as_bytes(),
                &mut out,
                &Theme::plain(80),
                std::slice::from_ref(&part),
                &[],
                false,
            );
            assert_eq!(matches!(answer, Answer::Accepted), accepted);
            let out = String::from_utf8(out).unwrap();
            assert!(out.contains("\n? Let demo run this code?\n  y  yes, install everything\n  n  no, install nothing (default, same as Enter)\n"), "{out}");
            assert!(
                out.ends_with(if accepted { "yes\n" } else { "no\n" }),
                "{out}"
            );
        }
        let long = format!("{}y\n", " ".repeat(1_000_000));
        assert_eq!(
            confirm_lines(
                long.as_bytes(),
                &mut Vec::new(),
                &Theme::plain(80),
                &[part],
                &[],
                false
            ),
            Answer::Declined
        );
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
    fn picker_keeps_event_exclusions_together_and_declines_when_empty() {
        let needed = [
            (
                ApprovalKind::Hook,
                "hooks/hooks.json:session_start:0:0",
                "first",
            ),
            (ApprovalKind::Hook, "extra.json:session_start:0:0", "second"),
            (ApprovalKind::Mcp, "keep", "serve"),
        ]
        .map(|(kind, id, command)| {
            Needed::fixture(
                "demo",
                None,
                &["claude"],
                kind,
                id,
                command,
                crate::sync::trust::Case::New,
            )
        });
        let options = [needed[0].key(), needed[2].key()];
        let attempt = |raw: &str, options: &[PartKey]| {
            let mut output = Vec::new();
            let answer = confirm_lines(
                raw.as_bytes(),
                &mut output,
                &Theme::plain(80),
                &needed,
                options,
                false,
            );
            (answer, String::from_utf8(output).unwrap())
        };
        let (answer, output) = attempt("c\ny\nn\ny\n", &options);
        assert_eq!(answer, Answer::Skip(vec![options[0].clone()]));
        assert!(output.contains("also leaves out the session_start hook in second"));
        assert_eq!(output.matches("Leave out? [y/N]").count(), 2);
        assert_eq!(attempt("c\n", &options).0, Answer::Declined);
        let (answer, output) = attempt("c\ny\ny\n", &options);
        assert_eq!(answer, Answer::Declined);
        assert!(output.ends_with("no\n"));
        assert!(output.contains("\nNothing selected.\n"));
        let (answer, output) = attempt("c\n", &[]);
        assert_eq!(answer, Answer::Declined);
        assert!(!output.contains("choose parts to leave out"));
        let (answer, output) = attempt("c\ny\nn\nc\nn\ny\ny\n", &options);
        assert_eq!(answer, Answer::Skip(vec![options[1].clone()]));
        assert!(output.contains("hook in first (currently left out)"));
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
        confirm_lines(
            &mut "n\n".as_bytes(),
            &mut out,
            &Theme::plain(80),
            &parts,
            &[],
            false,
        );
        let out = String::from_utf8(out).unwrap();
        assert_eq!(out.matches("Let hooky run this code?").count(), 2, "{out}");
        assert_eq!(
            out.matches("? Let hooky run this code?").count(),
            1,
            "{out}"
        );
        assert!(out.contains(DECLARED_NOTE), "{out}");
        assert!(
            out.contains("What the code does: 1 of 2 parts is not declared (demo-mcp)."),
            "{out}"
        );
        assert!(out.contains("  ks cannot verify this code.\n"), "{out}");
    }

    #[test]
    fn review_fields_strip_invisible_separators_and_bound_large_commands() {
        assert_eq!(review_field("raw\u{a0}name\u{2800}"), "rawname");
        let display = review_field(&"x".repeat(1_000_000));
        assert!(display.ends_with("(999744 more characters)"));
        assert!(display.len() < 300);
    }
}
