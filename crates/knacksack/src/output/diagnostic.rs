use std::io::{self, Write};

use anstyle::Style;

use super::theme::Theme;
use super::width::{wrap, wrap_width};
use crate::ExitCode;

pub struct Diagnostic {
    pub headline: String,
    pub causes: Vec<String>,
    pub help: Vec<String>,
    pub code: ExitCode,
}

impl Diagnostic {
    pub fn new(headline: impl Into<String>, code: ExitCode) -> Self {
        Self {
            headline: headline.into(),
            causes: Vec::new(),
            help: Vec::new(),
            code,
        }
    }

    pub fn warning(headline: impl Into<String>) -> Self {
        Self::new(headline, ExitCode::Success)
    }

    pub fn cause(mut self, cause: impl Into<String>) -> Self {
        self.causes.push(cause.into());
        self
    }

    pub fn help(mut self, help: impl Into<String>) -> Self {
        self.help.push(help.into());
        self
    }

    pub fn not_implemented(path: &str) -> Self {
        Self::new(
            format!("`ks {path}` is not implemented yet"),
            ExitCode::NotImplemented,
        )
        .cause("this command is planned for v1 and has no behaviour yet")
        .help("follow progress at https://github.com/doyled-it/knacksack/issues")
    }

    pub fn render(&self, out: &mut impl Write, theme: &Theme) -> io::Result<()> {
        let label = if self.code == ExitCode::Success {
            theme.paint(Theme::warning(), "warning")
        } else {
            theme.paint(Theme::error_label(), "error")
        };
        writeln!(out, "{label}: {}", self.headline)?;
        for cause in &self.causes {
            render_entry(out, theme, "cause", Style::new(), cause)?;
        }
        for help in &self.help {
            render_entry(out, theme, "help", Theme::help_label(), help)?;
        }
        Ok(())
    }
}

pub(super) fn render_entry(
    out: &mut impl Write,
    theme: &Theme,
    label: &str,
    style: Style,
    text: &str,
) -> io::Result<()> {
    let indent = " ".repeat(label.len() + 4);
    let lines = wrap(text, wrap_width(theme.width), &indent, &indent);
    let mut lines = lines.iter();
    write!(out, "  {}:", theme.paint(style, label))?;
    if let Some(first) = lines.next() {
        write!(out, " {}", first.trim_start())?;
    }
    writeln!(out)?;
    for line in lines {
        writeln!(out, "{line}")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::Diagnostic;
    use crate::ExitCode;
    use crate::output::theme::Theme;

    #[test]
    fn diagnostic_wraps_causes_and_help_and_keeps_its_headline_intact() {
        let headline = "no package named `superpowers` in any source";
        let text = "123456789";
        let long_help = [text; 12].join(" ");
        let diagnostic = Diagnostic::new(headline, ExitCode::Failure)
            .cause("looked in 2 sources: the doyled-it marketplace and the registry")
            .cause("another cause")
            .help(&long_help)
            .help("check the source names");

        for (width, causes, help_words) in [
            (
                40,
                "looked in 2 sources: the\n         doyled-it marketplace and the\n         registry",
                &[3, 3, 3, 3][..],
            ),
            (
                80,
                "looked in 2 sources: the doyled-it marketplace and the registry",
                &[7, 5][..],
            ),
            (
                120,
                "looked in 2 sources: the doyled-it marketplace and the registry",
                &[9, 3][..],
            ),
        ] {
            let mut lines = help_words.iter().map(|&count| vec![text; count].join(" "));
            let help = lines.next().unwrap();
            let rest = lines
                .map(|line| format!("        {line}\n"))
                .collect::<String>();
            assert_eq!(
                rendered(&diagnostic, &Theme::plain(width)),
                format!(
                    "error: {headline}\n  cause: {causes}\n  cause: another cause\n  help: {help}\n{rest}  help: check the source names\n"
                )
            );
            assert_eq!(
                rendered(&diagnostic, &Theme::coloured(width)),
                format!(
                    concat!(
                        "\x1b[1m\x1b[31merror\x1b[0m: {}\n",
                        "  cause: {}\n  cause: another cause\n",
                        "  \x1b[1m\x1b[36mhelp\x1b[0m: {}\n{}",
                        "  \x1b[1m\x1b[36mhelp\x1b[0m: check the source names\n"
                    ),
                    headline, causes, help, rest
                )
            );
        }
    }

    #[test]
    fn diagnostic_supports_a_headline_without_cause_or_help() {
        let diagnostic = Diagnostic::new("something failed", ExitCode::Failure);
        assert_eq!(
            rendered(&diagnostic, &Theme::plain(80)),
            "error: something failed\n"
        );
    }

    #[test]
    fn warning_uses_the_yellow_label_and_wraps_cause_and_help() {
        let warning = Diagnostic::warning("check the plugin")
            .cause("this plugin has ignored parts")
            .help("choose a different agent");
        assert_eq!(
            rendered(&warning, &Theme::plain(20)),
            "warning: check the plugin\n  cause: this plugin\n         has ignored\n         parts\n  help: choose a\n        different\n        agent\n"
        );
        assert_eq!(
            rendered(&warning, &Theme::coloured(80)),
            "\x1b[1m\x1b[33mwarning\x1b[0m: check the plugin\n  cause: this plugin has ignored parts\n  \x1b[1m\x1b[36mhelp\x1b[0m: choose a different agent\n"
        );
    }

    fn rendered(diagnostic: &Diagnostic, theme: &Theme) -> String {
        let mut out = Vec::new();
        diagnostic.render(&mut out, theme).unwrap();
        String::from_utf8(out).unwrap()
    }
}
