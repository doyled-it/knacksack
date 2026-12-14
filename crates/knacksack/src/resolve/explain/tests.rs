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

#[track_caller]
fn assert_golden(diagnostic: &Diagnostic, expected: &str) {
    let expected = expected.replace("\r\n", "\n");
    let (wide, narrow) = expected
        .split_once("\n---\n")
        .expect("golden fixture has both widths");
    assert_eq!(render(diagnostic, 100), wide, "width 100");
    assert_eq!(render(diagnostic, 60), narrow, "width 60");
}

macro_rules! golden {
    ($name:literal, $diagnostic:expr) => {
        assert_golden($diagnostic, include_str!(concat!($name, ".txt")))
    };
}

#[test]
fn root_requirement_has_no_matching_version() {
    let a = src("shared");
    let catalog = FakeCatalog::default().package(&a, [("1.0.0", vec![])]);
    let diagnostic = explain(&failure(&catalog, vec![edge("shared", "^2", &a)]));
    assert_eq!(diagnostic.code, ExitCode::Failure);
    golden!("missing", &diagnostic);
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
    golden!("tagless", &explain(&error));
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
    golden!("pin", &explain(&error));
}

#[test]
fn unavailable_only_candidate_leaves_none_to_try() {
    let a = src("shared");
    let catalog = FakeCatalog::default()
        .package(&a, [("1.2.0", vec![])])
        .unavailable(&a, "1.2.0");
    golden!(
        "unavailable",
        &explain(&failure(&catalog, vec![edge("shared", "*", &a)]))
    );
}

#[test]
fn empty_repository_has_no_default_branch_commit() {
    let a = src("shared");
    golden!(
        "empty",
        &explain(&failure(
            &FakeCatalog::default(),
            vec![edge("shared", "*", &a)],
        ))
    );
}

#[test]
fn diamond_explains_both_incompatible_shared_requirements() {
    let (roadmap, report, shared) = (src("roadmap"), src("report"), src("shared"));
    let catalog = FakeCatalog::default()
        .package(&roadmap, [("1.0.0", vec![("shared", "^2", &shared, None)])])
        .package(&report, [("1.0.0", vec![("shared", "^1", &shared, None)])])
        .package(&shared, [("1.0.0", vec![]), ("2.0.0", vec![])]);
    golden!(
        "diamond",
        &explain(&failure(
            &catalog,
            vec![edge("roadmap", "*", &roadmap), edge("report", "*", &report)],
        ))
    );
}

#[test]
fn name_conflict_names_both_sources_and_their_parents() {
    let upstream = src("upstream");
    let (left, right, first, second) = (
        src("left"),
        src("right"),
        src("one/shared"),
        src("two/shared"),
    );
    let catalog = FakeCatalog::default()
        .package(&upstream, [("1.0.0", vec![("left", "*", &left, None)])])
        .package(&left, [("1.0.0", vec![("shared", "*", &first, None)])])
        .package(&right, [("1.0.0", vec![("shared", "*", &second, None)])])
        .package(&first, [("1.0.0", vec![])])
        .package(&second, [("1.0.0", vec![])]);
    let error = failure(
        &catalog,
        vec![edge("upstream", "*", &upstream), edge("right", "*", &right)],
    );
    let SolveError::NoSolution(details) = &error else {
        panic!("{error:?}")
    };
    assert_eq!(
        details
            .facts
            .name_sources
            .values()
            .filter(|id| **id == first.id || **id == second.id)
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([&first.id, &second.id]),
    );
    golden!("name", &explain(&error));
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
    golden!(
        "deep",
        &explain(&failure(&catalog, vec![edge("a", "*", &a)]))
    );
}

#[test]
fn moved_tag_warns_with_every_edge_name() {
    let a = src("repo");
    let catalog = FakeCatalog::default().package(&a, [("1.2.0", vec![])]);
    let mut problem = problem(vec![edge("shared", "*", &a), edge("other", "*", &a)]);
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
    golden!("moved-tag", &warning_diagnostic(&solution.warnings[0]));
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
    let expected = include_str!("catalog.txt");
    if cfg!(windows) {
        assert_golden(&explain(&error), &expected.replace('\'', "\""));
    } else {
        assert_golden(&explain(&error), expected);
    }
    assert_eq!(
        format!("{error:?}"),
        r#"Catalog { error: Source { source: SourceId("git+https://example.org/shared?subdir=packages/tools"), message: "repository unreachable" }, .. }"#
    );
}

