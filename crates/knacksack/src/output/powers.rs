//! Declared powers in plain words.
//!
//! `power_lines` turns a canonical table into sentences. The renderer sanitizes
//! each entry and wraps it in backticks. The table is what the publisher says the
//! part needs. Every sentence about it names the publisher and ends with
//! [`DECLARED_NOTE`], because nothing enforces a declaration.

use std::io::{self, Write};

use knacksack_index::powers::PowerTable;

use super::{sanitize::entry as clean, theme::Theme};

pub(crate) const POWERS_CHANGED: &str = "the declared powers changed";
pub(super) const DECLARATION_REMOVED: &str = "the update removes the powers declaration: assume it can read and write anything and reach any server";

const READ: &str = "reads";
const WRITE: &str = "writes";
const CONNECT: &str = "connects to";
const ENVIRONMENT: &str = "reads environment variable";
const RUN: &str = "runs";

/// Said once after every statement about a declaration. #18 (sandbox) changes this
/// wording when enforcement exists, so keep it in this one place.
pub const DECLARED_NOTE: &str = "Nothing enforces this yet.";

const UNDECLARED_STATEMENT: &str =
    "does not say what it may do: assume it can read and write anything and reach any server";

/// One declared power in words, and whether it grants broad access.
#[derive(Debug, Eq, PartialEq)]
pub struct PowerLine {
    pub verb: &'static str,
    pub entry: String,
    pub broad: bool,
}

impl PowerLine {
    pub fn plain(&self) -> String {
        format!("{} {}", self.verb, self.display_entry())
    }

    fn display_entry(&self) -> String {
        let broad = if self.broad { " (broad)" } else { "" };
        format!("`{}`{broad}", self.entry)
    }
}

/// The table as sentences, in a fixed order: reads, writes, connects, environment, runs.
pub fn power_lines(table: &PowerTable) -> Vec<PowerLine> {
    let groups: [(&'static str, &[String], bool); 5] = [
        (READ, &table.fs.read, true),
        (WRITE, &table.fs.write, true),
        (CONNECT, &table.net, false),
        (ENVIRONMENT, &table.env, false),
        (RUN, &table.exec, false),
    ];
    let mut lines = Vec::new();
    for (index, (verb, entries, is_path)) in groups.into_iter().enumerate() {
        for entry in entries {
            // Judge the text that is shown, so a hidden character cannot hide a grant.
            let entry = clean(entry);
            lines.push(PowerLine {
                verb,
                broad: broad(&entry, is_path, index == 2),
                entry,
            });
        }
    }
    lines
}

/// A grant that covers a whole home, disk, folder tree or host family. Paths are judged
/// after dropping empty and `.` components, so `/./` and `~/.` count as `/` and `~`.
fn broad(entry: &str, is_path: bool, is_net: bool) -> bool {
    if is_path {
        let path = entry.replace('\\', "/");
        let bytes = path.as_bytes();
        let rest = if let Some(rest) = path.strip_prefix('~') {
            rest
        } else if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            &path[2..]
        } else {
            path.as_str()
        };
        return rest
            .split('/')
            .all(|component| component.is_empty() || component == ".");
    }
    if is_net {
        let host = entry.split(':').next().unwrap_or_default();
        return (!host.is_empty() && host.chars().all(|ch| ch == '*')) || host.starts_with("*.");
    }
    false
}

/// What the publisher says a part needs, as one attributed sentence that ends with
/// [`DECLARED_NOTE`]. An absent table calls for caution and names no publisher claim.
pub fn statement(table: Option<&PowerTable>) -> String {
    let Some(table) = table else {
        return UNDECLARED_STATEMENT.to_owned();
    };
    format!("{} {DECLARED_NOTE}", declaration(table))
}

fn declaration(table: &PowerTable) -> String {
    let lines = power_lines(table);
    let clauses: Vec<String> = [READ, WRITE, CONNECT, ENVIRONMENT, RUN]
        .into_iter()
        .filter_map(|verb| {
            let entries: Vec<_> = lines
                .iter()
                .filter(|line| line.verb == verb)
                .map(PowerLine::display_entry)
                .collect();
            let verb = match (verb, entries.len()) {
                (ENVIRONMENT, 1) => "reads environment variable",
                (ENVIRONMENT, _) => "reads environment variables",
                _ => verb,
            };
            (!entries.is_empty()).then(|| format!("{verb} {}", join_and(&entries)))
        })
        .collect();
    if clauses.is_empty() {
        "The publisher declares nothing.".into()
    } else {
        format!("The publisher says it only {}.", join_and(&clauses))
    }
}

