//! Manifest validation and actionable diagnostics.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    ops::Range,
};

use semver::VersionReq;
use toml::Table;

use super::{
    Agent, Dependency, DependencySpec, Manifest, Marketplace, MarketplaceLocation,
    MarketplacePlugin, MarketplaceRemote, Powers,
};
use crate::{
    ExitCode,
    https_marketplace::{MarketplaceUrl, UrlError},
    names::validate_package_name,
    output::diagnostic::Diagnostic,
    registry::PackageKey,
    source::{SourceError, SourceId, normalize_subdir, valid_git_tag},
};

const MAX_MARKETPLACES: usize = 64;
const MARKETPLACES_HELP: &str = r#"use `marketplaces.<name> = "https://host/owner/repo"`"#;
const URL_MARKETPLACE_HELP: &str =
    r#"use `marketplaces.<name> = { url = "https://host/path/marketplace.json" }`"#;
const PATH_MARKETPLACE_HELP: &str = r#"use `marketplaces.<name> = { path = "../skills" }` or an absolute path with forward slashes"#;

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

    pub(super) fn deserialize(text: &str, error: toml::de::Error) -> Self {
        let span = error.span();
        let mut result = Self::toml(text, error.message(), span.clone());
        if let Some(span) = span
            && let Ok(document) = toml_edit::Document::parse(text)
        {
            let mut keys = Vec::new();
            key_at(document.as_item(), span.start, &mut keys);
            if let ["marketplaces", name] = keys.as_slice() {
                result.problems[0].table = format!("marketplaces.{}", quote_key(name));
                result.problems[0].help = MARKETPLACES_HELP.to_owned();
                return result;
            }
            let expected = if let Some((_, expected)) = error.message().split_once(", expected ") {
                expected
            } else if keys.as_slice() == ["package", "version"] {
                "a semantic version string such as `1.2.3`"
            } else if matches!(keys.as_slice(), ["dependencies", _, "version"])
                || matches!(keys.as_slice(), ["dependencies", _])
            {
                "a semver requirement string such as `^1.2` or `*`"
            } else {
                return result;
            };
            let key = keys
                .into_iter()
                .map(quote_key)
                .collect::<Vec<_>>()
                .join(".");
            if !key.is_empty() {
                result.problems[0].help = format!("expected {expected} at `{key}`");
            }
        }
        result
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

fn key_at<'a>(item: &'a toml_edit::Item, offset: usize, keys: &mut Vec<&'a str>) -> bool {
    if let Some(table) = item.as_table_like() {
        for (key, child) in table.iter() {
            keys.push(key);
            if key_at(child, offset, keys) {
                return true;
            }
            keys.pop();
        }
    }
    item.span().is_some_and(|span| span.contains(&offset))
}

fn quote_key(key: &str) -> String {
    toml_edit::Key::new(key).to_string()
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
            && !validate_package_name(&package.name)
        {
            error.push(
                "package",
                "invalid package name",
                format!("`{}` does not match `[a-z0-9][a-z0-9._-]*`", package.name),
                "use 1 to 64 characters starting with a lowercase ASCII letter or digit",
            );
        }
        if let Some(marketplace) = &self.marketplace {
            validate_marketplace(marketplace, &mut error);
        }
        validate_marketplaces(&self.marketplaces, &mut error);
        if let Some(agents) = &self.agents {
            validate_agents("ks.toml", agents, &mut error);
        }
        if let Some(agents) = self
            .package
            .as_ref()
            .and_then(|package| package.agents.as_ref())
        {
            validate_agents("package", agents, &mut error);
        }
        for (name, dependency) in &self.dependencies {
            let table = format!("dependencies.{}", quote_key(name));
            if !validate_package_name(name) {
                error.push(
                    &table,
                    "invalid dependency name",
                    format!("`{name}` does not match `[a-z0-9][a-z0-9._-]*`"),
                    "use 1 to 64 characters starting with a lowercase ASCII letter or digit",
                );
            }
            if let Dependency::Table(spec) = dependency {
                validate_dependency(&table, name, spec, &mut error);
            }
        }
        for (_, section, powers) in self.powers_tables() {
            for (name, power) in powers {
                validate_powers(&format!("{section}.{}", quote_key(name)), power, &mut error);
            }
        }
        error.finish()
    }
}

