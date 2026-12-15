//! Declared powers in plain words.
//!
//! `power_lines` is a pure function from the canonical table to sentences, so the
//! install prompt (#17) can reuse it. Entries are shown inside backticks so they cannot
//! pose as the sentence around them, and they are sanitized here, at the output
//! boundary. Nothing here says a power is enforced: until the sandbox exists the table
//! is only what the publisher declared.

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

/// Said once above every table. #18 (sandbox) changes this wording when enforcement
/// exists, so keep it in this one place.
pub const DECLARED_NOTE: &str = "set by the publisher, not enforced";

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

/// Describe the publisher's declaration in one line. An absent table calls for caution.
pub fn summary(table: Option<&PowerTable>) -> String {
    let Some(table) = table else {
        return "does not say what it may do: assume it can read and write anything and reach any server".to_owned();
    };
    let lines = power_lines(table);
    [
        (READ, READ, "reads nothing"),
        (WRITE, WRITE, "writes nothing"),
        (CONNECT, CONNECT, "reaches no servers"),
        (
            ENVIRONMENT,
            "reads environment variables",
            "reads no environment variables",
        ),
        (RUN, "starts only", "does not name a program it starts"),
    ]
    .into_iter()
    .map(|(verb, prefix, empty)| {
        let entries: Vec<_> = lines
            .iter()
            .filter(|line| line.verb == verb)
            .map(PowerLine::display_entry)
            .collect();
        match entries.split_last() {
            None => empty.to_owned(),
            Some((last, [])) => format!("{prefix} {last}"),
            Some((last, rest)) => format!("{prefix} {} and {last}", rest.join(", ")),
        }
    })
    .collect::<Vec<_>>()
    .join(", ")
}

/// Describe entries added to or removed from a verified declaration.
pub(crate) fn changes(before: Option<&PowerTable>, after: Option<&PowerTable>) -> Vec<String> {
    let Some(after) = after else {
        return vec![format!("  {DECLARATION_REMOVED}")];
    };
    let old = before.map(power_lines).unwrap_or_default();
    let new = power_lines(after);
    let mut lines = Vec::new();
    for (entries, other, prefix) in [(&old, &new, "no longer"), (&new, &old, "now also")] {
        lines.extend(
            entries
                .iter()
                .filter(|line| !other.contains(line))
                .map(|line| format!("  {prefix} {}", line.plain())),
        );
    }
    lines
}

/// Write the summary and optionally the full declaration below it.
pub(crate) fn write_review(
    out: &mut impl Write,
    theme: &Theme,
    indent: &str,
    table: Option<&PowerTable>,
    detail: bool,
) -> io::Result<()> {
    let summary = summary(table);
    match table {
        Some(table) if detail => {
            writeln!(out, "{indent}{summary}")?;
            write_powers(out, theme, indent, table)
        }
        Some(_) => writeln!(out, "{indent}{summary} ({DECLARED_NOTE})"),
        None => writeln!(out, "{indent}{}", theme.paint(Theme::warning(), &summary)),
    }
}

/// Write the table under an executable line, each line indented by `indent`.
pub fn write_powers(
    out: &mut impl Write,
    theme: &Theme,
    indent: &str,
    table: &PowerTable,
) -> io::Result<()> {
    let lines = power_lines(table);
    let (contents, end) = if lines.is_empty() {
        (" an empty powers table", "")
    } else {
        ("", ":")
    };
    writeln!(out, "{indent}declares{contents} ({DECLARED_NOTE}){end}")?;
    for line in lines {
        let broad = if line.broad {
            format!(" {}", theme.paint(Theme::warning(), "(broad)"))
        } else {
            String::new()
        };
        writeln!(out, "{indent}  {} `{}`{broad}", line.verb, line.entry)?;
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

    #[test]
    fn summary_describes_declared_and_undeclared_powers() {
        let declared = table(&["~/.claude/projects", "./"], &[], &[], &[], &["git"]);
        let expected = "reads `./` (broad) and `~/.claude/projects`, writes nothing, reaches no servers, reads no environment variables, starts only `git`";
        let undeclared = "does not say what it may do: assume it can read and write anything and reach any server";
        assert_eq!(summary(Some(&declared)), expected);
        assert_eq!(summary(None), undeclared);
        for theme in [Theme::plain(80), Theme::coloured(80)] {
            let render = |table| {
                let mut out = Vec::new();
                write_review(&mut out, &theme, "  ", table, false).unwrap();
                String::from_utf8(out).unwrap()
            };
            assert_eq!(
                render(Some(&declared)),
                format!("  {expected} (set by the publisher, not enforced)\n")
            );
            let warning = if theme.colour {
                format!("  \x1b[1m\x1b[33m{undeclared}\x1b[0m\n")
            } else {
                format!("  {undeclared}\n")
            };
            assert_eq!(render(None), warning);
        }
    }

    #[test]
    fn summaries_show_empty_tables_broad_home_and_environment_variables() {
        let home = table(&["~"], &[], &[], &[], &[]);
        let env = table(&[], &[], &[], &["ProgramFiles(x86)"], &[]);
        assert_eq!(
            summary(Some(&PowerTable::default())),
            "reads nothing, writes nothing, reaches no servers, reads no environment variables, does not name a program it starts"
        );
        assert_eq!(
            summary(Some(&home)),
            "reads `~` (broad), writes nothing, reaches no servers, reads no environment variables, does not name a program it starts"
        );
        assert_eq!(
            summary(Some(&env)),
            "reads nothing, writes nothing, reaches no servers, reads environment variables `ProgramFiles(x86)`, does not name a program it starts"
        );
    }

    #[test]
    fn summaries_mark_the_same_entries_as_the_detail() {
        let table = table(
            &["./", "~", "/", "~/inside"],
            &["C:\\"],
            &["*", "example.org"],
            &[],
            &[],
        );
        let detail = rendered(&Theme::plain(80), &table);
        let text = summary(Some(&table));
        for line in power_lines(&table) {
            let marked = format!("`{}` (broad)", line.entry);
            assert_eq!(detail.contains(&marked), line.broad);
            assert_eq!(text.contains(&marked), line.broad, "{text}");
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
    fn a_broad_power_added_by_an_update_is_marked() {
        let new = table(&["~"], &[], &[], &[], &[]);
        assert_eq!(changes(None, Some(&new)), ["  now also reads `~` (broad)"]);
    }

    fn rendered(theme: &Theme, table: &PowerTable) -> String {
        let mut out = Vec::new();
        write_powers(&mut out, theme, "    ", table).unwrap();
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
            "    declares (set by the publisher, not enforced):\n      reads `~/.config/foo`\n      writes `./out`\n      connects to `api.example.com`\n      reads environment variable `HOME`\n      runs `git`\n"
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
    fn an_empty_table_says_so_without_claiming_safety() {
        assert_eq!(
            rendered(&Theme::plain(80), &PowerTable::default()),
            "    declares an empty powers table (set by the publisher, not enforced)\n"
        );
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
