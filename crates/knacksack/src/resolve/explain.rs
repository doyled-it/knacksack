//! Plain-language solver diagnostics.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use pubgrub::{
    DefaultStringReporter, DerivationTree, Derived, External, Map, ReportFormatter, Reporter, Term,
};
use semver::Version;

use super::{
    catalog::{CatalogError, FOLDER_ENTRY_CAUSE},
    model::Pin,
    solve::{EdgeFact, NoSolution, Pkg, Reason, SolveError, Warning},
    version::{CommitId, Set, V, range_for_candidates, range_of},
};
use crate::{ExitCode, output::diagnostic::Diagnostic, source::SourceId};

mod range;
use range::{range_text, version_description};

type Fact = External<Pkg, Set, Reason>;
type Inference = Derived<Pkg, Set, Reason>;
type Terms = Map<Pkg, Term<Set>>;

const UNSATISFIABLE: &str = "your requirements are unsatisfiable";
const MAX_FAILURES: usize = 3;
const MAX_VERSIONS: usize = 5;
const RETRY_LOCK: &str = "retry `ks lock` when the source is reachable";

/// Explain a failure with the full derivation of the conflict.
pub fn explain(error: &SolveError) -> Diagnostic {
    explain_with(error, true)
}

/// Explain a failure. A name conflict is already summarised by its requirement
/// chains, so without `verbose` its derivation lines are left out.
pub fn explain_with(error: &SolveError, verbose: bool) -> Diagnostic {
    match error {
        SolveError::NoSolution(details) => explain_failure(details, verbose),
        SolveError::Catalog { error, fetch } => {
            let error = error.as_ref();
            let (source, message) = match error {
                CatalogError::Diagnostic(diagnostic) => return diagnostic.clone(),
                CatalogError::Source { source, message }
                | CatalogError::Candidate {
                    source, message, ..
                } => (source, message),
            };
            if message.starts_with(FOLDER_ENTRY_CAUSE) {
                return Diagnostic::new(
                    "could not resolve a folder catalog dependency",
                    ExitCode::Failure,
                )
                .cause(message)
                .help(unavailable_help(source, message, None, false));
            }
            if let Some(relative) = source.as_str().strip_prefix("path+") {
                return super::path_catalog::path_package_diagnostic(relative, message);
            }
            if let CatalogError::Candidate {
                retryable: false, ..
            } = error
            {
                return Diagnostic::new("could not read the package", ExitCode::Failure)
                    .cause(format!("{}: {message}", short_source(source)))
                    .help(unavailable_help(source, message, None, false));
            }
            let mut diagnostic =
                Diagnostic::new("could not read the repository", ExitCode::Failure)
                    .cause(format!("{}: {message}", short_source(source)))
                    .help("check the URL and your git credentials");
            if let Some(command) = fetch
                .as_ref()
                .and_then(crate::git::FetchUrl::ls_remote_command)
            {
                diagnostic = diagnostic.help(format!("run `{command}`"));
            }
            diagnostic
        }
        SolveError::TooManyUnavailable { source, reasons } => {
            let diagnostic = Diagnostic::new(
                format!(
                    "too many unavailable candidates for {}",
                    short_source(source)
                ),
                ExitCode::Failure,
            );
            add_unavailable(
                diagnostic,
                source,
                reasons.iter().filter_map(unavailable_version),
            )
        }
        SolveError::LockedMalware { source, version } => Diagnostic::new(
            format!(
                "locked version {version} of {} is flagged as malware",
                short_source(source)
            ),
            ExitCode::Failure,
        )
        .cause("the registry yanked this version as malware")
        .help("run `ks update <name>` once the owner publishes a clean version")
        .help("or remove the dependency, or pin another source"),
        SolveError::RetryableCandidate(skip) => Diagnostic::new(
            format!(
                "could not read {} {}",
                short_source(&skip.source),
                skip.skipped
            ),
            ExitCode::Failure,
        )
        .cause(&skip.message)
        .cause(format!(
            "selecting {} instead would silently downgrade the package",
            skip.chosen
        ))
        .help(RETRY_LOCK),
        SolveError::SelfDependency { source } => {
            Diagnostic::new("a package depends on itself", ExitCode::Failure).cause(format!(
                "`{}` declares its own source as a dependency",
                short_source(source)
            ))
        }
    }
}

