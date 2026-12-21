//! Dependency edits prepared in memory under the command lock.

use semver::VersionReq;

use crate::resolve::directory::BUILT_IN_NAME;
use crate::{
    ExitCode,
    lock::Lock,
    manifest::{self, Dependency, DependencySpec, Manifest, ManifestDoc, MarketplaceLocation},
    names::validate_package_name,
    output::diagnostic::Diagnostic,
    resolve::lockgen::UpgradeSpec,
};

/// Inputs for an add operation.
pub struct Add<'a> {
    /// Names and optional requirements in command order.
    pub specs: &'a [(String, Option<VersionReq>)],
    /// Source, pin and component selections explicitly supplied on the command line.
    pub overrides: &'a DependencySpec,
}

/// One dependency and its marketplace declaration in a batch.
#[derive(Clone)]
pub struct AddSpec {
    /// Dependency name.
    pub name: String,
    /// Marketplace alias and definition, when a new alias must be declared.
    pub marketplace: Option<(String, MarketplaceLocation)>,
    /// Complete dependency declaration.
    pub dependency: DependencySpec,
}

/// How a sync invocation chooses its prospective manifest and lock.
#[derive(Default)]
pub enum Operation<'a> {
    /// Use the existing manifest and prefer the current lock.
    #[default]
    Sync,
    /// Add or change declared dependencies.
    Add(Add<'a>),
    /// Add a batch of native dependencies in one scope edit.
    AddMany(Vec<AddSpec>),
    /// Drop direct dependencies and prune the existing graph.
    Remove(&'a [String]),
    /// Refresh eligible versions.
    Update(UpgradeSpec),
}

impl Operation<'_> {
    /// Render the command and dependency arguments for retry help.
    pub(crate) fn invocation(&self, global: bool) -> String {
        let mut args = match self {
            Self::Sync => vec!["sync".to_owned()],
            Self::Add(add) => {
                let mut args = vec!["add".to_owned()];
                args.extend(add.specs.iter().map(spec_argument));
                let spec = add.overrides;
                for (flag, value) in [
                    ("--git", &spec.git),
                    ("--subdir", &spec.subdir),
                    ("--marketplace", &spec.marketplace),
                    ("--registry", &spec.registry),
                    ("--path", &spec.path),
                    ("--rev", &spec.rev),
                    ("--branch", &spec.branch),
                    ("--tag", &spec.tag),
                ] {
                    if let Some(value) = value {
                        let argument = if flag == "--marketplace" {
                            match marketplace_declaration(value) {
                                Some((alias, url)) => {
                                    format!("{alias}={}", crate::git::remote::retry_argument(url))
                                }
                                None => crate::git::remote::retry_argument(value),
                            }
                        } else if flag == "--git" {
                            crate::git::remote::retry_argument(value)
                        } else {
                            value.clone()
                        };
                        args.extend([flag.to_owned(), argument]);
                    }
                }
                for value in &spec.without {
                    args.extend(["--without".to_owned(), value.clone()]);
                }
                if !spec.agents.is_empty() {
                    args.extend([
                        "--agent".to_owned(),
                        spec.agents
                            .iter()
                            .map(|agent| agent.as_str())
                            .collect::<Vec<_>>()
                            .join(","),
                    ]);
                }
                args
            }
            Self::AddMany(_) => vec!["adopt".to_owned()],
            Self::Remove(names) => std::iter::once("remove".to_owned())
                .chain(names.iter().cloned())
                .collect(),
            Self::Update(UpgradeSpec::Names(names)) => std::iter::once("update".to_owned())
                .chain(names.iter().cloned())
                .collect(),
            Self::Update(UpgradeSpec::All) => vec!["update".to_owned()],
        };
        if global {
            args.push("-g".into());
        }
        format!(
            "ks {}",
            args.iter()
                .map(|arg| quote_argument(arg))
                .collect::<Vec<_>>()
                .join(" ")
        )
    }
}

pub(crate) fn quote_argument(arg: &str) -> String {
    if !arg.is_empty()
        && arg
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || b"-_./:@,+=%^".contains(&ch))
    {
        return arg.to_owned();
    }
    if cfg!(windows) {
        format!(r#""{}""#, arg.replace('"', r#"\""#))
    } else {
        format!("'{}'", arg.replace(char::from(39), "'\\''"))
    }
}

fn spec_argument((name, requirement): &(String, Option<VersionReq>)) -> String {
    match requirement {
        Some(requirement) => format!("{name}@{requirement}"),
        None => name.clone(),
    }
}

