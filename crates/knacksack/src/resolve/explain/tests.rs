use super::*;
use crate::resolve::{
    catalog::FakeCatalog,
    model::{Edge, Pin, SourceRef},
    solve::{Locked, LockedChoice, Problem, Upgrade, solve},
    solver_tests::{commit, src},
};
use crate::{ExitCode, output::theme::Theme};

fn edge(name: &str, req: &str, source: &SourceRef) -> Edge {
    Edge {
        name: name.into(),
        req: req.parse().unwrap(),
        source: source.clone(),
        pin: None,
        without: Vec::new(),
        agents: Vec::new(),
    }
}

fn problem(roots: Vec<Edge>) -> Problem {
    Problem {
        roots,
        locked: Locked::default(),
        upgrade: Upgrade::None,
    }
}

fn failure(catalog: &FakeCatalog, roots: Vec<Edge>) -> SolveError {
    solve(catalog, &problem(roots)).unwrap_err()
}

fn render(diagnostic: &Diagnostic, width: usize) -> String {
    let mut out = Vec::new();
    diagnostic.render(&mut out, &Theme::plain(width)).unwrap();
    String::from_utf8(out).unwrap()
}

fn assert_golden(diagnostic: &Diagnostic, expected: &str) {
    let actual = render(diagnostic, 100);
    assert_eq!(actual, expected.replace("\r\n", "\n"));
    for width in [60, 100] {
        let actual = render(diagnostic, width);
        for forbidden in ["∅", " | ", "{", "\u{2014}"] {
            assert!(!actual.contains(forbidden), "{actual}");
        }
        assert!(actual.is_ascii(), "{actual}");
        let labels: Vec<_> = actual
            .lines()
            .filter_map(|line| {
                line.strip_prefix("  cause: ")
                    .map(|_| false)
                    .or_else(|| line.strip_prefix("  help: ").map(|_| true))
            })
            .collect();
        assert_eq!(
            labels,
            [
                vec![false; diagnostic.causes.len()],
                vec![true; diagnostic.help.len()]
            ]
            .concat(),
            "{actual}",
        );
    }
}

#[test]
fn root_requirement_has_no_matching_version() {
    let a = src("shared");
    let catalog = FakeCatalog::default().package(&a, [("1.0.0", vec![])]);
    let diagnostic = explain(&failure(&catalog, vec![edge("shared", "^2", &a)]));
    assert_eq!(diagnostic.code, ExitCode::Failure);
    assert_golden(
        &diagnostic,
        "error: no version of your dependencies satisfies the requirements\n  cause: Because your requirements need `shared>=2.0.0, <3.0.0` and `shared` has no versions\n         matching `>=2.0.0, <3.0.0`, we can conclude that your requirements are unsatisfiable.\n  help: run ks lock after changing a requirement\n",
    );
}

#[test]
fn tagless_source_keeps_the_catalog_fact_separate_from_missing_versions() {
    let a = src("shared");
    let catalog = FakeCatalog::default().tagless(&a, commit(1), vec![]);
    let error = failure(&catalog, vec![edge("shared", "^1", &a)]);
    let SolveError::NoSolution(details) = &error else {
        panic!("{error:?}")
    };
    assert!(details.facts.sources[&a.id].tagged.is_empty());
    assert!(details.facts.sources[&a.id].has_default);
    assert_golden(
        &explain(&error),
        "error: no version of your dependencies satisfies the requirements\n  cause: Because your requirements need `shared>=1.0.0, <2.0.0` and `shared` has no versions\n         matching `>=1.0.0, <2.0.0`, we can conclude that your requirements are unsatisfiable.\n  help: `shared` has no semver tags, so it can only be required as `*` or pinned with rev, branch or\n        tag\n  help: run ks lock after changing a requirement\n",
    );
}

#[test]
fn pin_conflict_keeps_the_requested_range_and_the_pinned_version() {
    let a = src("shared");
    let catalog = FakeCatalog::default().package(&a, [("1.0.0", vec![]), ("2.0.0", vec![])]);
    let mut requirement = edge("shared", "^2", &a);
    requirement.pin = Some(Pin::Tag("1.0.0".into()));
    let error = failure(&catalog, vec![requirement]);
    let SolveError::NoSolution(details) = &error else {
        panic!("{error:?}")
    };
    assert_eq!(details.facts.edges[0].req.to_string(), "^2");
    assert_eq!(
        details.facts.sources[&a.id].pins[0].as_version.to_string(),
        "1.0.0"
    );
    assert_golden(&explain(&error), include_str!("pin.txt"));
}