pub(crate) fn normalize_plugin_path(path: &str) -> Result<String, SourceError> {
    if path.contains(':') {
        return Err(SourceError::InvalidSubdir);
    }
    normalize_subdir(path)
}

pub(super) fn check_marketplace_form(
    text: &str,
    marketplaces: &BTreeMap<String, MarketplaceLocation>,
) -> Result<(), ManifestError> {
    let mut tables = marketplaces
        .iter()
        .filter_map(|(name, location)| match location {
            MarketplaceLocation::Url(_) => Some((
                name,
                "an HTTPS marketplace requires an inline table with one `url` key",
                URL_MARKETPLACE_HELP,
            )),
            MarketplaceLocation::Path(_) => Some((
                name,
                "a folder marketplace requires an inline table with one `path` key",
                PATH_MARKETPLACE_HELP,
            )),
            MarketplaceLocation::Git(_) => None,
        })
        .peekable();
    if tables.peek().is_none() {
        return Ok(());
    }
    let document = toml_edit::Document::parse(text)
        .map_err(|error| ManifestError::toml(text, error.message(), error.span()))?;
    let table = document
        .get("marketplaces")
        .and_then(toml_edit::Item::as_table_like);
    let mut error = ManifestError {
        problems: Vec::new(),
    };
    for (name, cause, help) in tables {
        if !table
            .and_then(|table| table.get(name))
            .is_some_and(toml_edit::Item::is_inline_table)
        {
            error.push(
                &format!("marketplaces.{}", quote_key(name)),
                "invalid marketplace declaration",
                cause,
                help,
            );
        }
    }
    error.finish()
}

pub(crate) fn absolute_marketplace_path(path: &str) -> bool {
    path.starts_with('/')
        || matches!(path.as_bytes(), [drive, b':', b'/', ..] if drive.is_ascii_alphabetic())
}

pub(crate) fn valid_marketplace_path(path: &str) -> bool {
    if path.starts_with("//")
        || path.contains(['\\', '~', '$', '%'])
        || path.chars().any(crate::marketplace::invalid_path_character)
    {
        return false;
    }
    let absolute = absolute_marketplace_path(path);
    if !absolute && !path.starts_with("./") && !path.starts_with("../") {
        return false;
    }
    let remainder = if absolute && path.as_bytes().get(1) == Some(&b':') {
        &path[3..]
    } else {
        path
    };
    let mut leading_parents = !absolute;
    for component in remainder.split('/') {
        match component {
            "" | "." => {}
            ".." if leading_parents => {}
            ".." => return false,
            name if name.contains(':') => return false,
            _ => leading_parents = false,
        }
    }
    true
}

