//! Manifest validation and actionable diagnostics.

use std::{fmt, ops::Range};

use semver::VersionReq;
use toml::Table;

use super::{Dependency, DependencySpec, Manifest, Powers};
use crate::{ExitCode, output::diagnostic::Diagnostic};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ManifestProblem {
    pub table: String,
    pub headline: String,
    pub cause: String,
    pub help: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ManifestError {
    pub problems: Vec<ManifestProblem>,
}

impl ManifestError {
    fn finish(self) -> Result<(), Self> {
        if self.problems.is_empty() {
            Ok(())
        } else {
            Err(self)
        }
    }

    fn push(
        &mut self,
        table: &str,
        headline: &str,
        cause: impl Into<String>,
        help: impl Into<String>,
    ) {
        self.problems.push(ManifestProblem {
            table: table.to_owned(),
            headline: headline.to_owned(),
            cause: cause.into(),
            help: help.into(),
        });
    }

    pub(super) fn toml(text: &str, message: &str, span: Option<Range<usize>>) -> Self {
        let location = span.and_then(|span| text.get(..span.start)).map(|prefix| {
            let line = prefix.bytes().filter(|&byte| byte == b'\n').count() + 1;
            let column = prefix
                .rsplit('\n')
                .next()
                .unwrap_or_default()
                .chars()
                .count()
                + 1;
            format!(" at line {line}, column {column}")
        });
        let mut error = Self {
            problems: Vec::new(),
        };
        error.push(
            "ks.toml",
            "invalid TOML manifest",
            format!(
                "{}{message}",
                location.map_or_else(String::new, |loc| format!("TOML error{loc}: "))
            ),
            "correct the indicated value or key in ks.toml",
        );
        error
    }
}

impl fmt::Display for ManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid ks.toml manifest")?;
        for problem in &self.problems {
            write!(
                f,
                "\n{}: {}: {}",
                problem.table, problem.headline, problem.cause
            )?;
        }
        Ok(())
    }
}

impl std::error::Error for ManifestError {}

impl From<ManifestError> for Diagnostic {
    fn from(error: ManifestError) -> Self {
        let mut diagnostic = Self::new("invalid ks.toml manifest", ExitCode::Failure);
        for problem in error.problems {
            diagnostic = diagnostic
                .cause(format!(
                    "{}: {}: {}",
                    problem.table, problem.headline, problem.cause
                ))
                .help(problem.help);
        }
        diagnostic
    }
}

impl Manifest {
    /// Check semantic rules on a deserialized or manually constructed manifest.
    pub fn validate(&self) -> Result<(), ManifestError> {
        let mut error = ManifestError {
            problems: Vec::new(),
        };
        if let Some(package) = &self.package
            && !valid_package_name(&package.name)
        {
            error.push(
                "package",
                "invalid package name",
                format!("`{}` does not match `[a-z0-9][a-z0-9._-]*`", package.name),
                "use 1 to 64 characters starting with a lowercase ASCII letter or digit",
            );
        }
        for (name, dependency) in &self.dependencies {
            if let Dependency::Table(spec) = dependency {
                validate_dependency(&format!("dependencies.{name}"), spec, &mut error);
            }
        }
        for (section, powers) in [("hooks", &self.hooks), ("mcp", &self.mcp)] {
            for (name, power) in powers {
                validate_powers(&format!("{section}.{name}"), power, &mut error);
            }
        }
        error.finish()
    }
}

fn valid_package_name(name: &str) -> bool {
    let alphanumeric = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    name.len() <= 64
        && name.bytes().next().is_some_and(alphanumeric)
        && name
            .bytes()
            .all(|byte| alphanumeric(byte) || b"._-".contains(&byte))
}

fn validate_dependency(table: &str, spec: &DependencySpec, error: &mut ManifestError) {
    let sources = [&spec.git, &spec.marketplace, &spec.path];
    if sources.iter().filter(|source| source.is_some()).count() > 1 {
        error.push(
            table,
            "conflicting dependency sources",
            "only one of `git`, `marketplace`, and `path` can be set",
            "keep the source you want to use and remove the others",
        );
    }
    let pins = [&spec.rev, &spec.branch, &spec.tag]
        .iter()
        .filter(|pin| pin.is_some())
        .count();
    if pins > 1 {
        error.push(
            table,
            "conflicting dependency pins",
            "only one of `rev`, `branch`, and `tag` can be set",
            "keep the pin you want to use and remove the others",
        );
    }
    let git = spec.git.is_some();
    if pins != 0 && !git && spec.marketplace.is_none() {
        error.push(
            table,
            "dependency pin requires a remote source",
            "`rev`, `branch`, and `tag` require `git` or `marketplace`",
            "remove the pin or use a `git` or `marketplace` source",
        );
    }
    if spec.subdir.is_some() && !git {
        error.push(
            table,
            "dependency subdirectory requires a git source",
            "`subdir` requires `git`",
            "remove `subdir` or use a `git` source",
        );
    }
    if git
        && pins != 0
        && spec
            .version
            .as_ref()
            .is_some_and(|req| req != &VersionReq::STAR)
    {
        error.push(
            table,
            "conflicting git version and pin",
            "a pinned git dependency can only use `version = \"*\"`",
            "remove the pin or change the version to `*`",
        );
    }
    for entry in &spec.without {
        if !valid_without(entry) {
            error.push(table, "invalid `without` entry", format!("`{entry}` is not a valid selector"),
                "use `hooks`, `agents`, `commands`, `skills/<name>`, `mcp:<name>`, or `hooks:<name>`");
        }
    }
}