#[test]
fn unavailable_only_candidate_leaves_none_to_try() {
    let a = src("shared");
    let catalog = FakeCatalog::default()
        .package(&a, [("1.2.0", vec![])])
        .unavailable(&a, "1.2.0");
    assert_golden(
        &explain(&failure(&catalog, vec![edge("shared", "*", &a)])),
        include_str!("unavailable.txt"),
    );
}

#[test]
fn empty_repository_has_no_default_branch_commit() {
    let a = src("shared");
    assert_golden(
        &explain(&failure(
            &FakeCatalog::default(),
            vec![edge("shared", "*", &a)],
        )),
        include_str!("empty.txt"),
    );
}

#[test]
fn diamond_explains_both_incompatible_shared_requirements() {
    let (roadmap, report, shared) = (src("roadmap"), src("report"), src("shared"));
    let catalog = FakeCatalog::default()
        .package(&roadmap, [("1.0.0", vec![("shared", "^2", &shared, None)])])
        .package(&report, [("1.0.0", vec![("shared", "^1", &shared, None)])])
        .package(&shared, [("1.0.0", vec![]), ("2.0.0", vec![])]);
    assert_golden(
        &explain(&failure(
            &catalog,
            vec![edge("roadmap", "*", &roadmap), edge("report", "*", &report)],
        )),
        include_str!("diamond.txt"),
    );
}

#[test]
fn name_conflict_names_both_sources_and_their_parents() {
    let (left, right, first, second) = (
        src("left"),
        src("right"),
        src("one/shared"),
        src("two/shared"),
    );
    let catalog = FakeCatalog::default()
        .package(&left, [("1.0.0", vec![("shared", "*", &first, None)])])
        .package(&right, [("1.0.0", vec![("shared", "*", &second, None)])])
        .package(&first, [("1.0.0", vec![])])
        .package(&second, [("1.0.0", vec![])]);
    let error = failure(
        &catalog,
        vec![edge("left", "*", &left), edge("right", "*", &right)],
    );
    let SolveError::NoSolution(details) = &error else {
        panic!("{error:?}")
    };
    assert_eq!(details.facts.name_sources[&("shared".into(), 0)], first.id);
    assert_eq!(details.facts.name_sources[&("shared".into(), 1)], second.id);
    assert_golden(&explain(&error), include_str!("name.txt"));
}

#[test]
fn deep_chain_keeps_every_step() {
    let [a, b, c, d, e] = ["a", "b", "c", "d", "e"].map(src);
    let catalog = FakeCatalog::default()
        .package(&a, [("1.0.0", vec![("b", "*", &b, None)])])
        .package(&b, [("1.0.0", vec![("c", "*", &c, None)])])
        .package(&c, [("1.0.0", vec![("d", "*", &d, None)])])
        .package(&d, [("1.0.0", vec![("e", "^2", &e, None)])])
        .package(&e, [("1.0.0", vec![])]);
    assert_golden(
        &explain(&failure(&catalog, vec![edge("a", "*", &a)])),
        include_str!("deep.txt"),
    );
}

#[test]
fn moved_tag_warns_with_the_original_edge_name() {
    let a = src("repo");
    let catalog = FakeCatalog::default().package(&a, [("1.2.0", vec![])]);
    let mut problem = problem(vec![edge("shared", "*", &a)]);
    problem.locked.0.insert(
        a.id.clone(),
        LockedChoice {
            version: Some("1.2.0".parse().unwrap()),
            commit: Some(CommitId::from(
                &"a123456000000000000000000000000000000000"
                    .parse::<crate::git::Commit>()
                    .unwrap(),
            )),
            ..LockedChoice::default()
        },
    );
    let solution = solve(&catalog, &problem).unwrap();
    assert_golden(
        &warning_diagnostic(&solution.warnings[0]),
        "warning: tag v1.2.0 of example.org/repo moved\n  cause: locked commit a123456\n  cause: current commit 0000000\n  help: keeping the locked commit; run `ks update shared` to take the new one\n",
    );
}

