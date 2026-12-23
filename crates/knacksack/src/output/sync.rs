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
    screen::{
        self,
        driver::{self, PickerView, QuestionView, RunError, ScreenModel},
        layout::{KeyHints, Section},
        session::{StderrTerminal, Terminal},
        summary::{SummaryInput, write_summary},
    },
    selector::{CheckboxPicker, use_checkbox},
    theme::Theme,
};
use crate::{
    ExitCode, Globals,
    executable::PartSource,
    lock::{ApprovalKind, Lock, LockedPackage},
    sync::trust::{
        Answer, Needed, PartKey, Prompter, approved_counts, compact_packages, recovery_only,
        review_sections, write_prompt_lines, write_review_lines,
    },
};

/// Prompt on stderr only when the input and output are terminals.
pub struct TerminalPrompter<'a> {
    globals: &'a Globals,
}

struct PromptFacts {
    symbols: Symbols,
    fullscreen: bool,
    checkbox: bool,
    keypress: bool,
}

impl<'a> TerminalPrompter<'a> {
    /// Bind terminal checks and output to the current command.
    pub fn new(globals: &'a Globals) -> Self {
        Self { globals }
    }

    fn confirm_with(
        &self,
        terminal: &mut impl Terminal,
        io: &RefCell<(impl BufRead, impl Write)>,
        theme: &Theme,
        needed: &[Needed],
        skippable: &[PartKey],
        facts: PromptFacts,
    ) -> Answer {
        let verbose = self.globals.verbose > 0;
        if facts.fullscreen
            && let Some(answer) = TrustReview::new(theme, needed, skippable, verbose)
                .confirm_screen(
                    terminal,
                    &mut io.borrow_mut().1,
                    facts.symbols,
                    self.globals.global,
                )
        {
            return answer;
        }
        let line = LinePicker { io, theme };
        let checkbox = CheckboxPicker {
            theme: *theme,
            line: &line,
        };
        let picker: &dyn GroupPicker = if facts.checkbox { &checkbox } else { &line };
        confirm_from(
            io,
            theme,
            needed,
            skippable,
            verbose,
            picker,
            facts.keypress,
        )
    }
}

impl Prompter for TerminalPrompter<'_> {
    fn shows_review(&self) -> bool {
        can_confirm(self.globals)
    }

    fn confirm(&self, needed: &[Needed], skippable: &[PartKey]) -> Answer {
        let (stdin, stderr) = (io::stdin(), io::stderr());
        let (stdin_terminal, stderr_terminal) = (stdin.is_terminal(), stderr.is_terminal());
        if !can_confirm(self.globals) {
            return Answer::Unavailable;
        }
        let _progress = crate::progress::pause();
        let (theme, colour) = Theme::stderr_with_stream_colour(self.globals);
        let symbols = Symbols::from_process();
        let io = RefCell::new((stdin.lock(), AutoStream::new(stderr, colour)));
        self.confirm_with(
            &mut StderrTerminal,
            &io,
            &theme,
            needed,
            skippable,
            PromptFacts {
                symbols,
                fullscreen: screen::available(self.globals, symbols),
                checkbox: use_checkbox(stdin_terminal, stderr_terminal, &|name| {
                    std::env::var(name).ok()
                }),
                keypress: prompt::keypress_available(stdin_terminal, stderr_terminal),
            },
        )
    }
}

pub(crate) fn can_confirm(globals: &Globals) -> bool {
    !globals.json && io::stdin().is_terminal() && io::stderr().is_terminal()
}

struct TrustReview<'a> {
    theme: &'a Theme,
    needed: &'a [Needed],
    first_package: Option<&'a str>,
    multiple_packages: bool,
    subject: String,
    rows: Vec<PickRow>,
    verbose: bool,
    sort_packages: bool,
    recovery: bool,
    lock_only: bool,
    can_choose: bool,
}