fn validate_marketplaces(
    marketplaces: &BTreeMap<String, MarketplaceLocation>,
    error: &mut ManifestError,
) {
    if marketplaces.len() > MAX_MARKETPLACES {
        error.push(
            "marketplaces",
            "too many marketplaces",
            format!(
                "the table has {} entries and allows at most {MAX_MARKETPLACES}",
                marketplaces.len()
            ),
            format!("keep at most {MAX_MARKETPLACES} entries in `[marketplaces]`"),
        );
        return;
    }
    let mut folder_paths = BTreeMap::new();
    for (name, location) in marketplaces {
        let table = format!("marketplaces.{}", quote_key(name));
        if !validate_package_name(name) {
            error.push(
                &table,
                "invalid marketplace name",
                format!("`{name}` does not match `[a-z0-9][a-z0-9._-]*`"),
                MARKETPLACES_HELP,
            );
        }
        if let MarketplaceLocation::Path(path) = location
            && !valid_marketplace_path(path)
        {
            error.push(
                &table,
                "invalid marketplace folder path",
                "expected an absolute path or a path starting with ./ or ../, without expansions, backslashes or interior parent components",
                PATH_MARKETPLACE_HELP,
            );
        }
        if let MarketplaceLocation::Path(path) = location
            && valid_marketplace_path(path)
            && let Ok(identity) = SourceId::marketplace_path(path)
            && let Some(first) = folder_paths.insert(identity, name)
        {
            error.push(
                &table,
                "marketplace aliases name the same marketplace folder",
                format!("`{first}` and `{name}` both name `{path}`"),
                "keep one alias for this folder",
            );
        }
        let MarketplaceLocation::Git(git) = location else {
            if let MarketplaceLocation::Url(url) = location
                && let Err(reason) = MarketplaceUrl::parse(url)
            {
                let diagnostic = Diagnostic::from(reason);
                let help = if reason == UrlError::Credentials {
                    MARKETPLACES_HELP.to_owned()
                } else {
                    diagnostic.help.join(" ")
                };
                error.push(
                    &table,
                    &diagnostic.headline,
                    diagnostic.causes.join(" "),
                    help,
                );
            }
            continue;
        };
        let git_help = if git.split_once("://").is_some_and(|(scheme, rest)| {
            scheme.eq_ignore_ascii_case("https")
                && rest.split_once('/').is_some_and(|(_, path)| {
                    path.split(['?', '#'])
                        .next()
                        .is_some_and(|path| path.ends_with(".json"))
                })
        }) {
            URL_MARKETPLACE_HELP
        } else {
            MARKETPLACES_HELP
        };
        if git_url_has_credentials(git) {
            error.push(
                &table,
                "credentials in the git URL",
                "the marketplace Git URL carries credentials",
                MARKETPLACES_HELP,
            );
        } else if git.contains(['?', '#']) {
            error.push(
                &table,
                "invalid marketplace Git URL",
                "the Git URL cannot contain a query or fragment",
                git_help,
            );
        } else if !parse_marketplace_git_url(git).is_ok_and(is_marketplace_repository_root) {
            let local = git
                .get(..7)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("file://"))
                || ["./", "../", "~/", ".\\", "..\\", "~\\"]
                    .iter()
                    .any(|prefix| git.starts_with(prefix))
                || (!git.is_empty() && !git.contains([':', '/', '\\']))
                || std::path::Path::new(git).is_absolute();
            let (cause, help) = if local {
                (
                    "requires an HTTPS or SSH Git URL for a repository root (local paths and file:// repositories are refused)",
                    "push the branch and use its HTTPS Git URL in [marketplaces]",
                )
            } else {
                (
                    "requires an HTTPS or SSH Git URL for a repository root",
                    git_help,
                )
            };
            error.push(&table, "invalid marketplace Git URL", cause, help);
        }
    }
}

fn is_marketplace_repository_root(source: SourceId) -> bool {
    // SourceId enforces owner/repo on other mapped hosts and allows nested GitLab groups.
    !source
        .as_str()
        .strip_prefix("git+https://")
        .and_then(|url| url.split_once('/'))
        .is_some_and(|(authority, path)| {
            authority.split(':').next() == Some("gitlab.com") && path.split('/').count() > 2
        })
}

fn parse_marketplace_git_url(git: &str) -> Result<SourceId, SourceError> {
    let valid_scheme = git.split_once("://").is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("ssh")
    });
    if !valid_scheme || git.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(SourceError::InvalidGitUrl);
    }
    SourceId::parse_git(git, None)
}

