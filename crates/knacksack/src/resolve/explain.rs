//! Plain-language solver diagnostics.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    ops::Bound::{Excluded, Included, Unbounded},
};

use pubgrub::{
    DefaultStringReporter, DerivationTree, Derived, External, Map, ReportFormatter, Reporter, Term,
};

use super::{
    catalog::CatalogError,
    model::Pin,
    solve::{EdgeFact, NoSolution, Pkg, Reason, SolveError, Warning},
    version::{CommitId, Set, V, range_for_candidates},
};
use crate::{ExitCode, output::diagnostic::Diagnostic, source::SourceId};

type Fact = External<Pkg, Set, Reason>;
type Inference = Derived<Pkg, Set, Reason>;
type Terms = Map<Pkg, Term<Set>>;

const UNSATISFIABLE: &str = "your requirements are unsatisfiable";

pub fn explain(error: &SolveError) -> Diagnostic {
    match error {
        SolveError::NoSolution(details) => explain_failure(details),
        SolveError::Catalog { error, fetch } => {
            let (source, message) = match error {
                CatalogError::Source { source, message }
                | CatalogError::Candidate { source, message } => (source, message),
            };
            let mut diagnostic = Diagnostic::new(
                format!("could not read the repository ({})", short_source(source)),
                ExitCode::Failure,
            )
            .cause(format!("{source}: {message}"))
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
            let mut diagnostic = Diagnostic::new(
                format!(
                    "too many unavailable candidates for {}",
                    short_source(source)
                ),
                ExitCode::Failure,
            );
            for reason in reasons.iter().take(5) {
                diagnostic = diagnostic.cause(reason.to_string());
            }
            if reasons.len() > 5 {
                diagnostic = diagnostic.cause(format!(
                    "and {} more unavailable candidates",
                    reasons.len() - 5
                ));
            }
            diagnostic
        }
        SolveError::LockedMalware { source, version } => Diagnostic::new(
            format!(
                "your lock contains malware: {} {version}",
                short_source(source)
            ),
            ExitCode::Failure,
        )
        .help("`ks update <name>` requires a clean version")
        .help("remove the dependency or pin another source"),
        SolveError::SelfDependency { source } => {
            Diagnostic::new("a package depends on itself", ExitCode::Failure).cause(format!(
                "`{source}` declares its own source as a dependency"
            ))
        }
    }
}

pub fn warning_diagnostic(warning: &Warning) -> Diagnostic {
    match warning {
        Warning::TagMoved {
            source,
            edge_name,
            version,
            locked,
            now,
        } => Diagnostic::warning(format!("tag v{version} of {} moved", short_source(source)))
            .cause(format!("locked commit {}", short_commit(locked)))
            .cause(format!("current commit {}", short_commit(now)))
            .help(format!(
                "keeping the locked commit; run `ks update {edge_name}` to take the new one"
            )),
        Warning::LockedUnavailable {
            source,
            version,
            message,
        } => Diagnostic::warning(format!(
            "locked {version} of {} is unavailable",
            short_source(source)
        ))
        .cause(message)
        .help("`ks lock` selected a new version and is keeping it")
        .help("restore network access or the old commit to select it again"),
        Warning::LockedYanked { source, version } => Diagnostic::warning(format!(
            "keeping locked version {version} of {}, which has been yanked",
            short_source(source)
        )),
    }
}

fn explain_failure(details: &NoSolution) -> Diagnostic {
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
            External::Custom(
                _,
                _,
                Reason::Unavailable {
                    source,
                    version,
                    message,
                },
            ) => {
                let name = formatter.source_name(source);
                let source_label = formatter.source_suffix(source, true);
                let next = if facts
                    .iter()
                    .any(|fact| older_candidate(fact, source, version))
                {
                    "the next older version was tried"
                } else {
                    "no other matching version was left"
                };
                hints.push(format!(
                    "`{name} {version}`{source_label} could not be read: {message}; {next}"
                ));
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
            External::Custom(_, _, reason @ Reason::PinUnresolved { .. }) => {
                diagnostic = diagnostic.cause(reason.to_string());
            }
            _ => {}
        }
    }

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

    for (source, edges) in requirements {
        if tagless.contains(source) && edges.iter().any(|edge| !edge.req.comparators.is_empty()) {
            hints.push(tagless_hint(
                &formatter.package(&Pkg::Source(source.clone())),
            ));
        }
        hints.extend(formatter.pin_hints(source, &edges));
    }

    let report = DefaultStringReporter::report_with_formatter(&details.tree, &formatter);
    for line in report.lines().filter(|line| !line.is_empty()) {
        diagnostic = diagnostic.cause(line);
    }
    if matches!(details.tree, DerivationTree::External(_)) {
        diagnostic = diagnostic.cause(format!("We can conclude that {UNSATISFIABLE}."));
    }
    let mut seen_hints = BTreeSet::new();
    for hint in hints {
        if seen_hints.insert(hint.clone()) {
            diagnostic = diagnostic.help(hint);
        }
    }
    diagnostic.help("run ks lock after changing a requirement")
}