impl<'a> TrustReview<'a> {
    fn new(theme: &'a Theme, needed: &'a [Needed], skippable: &[PartKey], verbose: bool) -> Self {
        let names: BTreeSet<_> = needed.iter().map(|part| part.package.as_str()).collect();
        let compact = compact_packages(needed);
        let sort_packages = !skippable.is_empty();
        let lock_only = !compact.is_empty() && compact == names;
        let subject = if names.len() == 1 {
            review_field(names.first().expect("one package"))
        } else {
            format!("these {} packages", names.len())
        };
        let rows: Vec<_> = crate::sync::trust::pick_rows(needed, skippable)
            .into_iter()
            .filter(|row| !compact.contains(row.key.package.as_str()))
            .collect();
        let can_choose = !rows.is_empty()
            && (rows.len() > 1 || needed.iter().any(|part| !part.excluded_by(&rows[0].key)));
        // The Source sections put compact packages first, preserving their
        // input order unless this prompt offers exclusions.
        let first_package = needed
            .iter()
            .map(|part| part.package.as_str())
            .min_by_key(|name| {
                (
                    !compact.contains(name),
                    if sort_packages { *name } else { "" },
                )
            });
        Self {
            theme,
            needed,
            first_package,
            multiple_packages: names.len() > 1,
            subject,
            rows,
            verbose,
            sort_packages,
            recovery: recovery_only(needed),
            lock_only,
            can_choose,
        }
    }

    fn excluded(&self, checked: &[bool]) -> Vec<&PickRow> {
        self.rows
            .iter()
            .zip(checked)
            .filter_map(|(row, &checked)| (!checked).then_some(row))
            .collect()
    }

    fn question_text(
        &self,
        excluded: &[&PickRow],
    ) -> (String, &'static str, &'static str, Option<&'static str>) {
        let subject = &self.subject;
        let (text, yes, no, choose) = if self.recovery {
            let (yes, choose) = if excluded.is_empty() {
                ("yes, trust them", "choose hooks to leave out")
            } else {
                ("yes, trust the rest", "change what is left out")
            };
            (
                format!("Trust the installed hooks of {subject}?"),
                yes,
                "no, leave them untrusted",
                Some(choose),
            )
        } else if self.lock_only {
            (
                format!("Let {subject} run this code on this machine?"),
                "yes, trust this lock here",
                "no, trust none of them",
                None,
            )
        } else if excluded.is_empty() {
            (
                format!("Let {subject} run this code?"),
                "yes, install everything",
                "no, install nothing",
                Some("choose parts to leave out"),
            )
        } else {
            let noun = if excluded.len() == 1 {
                crate::sync::trust::skip_noun(self.needed, &excluded[0].key)
            } else {
                "parts"
            };
            (
                format!(
                    "Let {subject} run this code, without {} {noun}?",
                    excluded.len()
                ),
                "yes, install the rest",
                "no, install nothing",
                Some("change what is left out"),
            )
        };
        (text, yes, no, choose.filter(|_| self.can_choose))
    }

    fn confirm_screen(
        &self,
        terminal: &mut impl Terminal,
        out: &mut impl Write,
        symbols: Symbols,
        global: bool,
    ) -> Option<Answer> {
        let outcome = match driver::run(terminal, self.theme, self, self.can_choose) {
            Ok(outcome) => outcome,
            Err(RunError::BeforeFrame) => return None,
            Err(RunError::DuringReview(_)) => return Some(Answer::Declined),
        };
        let excluded = self.excluded(&outcome.checked);
        let (text, _, _, _) = self.question_text(&excluded);
        let accepted = outcome.answer == driver::Answer::Yes;
        let keys: Vec<_> = excluded.iter().map(|row| row.key.clone()).collect();
        let pointer = self.first_package.map(|name| {
            let scope = if global { " -g" } else { "" };
            let each = if self.multiple_packages {
                ", and the same for each package"
            } else {
                ""
            };
            format!("ks info {}{scope} --local{each}", review_field(name))
        });
        let result = (|| {
            if outcome.answer == driver::Answer::NothingSelected {
                writeln!(out, "Nothing selected.")?;
            }
            write_summary(
                out,
                self.theme,
                &SummaryInput {
                    answered_text: &text,
                    answer_word: if accepted { "yes" } else { "no" },
                    answer: outcome.answer,
                    approved: if accepted {
                        approved_counts(self.needed, &keys)
                    } else {
                        Vec::new()
                    },
                    left_out: self.left_out_labels(&outcome.checked),
                    pointer,
                },
                symbols,
            )?;
            out.flush()
        })();
        Some(if result.is_err() || !accepted {
            Answer::Declined
        } else if keys.is_empty() {
            Answer::Accepted
        } else {
            Answer::Skip(keys)
        })
    }
}