fn validate_marketplace(marketplace: &Marketplace, error: &mut ManifestError) {
    if !validate_package_name(&marketplace.name) {
        error.push(
            "marketplace",
            "invalid marketplace name",
            format!(
                "`{}` does not match `[a-z0-9][a-z0-9._-]*`",
                marketplace.name
            ),
            "use 1 to 64 characters starting with a lowercase ASCII letter or digit",
        );
    }
    if marketplace.owner.trim().is_empty() {
        error.push(
            "marketplace",
            "empty marketplace owner",
            "`owner` is blank",
            "set `owner` to a non-empty name",
        );
    }
    let mut remote_names = BTreeSet::new();
    for (index, plugin) in marketplace.plugin.iter().enumerate() {
        let table = format!("marketplace.plugin[{index}]");
        match plugin {
            MarketplacePlugin::Local { path } if normalize_plugin_path(path).is_err() => {
                error.push(
                    &table,
                    "invalid marketplace plugin path",
                    format!("`{path}` is not a local relative plugin directory"),
                    "use a relative path such as `plugins/example` and omit `..` components",
                );
            }
            MarketplacePlugin::Local { .. } => {}
            MarketplacePlugin::Remote(remote) => {
                validate_marketplace_remote(&table, remote, error);
                if !remote_names.insert(&remote.name) {
                    error.push(
                        &table,
                        "duplicate marketplace plugin name",
                        format!("`{}` appears in multiple remote entries", remote.name),
                        "list each plugin once and use distinct package names",
                    );
                }
            }
        }
    }
}