pub fn warning_diagnostic(warning: &Warning) -> Diagnostic {
    match warning {
        Warning::TagMoved {
            source,
            edge_names,
            tag,
            locked,
            now,
            ..
        } => {
            let commands = edge_names
                .iter()
                .map(|name| format!("`ks update {name}`"))
                .collect::<Vec<_>>()
                .join(" or ");
            Diagnostic::warning(format!("tag {tag} of {} moved", short_source(source)))
                .cause(format!("locked commit {}", short_commit(locked)))
                .cause(format!("current commit {}", short_commit(now)))
                .help(format!(
                    "keeping the locked commit; run {commands} to take the new one"
                ))
        }
        Warning::CandidateSkipped {
            source,
            skipped,
            chosen,
            message,
            commit,
            retryable,
        } => {
            let repo = source.repo();
            let name = source
                .subdir()
                .unwrap_or(repo.as_str())
                .rsplit('/')
                .next()
                .unwrap_or(repo.as_str());
            Diagnostic::warning(format!(
                "`{name} {skipped}` was skipped: {message}; using {chosen}"
            ))
            .help(unavailable_help(source, message, Some(commit), *retryable))
        }
        Warning::LockedUnavailable {
            source,
            version,
            message,
            commit,
            retryable,
        } => Diagnostic::warning(format!(
            "locked {version} of {} is unavailable",
            short_source(source)
        ))
        .cause(message)
        .help("`ks lock` selected a new version and is keeping it")
        .help(if *retryable {
            "restore network access or the old commit to select it again".into()
        } else {
            unavailable_help(source, message, Some(commit), false)
        }),
        Warning::Delisted { key } => Diagnostic::warning(format!(
            "registry package {key} is delisted"
        ))
        .cause(
            "its owner or the registry operators removed it from search and short-name resolution",
        )
        .help("check the package before relying on it, or choose another source"),
        Warning::LockedYanked { source, version } => Diagnostic::warning(format!(
            "keeping locked version {version} of {}, which has been yanked",
            short_source(source)
        )),
    }
}