#[test]
fn self_dependency_names_the_source() {
    let a = src("shared");
    let catalog = FakeCatalog::default().package(&a, [("1.0.0", vec![("shared", "*", &a, None)])]);
    let diagnostic = explain(&failure(&catalog, vec![edge("shared", "*", &a)]));
    golden!("self-dependency", &diagnostic);
}

#[test]
fn availability_budget_lists_oldest_failures_and_the_remaining_count() {
    let a = src("shared");
    let versions: Vec<_> = (1..=21).map(|i| format!("{i}.0.0")).collect();
    let mut catalog =
        FakeCatalog::default().package(&a, versions.iter().map(|v| (v.as_str(), vec![])));
    for version in &versions {
        catalog = catalog.unavailable(&a, version);
    }
    let diagnostic = explain(&failure(&catalog, vec![edge("shared", "*", &a)]));
    assert_eq!(
        diagnostic.causes,
        [
            "`1.0.0` exists but could not be read: manifest unreadable",
            "`2.0.0` exists but could not be read: manifest unreadable",
            "`3.0.0` exists but could not be read: manifest unreadable",
            "and 18 more",
        ]
    );
    golden!("unavailable-budget", &diagnostic);
}

#[test]
fn range_text_describes_singletons_commits_empty_and_disjoint_sets() {
    let one = V::Tagged("1.2.3".parse().unwrap());
    let two = V::Tagged("2.0.0".parse().unwrap());
    let fixed = V::Fixed(commit(1));
    assert_eq!(range_text(&Set::full(), &[]), "any version");
    assert_eq!(range_text(&Set::empty(), &[]), "no version");
    for requirement in ["=0.0.3", "^0.0.3"] {
        assert_eq!(
            range_text(&range_of(&requirement.parse().unwrap()), &[]),
            "=0.0.3",
        );
    }
    assert_eq!(range_text(&Set::singleton(fixed), &[]), "commit `0000000`");
    assert_eq!(range_text(&Set::singleton(one.clone()), &[]), "=1.2.3");
    assert_eq!(
        range_text(&Set::singleton(one).union(&Set::singleton(two)), &[]),
        "=1.2.3 or =2.0.0",
    );
}

#[test]
fn an_unreadable_default_commit_does_not_make_a_star_requirement_tagless() {
    let a = src("shared");
    let catalog = FakeCatalog::default()
        .tagless(&a, commit(1), vec![])
        .unavailable_commit(&a, commit(1));
    let diagnostic = explain(&failure(&catalog, vec![edge("shared", "*", &a)]));
    golden!("unavailable-commit", &diagnostic);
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
    golden!("transitive-pin", &diagnostic);
}

#[test]
fn rejected_prereleases_explain_the_matching_core() {
    let a = src("shared");
    let catalog = FakeCatalog::default().package(&a, [("1.0.0-beta.1", vec![]), ("2.0.0", vec![])]);
    let diagnostic = explain(&failure(&catalog, vec![edge("shared", "^1", &a)]));
    assert_eq!(
        diagnostic.help,
        [
            "`shared`: only prerelease versions exist in the requested range (`1.0.0-beta.1`); require `>=1.0.0-beta.1, <2.0.0` to use one",
            "run `ks lock` after changing a requirement",
        ]
    );
    golden!("prerelease-caret", &diagnostic);
}

#[test]
fn unknown_pin_names_the_branch_and_the_catalog_error() {
    let a = src("shared");
    let mut requirement = edge("shared", "*", &a);
    requirement.pin = Some(Pin::Branch("missing".into()));
    let diagnostic = explain(&failure(&FakeCatalog::default(), vec![requirement]));
    assert_eq!(
        diagnostic.causes,
        [
            "the branch `missing` of git+https://example.org/shared could not be resolved: unknown pin",
            "We can conclude that your requirements are unsatisfiable.",
        ]
    );
    golden!("unknown-pin", &diagnostic);
}

#[test]
fn root_conflicts_explain_the_original_requirements() {
    let a = src("shared");
    let catalog = FakeCatalog::default().package(&a, [("1.0.0", vec![]), ("2.0.0", vec![])]);
    for (first, second) in [("^1", "^2"), ("=2.0.0", "^1")] {
        let diagnostic = explain(&failure(
            &catalog,
            vec![edge("shared", first, &a), edge("shared", second, &a)],
        ));
        assert_eq!(
            diagnostic.causes[0],
            format!(
                "your requirements need `shared {first}` and `shared {second}` at the same time"
            )
        );
        if first == "^1" {
            golden!("root-carets", &diagnostic);
        } else {
            golden!("root-exact", &diagnostic);
        }
    }
}