fn validate_marketplace_remote(table: &str, remote: &MarketplaceRemote, error: &mut ManifestError) {
    if !validate_package_name(&remote.name) {
        error.push(
            table,
            "invalid marketplace plugin package name",
            "`name` must match `[a-z0-9][a-z0-9._-]*`",
            "use 1 to 64 characters starting with a lowercase ASCII letter or digit",
        );
    }
    if remote.git.contains(['?', '#']) {
        error.push(
            table,
            "invalid remote marketplace plugin Git URL",
            "`git` cannot contain a query or fragment",
            "remove the query or fragment from the Git URL in ks.toml",
        );
    } else if parse_marketplace_git_url(&remote.git).is_err() {
        error.push(
            table,
            "invalid remote marketplace plugin Git URL",
            "`git` requires an HTTPS or SSH URL with a host and repository path",
            "use `https://example.org/owner/repo.git` or `ssh://git@example.org/owner/repo.git`",
        );
    }
    if git_url_has_credentials(&remote.git) {
        error.push(
            table,
            "credentials in the git URL",
            "the Git URL of a remote marketplace plugin carries credentials that would be \
             copied into the committed marketplace files",
            "use ssh, or a git credential helper, and remove the credentials from ks.toml",
        );
    }
    if let Some(subdir) = &remote.subdir
        && let Err(source) = normalize_subdir(subdir)
    {
        push_source_error(error, table, source);
    }
    if let Some(rev) = &remote.rev
        && (rev.len() != 40
            || !rev
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
    {
        error.push(
            table,
            "invalid remote marketplace plugin revision",
            "`rev` must contain 40 lowercase hexadecimal digits",
            "set `rev` to the full Git commit hash",
        );
    }
    if let Some(tag) = &remote.tag
        && !valid_git_tag(tag)
    {
        error.push(
            table,
            "invalid remote marketplace plugin tag",
            "`tag` must be a valid Git tag name",
            "set `tag` to a tag such as `v1.2.3` or `release/v1`",
        );
    }
    match (
        remote.rev.is_some() || remote.tag.is_some(),
        remote.unpinned,
    ) {
        (false, false) => error.push(
            table,
            "remote marketplace plugin requires a pin",
            "no `rev` or `tag` is set",
            "pin with `rev` or `tag`, or set `unpinned = true` to follow the default branch",
        ),
        (true, true) => error.push(
            table,
            "conflicting remote marketplace plugin pins",
            "`unpinned = true` cannot be used with `rev` or `tag`",
            "remove `unpinned` to use the pin",
        ),
        _ => {}
    }
}

fn validate_dependency(table: &str, name: &str, spec: &DependencySpec, error: &mut ManifestError) {
    let sources = [&spec.git, &spec.marketplace, &spec.path, &spec.registry];
    if sources.iter().filter(|source| source.is_some()).count() > 1 {
        let cause = if spec.registry.is_some() {
            "`registry` cannot be combined with `git`, `marketplace`, or `path`"
        } else {
            "only one of `git`, `marketplace`, and `path` can be set"
        };
        error.push(
            table,
            "conflicting dependency sources",
            cause,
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
    if let Some(registry) = &spec.registry {
        match registry.parse::<PackageKey>() {
            Ok(key) if key.name != name => error.push(
                table,
                "registry package name does not match the dependency name",
                format!(
                    "`{name}` must have the name `{}` to use registry package `{key}`",
                    key.name
                ),
                format!("rename the dependency to `{}`", key.name),
            ),
            Err(reason) => error.push(
                table,
                "invalid registry package key",
                reason.to_string(),
                "set `registry` to a package in `owner/name` form",
            ),
            Ok(_) => {}
        }
        if pins != 0 || spec.subdir.is_some() {
            error.push(
                table,
                "registry dependency cannot use Git options",
                "`registry` cannot be combined with `subdir`, `rev`, `branch`, or `tag`",
                "remove the Git options and use `version` to select a release",
            );
        }
    }
    if pins != 0 && !git && spec.marketplace.is_none() && spec.registry.is_none() {
        error.push(
            table,
            "dependency pin requires a remote source",
            "`rev`, `branch`, and `tag` require `git` or `marketplace`",
            "remove the pin or use a `git` or `marketplace` source",
        );
    }
    if spec.subdir.is_some() && !git && spec.registry.is_none() {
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
    if let Some(git) = &spec.git
        && let Err(source) = SourceId::parse_git(git, None)
    {
        push_source_error(error, table, source);
    }
    if let Some(path) = &spec.path
        && let Err(source) = SourceId::path(path)
    {
        push_source_error(error, table, source);
    }
    if let Some(subdir) = &spec.subdir
        && let Err(source) = normalize_subdir(subdir)
    {
        push_source_error(error, table, source);
    }
    validate_agents(table, &spec.agents, error);
    for entry in &spec.without {
        if !valid_without(entry) {
            let help = entry
                .strip_prefix("hook:")
                .map(crate::executable::snake_case)
                .filter(|event| valid_without(&format!("hook:{event}")))
                .map_or_else(
                    || "use `hooks`, `hook:<event>`, `mcp:<name>`, `lsp:<name>`, `monitor:<name>`, `module:<path>`, `setting:<key>`, `skills/<name>`, `commands/<name>`, `agents/<name>`, `commands`, or `agents`".to_owned(),
                    |event| format!("write `hook:{event}` with the event in snake_case"),
                );
            error.push(
                table,
                "invalid `without` entry",
                format!("`{entry}` is not a valid selector"),
                help,
            );
        }
    }
}

fn push_source_error(error: &mut ManifestError, table: &str, source: SourceError) {
    let Diagnostic {
        headline,
        causes,
        help,
        ..
    } = source.into();
    error.push(table, &headline, causes.join("\n"), help.join("\n"));
}

fn validate_agents(table: &str, agents: &[Agent], error: &mut ManifestError) {
    for (index, agent) in agents.iter().enumerate() {
        if agents[..index].contains(agent) {
            error.push(
                table,
                "duplicate agent",
                format!("`{}` appears more than once in `agents`", agent.as_str()),
                "keep only one entry for each agent",
            );
        }
    }
}

pub(crate) fn valid_without(entry: &str) -> bool {
    let valid_name = |name: &str| {
        !name.is_empty()
            && !matches!(name, "." | "..")
            && !name
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '/' | '\\' | ':'))
    };
    matches!(entry, "hooks" | "agents" | "commands")
        || entry
            .strip_prefix("hook:")
            .is_some_and(|event| valid_name(event) && event == crate::executable::snake_case(event))
        || entry
            .strip_prefix("module:")
            .is_some_and(|path| normalize_plugin_path(path).as_deref() == Ok(path))
        || [
            "skills/",
            "commands/",
            "agents/",
            "mcp:",
            "lsp:",
            "monitor:",
            "setting:",
        ]
        .into_iter()
        .filter_map(|prefix| entry.strip_prefix(prefix))
        .any(valid_name)
}

fn validate_powers(table: &str, powers: &Powers, error: &mut ManifestError) {
    use crate::powers::{MAX_POWER_ENTRIES, MAX_POWER_ENTRY_BYTES, MAX_POWER_TABLE_BYTES};

    let mut total = 0;
    for (field, entries) in [
        ("fs.read", &powers.fs.read),
        ("fs.write", &powers.fs.write),
        ("net", &powers.net),
        ("env", &powers.env),
        ("exec", &powers.exec),
    ] {
        if entries.len() > MAX_POWER_ENTRIES {
            error.push(
                table,
                "too many powers entries",
                format!(
                    "`{field}` has {} entries and the limit is {MAX_POWER_ENTRIES}",
                    entries.len()
                ),
                "group the access under a shorter path or host, or remove entries",
            );
        }
        for (index, entry) in entries.iter().enumerate() {
            total += entry.len();
            if entry.trim().is_empty() {
                error.push(
                    table,
                    "empty powers entry",
                    format!("entry {} in `{field}` is blank", index + 1),
                    "use a non-empty string or remove the entry",
                );
            } else if entry.len() > MAX_POWER_ENTRY_BYTES {
                error.push(
                    table,
                    "powers entry too long",
                    format!(
                        "entry {} in `{field}` is {} bytes and the limit is {MAX_POWER_ENTRY_BYTES}",
                        index + 1,
                        entry.len()
                    ),
                    "use a shorter entry",
                );
            } else if field.starts_with("fs.") && !valid_powers_path(entry) {
                error.push(table, "invalid filesystem powers path", format!("`{entry}` in `{field}` is not a rooted path or contains a parent component"),
                    "use `~`, or start the path with `~/`, `/`, `./`, `.\\`, or a drive letter and omit `..` components");
            } else if let Some(reason) = powers_entry_problem(field, entry) {
                error.push(
                    table,
                    "invalid powers entry",
                    format!("entry {} in `{field}` {reason}", index + 1),
                    "use plain characters as the entry rules in docs/registry-index.md describe",
                );
            }
        }
    }
    if total > MAX_POWER_TABLE_BYTES {
        error.push(
            table,
            "powers table too large",
            format!("the entries add up to {total} bytes and the limit is {MAX_POWER_TABLE_BYTES}"),
            "remove entries or group access under shorter paths or hosts",
        );
    }
}

/// Why an entry could mislead a reader, if it could. Entries are shown to people in
/// plain words, so they must not hide, reorder, or pose as the sentence around them.
fn powers_entry_problem(field: &str, entry: &str) -> Option<&'static str> {
    if entry.chars().any(crate::text::is_unsafe_entry) {
        return Some("contains a control, invisible, or look-alike space character");
    }
    if entry.contains(['`', '"', '\'']) {
        return Some("contains a quote or backtick");
    }
    match field {
        "net" if !entry.is_ascii() => {
            Some("must be ASCII, with internationalized hosts in punycode")
        }
        "net" if entry.contains(char::is_whitespace) => Some("must not contain spaces"),
        "exec" if entry.contains(|ch: char| ch != ' ' && ch.is_whitespace()) => {
            Some("must use ordinary spaces in a rooted program path")
        }
        "exec" if entry.contains(' ') && !valid_spaced_exec_path(entry) => Some(
            "may use single spaces in a rooted program path without parent components or options like -x and /c",
        ),
        "net" if entry.contains([',', ';']) => Some("must not contain commas or semicolons"),
        "env" if !valid_env_name(entry) => Some(
            "must be an environment variable name starting with an ASCII letter or underscore, followed by ASCII letters, digits, underscores, or parentheses",
        ),
        _ => None,
    }
}

fn valid_env_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|first| first == b'_' || first.is_ascii_alphabetic())
        && bytes.all(|byte| matches!(byte, b'_' | b'(' | b')') || byte.is_ascii_alphanumeric())
}