fn explain_failure(details: &NoSolution, verbose: bool) -> Diagnostic {
    let mut diagnostic = Diagnostic::new(
        "no version of your dependencies satisfies the requirements",
        ExitCode::Failure,
    );
    let formatter = Formatter { details };
    let mut hints = Vec::new();
    let mut name_conflicts = BTreeMap::<&str, BTreeMap<&SourceId, &EdgeFact>>::new();
    let mut seen = BTreeSet::new();
    let mut stack = vec![&details.tree];
    let mut facts = Vec::new();
    while let Some(node) = stack.pop() {
        match node {
            DerivationTree::External(fact) => facts.push(fact),
            DerivationTree::Derived(inference) => {
                if inference.shared_id.is_none_or(|id| seen.insert(id)) {
                    stack.extend([inference.cause2.as_ref(), inference.cause1.as_ref()]);
                }
            }
        }
    }

    let mut unavailable = BTreeMap::<&SourceId, BTreeSet<Unavailable<'_>>>::new();
    for fact in &facts {
        if let External::Custom(_, _, reason @ Reason::Unavailable { source, .. }) = fact
            && let Some(failure) = unavailable_version(reason)
        {
            unavailable.entry(source).or_default().insert(failure);
        }
    }
    if let Some((source, failures)) = unavailable.first_key_value()
        && unavailable.len() == 1
        && facts.iter().all(|fact| match fact {
            External::NotRoot(..) => true,
            External::FromDependencyOf(Pkg::Root, _, Pkg::Source(child), _)
            | External::NoVersions(Pkg::Source(child), _) => child == *source,
            External::Custom(_, _, Reason::Unavailable { .. }) => true,
            _ => false,
        })
    {
        let pkg = Pkg::Source((*source).clone());
        let edges = details
            .facts
            .edges
            .iter()
            .filter(|edge| edge.parent.is_none() && &edge.source == *source);
        let selection = if edges.clone().any(|edge| edge.pin.is_some()) {
            edges
                .map(|edge| formatter.edge_text(edge))
                .collect::<Vec<_>>()
                .join(" and ")
        } else {
            let requirement = edges.fold(Set::full(), |range, edge| {
                range.intersection(&range_of(&edge.req))
            });
            formatter.selection(&pkg, &requirement)
        };
        diagnostic = diagnostic.cause(format!(
            "your requirements need {selection}, but no matching version could be read",
        ));
        return add_unavailable(diagnostic, source, failures.iter().copied());
    }

    let mut requirements = BTreeMap::<&SourceId, Vec<&EdgeFact>>::new();
    let mut tagless = BTreeSet::new();
    for fact in &facts {
        match fact {
            External::NoVersions(Pkg::Source(source), range) => {
                if let Some(info) = details.facts.sources.get(source)
                    && info.tagged.is_empty()
                {
                    let name = formatter.package(&Pkg::Source(source.clone()));
                    if !info.has_default && info.pins.is_empty() {
                        hints.push(format!(
                            "{name}: the repository has no tags and no default branch commit"
                        ));
                    } else if !range.is_empty() && range != &Set::full() {
                        tagless.insert(source);
                    }
                }
            }
            External::FromDependencyOf(parent, versions, Pkg::Source(source), range) => {
                requirements.entry(source).or_default().extend(
                    formatter.edges(parent, versions).filter(|edge| {
                        &edge.source == source && range.intersection(&edge.range) == *range
                    }),
                );
            }
            External::Custom(_, _, Reason::NoCandidates(source)) => {
                let name = formatter.package(&Pkg::Source(source.clone()));
                hints.push(format!(
                    "{name}: the repository has no tags and no default branch commit"
                ));
            }
            External::FromDependencyOf(parent, versions, Pkg::Name(name), range) => {
                for edge in formatter
                    .edges(parent, versions)
                    .filter(|edge| &edge.name == name)
                {
                    if range.is_empty()
                        || formatter
                            .name_sources(name, range)
                            .any(|source| source == &edge.source)
                    {
                        name_conflicts
                            .entry(name)
                            .or_default()
                            .insert(&edge.source, edge);
                    }
                }
            }
            _ => {}
        }
    }

    let summarised = name_conflicts.values().any(|sources| sources.len() > 1);
    for (name, sources) in name_conflicts
        .into_iter()
        .filter(|(_, sources)| sources.len() > 1)
    {
        for (source, edge) in sources {
            let mut chain = formatter.chain(edge);
            chain.push(format!("`{name}` ({})", short_source(source)));
            diagnostic = diagnostic.cause(format!(
                "{} {} {}",
                chain[0],
                if chain[0] == "your requirements" {
                    "need"
                } else {
                    "needs"
                },
                chain[1..].join(", which needs "),
            ));
        }
        hints.push(format!("change the dependent that asks for the other source for `{name}` or require the same source from both; there is no override table"));
    }

    let mut pin_conflicts = Vec::new();
    for (source, edges) in &requirements {
        if tagless.contains(source) && edges.iter().any(|edge| !edge.req.comparators.is_empty()) {
            hints.push(tagless_hint(
                &formatter.package(&Pkg::Source((*source).clone())),
            ));
        }
        hints.extend(formatter.prerelease_hints(source, edges));
        pin_conflicts.extend(formatter.conflicting_pin_commits(source, edges));
        hints.extend(formatter.pin_hints(source, edges));
    }

    let show_derivation = verbose || !summarised;
    if show_derivation {
        let report = DefaultStringReporter::report_with_formatter(&details.tree, &formatter);
        for line in report.lines().filter(|line| !line.is_empty()) {
            diagnostic = diagnostic.cause(line);
        }
    }
    for conflict in pin_conflicts {
        diagnostic = diagnostic.cause(conflict);
    }
    if show_derivation && matches!(details.tree, DerivationTree::External(_)) {
        diagnostic = diagnostic.cause(format!("We can conclude that {UNSATISFIABLE}."));
    }
    for (source, failures) in unavailable {
        diagnostic = diagnostic.cause(format!(
            "unavailable versions of {}",
            formatter.package(&Pkg::Source(source.clone()))
        ));
        diagnostic = add_unavailable(diagnostic, source, failures.into_iter());
    }
    hints.extend(formatter.older_parent_hints(&facts));
    let mut seen_hints = BTreeSet::new();
    for hint in hints {
        if seen_hints.insert(hint.clone()) {
            diagnostic = diagnostic.help(hint);
        }
    }
    if !show_derivation {
        diagnostic = diagnostic.help("re-run with `-v` to see the full derivation");
    }
    diagnostic.help("run `ks lock` after changing a requirement")
}

type Unavailable<'a> = (&'a V, &'a str, &'a CommitId, bool);

fn unavailable_version(reason: &Reason) -> Option<Unavailable<'_>> {
    let Reason::Unavailable {
        version,
        message,
        commit,
        retryable,
        ..
    } = reason
    else {
        return None;
    };
    Some((version, message, commit, *retryable))
}