#[test]
fn catalog_failure_exposes_identity_and_a_credential_free_retry_command() {
    let mut a = src("shared");
    a.fetch = Some(crate::git::FetchUrl::parse("https://secret@example.org/shared").unwrap());
    a.id = SourceId::parse_git("https://example.org/shared", Some("packages/tools")).unwrap();
    let error = failure(
        &FakeCatalog::default().source_error(&a),
        vec![edge("shared", "*", &a)],
    );
    assert_golden(
        &explain(&error),
        "error: could not read the repository (example.org/shared (subdir packages/tools))\n  cause: git+https://example.org/shared?subdir=packages/tools: repository unreachable\n  help: check the URL and your git credentials\n  help: run `git ls-remote https://example.org/shared`\n",
    );
    assert!(!format!("{error:?}").contains("secret"));
}

#[test]
fn self_dependency_names_the_source() {
    let a = src("shared");
    let catalog = FakeCatalog::default().package(&a, [("1.0.0", vec![("shared", "*", &a, None)])]);
    let diagnostic = explain(&failure(&catalog, vec![edge("shared", "*", &a)]));
    assert_golden(
        &diagnostic,
        "error: a package depends on itself\n  cause: `git+https://example.org/shared` declares its own source as a dependency\n",
    );
}

#[test]
fn availability_budget_lists_five_failures_and_the_remaining_count() {
    let a = src("shared");
    let versions: Vec<_> = (1..=21).map(|i| format!("{i}.0.0")).collect();
    let mut catalog =
        FakeCatalog::default().package(&a, versions.iter().map(|v| (v.as_str(), vec![])));
    for version in &versions {
        catalog = catalog.unavailable(&a, version);
    }
    let diagnostic = explain(&failure(&catalog, vec![edge("shared", "*", &a)]));
    assert_eq!(diagnostic.causes.len(), 6);
    assert!(diagnostic.causes[0].contains("21.0.0"));
    assert!(diagnostic.causes[4].contains("17.0.0"));
    assert_eq!(diagnostic.causes[5], "and 16 more unavailable candidates");
}

#[test]
fn range_text_describes_singletons_commits_empty_and_disjoint_sets() {
    let one = V::Tagged("1.2.3".parse().unwrap());
    let two = V::Tagged("2.0.0".parse().unwrap());
    let fixed = V::Fixed(commit(1));
    assert_eq!(range_text(&Set::full()), "any version");
    assert_eq!(range_text(&Set::empty()), "no version");
    assert_eq!(range_text(&Set::singleton(fixed)), "commit 0000000");
    assert_eq!(range_text(&Set::singleton(one.clone())), "1.2.3");
    assert_eq!(
        range_text(&Set::singleton(one).union(&Set::singleton(two))),
        "1.2.3 or 2.0.0",
    );
}

#[test]
fn an_unreadable_default_commit_does_not_make_a_star_requirement_tagless() {
    let a = src("shared");
    let catalog = FakeCatalog::default()
        .tagless(&a, commit(1), vec![])
        .unavailable_commit(&a, commit(1));
    let diagnostic = explain(&failure(&catalog, vec![edge("shared", "*", &a)]));
    assert_eq!(diagnostic.help.len(), 2);
    assert!(diagnostic.help[0].contains("commit 0000000"));
    assert!(diagnostic.help[0].contains("no other matching version was left"));
}

#[test]
fn a_pin_can_conflict_with_another_parents_requirement() {
    let (left, right, shared) = (src("left"), src("right"), src("shared"));
    let catalog = FakeCatalog::default()
        .package(
            &left,
            [(
                "1.0.0",
                vec![("shared", "*", &shared, Some(Pin::Tag("1.0.0".into())))],
            )],
        )
        .package(&right, [("1.0.0", vec![("shared", "^2", &shared, None)])])
        .package(&shared, [("1.0.0", vec![]), ("2.0.0", vec![])]);
    let diagnostic = explain(&failure(
        &catalog,
        vec![edge("left", "*", &left), edge("right", "*", &right)],
    ));
    assert_eq!(
        diagnostic.help,
        [
            "the tag `1.0.0` pin for `shared` selects `1.0.0`, which conflicts with requirement `^2`",
            "run ks lock after changing a requirement",
        ]
    );
}