fn valid_spaced_exec_path(path: &str) -> bool {
    let rooted = path.starts_with('/')
        || path.starts_with("~/")
        || path.starts_with("./")
        || path.starts_with(".\\")
        || path.starts_with("\\\\")
        || matches!(path.as_bytes(), [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic());
    rooted
        && !path
            .split(['/', '\\', ' '])
            .any(|component| component == "..")
        && path.split(' ').enumerate().all(|(index, word)| {
            !word.is_empty()
                && !word.starts_with('-')
                && (index == 0
                    || !matches!(word.as_bytes(), [b'/', flag] if flag.is_ascii_alphabetic()))
        })
}

fn valid_powers_path(path: &str) -> bool {
    let rooted = path == "~"
        || path.starts_with("~/")
        || path.starts_with("~\\")
        || path.starts_with('/')
        || path.starts_with("./")
        || path.starts_with(".\\")
        || matches!(path.as_bytes(), [drive, b':', ..] if drive.is_ascii_alphabetic());
    rooted && !path.split(['/', '\\']).any(|component| component == "..")
}

pub(super) fn check_unknown_keys(document: &Table) -> Result<(), ManifestError> {
    let sections = knacksack_index::ApprovalKind::ALL.map(Manifest::powers_section);
    let mut known = vec![
        "package",
        "marketplace",
        "marketplaces",
        "dependencies",
        "agents",
    ];
    known.extend(sections);
    let mut error = ManifestError {
        problems: Vec::new(),
    };
    check_fields("ks.toml", document, &known, &mut error);
    if let Some(package) = document.get("package").and_then(toml::Value::as_table) {
        check_fields(
            "package",
            package,
            &["name", "version", "description", "license", "agents"],
            &mut error,
        );
    }
    if let Some(marketplace) = document.get("marketplace").and_then(toml::Value::as_table) {
        check_fields(
            "marketplace",
            marketplace,
            &["name", "owner", "description", "plugin"],
            &mut error,
        );
        if let Some(plugins) = marketplace.get("plugin").and_then(toml::Value::as_array) {
            for (index, plugin) in plugins.iter().enumerate() {
                if let Some(plugin) = plugin.as_table() {
                    let table = format!("marketplace.plugin[{index}]");
                    if plugin.contains_key("branch") {
                        error.push(
                            &table,
                            "unsupported marketplace plugin key",
                            "`branch` is unsupported in marketplace entries",
                            "remove `branch` and pin with `rev` or `tag`",
                        );
                    }
                    check_fields(
                        &table,
                        plugin,
                        &[
                            "path",
                            "name",
                            "git",
                            "subdir",
                            "rev",
                            "tag",
                            "description",
                            "unpinned",
                            "branch",
                        ],
                        &mut error,
                    );
                }
            }
        }
    }
    if let Some(marketplaces) = document.get("marketplaces").and_then(toml::Value::as_table) {
        for (name, location) in marketplaces {
            if let Some(location) = location.as_table() {
                check_fields(
                    &format!("marketplaces.{}", quote_key(name)),
                    location,
                    &["url", "path"],
                    &mut error,
                );
            }
        }
    }
    if let Some(dependencies) = document.get("dependencies").and_then(toml::Value::as_table) {
        for (name, spec) in dependencies {
            if let Some(spec) = spec.as_table() {
                check_fields(
                    &format!("dependencies.{}", quote_key(name)),
                    spec,
                    &[
                        "version",
                        "git",
                        "subdir",
                        "marketplace",
                        "registry",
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
    for section in sections {
        if let Some(powers) = document.get(section).and_then(toml::Value::as_table) {
            for (id, power) in powers {
                if let Some(power) = power.as_table() {
                    let table = format!("{section}.{}", quote_key(id));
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

/// True when the authority of an https or ssh URL carries a secret: any user
/// information on https (a token is often the user name) or a password on ssh.
fn git_url_has_credentials(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or_default();
    let Some((userinfo, _)) = authority.rsplit_once('@') else {
        return false;
    };
    if scheme.eq_ignore_ascii_case("ssh") {
        userinfo.contains(':')
    } else {
        true
    }
}

#[cfg(test)]
mod power_entry_tests {
    use super::powers_entry_problem;

    #[test]
    fn env_allows_windows_parentheses_after_the_first_character() {
        assert_eq!(powers_entry_problem("env", "ProgramFiles(x86)"), None);
        for entry in ["(x)", "A B", "2HOME"] {
            assert!(powers_entry_problem("env", entry).is_some(), "{entry}");
        }
    }

    #[test]
    fn exec_allows_spaces_in_rooted_program_paths() {
        for entry in [
            r"C:\Program Files\Git\bin\git.exe",
            "C:/Program Files/Git/bin/git.exe",
            r"\\server\shared programs\git.exe",
            "./my program",
            r".\my program.exe",
            "~/my program",
            "/bin/my program",
            "/bin/sh script.sh",
            "/c tool",
        ] {
            assert_eq!(powers_entry_problem("exec", entry), None, "{entry}");
        }
        for entry in [
            "git push --force",
            "/bin/sh -c x",
            "./run.sh --force",
            "../x y",
            "/bin/x ../y",
            "/bin/x ..",
            "/x/.. /y",
            "/x/.. ",
            "/bin/git ",
            "/bin/git  push",
            " /bin/git",
            r"C:\Windows\System32\cmd.exe /c calc",
            r"C:\Windows\System32\cmd.exe /K calc",
            r"C:Program Files\git.exe",
            r"~\my program",
            r"\my program",
            r"C:\Program Files\..\git.exe",
            "/bin/my \tprogram",
            "/bin/my\u{a0}program",
        ] {
            assert!(powers_entry_problem("exec", entry).is_some(), "{entry}");
        }
    }

    #[test]
    fn accepted_exec_entries_with_spaces_have_the_shape_of_a_rooted_program_path() {
        let prefixes = [
            "", "/", "~/", "./", ".\\", "~\\", "\\\\", "\\", "../", "C:", "C:/", "z:\\", "0:/",
            "é:/", " /",
        ];
        let components = ["git", "git tools", "git -tools", "..", "..notes", ".git"];
        let endings = [
            "program name",
            "program --arg",
            "program  name",
            "program ",
            " program",
            "program ../name",
            "program ..",
            "program/.. ",
            "program /c calc",
            "program /K calc",
            "tool\tname",
            "tool\u{a0}name",
        ];
        let mut accepted = 0;
        for prefix in prefixes {
            for first in components {
                for separator in ["/", "\\"] {
                    for last in endings {
                        let entry = format!("{prefix}{first}{separator}{last}");
                        if !entry.contains(' ') || powers_entry_problem("exec", &entry).is_some() {
                            continue;
                        }
                        accepted += 1;
                        assert!(
                            ["/", "~/", "./", ".\\", "\\\\"]
                                .iter()
                                .any(|p| entry.starts_with(p))
                                || matches!(entry.as_bytes(), [drive, b':', b'/' | b'\\', ..]
                                    if drive.is_ascii_alphabetic()),
                            "{entry}"
                        );
                        assert!(
                            entry.split(['/', '\\', ' ']).all(|part| part != ".."),
                            "{entry}"
                        );
                        assert!(
                            entry
                                .split(' ')
                                .all(|word| !word.is_empty() && !word.starts_with('-')),
                            "{entry}"
                        );
                        assert!(
                            entry.split(' ').skip(1).all(|word| {
                                word.strip_prefix('/').is_none_or(|suffix| {
                                    suffix.len() != 1 || !suffix.as_bytes()[0].is_ascii_alphabetic()
                                })
                            }),
                            "{entry}"
                        );
                        assert!(
                            !entry.contains(|ch: char| ch != ' ' && ch.is_whitespace()),
                            "{entry}"
                        );
                    }
                }
            }
        }
        assert!(
            accepted > 20,
            "the generated cases must include accepted paths"
        );
    }
}