fn add_unavailable<'a>(
    mut diagnostic: Diagnostic,
    source: &SourceId,
    failures: impl Iterator<Item = Unavailable<'a>>,
) -> Diagnostic {
    let failures: BTreeSet<_> = failures.collect();
    for (version, message, commit, retryable) in failures.iter().take(MAX_FAILURES) {
        diagnostic = diagnostic.cause(format!(
            "{} exists but could not be read: {message}",
            version_description(version)
        ));
        let hint = unavailable_help(source, message, Some(commit), *retryable);
        if !diagnostic.help.contains(&hint) {
            diagnostic = diagnostic.help(hint);
        }
    }
    if failures.len() > MAX_FAILURES {
        diagnostic = diagnostic.cause(format!("and {} more", failures.len() - MAX_FAILURES));
    }
    diagnostic
}

fn unavailable_help(
    source: &SourceId,
    message: &str,
    commit: Option<&CommitId>,
    retryable: bool,
) -> String {
    if retryable {
        return RETRY_LOCK.into();
    }
    if message.starts_with(FOLDER_ENTRY_CAUSE) {
        return "give the dependency a source or remove it from the folder catalog entry".into();
    }
    let file = message
        .split_once(": ")
        .map(|(file, _)| file)
        .filter(|file| file.ends_with(".toml") || file.ends_with(".json"))
        .unwrap_or("the package manifest");
    let source = source
        .as_str()
        .strip_prefix("git+")
        .or_else(|| source.as_str().strip_prefix("path+"))
        .unwrap_or(source.as_str());
    let help = format!("fix {file} at {source}");
    match commit.filter(|commit| !commit.is_path_placeholder()) {
        Some(commit) => format!("{help} (commit {})", short_commit(commit)),
        None => help,
    }
}

fn pin_description(pin: &Pin) -> String {
    match pin {
        Pin::Rev(commit) => format!("rev {}", short_commit(commit)),
        Pin::Branch(branch) => format!("branch {branch}"),
        Pin::Tag(tag) => format!("tag {tag}"),
    }
}

fn tagless_hint(name: &str) -> String {
    format!(
        "{name} has no semver tags, so it can only be required as `*` or pinned with rev, branch or tag"
    )
}

fn short_commit(commit: &CommitId) -> &str {
    &commit.as_str()[..7]
}

fn short_source(source: &SourceId) -> String {
    let id = source.as_str();
    let body = id
        .strip_prefix("git+https://")
        .or_else(|| id.strip_prefix("git+ssh://"))
        .or_else(|| id.strip_prefix("path+"))
        .unwrap_or(id);
    match body.split_once("?subdir=") {
        Some((repo, subdir)) => format!("{repo} (subdir {subdir})"),
        None => body.into(),
    }
}

fn list_versions(versions: BTreeSet<&Version>, quote: bool) -> String {
    let mut list: Vec<_> = versions
        .iter()
        .take(MAX_VERSIONS)
        .map(|version| {
            if quote {
                format!("`{version}`")
            } else {
                version.to_string()
            }
        })
        .collect();
    if versions.len() > MAX_VERSIONS {
        list.push(format!("and {} more", versions.len() - MAX_VERSIONS));
    }
    list.join(", ")
}

struct Formatter<'a> {
    details: &'a NoSolution,
}