/// Parse the name and optional semver requirement for a dependency argument.
pub fn parse_spec(spec: &str) -> Result<(String, Option<VersionReq>), String> {
    let (name, req) = spec
        .split_once('@')
        .map_or((spec, None), |(name, req)| (name, Some(req)));
    if !validate_package_name(name) {
        return Err(format!("invalid dependency name {name:?}"));
    }
    let version = req
        .map(str::parse)
        .transpose()
        .map_err(|error| format!("invalid requirement for {name:?}: {error}"))?;
    Ok((name.into(), version))
}

pub(super) fn spec_of(manifest: &Manifest, name: &str) -> DependencySpec {
    match manifest.dependencies.get(name) {
        Some(Dependency::Table(spec)) => (**spec).clone(),
        Some(Dependency::Version(req)) => DependencySpec {
            version: Some(req.clone()),
            ..Default::default()
        },
        None => DependencySpec::default(),
    }
}

/// The edited text and its post-resolution dependencies.
pub(super) struct PreparedEdit {
    pub(super) document: ManifestDoc,
    pub(super) notes: Vec<String>,
}

/// Prepare the complete batch without touching the scope files.
pub(crate) fn batch_document(text: &str, specs: &[AddSpec]) -> Result<ManifestDoc, Diagnostic> {
    let mut document = ManifestDoc::parse(text)?;
    if manifest::parse(text)?.package.is_some() && !document.has_dependencies_table() {
        return Err(package_folder());
    }
    for spec in specs {
        if let Some((alias, location)) = &spec.marketplace {
            document.add_marketplace(alias, location)?;
        }
        document.add_dependency(&spec.name, &spec.dependency)?;
    }
    Ok(document)
}

pub(super) fn add(
    text: &str,
    add: &Add<'_>,
    manifest_dir: &std::path::Path,
    global: bool,
) -> Result<PreparedEdit, Diagnostic> {
    let manifest = manifest::parse(text)?;
    let mut document = ManifestDoc::parse(text)?;
    if manifest.package.is_some() && !document.has_dependencies_table() {
        return Err(package_folder());
    }
    let marketplace = add.overrides.marketplace.as_deref();
    let alias = if let Some((alias, url)) = marketplace.and_then(marketplace_declaration) {
        let location = MarketplaceLocation::Git(url.to_owned());
        if let Some(existing) = manifest.marketplaces.get(alias)
            && existing != &location
        {
            return Err(Diagnostic::new(
                format!("{alias} is already declared with another address"),
                ExitCode::Failure,
            )
            .help(format!(
                "edit `marketplaces.{alias}` in ks.toml before running `ks add`"
            )));
        }
        document.add_marketplace(alias, &location)?;
        Some(alias)
    } else {
        if let Some(alias) = marketplace
            && validate_package_name(alias)
            && alias != BUILT_IN_NAME
            && !manifest.marketplaces.contains_key(alias)
            && !add.specs.is_empty()
        {
            return Err(
                Diagnostic::new(format!("{alias} is not declared"), ExitCode::Failure).help(
                    marketplace_add_help(add.specs.iter().map(spec_argument), Some(alias), global),
                ),
            );
        }
        marketplace
    };
    let mut notes = Vec::new();
    for (name, req) in add.specs {
        let mut spec = spec_of(&manifest, name);
        let overrides = add.overrides;
        if let Some(url) = &overrides.git {
            spec.git = Some(url.clone());
            spec.marketplace = None;
            spec.registry = None;
            spec.path = None;
        } else if let Some(marketplace) = alias {
            spec.marketplace = Some(marketplace.to_owned());
            spec.git = None;
            spec.subdir = None;
            spec.registry = None;
            spec.path = None;
        } else if overrides.registry.is_some() || overrides.path.is_some() {
            spec.registry.clone_from(&overrides.registry);
            spec.path.clone_from(&overrides.path);
            spec.git = None;
            spec.subdir = None;
            spec.marketplace = None;
            spec.rev = None;
            spec.branch = None;
            spec.tag = None;
        }
        if overrides.subdir.is_some() {
            spec.subdir.clone_from(&overrides.subdir);
        }
        if overrides.rev.is_some() || overrides.branch.is_some() || overrides.tag.is_some() {
            spec.rev.clone_from(&overrides.rev);
            spec.branch.clone_from(&overrides.branch);
            spec.tag.clone_from(&overrides.tag);
        }
        for component in &overrides.without {
            if !spec.without.contains(component) {
                spec.without.push(component.clone());
            }
        }
        for agent in &overrides.agents {
            if !spec.agents.contains(agent) {
                spec.agents.push(*agent);
            }
        }
        if req.is_some() {
            spec.version.clone_from(req);
        }
        if manifest.dependencies.contains_key(name) {
            notes.push(format!("updated dependency {name:?}"));
        }
        document
            .add_dependency(name, &spec)
            .map_err(|error| invalid_add(name, &spec, error))?;
        if let Some(path) = &overrides.path {
            crate::resolve::path_catalog::package_directory(manifest_dir, path)
                .map_err(|error| invalid_add(name, &spec, error))?;
        }
    }
    Ok(PreparedEdit { document, notes })
}

