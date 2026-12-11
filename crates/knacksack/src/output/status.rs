use std::io::{self, Write};
use std::time::Duration;

use super::theme::Theme;

pub struct Status {
    verb: String,
    count: Option<(usize, String)>,
    plural: Option<String>,
    elapsed: Option<Duration>,
    detail: Option<String>,
}

impl Status {
    pub fn new(verb: impl Into<String>) -> Self {
        Self {
            verb: verb.into(),
            count: None,
            plural: None,
            elapsed: None,
            detail: None,
        }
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

    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn render(&self, out: &mut impl Write, theme: &Theme) -> io::Result<()> {
        write!(out, "{}", theme.paint(Theme::verb(), &self.verb))?;
        if let Some((count, noun)) = &self.count {
            match (*count, &self.plural) {
                (1, _) => write!(out, " {count} {noun}")?,
                (_, Some(plural)) => write!(out, " {count} {plural}")?,
                _ => write!(out, " {count} {noun}s")?,
            }
        }
        if let Some(elapsed) = self.elapsed {
            write!(
                out,
                " in {}",
                theme.paint(Theme::dim(), &format_duration(elapsed))
            )?;
        }
        writeln!(out)?;
        if let Some(detail) = &self.detail {
            writeln!(out, "  {}", theme.paint(Theme::dim(), detail))?;
        }
        Ok(())
    }
}

fn format_duration(duration: Duration) -> String {
    let seconds = duration.as_secs();
    match seconds {
        0 => format!("{}ms", (duration.subsec_micros() + 500) / 1000),
        1..60 => format!("{:.2}s", duration.as_secs_f64()),
        _ => format!("{}m {:02}s", seconds / 60, seconds % 60),
    }
}

#[cfg(test)]
mod tests {
    use super::{Status, format_duration};
    use crate::output::theme::Theme;
    use std::time::Duration;

    #[test]
    fn status_rendering_is_independent_of_width() {
        let status = Status::new("Resolved")
            .count(14, "package")
            .elapsed(Duration::from_millis(38))
            .detail("looked at 2 sources");

        for width in [40, 80, 120] {
            assert_eq!(
                rendered(&status, &Theme::plain(width)),
                "Resolved 14 packages in 38ms\n  looked at 2 sources\n"
            );
            assert_eq!(
                rendered(&status, &Theme::coloured(width)),
                concat!(
                    "\x1b[1m\x1b[32mResolved\x1b[0m 14 packages in \x1b[2m38ms\x1b[0m\n",
                    "  \x1b[2mlooked at 2 sources\x1b[0m\n"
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
            (999_500, "1000ms"),
            (1_000_000, "1.00s"),
            (1_234_000, "1.23s"),
            (1_236_000, "1.24s"),
            (59_990_000, "59.99s"),
            (60_000_000, "1m 00s"),
            (64_900_000, "1m 04s"),
            (125_000_000, "2m 05s"),
        ] {
            assert_eq!(format_duration(Duration::from_micros(micros)), expected);
        }
    }

    fn rendered(status: &Status, theme: &Theme) -> String {
        let mut out = Vec::new();
        status.render(&mut out, theme).unwrap();
        String::from_utf8(out).unwrap()
    }
}