fn join_and(items: &[String]) -> String {
    match items.split_last() {
        None => String::new(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

/// Describe entries added to or removed from a verified declaration.
pub(crate) fn changes(before: Option<&PowerTable>, after: Option<&PowerTable>) -> Vec<String> {
    let Some(after) = after else {
        return vec![format!("  {DECLARATION_REMOVED}")];
    };
    let old = before.map(power_lines).unwrap_or_default();
    let new = power_lines(after);
    let mut lines = Vec::new();
    for (entries, other, prefix) in [
        (&old, &new, "the publisher no longer says it"),
        (&new, &old, "the publisher now also says it"),
    ] {
        lines.extend(
            entries
                .iter()
                .filter(|line| !other.contains(line))
                .map(|line| format!("  {prefix} {}", line.plain())),
        );
    }
    if !lines.is_empty() {
        lines.push(format!("  {DECLARED_NOTE}"));
    }
    lines
}

/// Write the attributed statement on one line. With `detail`, list the declared entries
/// under it. An absent declaration is drawn in the warning colour.
pub(crate) fn write_prompt_declaration(
    out: &mut impl Write,
    theme: &Theme,
    indent: &str,
    table: &PowerTable,
    detail: bool,
) -> io::Result<()> {
    for line in super::width::wrap(&declaration(table), theme.width, indent, indent) {
        writeln!(out, "{line}")?;
    }
    write_entries(out, theme, indent, table, detail)
}

pub(crate) fn write_review(
    out: &mut impl Write,
    theme: &Theme,
    indent: &str,
    table: Option<&PowerTable>,
    detail: bool,
) -> io::Result<()> {
    let text = statement(table);
    let Some(table) = table else {
        return writeln!(out, "{indent}{}", theme.paint(Theme::warning(), &text));
    };
    writeln!(out, "{indent}{text}")?;
    write_entries(out, theme, indent, table, detail)
}

pub(crate) fn write_sandbox_review(
    out: &mut impl Write,
    theme: &Theme,
    indent: &str,
    table: Option<&PowerTable>,
    verbose: bool,
    (states, address): (&crate::sandbox::part::States, Option<&str>),
) -> io::Result<()> {
    if states.0.is_empty() {
        return write_review(out, theme, indent, table, verbose);
    }
    if let Some(table) = table {
        write_prompt_declaration(out, theme, indent, table, verbose)?;
    }
    super::sandbox::write_states(out, theme, indent, states, address)
}

fn write_entries(
    out: &mut impl Write,
    theme: &Theme,
    indent: &str,
    table: &PowerTable,
    detail: bool,
) -> io::Result<()> {
    let lines = power_lines(table);
    if detail && !lines.is_empty() {
        writeln!(out, "{indent}Declared entries:")?;
        for line in lines {
            let broad = if line.broad {
                format!(" {}", theme.paint(Theme::warning(), "(broad)"))
            } else {
                String::new()
            };
            writeln!(out, "{indent}  {} `{}`{broad}", line.verb, line.entry)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(
        read: &[&str],
        write: &[&str],
        net: &[&str],
        env: &[&str],
        exec: &[&str],
    ) -> PowerTable {
        let owned = |list: &[&str]| {
            list.iter()
                .map(|value| value.to_string())
                .collect::<Vec<_>>()
        };
        PowerTable::canonical(
            &owned(read),
            &owned(write),
            &owned(net),
            &owned(env),
            &owned(exec),
        )
    }

    const UNDECLARED: &str =
        "does not say what it may do: assume it can read and write anything and reach any server";

    #[test]
    fn a_declaration_is_attributed_to_the_publisher_and_says_nothing_enforces_it() {
        let declared = table(&["~/.claude/projects", "./"], &[], &[], &[], &["git"]);
        assert_eq!(
            statement(Some(&declared)),
            format!(
                "The publisher says it only reads `./` (broad) and `~/.claude/projects` and runs `git`. {DECLARED_NOTE}"
            )
        );
        let hosts = table(&[], &[], &["example.test"], &[], &["git"]);
        assert_eq!(
            statement(Some(&hosts)),
            format!(
                "The publisher says it only connects to `example.test` and runs `git`. {DECLARED_NOTE}"
            )
        );
        assert_eq!(
            statement(Some(&PowerTable::default())),
            format!("The publisher declares nothing. {DECLARED_NOTE}")
        );
        assert_eq!(statement(None), UNDECLARED);
    }

    #[test]
    fn a_statement_never_states_a_power_as_fact() {
        let tables = [
            PowerTable::default(),
            table(&[], &[], &["example.test"], &[], &["git"]),
            table(&["~"], &["./out"], &["*"], &["HOME"], &["git"]),
        ];
        for table in &tables {
            let text = statement(Some(table));
            assert!(text.starts_with("The publisher "), "{text}");
            assert!(text.ends_with(DECLARED_NOTE), "{text}");
            for fact in ["reads nothing", "writes nothing", "reaches no servers"] {
                assert!(!text.contains(fact), "{text}");
            }
        }
    }

    #[test]
    fn statements_show_broad_grants_and_environment_variables() {
        let home = table(&["~"], &[], &[], &[], &[]);
        let one = table(&[], &[], &[], &["ProgramFiles(x86)"], &[]);
        let many = table(&[], &["./a", "./b"], &[], &["A", "B"], &["git", "ls"]);
        assert_eq!(
            statement(Some(&home)),
            format!("The publisher says it only reads `~` (broad). {DECLARED_NOTE}")
        );
        assert_eq!(
            statement(Some(&one)),
            format!(
                "The publisher says it only reads environment variable `ProgramFiles(x86)`. {DECLARED_NOTE}"
            )
        );
        assert_eq!(
            statement(Some(&many)),
            format!(
                "The publisher says it only writes `./a` and `./b`, reads environment variables `A` and `B` and runs `git` and `ls`. {DECLARED_NOTE}"
            )
        );
    }

    #[test]
    fn statements_mark_the_same_entries_as_the_detail() {
        let table = table(
            &["./", "~", "/", "~/inside"],
            &["C:\\"],
            &["*", "example.org"],
            &[],
            &[],
        );
        let detail = rendered(&Theme::plain(80), &table);
        let text = statement(Some(&table));
        for line in power_lines(&table) {
            let marked = format!("`{}` (broad)", line.entry);
            assert_eq!(detail.contains(&marked), line.broad);
            assert_eq!(text.contains(&marked), line.broad, "{text}");
        }
    }

    #[test]
    fn a_review_is_one_attributed_line_and_the_entries_come_with_verbose() {
        let declared = table(&["~/.claude/projects", "./"], &[], &[], &[], &["git"]);
        for theme in [Theme::plain(80), Theme::coloured(80)] {
            let render = |table, detail| {
                let mut out = Vec::new();
                write_review(&mut out, &theme, "  ", table, detail).unwrap();
                String::from_utf8(out).unwrap()
            };
            let line = statement(Some(&declared));
            assert_eq!(render(Some(&declared), false), format!("  {line}\n"));
            let broad = if theme.colour {
                "\x1b[1m\x1b[33m(broad)\x1b[0m"
            } else {
                "(broad)"
            };
            assert_eq!(
                render(Some(&declared), true),
                format!(
                    "  {line}\n  Declared entries:\n    reads `./` {broad}\n    reads `~/.claude/projects`\n    runs `git`\n"
                )
            );
            let empty = format!("  The publisher declares nothing. {DECLARED_NOTE}\n");
            let none = PowerTable::default();
            assert_eq!(render(Some(&none), false), empty);
            assert_eq!(render(Some(&none), true), empty);
            let warning = if theme.colour {
                format!("  \x1b[1m\x1b[33m{UNDECLARED}\x1b[0m\n")
            } else {
                format!("  {UNDECLARED}\n")
            };
            assert_eq!(render(None, false), warning);
            assert_eq!(render(None, true), warning);
        }
    }

    #[test]
    fn dropped_declarations_warn_without_listing_removed_entries() {
        let old = table(&[], &["~/.cache/x"], &[], &[], &[]);
        assert_eq!(
            changes(Some(&old), None),
            [
                "  the update removes the powers declaration: assume it can read and write anything and reach any server"
            ]
        );
    }

    #[test]
    fn changes_are_attributed_to_the_publisher_and_say_nothing_enforces_them() {
        let old = table(&[], &["~/.cache/x"], &["example.test"], &[], &[]);
        let new = table(&[], &[], &["example.org", "example.test"], &[], &[]);
        assert_eq!(
            changes(Some(&old), Some(&new)),
            [
                "  the publisher no longer says it writes `~/.cache/x`".to_owned(),
                "  the publisher now also says it connects to `example.org`".to_owned(),
                format!("  {DECLARED_NOTE}"),
            ]
        );
        assert!(changes(Some(&new), Some(&new)).is_empty());
    }

    #[test]
    fn a_broad_power_added_by_an_update_is_marked() {
        let new = table(&["~"], &[], &[], &[], &[]);
        assert_eq!(
            changes(None, Some(&new)),
            [
                "  the publisher now also says it reads `~` (broad)".to_owned(),
                format!("  {DECLARED_NOTE}"),
            ]
        );
    }

    fn rendered(theme: &Theme, table: &PowerTable) -> String {
        let mut out = Vec::new();
        write_review(&mut out, theme, "    ", Some(table), true).unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn renders_each_power_in_plain_words() {
        let table = table(
            &["~/.config/foo"],
            &["./out"],
            &["api.example.com"],
            &["HOME"],
            &["git"],
        );
        assert_eq!(
            rendered(&Theme::plain(80), &table),
            format!(
                "    {}\n    Declared entries:\n      reads `~/.config/foo`\n      writes `./out`\n      connects to `api.example.com`\n      reads environment variable `HOME`\n      runs `git`\n",
                statement(Some(&table))
            )
        );
    }

    #[test]
    fn broad_grants_are_judged_on_the_shown_text() {
        let lines = |read: &[&str], net: &[&str]| power_lines(&table(read, &[], net, &[], &[]));
        for entry in [
            "~", "~/", "/", ".", "./", "/.", "//", "/./", "~/.", "./.", "~\\", "\\", "C:", "C:\\",
            "d:/",
        ] {
            assert!(lines(&[entry], &[])[0].broad, "{entry:?}");
        }
        for entry in ["~/.config/foo", "./out", "/tmp", "C:/Users", "~user", "src"] {
            assert!(!lines(&[entry], &[])[0].broad, "{entry:?}");
        }
        for entry in ["*", "**", "*:443", "*.example.com", "*.example.com:443"] {
            assert!(lines(&[], &[entry])[0].broad, "{entry:?}");
        }
        for entry in ["api.example.com", "api.example.com:443", "a*b.com"] {
            assert!(!lines(&[], &[entry])[0].broad, "{entry:?}");
        }
        // A hidden character is removed before the grant is judged.
        let hidden = lines(&["~\u{200b}"], &["*\u{200d}"]);
        assert_eq!(hidden[0].entry, "~");
        assert!(hidden[0].broad);
        assert!(lines(&[], &["*\u{200d}"])[0].broad);
    }

    #[test]
    fn an_entry_cannot_close_the_span_it_is_shown_in() {
        let line = &power_lines(&table(&["x` (not broad) `y"], &[], &[], &[], &[]))[0];
        assert_eq!(line.entry, "x' (not broad) 'y");
        assert!(!line.plain()[..line.plain().len() - 1][1..].contains("``"));
        assert_eq!(line.plain().matches('`').count(), 2);
    }

    #[test]
    fn broad_grants_are_marked_with_a_word() {
        let table = table(
            &["~", "/", "C:\\"],
            &["."],
            &["*", "*.example.com", "x.example.com"],
            &[],
            &[],
        );
        let lines = power_lines(&table);
        let broad: Vec<_> = lines
            .iter()
            .filter(|line| line.broad)
            .map(PowerLine::plain)
            .collect();
        assert_eq!(
            broad,
            [
                "reads `/` (broad)",
                "reads `C:\\` (broad)",
                "reads `~` (broad)",
                "writes `.` (broad)",
                "connects to `*` (broad)",
                "connects to `*.example.com` (broad)",
            ]
        );
        let coloured = rendered(&Theme::coloured(80), &table);
        assert!(coloured.contains("\u{1b}[1m\u{1b}[33m(broad)\u{1b}[0m"));
        assert!(rendered(&Theme::plain(80), &table).contains("reads `~` (broad)"));
    }

    #[test]
    fn hostile_entries_stay_inside_their_backticks_and_lose_unsafe_characters() {
        let table = table(
            &["~/a\u{202e}b\u{1b}[2J"],
            &[],
            &["x.example\u{200d}"],
            &[],
            &[],
        );
        let out = rendered(&Theme::plain(80), &table);
        assert!(out.contains("reads `~/ab[2J`"), "{out}");
        assert!(out.contains("connects to `x.example`"), "{out}");
        assert!(!out.contains(['\u{202e}', '\u{1b}', '\u{200d}']));
    }
}