impl Formatter<'_> {
    fn tagged(&self, source: &SourceId) -> &[Version] {
        self.details
            .facts
            .sources
            .get(source)
            .map_or(&[], |info| &info.tagged)
    }

    fn edge_text(&self, edge: &EdgeFact) -> String {
        let mut requirement = edge.name.clone();
        if let Some(pin) = &edge.pin {
            requirement.push(' ');
            requirement.push_str(&pin_description(pin));
        }
        if !edge.req.comparators.is_empty() || edge.pin.is_none() {
            requirement.push(' ');
            requirement.push_str(&edge.req.to_string());
        }
        format!("`{requirement}`{}", self.source_suffix(&edge.source))
    }

    fn prerelease_hints(&self, source: &SourceId, edges: &[&EdgeFact]) -> Vec<String> {
        let tagged = self.tagged(source);
        let name = self.package(&Pkg::Source(source.clone()));
        edges.iter().filter_map(|edge| {
            if edge.pin.is_some() || tagged.iter().any(|version| edge.req.matches(version)) {
                return None;
            }
            let range = range_of(&edge.req);
            let prereleases: BTreeSet<_> = tagged.iter().filter(|version| {
                !version.pre.is_empty() && range.contains(&V::Tagged((*version).clone()))
            }).collect();
            let oldest = prereleases.first()?;
            let admitted = range.intersection(&Set::higher_than(V::Tagged((*oldest).clone())));
            let mut suggestion = range_text(&admitted, tagged);
            if oldest.pre.as_str() == "0" {
                let core = Version::new(oldest.major, oldest.minor, oldest.patch);
                suggestion = suggestion.replacen(&format!(">={core}"), &format!(">={oldest}"), 1);
            }
            let qualifier = if prereleases.len() == tagged.len() { "" } else { " in the requested range" };
            let versions = list_versions(prereleases, true);
            Some(format!(
                "{name}: only prerelease versions exist{qualifier} ({versions}); require `{}` to use one",
                suggestion,
            ))
        }).collect()
    }

    fn conflicting_pin_commits(&self, source: &SourceId, edges: &[&EdgeFact]) -> Vec<String> {
        let Some(info) = self.details.facts.sources.get(source) else {
            return Vec::new();
        };
        let pins: Vec<_> = info
            .pins
            .iter()
            .filter(|pin| {
                edges
                    .iter()
                    .any(|edge| edge.pin.as_ref() == Some(&pin.requested))
            })
            .collect();
        let mut messages = Vec::new();
        for (index, left) in pins.iter().enumerate() {
            for right in &pins[index + 1..] {
                if left.requested != right.requested && left.commit != right.commit {
                    messages.push(format!(
                        "`{}` and `{}` select different commits of {}",
                        pin_description(&left.requested),
                        pin_description(&right.requested),
                        short_source(source)
                    ));
                }
            }
        }
        messages
    }

    fn older_parent_hints(&self, facts: &[&Fact]) -> Vec<String> {
        let mut hints = Vec::new();
        for fact in facts {
            let External::FromDependencyOf(
                Pkg::Source(parent),
                versions,
                Pkg::Source(child),
                required,
            ) = fact
            else {
                continue;
            };
            let Some(V::Tagged(current)) = versions.as_singleton() else {
                continue;
            };
            let mut roots = self
                .details
                .facts
                .edges
                .iter()
                .filter(|edge| edge.parent.is_none());
            if let Some(root) = roots.clone().find(|edge| {
                edge.source == *child
                    && edge.pin.is_none()
                    && edge.range.intersection(required).is_empty()
            }) && roots.any(|edge| {
                edge.source == *parent && edge.pin.is_none() && !edge.req.comparators.is_empty()
            }) && let Some(older) = self
                .tagged(parent)
                .iter()
                .filter(|version| version.pre.is_empty() && *version < current)
                .max()
            {
                let older_version = V::Tagged(older.clone());
                let mut dependencies = self
                    .details
                    .facts
                    .edges
                    .iter()
                    .filter(|edge| {
                        edge.parent.as_ref() == Some(parent)
                            && edge.parent_version.as_ref() == Some(&older_version)
                            && edge.source == *child
                    })
                    .peekable();
                let known = dependencies.peek().is_some();
                let older_needs =
                    dependencies.fold(Set::full(), |range, edge| range.intersection(&edge.range));
                if !known || !older_needs.intersection(&root.range).is_empty() {
                    let selection = self
                        .selection(&Pkg::Source(parent.clone()), &Set::singleton(older_version));
                    let requirement = self.edge_text(root);
                    hints.push(if known {
                        format!("try {selection}, which allows {requirement}")
                    } else {
                        format!("try {selection} if it supports {requirement}")
                    });
                }
            }
        }
        hints
    }

    fn pin_hints(&self, source: &SourceId, edges: &[&EdgeFact]) -> Vec<String> {
        let Some(info) = self.details.facts.sources.get(source) else {
            return Vec::new();
        };
        let mut hints = Vec::new();
        let name = self.package(&Pkg::Source(source.clone()));
        for pin in &info.pins {
            if !edges
                .iter()
                .any(|edge| edge.pin.as_ref() == Some(&pin.requested))
            {
                continue;
            }
            for edge in edges {
                if !range_for_candidates(&edge.req, &info.tagged).contains(&pin.as_version) {
                    hints.push(format!(
                        "the `{}` pin for {name} selects {}, which conflicts with requirement `{}`",
                        pin_description(&pin.requested),
                        version_description(&pin.as_version),
                        edge.req,
                    ));
                }
            }
        }
        hints
    }

    fn source_name<'a>(&'a self, source: &'a SourceId) -> &'a str {
        self.details
            .names
            .get(source)
            .map_or_else(|| source.as_str(), String::as_str)
    }

    fn source_suffix(&self, source: &SourceId) -> String {
        let name = self.source_name(source);
        if self
            .details
            .names
            .iter()
            .any(|(other, other_name)| other != source && other_name == name)
        {
            format!(" ({})", short_source(source))
        } else {
            String::new()
        }
    }

    fn package(&self, pkg: &Pkg) -> String {
        self.selection(pkg, &Set::full())
    }

    fn selection(&self, pkg: &Pkg, range: &Set) -> String {
        match pkg {
            Pkg::Root => "your requirements".into(),
            Pkg::Source(source) => {
                let name = self.source_name(source);
                let suffix = self.source_suffix(source);
                match range.as_singleton() {
                    Some(V::Fixed(commit)) if commit.is_path_placeholder() => {
                        let location = source.as_str().strip_prefix("path+");
                        return format!(
                            "`{name}` (path {})",
                            location.unwrap_or(&short_source(source))
                        );
                    }
                    Some(V::Fixed(commit)) => {
                        return format!("`{name}`{suffix} at commit `{}`", short_commit(commit));
                    }
                    Some(V::Tagged(version)) => return format!("`{name} {version}`{suffix}"),
                    None => {}
                }
                let text = range_text(range, self.tagged(source));
                if text == "any version" {
                    format!("`{name}`{suffix}")
                } else if let Some(versions) = text.strip_prefix("every version except ") {
                    format!("every version of `{name}`{suffix} except {versions}")
                } else if let Some((requirement, exceptions)) = text.split_once(" except ") {
                    format!(
                        "versions of `{name}`{suffix} matching `{requirement}` except {exceptions}"
                    )
                } else if text.contains(" or ") {
                    format!("versions of `{name}`{suffix} matching `{text}`")
                } else {
                    format!("`{name} {text}`{suffix}")
                }
            }
            Pkg::Name(name) => {
                let sources = self
                    .name_sources(name, range)
                    .map(short_source)
                    .collect::<Vec<_>>();
                match sources.as_slice() {
                    [] if range.is_empty() => format!("`{name}` from conflicting sources"),
                    [] => format!("`{name}`"),
                    _ => format!("`{name}` from {}", sources.join(" or ")),
                }
            }
        }
    }

    fn name_sources<'a>(
        &'a self,
        name: &'a str,
        range: &'a Set,
    ) -> impl Iterator<Item = &'a SourceId> {
        self.details
            .facts
            .name_sources
            .iter()
            .filter_map(move |((candidate, index), source)| {
                (candidate == name
                    && range.contains(&V::Tagged(semver::Version::new(0, 0, u64::from(*index)))))
                .then_some(source)
            })
    }

    fn edges<'a>(
        &'a self,
        parent: &'a Pkg,
        versions: &'a Set,
    ) -> impl Iterator<Item = &'a EdgeFact> {
        self.details
            .facts
            .edges
            .iter()
            .filter(move |edge| match parent {
                Pkg::Root => edge.parent.is_none(),
                Pkg::Source(source) => {
                    edge.parent.as_ref() == Some(source)
                        && edge
                            .parent_version
                            .as_ref()
                            .is_some_and(|version| versions.contains(version))
                }
                Pkg::Name(_) => false,
            })
    }

    fn chain(&self, claim: &EdgeFact) -> Vec<String> {
        let Some(parent) = claim.parent.as_ref().zip(claim.parent_version.as_ref()) else {
            return vec!["your requirements".into()];
        };
        let mut next_step = BTreeMap::from([(parent, None)]);
        let mut pending = VecDeque::from([parent]);
        while let Some(step @ (source, version)) = pending.pop_front() {
            for edge in self
                .details
                .facts
                .edges
                .iter()
                .filter(|edge| &edge.source == source && edge.range.contains(version))
            {
                let Some(prior) = edge.parent.as_ref().zip(edge.parent_version.as_ref()) else {
                    let mut chain = vec!["your requirements".into()];
                    let mut at = Some(step);
                    while let Some(node) = at {
                        chain.push(self.chain_package(node.0, node.1));
                        at = next_step[&node];
                    }
                    return chain;
                };
                if let std::collections::btree_map::Entry::Vacant(entry) = next_step.entry(prior) {
                    entry.insert(Some(step));
                    pending.push_back(prior);
                }
            }
        }
        vec![self.package(&Pkg::Source(parent.0.clone()))]
    }

    fn chain_package(&self, source: &SourceId, version: &V) -> String {
        let aliases: BTreeSet<_> = self
            .details
            .facts
            .edges
            .iter()
            .filter(|edge| &edge.source == source && edge.range.contains(version))
            .map(|edge| format!("`{}`", edge.name))
            .collect();
        if aliases.len() > 1 {
            let aliases = aliases.into_iter().collect::<Vec<_>>().join(" and ");
            format!("{aliases} ({})", short_source(source))
        } else {
            self.package(&Pkg::Source(source.clone()))
        }
    }

    fn dependency(&self, parent: &Pkg, parent_set: &Set, child: &str) -> String {
        if *parent == Pkg::Root {
            format!("your requirements need {child}")
        } else {
            format!("{} depends on {child}", self.selection(parent, parent_set))
        }
    }

    fn conclude(&self, subject: &str, terms: &Terms) -> String {
        format!(
            "{subject}, we can conclude that {}.",
            self.format_terms(terms)
        )
    }

    /// A package with exactly one candidate has "no other versions" by
    /// definition, so that clause tells the reader nothing.
    fn single_candidate(&self, fact: &Fact) -> bool {
        let External::NoVersions(Pkg::Source(source), versions) = fact else {
            return false;
        };
        let Some(info) = self.details.facts.sources.get(source) else {
            return false;
        };
        match versions.complement().as_singleton() {
            Some(V::Fixed(_)) => info.tagged.is_empty(),
            Some(V::Tagged(_)) => info.tagged.len() == 1 && !info.has_fixed,
            None => false,
        }
    }

    fn external_pair(&self, prefix: &str, first: &Fact, second: &Fact, terms: &Terms) -> String {
        if self.single_candidate(first) != self.single_candidate(second) {
            let kept = if self.single_candidate(first) {
                second
            } else {
                first
            };
            return self.conclude(&format!("{prefix} {}", self.format_external(kept)), terms);
        }
        if let (
            External::FromDependencyOf(Pkg::Root, _, first, a),
            External::FromDependencyOf(Pkg::Root, _, second, b),
        ) = (first, second)
        {
            let mut requirements = [self.selection(first, a), self.selection(second, b)];
            requirements.sort();
            if requirements[0] == requirements[1] {
                return self.conclude(
                    &format!("{prefix} your requirements need {}", requirements[0]),
                    terms,
                );
            }
            return self.conclude(
                &format!(
                    "{prefix} your requirements need {} and {}",
                    requirements[0], requirements[1]
                ),
                terms,
            );
        }
        let (first, second) = if matches!(first, External::NoVersions(..) | External::Custom(..))
            && matches!(second, External::FromDependencyOf(..))
        {
            (second, first)
        } else {
            (first, second)
        };
        self.conclude(
            &format!(
                "{prefix} {} and {}",
                self.format_external(first),
                self.format_external(second)
            ),
            terms,
        )
    }

    fn reference(&self, id: usize, inference: &Inference) -> String {
        format!("{} ({id})", self.format_terms(&inference.terms))
    }
}