fn marketplace_declaration(value: &str) -> Option<(&str, &str)> {
    value
        .split_once('=')
        .filter(|(alias, _)| validate_package_name(alias))
}

pub(crate) fn marketplace_add_help(
    specs: impl IntoIterator<Item = impl AsRef<str>>,
    alias: Option<&str>,
    global: bool,
) -> String {
    let scope = if global { " -g" } else { "" };
    let specs = specs
        .into_iter()
        .map(|spec| quote_argument(spec.as_ref()))
        .collect::<Vec<_>>()
        .join(" ");
    let marketplace = match alias {
        Some(alias) => format!("{alias}=https://github.com/example-org/{alias}"),
        None => "<alias>=<url>".to_owned(),
    };
    format!("`ks add{scope} {specs} --marketplace {marketplace}`")
}

fn invalid_add(name: &str, spec: &DependencySpec, error: impl std::fmt::Display) -> Diagnostic {
    let mut options = Vec::new();
    for (flag, value) in [
        ("--git", &spec.git),
        ("--subdir", &spec.subdir),
        ("--marketplace", &spec.marketplace),
        ("--registry", &spec.registry),
        ("--path", &spec.path),
        ("--rev", &spec.rev),
        ("--tag", &spec.tag),
        ("--branch", &spec.branch),
    ] {
        if value.is_some() {
            options.push(flag);
        }
    }
    if !spec.without.is_empty() {
        options.push("--without");
    }
    if !spec.agents.is_empty() {
        options.push("--agent");
    }
    let flags = if options.is_empty() {
        String::new()
    } else {
        format!(" ({})", options.join(", "))
    };
    Diagnostic::new(
        format!("invalid arguments for `ks add {name}`{flags}"),
        ExitCode::Failure,
    )
    .cause(spec.path.as_ref().map_or_else(
        || error.to_string(),
        |path| format!("--path {path:?}: {error}"),
    ))
    .help("correct the dependency arguments and run `ks add` again")
}

pub(super) fn finish_add(
    doc: &mut ManifestDoc,
    specs: &[(String, Option<VersionReq>)],
    lock: &Lock,
) -> Result<(), Diagnostic> {
    let manifest = manifest::parse(&doc.to_string())?;
    for (name, req) in specs {
        let mut spec = spec_of(&manifest, name);
        let Some(package) = lock.packages.iter().find(|package| package.name == *name) else {
            continue;
        };
        if spec.git.is_none()
            && spec.path.is_none()
            && spec.marketplace.is_none()
            && let Some(registry) = package
                .via
                .as_deref()
                .and_then(|via| via.strip_prefix("registry:"))
        {
            spec.registry = Some(registry.to_owned());
        }
        if req.is_none()
            && spec
                .version
                .as_ref()
                .is_none_or(|req| req == &VersionReq::STAR)
            && spec.rev.is_none()
            && spec.tag.is_none()
            && spec.branch.is_none()
            && let Some(version) = &package.version
        {
            spec.version = Some(
                format!("^{version}")
                    .parse()
                    .expect("valid resolved version"),
            );
        }
        if spec != spec_of(&manifest, name) {
            doc.add_dependency(name, &spec)
                .map_err(|error| invalid_add(name, &spec, error))?;
        }
    }
    Ok(())
}

pub(super) fn remove(
    text: &str,
    names: &[String],
    lock: &Lock,
) -> Result<PreparedEdit, Diagnostic> {
    let manifest = manifest::parse(text)?;
    let mut document = ManifestDoc::parse(text)?;
    for name in names.iter().collect::<std::collections::BTreeSet<_>>() {
        if manifest.dependencies.contains_key(name) {
            document.remove_dependency(name)?;
            continue;
        }
        let parents = requirers(lock, name);
        let mut error = Diagnostic::new(
            format!("{name:?} is not a direct dependency"),
            ExitCode::Failure,
        );
        if parents.is_empty() {
            let direct: Vec<_> = manifest.dependencies.keys().map(String::as_str).collect();
            error = error
                .cause(format!(
                    "direct dependencies: {}",
                    if direct.is_empty() {
                        "none".into()
                    } else {
                        direct.join(", ")
                    }
                ))
                .help("run `ks list` to see locked packages");
        } else {
            error = error
                .cause(format!("required by {}", parents.join(", ")))
                .help(format!("run `ks why {name}` to see the dependency chains"));
        }
        return Err(error);
    }
    Ok(PreparedEdit {
        document,
        notes: Vec::new(),
    })
}

