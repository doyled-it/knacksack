use std::io::{self, Write};
use std::time::Duration;

use anstyle::Style;

use super::diagnostic::render_entry;
use super::theme::Theme;

pub struct Status {
    verb: String,
    summary: Option<String>,
    count: Option<(usize, String)>,
    plural: Option<String>,
    suffix: Option<String>,
    elapsed: Option<Duration>,
    detail: Option<String>,
    next: Option<String>,
    dimmed: bool,
}

impl Status {
    pub fn new(verb: impl Into<String>) -> Self {
        Self {
            verb: verb.into(),
            summary: None,
            count: None,
            plural: None,
            suffix: None,
            elapsed: None,
            detail: None,
            next: None,
            dimmed: false,
        }
    }

    pub(crate) fn resolution(count: usize, elapsed: Duration) -> Self {
        let mut status = Self::new("Resolved")
            .count(count, "package")
            .elapsed(elapsed);
        status.dimmed = true;
        status
    }

    pub fn summary(mut self, summary: impl Into<String>) -> Self {
        self.summary = Some(summary.into());
        self
    }

    pub fn count(mut self, count: usize, noun: impl Into<String>) -> Self {
        self.count = Some((count, noun.into()));
        self
    }

    pub fn plural(mut self, plural: impl Into<String>) -> Self {
        self.plural = Some(plural.into());
        self
    }

    pub fn elapsed(mut self, elapsed: Duration) -> Self {
        self.elapsed = Some(elapsed);
        self
    }

    pub fn suffix(mut self, suffix: impl Into<String>) -> Self {
        self.suffix = Some(suffix.into());
        self
    }

    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn next(mut self, next: impl Into<String>) -> Self {
        self.next = Some(next.into());
        self
    }

    pub fn render(&self, out: &mut impl Write, theme: &Theme) -> io::Result<()> {
        let dim = if self.dimmed {
            Theme::dim()
        } else {
            Style::new()
        };
        let verb = if self.dimmed { dim } else { Theme::verb() };
        let label = if self.dimmed {
            format!("{} ", self.verb)
        } else {
            self.verb.clone()
        };
        write!(out, "{}", theme.paint(verb, &label))?;
        if let Some(summary) = &self.summary {
            write!(out, " {summary}")?;
        }
        if let Some((count, noun)) = &self.count {
            let count = match (*count, &self.plural) {
                (1, _) => format!("{count} {noun}"),
                (_, Some(plural)) => format!("{count} {plural}"),
                _ => format!("{count} {noun}s"),
            };
            if self.dimmed && theme.colour {
                write!(
                    out,
                    "{dim}{}{count}{}",
                    Style::new().bold(),
                    dim.render_reset()
                )?;
            } else if self.dimmed {
                write!(out, "{count}")?;
            } else {
                write!(out, " {count}")?;
            }
        }
        if let Some(suffix) = &self.suffix {
            write!(out, "{suffix}")?;
        }
        if let Some(elapsed) = self.elapsed {
            write!(
                out,
                "{}{}",
                theme.paint(dim, " in "),
                theme.paint(Theme::dim(), &format_duration(elapsed))
            )?;
        }
        writeln!(out)?;
        if let Some(detail) = &self.detail {
            writeln!(out, "  {}", theme.paint(Theme::dim(), detail))?;
        }
        if let Some(next) = &self.next {
            render_entry(out, theme, "next", Theme::help_label(), next)?;
        }
        Ok(())
    }
}

fn format_duration(duration: Duration) -> String {
    let micros = duration.as_micros();
    let millis = (micros + 500) / 1_000;
    if millis < 1_000 {
        return format!("{millis}ms");
    }

    let centis = (micros + 5_000) / 10_000;
    if centis < 6_000 {
        return format!("{}.{:02}s", centis / 100, centis % 100);
    }

    // Keep total minutes even for durations over an hour.
    let seconds = duration.as_secs().max(60);
    format!("{}m {:02}s", seconds / 60, seconds % 60)
}

#[cfg(test)]
mod tests {
    use super::{Status, format_duration};
    use crate::output::theme::Theme;
    use std::time::Duration;

    #[test]
    fn resolution_status_matches_the_summary_layout() {
        let status = Status::resolution(1, Duration::from_millis(12));
        assert_eq!(
            rendered(&status, &Theme::plain(80)),
            "Resolved 1 package in 12ms\n"
        );
        assert_eq!(
            rendered(&status, &Theme::coloured(80)),
            "\x1b[2mResolved \x1b[0m\x1b[2m\x1b[1m1 package\x1b[0m\x1b[2m in \x1b[0m\x1b[2m12ms\x1b[0m\n"
        );
    }

    #[test]
    fn status_rendering_is_independent_of_width() {
        let status = Status::new("Resolved")
            .count(14, "package")
            .elapsed(Duration::from_millis(38))
            .detail("looked at 2 package sources");

        for width in [20, 40, 80, 120] {
            assert_eq!(
                rendered(&status, &Theme::plain(width)),
                "Resolved 14 packages in 38ms\n  looked at 2 package sources\n"
            );
            assert_eq!(
                rendered(&status, &Theme::coloured(width)),
                concat!(
                    "\x1b[1m\x1b[32mResolved\x1b[0m 14 packages in \x1b[2m38ms\x1b[0m\n",
                    "  \x1b[2mlooked at 2 package sources\x1b[0m\n"
                )
            );
        }
    }

    #[test]
    fn status_supports_optional_counts_and_irregular_plurals() {
        let theme = Theme::plain(40);
        for (status, expected) in [
            (Status::new("Finished"), "Finished\n"),
            (
                Status::new("Checked").count(0, "package"),
                "Checked 0 packages\n",
            ),
            (
                Status::new("Checked").count(1, "package"),
                "Checked 1 package\n",
            ),
            (
                Status::new("Found").count(2, "entry").plural("entries"),
                "Found 2 entries\n",
            ),
            (
                Status::new("Found").count(1, "entry").plural("entries"),
                "Found 1 entry\n",
            ),
            (
                Status::new("Finished").elapsed(Duration::from_secs(2)),
                "Finished in 2.00s\n",
            ),
        ] {
            assert_eq!(rendered(&status, &theme), expected);
        }
    }

    #[test]
    fn durations_use_milliseconds_seconds_or_minutes() {
        for (micros, expected) in [
            (0, "0ms"),
            (37_499, "37ms"),
            (37_500, "38ms"),
            (999_499, "999ms"),
            (999_500, "1.00s"),
            (999_999, "1.00s"),
            (1_000_000, "1.00s"),
            (1_234_000, "1.23s"),
            (1_236_000, "1.24s"),
            (59_990_000, "59.99s"),
            (59_994_999, "59.99s"),
            (59_995_000, "1m 00s"),
            (59_996_000, "1m 00s"),
            (59_999_999, "1m 00s"),
            (60_000_000, "1m 00s"),
            (64_900_000, "1m 04s"),
            (125_000_000, "2m 05s"),
            (3_599_000_000, "59m 59s"),
            (3_660_000_000, "61m 00s"),
        ] {
            assert_eq!(
                format_duration(Duration::from_micros(micros)),
                expected,
                "{micros} microseconds"
            );
        }
    }

    fn rendered(status: &Status, theme: &Theme) -> String {
        let mut out = Vec::new();
        status.render(&mut out, theme).unwrap();
        String::from_utf8(out).unwrap()
    }
}