impl ReportFormatter<Pkg, Set, Reason> for Formatter<'_> {
    type Output = String;

    fn format_external(&self, fact: &Fact) -> String {
        match fact {
            External::NotRoot(..) => "your requirements must be satisfied".into(),
            External::NoVersions(pkg, versions)
                if versions == &Set::full()
                    && !matches!(pkg, Pkg::Source(source) if !self.tagged(source).is_empty()) =>
            {
                format!("{} has no available versions", self.package(pkg))
            }
            External::NoVersions(pkg, versions) => {
                let tagged = match pkg {
                    Pkg::Source(source) => self.tagged(source),
                    _ => &[],
                };
                let name = self.package(pkg);
                if let Some(only) = versions.complement().as_singleton() {
                    format!(
                        "{name} has no versions other than {}",
                        version_description(only)
                    )
                } else {
                    let text = range_text(versions, tagged);
                    let available = list_versions(tagged.iter().collect(), false);
                    let mut description = if text == "any version" {
                        format!("{name} has no eligible versions")
                    } else if let Some(excluded) = text.strip_prefix("every version except ") {
                        format!("{name} has no versions apart from {excluded}")
                    } else if let Some((requirement, exceptions)) = text.split_once(" except ") {
                        format!(
                            "{name} has no versions matching `{requirement}` other than {exceptions}"
                        )
                    } else {
                        format!("{name} has no versions matching `{text}`")
                    };
                    if !available.is_empty() {
                        description.push_str("; available: ");
                        description.push_str(&available);
                    }
                    description
                }
            }
            External::FromDependencyOf(parent, parent_set, child, child_set)
                if child_set.is_empty() =>
            {
                if *parent == Pkg::Root {
                    if let Pkg::Source(source) = child {
                        let edges: Vec<_> = self
                            .edges(parent, parent_set)
                            .filter(|edge| &edge.source == source)
                            .map(|edge| self.edge_text(edge))
                            .collect();
                        match edges.as_slice() {
                            [] => {}
                            [edge] => return format!("your requirements need {edge}"),
                            _ => {
                                return format!(
                                    "your requirements need {} at the same time",
                                    edges.join(" and ")
                                );
                            }
                        }
                    }
                    format!(
                        "your requirements have conflicting constraints for {}",
                        self.package(child)
                    )
                } else {
                    format!(
                        "{} has conflicting requirements for {}",
                        self.selection(parent, parent_set),
                        self.package(child)
                    )
                }
            }
            External::FromDependencyOf(parent, parent_set, child, child_set) => {
                let selection = if let Pkg::Source(source) = child
                    && let Some(edge) = self.edges(parent, parent_set).find(|edge| {
                        &edge.source == source
                            && (edge.pin.is_some() || edge.req.to_string().starts_with('='))
                            && edge.range == *child_set
                    }) {
                    self.edge_text(edge)
                } else {
                    self.selection(child, child_set)
                };
                self.dependency(parent, parent_set, &selection)
            }
            External::Custom(
                _,
                _,
                Reason::Unavailable {
                    source, version, ..
                },
            ) => format!(
                "{} could not be read",
                self.selection(
                    &Pkg::Source(source.clone()),
                    &Set::singleton(version.clone())
                )
            ),
            External::Custom(_, _, Reason::NoCandidates(source)) => format!(
                "{} has no available versions",
                self.package(&Pkg::Source(source.clone()))
            ),
            External::Custom(_, _, reason @ Reason::PinUnresolved { .. }) => reason.to_string(),
        }
    }

    fn format_terms(&self, terms: &Terms) -> String {
        let mut packages: Vec<_> = terms.iter().filter(|(pkg, _)| **pkg != Pkg::Root).collect();
        packages.sort_by_key(|(pkg, _)| *pkg);
        match packages.as_slice() {
            [] => UNSATISFIABLE.into(),
            [(pkg, Term::Positive(range))] => {
                format!("{} cannot be used", self.selection(pkg, range))
            }
            [(pkg, Term::Negative(range))] => {
                format!("your requirements need {}", self.selection(pkg, range))
            }
            [(parent, Term::Positive(a)), (child, Term::Negative(b))]
            | [(child, Term::Negative(b)), (parent, Term::Positive(a))] => {
                self.dependency(parent, a, &self.selection(child, b))
            }
            _ => {
                let items = packages
                    .iter()
                    .map(|(pkg, term)| match term {
                        Term::Positive(range) => self.selection(pkg, range),
                        Term::Negative(range) => {
                            format!("the absence of {}", self.selection(pkg, range))
                        }
                    })
                    .collect::<Vec<_>>();
                format!("{} cannot be used together", items.join(" and "))
            }
        }
    }

    fn explain_both_external(&self, first: &Fact, second: &Fact, terms: &Terms) -> String {
        self.external_pair("Because", first, second, terms)
    }

    fn explain_both_ref(
        &self,
        first: usize,
        a: &Inference,
        second: usize,
        b: &Inference,
        terms: &Terms,
    ) -> String {
        self.conclude(
            &format!(
                "Because {} and {}",
                self.reference(first, a),
                self.reference(second, b)
            ),
            terms,
        )
    }

    fn explain_ref_and_external(
        &self,
        id: usize,
        inference: &Inference,
        fact: &Fact,
        terms: &Terms,
    ) -> String {
        if self.single_candidate(fact) {
            return self.conclude(&format!("Because {}", self.reference(id, inference)), terms);
        }
        self.conclude(
            &format!(
                "Because {} and {}",
                self.reference(id, inference),
                self.format_external(fact)
            ),
            terms,
        )
    }

    fn and_explain_external(&self, fact: &Fact, terms: &Terms) -> String {
        if self.single_candidate(fact) {
            return self.conclude("And so", terms);
        }
        self.conclude(
            &format!("And because {}", self.format_external(fact)),
            terms,
        )
    }

    fn and_explain_ref(&self, id: usize, inference: &Inference, terms: &Terms) -> String {
        self.conclude(
            &format!("And because {}", self.reference(id, inference)),
            terms,
        )
    }

    fn and_explain_prior_and_external(&self, prior: &Fact, fact: &Fact, terms: &Terms) -> String {
        self.external_pair("And because", prior, fact, terms)
    }
}

#[cfg(test)]
mod tests;