impl ScreenModel for TrustReview<'_> {
    fn sections(&self, inner: usize, _: bool) -> Vec<Section> {
        let theme = Theme {
            width: inner,
            ..*self.theme
        };
        review_sections(&theme, self.needed, self.verbose, self.sort_packages)
            .into_iter()
            .map(|section| Section {
                title: section.title.into(),
                lines: section.lines,
            })
            .collect()
    }

    fn question(&self, inner: usize, checked: &[bool]) -> QuestionView<'_> {
        let theme = Theme {
            width: inner,
            ..*self.theme
        };
        let (text, yes, no, choose) = self.question_text(&self.excluded(checked));
        let hints = if choose.is_some() {
            KeyHints {
                wide: "↑↓ j k scroll   PgUp PgDn page   y yes   n no   c choose parts   Ctrl-C cancel",
                mid: "↑↓ scroll   PgUp/PgDn page   y n c   Ctrl-C cancel",
                narrow: "↑↓ scroll   y yes   n no   c choose",
            }
        } else {
            screen::NO_CHOOSE_HINTS
        };
        screen::question_view(
            &theme,
            &Question {
                text: &text,
                yes,
                no,
                choose,
            },
            &self.left_out_labels(checked),
            hints,
        )
    }

    fn picker_title(&self) -> String {
        format!("Choose what to install from {}", self.subject)
    }

    fn picker_lines(&self, inner: usize, checked: &[bool], focus: usize) -> PickerView {
        super::selector::picker_lines(
            Theme {
                width: inner,
                ..*self.theme
            },
            &self.rows,
            checked,
            focus,
        )
        .expect("writing picker rows to a Vec cannot fail")
    }

    fn picker_rows(&self) -> usize {
        self.rows.len()
    }

    fn left_out_labels(&self, checked: &[bool]) -> Vec<String> {
        self.excluded(checked)
            .iter()
            .map(|row| row.label_in(self.multiple_packages))
            .collect()
    }

    fn selection_is_empty(&self, checked: &[bool]) -> bool {
        let excluded = self.excluded(checked);
        checked.iter().all(|checked| !checked)
            || self
                .needed
                .iter()
                .all(|part| excluded.iter().any(|row| part.excluded_by(&row.key)))
    }
}

/// One choice in the picker, corresponding to a single manifest exclusion.
pub(crate) struct PickRow {
    pub(crate) key: PartKey,
    pub(crate) name: String,
    pub(crate) is_path: bool,
    /// The description says what the part can do and leads the row, with the
    /// name after it. Other rows lead with the name.
    pub(crate) capability_first: bool,
    pub(crate) description: String,
    pub(crate) removes: String,
}

impl PickRow {
    /// What the part can do, then which hook or file it is: `see results
    /// (post_tool_use hook in hooks/hooks.sh)`.
    fn label(&self) -> String {
        match (self.description.is_empty(), self.capability_first) {
            (true, _) => self.name.clone(),
            (false, true) => format!("{} ({})", self.description, self.name),
            (false, false) => format!("{}, {}", self.name, self.description),
        }
    }

    /// The label with the package named first when several packages are listed.
    pub(crate) fn label_in(&self, multiple: bool) -> String {
        if multiple && self.key.package != self.name {
            format!("{}: {}", review_field(&self.key.package), self.label())
        } else {
            self.label()
        }
    }
}

pub(crate) trait GroupPicker {
    /// Checked rows stay installed. Returning None cancels the selection.
    fn pick(&self, rows: &[PickRow], checked: &[bool]) -> Option<Vec<bool>>;

    fn returns_to_question_on_cancel(&self) -> bool {
        false
    }
}

pub(crate) struct LinePicker<'a, I, O> {
    pub(crate) io: &'a RefCell<(I, O)>,
    pub(crate) theme: &'a Theme,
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
                let current = if checked { "" } else { " (currently left out)" };
                let line = format!("{}{current}", row.label_in(multiple));
                write_wrapped_plain(output, self.theme, &line, "", "  ").ok()?;
                if !row.removes.is_empty() {
                    write_wrapped_plain(output, self.theme, &row.removes, "  ", "  ").ok()?;
                }
                write!(output, "  Leave out? [y/N] ").ok()?;
                output.flush().ok()?;
                let choice = prompt::read_choice(input, false)?;
                writeln!(output).ok()?;
                Some(choice != Choice::Yes)
            })
            .collect()
    }
}