/// Names of the locked packages that directly require this dependency.
pub(crate) fn requirers<'a>(lock: &'a Lock, name: &str) -> Vec<&'a str> {
    let mut parents: Vec<_> = lock
        .packages
        .iter()
        .filter(|package| package.dependencies.iter().any(|dep| dep.name == name))
        .map(|package| package.name.as_str())
        .collect();
    parents.sort_unstable();
    parents.dedup();
    parents
}

/// Explain why add cannot edit a package authoring folder.
pub fn package_folder() -> Diagnostic {
    Diagnostic::new(
        "cannot add a dependency to a package folder",
        ExitCode::Failure,
    )
    .help("run ks add in the project that uses this package")
}

#[cfg(test)]
mod tests {
    use super::parse_spec;

    #[test]
    fn parses_only_names_and_semver_requirements() {
        for value in ["foo@", "@foo", "foo@latest", "foo@@1", "a/b@1"] {
            assert!(parse_spec(value).is_err(), "{value}");
        }
        for (value, req) in [("foo@>=1, <2", ">=1, <2"), ("foo@=1.0.0", "=1.0.0")] {
            assert_eq!(
                parse_spec(value).unwrap(),
                ("foo".to_owned(), Some(req.parse().unwrap()))
            );
        }
    }
}

#[cfg(test)]
mod option_tests {
    use super::*;

    #[test]
    fn marketplace_add_edits_every_spec_in_one_document() {
        let input = "# Project settings
[marketplaces]
other = 'https://example.org/other/catalog' # Existing catalog

[dependencies]
first = '*' # Keep this dependency
a = { version = '1', without = ['skills/old'] }
last = '*'
";
        let specs = [parse_spec("a@2").unwrap(), parse_spec("b@3").unwrap()];
        let overrides = DependencySpec {
            marketplace: Some("team=https://example.org/team/skills".into()),
            without: vec!["commands".into()],
            agents: vec![manifest::Agent::Claude],
            ..Default::default()
        };
        let edited = add(
            input,
            &Add {
                specs: &specs,
                overrides: &overrides,
            },
            std::path::Path::new("."),
            false,
        )
        .unwrap();
        let text = edited.document.to_string();
        assert!(text.starts_with(
            "# Project settings\n[marketplaces]\nother = 'https://example.org/other/catalog' # Existing catalog\n"
        ));
        assert!(text.contains("first = '*' # Keep this dependency\n"));
        assert_eq!(text.matches("team = ").count(), 1);
        let doc: toml_edit::DocumentMut = text.parse().unwrap();
        let keys = |table: &str| {
            doc[table]
                .as_table()
                .unwrap()
                .iter()
                .map(|(key, _)| key)
                .collect::<Vec<_>>()
        };
        assert_eq!(keys("marketplaces"), ["other", "team"]);
        assert_eq!(keys("dependencies"), ["first", "a", "last", "b"]);
        let manifest = manifest::parse(&text).unwrap();
        for (name, requirement) in specs {
            let spec = spec_of(&manifest, &name);
            assert_eq!(spec.marketplace.as_deref(), Some("team"));
            assert_eq!(spec.version, requirement);
            assert_eq!(spec.agents, [manifest::Agent::Claude]);
        }
        assert_eq!(spec_of(&manifest, "a").without, ["skills/old", "commands"]);
        assert_eq!(spec_of(&manifest, "b").without, ["commands"]);
        assert_eq!(edited.notes, ["updated dependency \"a\""]);
    }

    #[test]
    fn add_unions_component_and_agent_options() {
        let specs = [("demo".into(), None)];
        let overrides = DependencySpec {
            without: vec!["skills/b".into(), "skills/b".into()],
            agents: vec![manifest::Agent::Codex],
            ..Default::default()
        };
        let input = "[dependencies]\ndemo={git='https://example.test/demo', without=['skills/a'], agents=['claude']}\n";
        let edited = add(
            input,
            &Add {
                specs: &specs,
                overrides: &overrides,
            },
            std::path::Path::new("."),
            false,
        )
        .unwrap();
        let manifest = manifest::parse(&edited.document.to_string()).unwrap();
        let spec = spec_of(&manifest, "demo");
        assert_eq!(spec.without, ["skills/a", "skills/b"]);
        assert_eq!(
            spec.agents,
            [manifest::Agent::Claude, manifest::Agent::Codex]
        );
    }
}