#[test]
fn newer_invalid_candidate_warns_only_within_the_final_range() {
    let a = src("shared");
    let catalog = FakeCatalog::default()
        .package(
            &a,
            [("1.2.0", vec![]), ("1.3.0", vec![]), ("1.4.0", vec![])],
        )
        .invalid(&a, "1.3.0")
        .invalid(&a, "1.4.0");
    let result = solve(&catalog, &problem(vec![edge("shared", "^1", &a)])).unwrap();
    assert_eq!(result.chosen[0].candidate.v.to_string(), "1.2.0");
    assert_eq!(result.warnings.len(), 1);
    let diagnostic = warning_diagnostic(&result.warnings[0]);
    golden!("skipped", &diagnostic);
    assert_eq!(
        diagnostic.headline,
        "`shared 1.4.0` was skipped: manifest unreadable; using 1.2.0"
    );
    let result = solve(&catalog, &problem(vec![edge("shared", "<1.3", &a)])).unwrap();
    assert_eq!(result.chosen[0].candidate.v.to_string(), "1.2.0");
    assert_eq!(result.warnings, []);
}

#[test]
fn newer_candidate_with_a_transient_failure_fails_resolution() {
    let a = src("shared");
    let catalog = FakeCatalog::default()
        .package(&a, [("1.2.0", vec![]), ("1.3.0", vec![])])
        .unavailable(&a, "1.3.0");
    let error = solve(&catalog, &problem(vec![edge("shared", "^1", &a)])).unwrap_err();
    let SolveError::RetryableCandidate(skip) = &error else {
        panic!("{error:?}");
    };
    assert_eq!(skip.skipped.to_string(), "1.3.0");
    assert_eq!(skip.chosen.to_string(), "1.2.0");
    let diagnostic = explain(&error);
    assert_eq!(diagnostic.code, ExitCode::Failure);
    assert!(
        diagnostic.headline.contains("shared 1.3.0"),
        "{}",
        diagnostic.headline
    );
    assert!(
        diagnostic
            .causes
            .iter()
            .any(|c| c.contains("manifest unreadable")),
        "{}",
        diagnostic.headline
    );
    assert!(
        diagnostic.help.iter().any(|h| h.contains("ks lock")),
        "{}",
        diagnostic.headline
    );
    golden!("retryable-skip", &diagnostic);
    // A range that excludes the failing version is unaffected.
    let ok = solve(&catalog, &problem(vec![edge("shared", "<1.3", &a)])).unwrap();
    assert_eq!(ok.chosen[0].candidate.v.to_string(), "1.2.0");
}

#[test]
fn unavailable_candidate_from_a_backtracked_parent_does_not_warn() {
    let (parent, a) = (src("parent"), src("shared"));
    let catalog = FakeCatalog::default()
        .package(
            &parent,
            [
                ("1.0.0", vec![("shared", "^1", &a, None)]),
                ("2.0.0", vec![("shared", "^2", &a, None)]),
            ],
        )
        .package(&a, [("1.0.0", vec![]), ("2.0.0", vec![])])
        .unavailable(&a, "2.0.0");
    let solution = solve(&catalog, &problem(vec![edge("parent", "*", &parent)])).unwrap();
    assert_eq!(solution.chosen[0].candidate.v.to_string(), "1.0.0");
    assert_eq!(solution.chosen[1].candidate.v.to_string(), "1.0.0");
    assert_eq!(solution.warnings, []);
}

fn pinned(name: &str, req: &str, source: &SourceRef, pin: Pin) -> Edge {
    let mut requirement = edge(name, req, source);
    requirement.pin = Some(pin);
    requirement
}