pub(super) fn write_wrapped_plain(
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
    confirm_from(&io, theme, needed, skippable, verbose, &picker, false)
}

fn confirm_from(
    io: &RefCell<(impl BufRead, impl Write)>,
    theme: &Theme,
    needed: &[Needed],
    skippable: &[PartKey],
    verbose: bool,
    picker: &dyn GroupPicker,
    keypress: bool,
) -> Answer {
    if write_prompt_lines(&mut io.borrow_mut().1, theme, needed, skippable, verbose).is_err() {
        return Answer::Declined;
    }
    let review = TrustReview::new(theme, needed, skippable, verbose);
    let mut checked = vec![true; review.rows.len()];
    loop {
        let excluded = review.excluded(&checked);
        let (text, yes, no, choose) = review.question_text(&excluded);
        let question = Question {
            text: &text,
            yes,
            no,
            choose,
        };
        let choice = {
            let (input, out) = &mut *io.borrow_mut();
            if writeln!(out).is_err() {
                return Answer::Declined;
            }
            let asked = prompt::ask_choice(input, out, keypress, review.can_choose, |block| {
                if excluded.is_empty() {
                    return prompt::write_question(block, theme, &question);
                }
                prompt::write_question_with_context(block, theme, &question, |block| {
                    let labels = review.left_out_labels(&checked);
                    write_wrapped_plain(
                        block,
                        theme,
                        &format!("Left out: {}", labels.join(", ")),
                        "  ",
                        "    ",
                    )
                })
            });
            match asked {
                Ok(choice) => choice,
                Err(_) => return Answer::Declined,
            }
        };
        match choice {
            Some(Choice::Choose) => {
                let Some(next) = picker
                    .pick(&review.rows, &checked)
                    .filter(|next| next.len() == review.rows.len())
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
                if review.selection_is_empty(&next) {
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
    use crate::output::screen::test_terminal::FakeTerminal;
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
    use std::cell::Cell;

    fn boxed_review(
        keys: &[KeyCode],
        parts: &[Needed],
        skippable: &[PartKey],
        global: bool,
    ) -> (Option<Answer>, String, String) {
        let mut terminal = FakeTerminal::new(
            (100, 24),
            keys.iter()
                .map(|&key| Event::Key(KeyEvent::new(key, KeyModifiers::NONE))),
        );
        let theme = Theme::plain(100);
        let review = TrustReview::new(&theme, parts, skippable, false);
        let mut summary = Vec::new();
        let symbols = Symbols::detect(&|name| match name {
            "TERM" => Some("xterm".into()),
            "LANG" => Some("C.UTF-8".into()),
            _ => None,
        });
        let answer = review.confirm_screen(&mut terminal, &mut summary, symbols, global);
        let writes = terminal.writes.lock().unwrap().concat();
        (
            answer,
            String::from_utf8(writes).unwrap(),
            String::from_utf8(summary).unwrap(),
        )
    }

    #[test]
    fn boxed_trust_accepts_and_declines_with_the_plain_answered_wording() {
        let parts = [mcp_part("serve")];
        let (answer, screen, summary) = boxed_review(&[KeyCode::Char('y')], &parts, &[], false);
        assert_eq!(answer, Some(Answer::Accepted));
        assert!(screen.contains("╭─ Source "));
        assert!(screen.contains("╭─ Decision "));
        assert!(screen.contains("y  yes, install everything"));
        assert_eq!(
            summary,
            concat!(
                "✔ Let demo run this code? · yes\n",
                "  approved  1 MCP server\n",
                "  Full review again: ks info demo --local\n",
            )
        );
        let (answer, _, summary) = boxed_review(&[KeyCode::Esc], &parts, &[], false);
        assert_eq!(answer, Some(Answer::Declined));
        assert_eq!(summary, "✔ Let demo run this code? · no\n");
    }

    #[test]
    fn boxed_trust_repeats_the_question_after_excluding_a_part() {
        let parts = [mcp_part("keep"), mcp_part("omit")];
        let skippable = parts.each_ref().map(Needed::key);
        let (answer, screen, summary) = boxed_review(
            &[
                KeyCode::Char('c'),
                KeyCode::Down,
                KeyCode::Char(' '),
                KeyCode::Enter,
                KeyCode::Char('y'),
            ],
            &parts,
            &skippable,
            true,
        );
        assert_eq!(answer, Some(Answer::Skip(vec![skippable[1].clone()])));
        assert!(screen.contains("Left out: MCP server (omit)"));
        assert!(screen.contains("yes, install the rest"));
        assert!(summary.contains("  approved  1 MCP server\n"));
        assert!(summary.contains("  left out  MCP server (omit)\n"));
        assert!(summary.contains("  Full review again: ks info demo -g --local\n"));
    }

    #[test]
    fn boxed_trust_declines_an_empty_selection_immediately() {
        let parts = [mcp_part("keep"), mcp_part("omit")];
        let skippable = parts.each_ref().map(Needed::key);
        let (answer, _, summary) = boxed_review(
            &[
                KeyCode::Char('c'),
                KeyCode::Char(' '),
                KeyCode::Down,
                KeyCode::Char(' '),
                KeyCode::Enter,
            ],
            &parts,
            &skippable,
            false,
        );
        assert_eq!(answer, Some(Answer::Declined));
        assert_eq!(
            summary,
            "Nothing selected.\n✔ Let demo run this code? · no\n"
        );
    }

    #[test]
    fn boxed_trust_keeps_compact_lock_wording_and_a_multi_package_pointer() {
        let parts = [locked_mcp("beta"), locked_mcp("alpha")];
        let (answer, screen, summary) = boxed_review(&[KeyCode::Char('y')], &parts, &[], false);
        assert_eq!(answer, Some(Answer::Accepted));
        assert!(screen.contains("╭─ What the lock says "));
        assert!(screen.contains("yes, trust this lock here"));
        assert!(!screen.contains("c choose"));
        assert!(summary.contains("  approved  2 MCP servers\n"));
        assert!(summary.contains("ks info beta --local, and the same for each package"));
    }

    #[test]
    fn boxed_trust_falls_back_to_plain_when_terminal_size_is_unreadable() {
        let mut terminal = FakeTerminal::new((100, 24), []);
        terminal.fail_size = true;
        let parts = [mcp_part("serve")];
        let theme = Theme::plain(100);
        let globals = Globals {
            quiet: false,
            verbose: 0,
            json: false,
            locked: false,
            global: false,
            no_sandbox: false,
            color: crate::output::colour::ColorChoice::Never,
        };
        let io = RefCell::new((b"y\n".as_slice(), Vec::new()));
        let answer = TerminalPrompter::new(&globals).confirm_with(
            &mut terminal,
            &io,
            &theme,
            &parts,
            &[],
            PromptFacts {
                symbols: Symbols::detect(&|_| None),
                fullscreen: true,
                checkbox: false,
                keypress: false,
            },
        );
        assert_eq!(answer, Answer::Accepted);
        assert!(terminal.writes.lock().unwrap().is_empty());
        let out = String::from_utf8(io.into_inner().1).unwrap();
        assert!(out.starts_with("Source\n"));
        assert!(out.contains("\nWhat it can do\n"));
    }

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
            false,
        );
        assert_eq!(answer, Answer::Skip(vec![keys[1].clone()]));
    }

    #[test]
    fn a_single_group_does_not_offer_selection() {
        let parts = [mcp_part("omit")];
        let mut out = Vec::new();
        let answer = confirm_lines(
            b"c\ny\n".as_slice(),
            &mut out,
            &Theme::plain(80),
            &parts,
            &[parts[0].key()],
            false,
        );
        assert_eq!(answer, Answer::Declined);
        assert!(
            !String::from_utf8(out)
                .unwrap()
                .contains("choose parts to leave out")
        );
    }

    #[test]
    fn two_groups_offer_selection() {
        let parts = [mcp_part("keep"), mcp_part("omit")];
        let mut out = Vec::new();
        let keys = parts.each_ref().map(Needed::key);
        let answer = confirm_lines(
            b"c\nn\ny\ny\n".as_slice(),
            &mut out,
            &Theme::plain(80),
            &parts,
            &keys,
            false,
        );
        assert_eq!(answer, Answer::Skip(vec![keys[1].clone()]));
        assert!(
            String::from_utf8(out)
                .unwrap()
                .contains("choose parts to leave out")
        );
    }

    fn transcript(parts: &[Needed], verbose: bool, theme: &Theme) -> String {
        let mut out = Vec::new();
        assert_eq!(
            confirm_lines(b"n\n".as_slice(), &mut out, theme, parts, &[], verbose),
            Answer::Declined
        );
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn verbose_expands_a_lock_review_and_recovers_weaker_capabilities() {
        let parts = [locked_mcp("demo")];
        let theme = Theme::plain(80);
        let compact = transcript(&parts, false, &theme);
        assert!(compact.contains("run again with -v"), "{compact}");
        assert!(!compact.contains("ks info"), "{compact}");
        let verbose = transcript(&parts, true, &theme);
        assert!(
            verbose.contains("is a program Claude can call as a tool"),
            "{verbose}"
        );
        assert!(verbose.contains("\nWhat the code does\n"), "{verbose}");
        assert!(!verbose.contains("weaker"), "{verbose}");
    }

    #[test]
    fn lock_and_full_reviews_keep_the_launch_span_on_one_line() {
        for compact in [false, true] {
            let part = Needed::fixture(
                "demo",
                None,
                &["claude"],
                ApprovalKind::Mcp,
                "serve",
                "server --a-very-long-option relative/path",
                crate::sync::trust::Case::Local,
            );
            let part = if compact {
                part.with_lock_match()
            } else {
                part
            };
            let text = transcript(&[part], false, &Theme::plain(32));
            assert!(
                text.lines()
                    .any(|line| line.contains("`server --a-very-long-option relative/path`")),
                "{text}"
            );
        }
    }

    #[test]
    fn script_groups_show_non_plain_argument_lists_by_event() {
        let parts = [
            (
                "session_start",
                r#"sh "${PLUGIN_ROOT}/a.sh" https://example.org/p.sh 'two words'"#,
            ),
            (
                "pre_tool_use",
                r#"sh "${PLUGIN_ROOT}/a.sh" https://example.org/p.sh tip https://example.org/q.sh"#,
            ),
            ("stop", r#"sh "${PLUGIN_ROOT}/a.sh" local check"#),
        ]
        .map(|(event, command)| {
            Needed::fixture(
                "demo",
                None,
                &["claude"],
                ApprovalKind::Hook,
                &format!("hooks/hooks.json:{event}:0:0"),
                command,
                crate::sync::trust::Case::Local,
            )
        });
        let theme = Theme::plain(80);
        for compact in [false, true] {
            let parts = parts.clone().map(|part| {
                if compact {
                    part.with_lock_match()
                } else {
                    part
                }
            });
            let text = transcript(&parts, false, &theme);
            assert!(
                text.contains("session_start arguments: https://example.org/p.sh `two words`"),
                "{text}"
            );
            assert_eq!(
                text.matches("https://example.org/p.sh").count(),
                2,
                "{text}"
            );
            assert!(
                text.contains("pre_tool_use arguments: https://example.org/p.sh tip"),
                "{text}"
            );
            assert!(text.contains("https://example.org/q.sh"), "{text}");
            assert!(!text.contains("local check"), "{text}");
            let verbose = transcript(&parts, true, &theme);
            assert!(verbose.contains("local check"), "{verbose}");
        }
    }

    #[test]
    fn full_review_wraps_the_bold_banner_at_sixty_columns() {
        let part = Needed::fixture(
            "demo",
            None,
            &["claude"],
            ApprovalKind::Hook,
            "hooks/hooks.json:stop:0:0",
            "echo fixture",
            crate::sync::trust::Case::New,
        );
        let text = transcript(&[part], false, &Theme::plain(60));
        assert!(
            text.contains("Runs code on your computer, as you, every time, without\nasking."),
            "{text}"
        );
    }

    #[test]
    fn mixed_powers_counts_scripts_once_and_keeps_leading_dot_names_separate() {
        for compact in [false, true] {
            for missing in [1, 2] {
                let parts = ["a.sh", ".claude/hooks/x.sh", "declared.sh", "a.sh"]
                    .into_iter()
                    .enumerate()
                    .map(|(index, script)| {
                        let part = Needed::fixture(
                            "demo",
                            None,
                            &["claude"],
                            ApprovalKind::Hook,
                            &format!("hooks/hooks.json:pre_tool_use:0:{index}"),
                            &format!(r#"sh "${{PLUGIN_ROOT}}/{script}""#),
                            crate::sync::trust::Case::Local,
                        );
                        let part = if index >= missing && index < 3 {
                            part.with_powers(knacksack_index::powers::PowerTable::canonical(
                                &["./".into()],
                                &[],
                                &[],
                                &[],
                                &[],
                            ))
                        } else {
                            part
                        };
                        if compact {
                            part.with_lock_match()
                        } else {
                            part
                        }
                    })
                    .collect::<Vec<_>>();
                let text = transcript(&parts, false, &Theme::plain(45));
                let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
                let expected = if missing == 1 {
                    "1 of 3 scripts declares nothing: a.sh"
                } else {
                    "2 of 3 scripts declare nothing: a.sh, .claude/hooks/x.sh"
                };
                assert!(words.contains(expected), "{text}");
            }
        }
    }

    #[test]
    fn findings_close_the_code_block_above_the_confirmation() {
        for part in [mcp_part("serve"), locked_mcp("demo")] {
            let text = transcript(&[part], false, &Theme::plain(80));
            let (_, block) = text.split_once("\nWhat the code does\n").unwrap();
            let (findings, _) = block.split_once("\n? ").unwrap();
            assert!(
                findings.trim_end().ends_with("ks cannot verify this code."),
                "{text}"
            );
        }
    }

    #[test]
    fn unknown_handlers_warn_by_default_in_bold_yellow() {
        let part = Needed::fixture(
            "demo",
            None,
            &["claude"],
            ApprovalKind::Hook,
            "hooks/hooks.json:pre_tool_use:0:0",
            "hook type not a command: unknown_handler",
            crate::sync::trust::Case::New,
        );
        let warning = "a handler type ks does not know, so it cannot say what this does";
        for theme in [Theme::plain(80), Theme::coloured(80)] {
            let text = transcript(std::slice::from_ref(&part), false, &theme);
            assert!(
                text.contains(&*theme.paint(Theme::strong(), warning)),
                "{text}"
            );
        }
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

    fn locked_mcp(name: &str) -> Needed {
        use crate::sync::trust::Case;
        Needed::fixture(
            name,
            Some("1.0.0"),
            &["claude"],
            ApprovalKind::Mcp,
            "serve",
            "server",
            Case::Local,
        )
        .with_lock_match()
    }

    #[test]
    fn lock_review_uses_one_compact_question_for_local_approval() {
        let parts = [locked_mcp("demo"), locked_mcp("second")];
        for width in [80, 100] {
            for theme in [Theme::plain(width), Theme::coloured(width)] {
                for count in 1..=2 {
                    let mut out = Vec::new();
                    let keys = parts[..count].iter().map(Needed::key).collect::<Vec<_>>();
                    let answer = confirm_lines(
                        b"n\n".as_slice(),
                        &mut out,
                        &theme,
                        &parts[..count],
                        &keys,
                        false,
                    );
                    assert_eq!(answer, Answer::Declined);
                    let text = String::from_utf8(out).unwrap();
                    let list = if count == 1 {
                        "demo, which runs"
                    } else {
                        "2 packages that run"
                    };
                    let intro =
                        format!("ks.lock lists {list} code on your computer, as you, every time,");
                    let bold = |text: &str| theme.paint(Theme::bold(), text);
                    let verification = "The files match the lock. That does not mean anyone you know reviewed the code,";
                    let mut expected = if width == 80 {
                        format!(
                            "{}\n  {}\n{verification}\n  or that it is safe.\n",
                            bold(&intro),
                            bold("without asking.")
                        )
                    } else {
                        format!(
                            "{}\n{verification} or that it is safe.\n",
                            bold(&format!("{intro} without asking."))
                        )
                    };
                    expected.insert_str(0, &format!("{}\n", bold("What the lock says")));
                    for part in &parts[..count] {
                        let name = &part.package;
                        let path = format!("path+{name}");
                        expected.push_str(&format!(
                            "\n{}\n{} 1.0.0   matches ks.lock\n  from {}\n\n{}\n  {}  {}\n    {}: run again with -v\n    runs `server`\n  {}\n\n{}\n{}. The publisher does not say, and nothing limits it yet.\nks cannot verify this code.\n",
                            bold("Source"),
                            bold(name),
                            theme.paint(Theme::path(), &path),
                            bold("What it can do"),
                            theme.paint(Theme::path(), "serve"),
                            bold("1 MCP server"),
                            bold("and 1 weaker"),
                            theme.paint(Theme::dim(), "For all capabilities, events and arguments, run again with -v."),
                            bold("What the code does"),
                            theme.paint(Theme::undeclared(), "Not declared"),
                        ));
                    }
                    let name = if count == 1 {
                        "demo"
                    } else {
                        "these 2 packages"
                    };
                    let question = format!("Let {name} run this code on this machine?");
                    expected.push_str(&format!(
                        "\n{} {}\n  {}  yes, trust this lock here\n  {}  no, trust none of them {}\n",
                        theme.paint(Theme::strong(), "?"),
                        bold(&question),
                        theme.paint(Theme::key_yes(), "y"),
                        theme.paint(Theme::key_no(), "n"),
                        bold("(default, same as Enter)"),
                    ));
                    let (screen, answered) =
                        text.rsplit_once('\n').unwrap().0.rsplit_once('\n').unwrap();
                    assert_eq!(format!("{screen}\n"), expected);
                    assert!(answered.ends_with(&*theme.paint(Theme::path(), "no")));
                }
            }
        }
    }

    #[test]
    fn lock_review_shows_all_strong_capabilities_on_a_row_with_weaker_ones() {
        use crate::sync::trust::Case;
        let parts = [
            "session_start",
            "pre_tool_use",
            "permission_request",
            "notification",
        ]
        .map(|event| {
            Needed::fixture(
                "demo",
                Some("1.0.0"),
                if event == "notification" {
                    &["claude"]
                } else {
                    &["claude", "codex"]
                },
                ApprovalKind::Hook,
                &format!("hooks/hooks.json:{event}:0:0"),
                r#"sh "${CLAUDE_PLUGIN_ROOT}/script.sh""#,
                Case::Local,
            )
            .with_lock_match()
        });
        let mut output = Vec::new();
        assert_eq!(
            confirm_lines(
                b"y\n".as_slice(),
                &mut output,
                &Theme::plain(100),
                &parts,
                &[],
                false
            ),
            Answer::Accepted
        );
        let text = String::from_utf8(output).unwrap();
        let flattened = text.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(flattened.contains("script.sh 4 hooks"), "{text}");
        assert!(
            flattened.contains("and 2 weaker: run again with -v"),
            "{text}"
        );
        for phrase in [
            "Claude Code: runs at session start, can add hidden text Claude reads, and make later shell commands start with code it chooses",
            "Claude Code: can rewrite, block or approve Claude's actions before they run, without asking you",
            "Claude Code: can answer permission prompts for you, and change your permission rules and mode",
            "Codex: can rewrite or block Codex's actions before they run",
            "Codex: can answer approval prompts for you",
        ] {
            assert!(flattened.contains(phrase), "{text}");
        }
        assert!(!text.contains("sees notifications"));
    }

    #[test]
    fn mixed_review_answers_once_and_keeps_the_full_review_for_new_code() {
        let locked = locked_mcp("demo");
        let fresh = Needed::fixture(
            "new",
            None,
            &["claude"],
            ApprovalKind::Mcp,
            "serve",
            "server",
            crate::sync::trust::Case::New,
        );
        let mut out = Vec::new();
        let answer = confirm_lines(
            b"y\n".as_slice(),
            &mut out,
            &Theme::plain(80),
            &[locked, fresh],
            &[],
            false,
        );
        assert_eq!(answer, Answer::Accepted);
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("demo 1.0.0   matches ks.lock\n"), "{text}");
        assert!(text.contains("new (untagged)   new source\n"), "{text}");
        assert_eq!(text.matches("\n? ").count(), 1, "{text}");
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
        assert!(out.contains("  Left out: MCP server (omit)"));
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
        assert!(output.contains("leaves out the session_start hook in second"));
        assert!(!output.contains("also leaves out"));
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
        assert!(output.contains("hook in first) (currently left out)"));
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
            out.contains("\nWhat the code does\n1 of 2 parts declares nothing: demo-mcp."),
            "{out}"
        );
        assert!(out.contains("\nks cannot verify this code.\n"), "{out}");
    }

    #[test]
    fn review_fields_strip_invisible_separators_and_bound_large_commands() {
        assert_eq!(review_field("raw\u{a0}name\u{2800}"), "rawname");
        let display = review_field(&"x".repeat(1_000_000));
        assert!(display.ends_with("(999744 more characters)"));
        assert!(display.len() < 300);
    }
}