fn older_candidate(fact: &Fact, source: &SourceId, version: &V) -> bool {
    let V::Tagged(version) = version else {
        return false;
    };
    match fact {
        External::Custom(
            _,
            _,
            Reason::Unavailable {
                source: other,
                version: V::Tagged(older),
                ..
            },
        ) => other == source && older < version,
        External::FromDependencyOf(Pkg::Source(other), versions, _, _) => {
            other == source
                && matches!(versions.as_singleton(), Some(V::Tagged(older)) if older < version)
        }
        _ => false,
    }
}

fn pin_description(pin: &Pin) -> String {
    match pin {
        Pin::Rev(commit) => format!("rev `{}`", short_commit(commit)),
        Pin::Branch(branch) => format!("branch `{branch}`"),
        Pin::Tag(tag) => format!("tag `{tag}`"),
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

fn range_text(range: &Set) -> String {
    if range == &Set::full() {
        return "any version".into();
    }
    if range.is_empty() {
        return "no version".into();
    }
    range
        .iter()
        .map(|(start, end)| {
            if let (Included(start), Included(end)) = (start, end)
                && start == end
            {
                return start.to_string();
            }
            let mut parts = Vec::new();
            match start {
                Included(v) => parts.push(format!(">={}", bound_version(v))),
                Excluded(v) => parts.push(format!(">{v}")),
                Unbounded => {}
            }
            match end {
                Included(v) => parts.push(format!("<={v}")),
                Excluded(V::Fixed(c)) if c.as_str().bytes().all(|b| b == b'0') => {
                    if parts.is_empty() {
                        parts.push("any tagged version".into());
                    }
                }
                Excluded(v) => parts.push(format!("<{}", bound_version(v))),
                Unbounded => {}
            }
            parts.join(", ")
        })
        .collect::<Vec<_>>()
        .join(" or ")
}

fn bound_version(version: &V) -> String {
    match version {
        V::Tagged(v) if v.pre.as_str() == "0" && v.build.is_empty() => {
            format!("{}.{}.{}", v.major, v.minor, v.patch)
        }
        _ => version.to_string(),
    }
}

struct Formatter<'a> {
    details: &'a NoSolution,
}

impl Formatter<'_> {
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
                        "the {} pin for {name} selects `{}`, which conflicts with requirement `{}`",
                        pin_description(&pin.requested),
                        pin.as_version,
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

    fn source_suffix(&self, source: &SourceId, force: bool) -> String {
        let name = self.source_name(source);
        if force
            || self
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
                let range_text = if range == &Set::full() {
                    String::new()
                } else if range.is_empty() || range.as_singleton().is_some() {
                    format!(" {}", range_text(range))
                } else {
                    let text = range_text(range);
                    if text.starts_with(['<', '>']) {
                        text
                    } else {
                        format!(" {text}")
                    }
                };
                let suffix = self.source_suffix(source, false);
                format!("`{name}{range_text}`{suffix}")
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
                        chain.push(self.package(&Pkg::Source(node.0.clone())));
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

    fn external_pair(&self, prefix: &str, first: &Fact, second: &Fact, terms: &Terms) -> String {
        if let (
            External::FromDependencyOf(Pkg::Root, _, first, a),
            External::FromDependencyOf(Pkg::Root, _, second, b),
        ) = (first, second)
        {
            let mut requirements = [self.selection(first, a), self.selection(second, b)];
            requirements.sort();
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
            External::NoVersions(pkg, versions) if versions == &Set::full() => {
                format!("{} has no available versions", self.package(pkg))
            }
            External::NoVersions(pkg, versions) => {
                if let Some(only) = versions.complement().as_singleton() {
                    format!("{} has no versions other than `{only}`", self.package(pkg))
                } else {
                    format!(
                        "{} has no versions matching `{}`",
                        self.package(pkg),
                        range_text(versions)
                    )
                }
            }
            External::FromDependencyOf(parent, parent_set, child, child_set)
                if child_set.is_empty() =>
            {
                if *parent == Pkg::Root {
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
                self.dependency(parent, parent_set, &self.selection(child, child_set))
            }
            External::Custom(
                _,
                _,
                Reason::Unavailable {
                    source, version, ..
                },
            ) => format!(
                "`{} {version}`{} could not be read",
                self.source_name(source),
                self.source_suffix(source, true)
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