#[test]
fn root_pin_conflicts_name_each_selection() {
    let a = src("shared");
    let rev = Pin::Rev(CommitId::from(
        &"abc1234000000000000000000000000000000000"
            .parse::<crate::git::Commit>()
            .unwrap(),
    ));
    let branch = Pin::Branch("main".into());
    let catalog = FakeCatalog::default()
        .package(&a, [("1.0.0", vec![]), ("2.0.0", vec![])])
        .pin_commit(&a, branch.clone(), commit(2));
    let two_pins = failure(
        &catalog,
        vec![
            pinned("shared", "*", &a, rev),
            pinned("shared", "*", &a, branch.clone()),
        ],
    );
    let diagnostic = explain(&two_pins);
    golden!("root-pins", &diagnostic);
    assert_eq!(
        diagnostic.causes[1],
        "`rev abc1234` and `branch main` select different commits of example.org/shared"
    );
    let branch_and_range = failure(
        &catalog,
        vec![edge("shared", "^1", &a), pinned("shared", "*", &a, branch)],
    );
    let diagnostic = explain(&branch_and_range);
    golden!("root-pin-with-range", &diagnostic);
    assert_eq!(
        diagnostic.causes[0],
        "your requirements need `shared branch main` and `shared ^1` at the same time"
    );
}

#[test]
fn star_explains_prerelease_only_sources() {
    let a = src("shared");
    let catalog =
        FakeCatalog::default().package(&a, [("2.0.0-rc.1", vec![]), ("2.0.0-rc.2", vec![])]);
    let diagnostic = explain(&failure(&catalog, vec![edge("shared", "*", &a)]));
    assert_eq!(
        diagnostic.help[0],
        "`shared`: only prerelease versions exist (`2.0.0-rc.1`, `2.0.0-rc.2`); require `>=2.0.0-rc.1` to use one"
    );
    golden!("prerelease-star", &diagnostic);
}

#[test]
fn zero_major_caret_lists_the_available_release() {
    let a = src("g");
    let catalog = FakeCatalog::default().package(&a, [("0.4.1", vec![])]);
    let diagnostic = explain(&failure(&catalog, vec![edge("g", "^0.3", &a)]));
    assert_eq!(
        diagnostic.causes[0],
        "Because your requirements need `g >=0.3.0, <0.4.0` and `g` has no versions matching `>=0.3.0, <0.4.0`; available: 0.4.1, we can conclude that your requirements are unsatisfiable."
    );
    golden!("zero-major", &diagnostic);
}

#[test]
fn eight_unreadable_versions_are_capped() {
    let a = src("shared");
    let versions: Vec<_> = (0..8).map(|i| format!("2.{i}.0")).collect();
    let mut catalog =
        FakeCatalog::default().package(&a, versions.iter().map(|v| (v.as_str(), vec![])));
    for version in &versions {
        catalog = catalog.unavailable(&a, version);
    }
    let diagnostic = explain(&failure(&catalog, vec![edge("shared", "^2", &a)]));
    assert_eq!(
        &diagnostic.causes[1..5],
        [
            "`2.0.0` exists but could not be read: manifest unreadable",
            "`2.1.0` exists but could not be read: manifest unreadable",
            "`2.2.0` exists but could not be read: manifest unreadable",
            "and 5 more",
        ]
    );
    golden!("unavailable-eight", &diagnostic);
}

#[test]
fn an_older_parent_can_be_suggested_without_claiming_its_dependencies_were_read() {
    let (x, shared) = (src("x"), src("shared"));
    let catalog = FakeCatalog::default()
        .package(
            &x,
            [
                ("1.0.0", vec![("shared", "^1", &shared, None)]),
                ("2.0.0", vec![("shared", "^3", &shared, None)]),
            ],
        )
        .package(&shared, [("1.0.0", vec![]), ("3.0.0", vec![])]);
    let diagnostic = explain(&failure(
        &catalog,
        vec![edge("x", "^2", &x), edge("shared", "^1", &shared)],
    ));
    assert_eq!(
        diagnostic.help[0],
        "try `x 1.0.0` if it supports `shared ^1`"
    );
    golden!("older-parent", &diagnostic);
}

#[test]
fn single_unavailable_release_preserves_the_caret_bounds() {
    let a = src("shared");
    let catalog = FakeCatalog::default()
        .package(&a, [("1.0.0", vec![]), ("2.0.0", vec![])])
        .unavailable(&a, "2.0.0");
    golden!(
        "unavailable-caret",
        &explain(&failure(&catalog, vec![edge("shared", "^2", &a)]))
    );
}