fn valid_without(entry: &str) -> bool {
    matches!(entry, "hooks" | "agents" | "commands")
        || ["skills/", "mcp:", "hooks:"]
            .into_iter()
            .filter_map(|prefix| entry.strip_prefix(prefix))
            .any(|name| {
                !name.is_empty()
                    && !matches!(name, "." | "..")
                    && !name.chars().any(|c| {
                        c.is_whitespace() || c.is_control() || matches!(c, '/' | '\\' | ':')
                    })
            })
}

fn validate_powers(table: &str, powers: &Powers, error: &mut ManifestError) {
    for (field, entries) in [
        ("fs.read", &powers.fs.read),
        ("fs.write", &powers.fs.write),
        ("net", &powers.net),
        ("env", &powers.env),
        ("exec", &powers.exec),
    ] {
        for (index, entry) in entries.iter().enumerate() {
            if entry.trim().is_empty() {
                error.push(
                    table,
                    "empty powers entry",
                    format!("entry {} in `{field}` is blank", index + 1),
                    "use a non-empty string or remove the entry",
                );
            } else if field.starts_with("fs.") && !valid_powers_path(entry) {
                error.push(table, "invalid filesystem powers path", format!("`{entry}` in `{field}` is not a rooted path or contains a parent component"),
                    "start the path with `~`, `/`, `./`, `.\\`, or a drive letter and omit `..` components");
            }
        }
    }
}

fn valid_powers_path(path: &str) -> bool {
    let rooted = path.starts_with(['~', '/'])
        || path.starts_with("./")
        || path.starts_with(".\\")
        || matches!(path.as_bytes(), [drive, b':', ..] if drive.is_ascii_alphabetic());
    rooted && !path.split(['/', '\\']).any(|component| component == "..")
}

pub(super) fn check_unknown_keys(document: &Table) -> Result<(), ManifestError> {
    let mut error = ManifestError {
        problems: Vec::new(),
    };
    check_fields(
        "ks.toml",
        document,
        &["package", "dependencies", "agents", "hooks", "mcp"],
        &mut error,
    );
    if let Some(package) = document.get("package").and_then(toml::Value::as_table) {
        check_fields(
            "package",
            package,
            &["name", "version", "description", "license", "agents"],
            &mut error,
        );
    }
    if let Some(dependencies) = document.get("dependencies").and_then(toml::Value::as_table) {
        for (name, spec) in dependencies {
            if let Some(spec) = spec.as_table() {
                check_fields(
                    &format!("dependencies.{name}"),
                    spec,
                    &[
                        "version",
                        "git",
                        "subdir",
                        "marketplace",
                        "path",
                        "rev",
                        "branch",
                        "tag",
                        "without",
                        "agents",
                    ],
                    &mut error,
                );
            }
        }
    }
    for section in ["hooks", "mcp"] {
        if let Some(powers) = document.get(section).and_then(toml::Value::as_table) {
            for (id, power) in powers {
                if let Some(power) = power.as_table() {
                    let table = format!("{section}.{id}");
                    check_fields(&table, power, &["fs", "net", "env", "exec"], &mut error);
                    if let Some(fs) = power.get("fs").and_then(toml::Value::as_table) {
                        check_fields(&format!("{table}.fs"), fs, &["read", "write"], &mut error);
                    }
                }
            }
        }
    }
    error.finish()
}

fn check_fields(table: &str, values: &Table, known: &[&str], error: &mut ManifestError) {
    for key in values.keys().filter(|key| !known.contains(&key.as_str())) {
        let suggestion = known
            .iter()
            .map(|name| (edit_distance(key, name), name))
            .filter(|(distance, _)| *distance <= 2)
            .min();
        let help = match suggestion {
            Some((_, name)) => format!("did you mean `{name}`?"),
            None => format!("remove `{key}` or use one of: {}", known.join(", ")),
        };
        error.push(
            table,
            "unknown manifest key",
            format!("`{key}` is not allowed in `{table}`"),
            help,
        );
    }
}

fn edit_distance(left: &str, right: &str) -> usize {
    let mut row: Vec<_> = (0..=right.len()).collect();
    for (i, a) in left.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, b) in right.chars().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (diagonal + usize::from(a != b)).min(1 + above.min(row[j]));
            diagonal = above;
        }
    }
    row[right.len()]
}