#[test]
fn repository_retry_keeps_the_ssh_login() {
    for (url, label) in [
        ("ssh://git@github.com/org/repo.git", "ssh"),
        ("git@github.com:org/repo.git", "scp"),
        ("ssh://git@github.com:2222/org/repo.git", "ssh-port"),
        ("git@example.org:2222/project.git", "scp-port"),
    ] {
        let mut a = src("shared");
        a.fetch = Some(crate::git::FetchUrl::parse(url).unwrap());
        a.id = SourceId::parse_git_transport(url).unwrap();
        let diagnostic = explain(&failure(
            &FakeCatalog::default().source_error(&a),
            vec![edge("shared", "*", &a)],
        ));
        match label {
            "ssh" => golden!("ssh", &diagnostic),
            "scp" => golden!("scp", &diagnostic),
            "ssh-port" => golden!("ssh-port", &diagnostic),
            _ => golden!("scp-port", &diagnostic),
        }
    }
}

#[test]
fn duplicate_display_names_get_source_suffixes_in_version_diagnostics() {
    let (a, b) = (src("one/shared"), src("two/shared"));
    let catalog = FakeCatalog::default()
        .package(&a, [("1.0.0", vec![])])
        .package(&b, [("2.0.0", vec![])]);
    let error = failure(
        &catalog,
        vec![edge("shared", "^1", &a), edge("shared", "^1", &b)],
    );
    let SolveError::NoSolution(details) = &error else {
        panic!("{error:?}")
    };
    let formatter = Formatter { details };
    assert_eq!(
        formatter.selection(
            &Pkg::Source(a.id.clone()),
            &Set::singleton(V::Tagged("1.0.0".parse().unwrap()))
        ),
        "`shared 1.0.0` (example.org/one/shared)"
    );
    golden!("disambiguation", &explain(&error));
}

#[test]
fn locked_package_warning_keeps_the_version_and_read_failure() {
    let a = src("shared");
    let catalog = FakeCatalog::default()
        .package(&a, [("1.0.0", vec![]), ("2.0.0", vec![])])
        .unavailable(&a, "1.0.0");
    let mut problem = problem(vec![edge("shared", "*", &a)]);
    problem.locked.0.insert(
        a.id.clone(),
        LockedChoice {
            version: Some("1.0.0".parse().unwrap()),
            commit: Some(commit(1)),
            ..LockedChoice::default()
        },
    );
    let solution = solve(&catalog, &problem).unwrap();
    assert_eq!(solution.chosen[0].candidate.v.to_string(), "2.0.0");
    assert_eq!(solution.warnings.len(), 1);
    golden!("locked", &warning_diagnostic(&solution.warnings[0]));
}

#[test]
fn one_source_from_two_marketplaces_can_reach_conflicting_sources() {
    let mut first = src("shared");
    first.via_marketplace = Some("first".into());
    let mut second = first.clone();
    second.via_marketplace = Some("second".into());
    let (x, y) = (src("one/leaf"), src("two/leaf"));
    let catalog = FakeCatalog::default()
        .package(&first, [("1.0.0", vec![("leaf", "*", &x, None)])])
        .package(&second, [("1.0.0", vec![("leaf", "*", &y, None)])])
        .package(&x, [("1.0.0", vec![])])
        .package(&y, [("1.0.0", vec![])]);
    golden!(
        "two-marketplaces",
        &explain(&failure(
            &catalog,
            vec![
                edge("shared-first", "*", &first),
                edge("shared-second", "*", &second)
            ],
        ))
    );
}

#[test]
fn range_text_fills_only_the_known_prerelease_hole() {
    let tagged: Vec<Version> = ["1.4.0-beta.1", "2.0.0"].map(|v| v.parse().unwrap()).into();
    let range = range_for_candidates(&"^1".parse().unwrap(), &tagged);
    assert_eq!(range.iter().count(), 2);
    assert_eq!(range_text(&range, &tagged), ">=1.0.0, <2.0.0");
    let two = V::Tagged(tagged[1].clone());
    assert_eq!(
        range_text(&Set::singleton(two).complement(), &tagged),
        "every version except `2.0.0`",
    );
}

#[test]
fn a_locked_malware_version_says_why_and_how_to_move_on() {
    let source = src("https://github.com/team/repo");
    let diagnostic = explain(&SolveError::LockedMalware {
        source: source.id,
        version: "1.0.0".parse().unwrap(),
    });
    assert_eq!(
        diagnostic.headline,
        "locked version 1.0.0 of example.org/https:/github.com/team/repo is flagged as malware"
    );
    assert_eq!(
        diagnostic.causes,
        ["the registry yanked this version as malware"]
    );
    assert_eq!(diagnostic.help.len(), 2);
}
