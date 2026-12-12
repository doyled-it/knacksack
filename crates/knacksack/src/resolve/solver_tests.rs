//! Hermetic solver fixtures.

use std::collections::BTreeSet;

use pubgrub::{DerivationTree, External};
use semver::Version;

use super::catalog::FakeCatalog;
use super::model::{Edge, Pin, SourceRef};
use super::registry::{NoRegistry, RegistryProvider};
use super::solve::{
    Locked, LockedChoice, Problem, Reason, Solution, SolveError, Upgrade, Warning, solve,
};
use super::version::{CommitId, V};
use crate::{git::Commit, output::diagnostic::Diagnostic, source::SourceId};

pub(super) fn src(name: &str) -> SourceRef {
    SourceRef {
        id: SourceId::parse_git(&format!("https://example.org/{name}"), None).unwrap(),
        fetch: None,
        via_marketplace: None,
        registry: None,
    }
}

pub(super) fn commit(value: usize) -> CommitId {
    CommitId::from(&format!("{value:040x}").parse::<Commit>().unwrap())
}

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

fn problem(roots: impl IntoIterator<Item = Edge>) -> Problem {
    Problem {
        roots: roots.into_iter().collect(),
        locked: Locked::default(),
        upgrade: Upgrade::None,
    }
}

fn run(catalog: &FakeCatalog, roots: impl IntoIterator<Item = Edge>) -> Solution {
    solve(catalog, &problem(roots)).unwrap()
}

fn tagged(solution: &Solution, source: &SourceRef, value: &str) {
    let chosen = solution
        .chosen
        .iter()
        .find(|p| p.source.id == source.id)
        .unwrap();
    assert_eq!(chosen.candidate.v, V::Tagged(value.parse().unwrap()));
}

#[test]
fn diamond_chooses_one_shared_dependency_and_backtracks() {
    let (a, b, c) = (src("a"), src("b"), src("c"));
    let catalog = FakeCatalog::default()
        .package(
            &a,
            [
                ("1.0.0", vec![("c", "^1", &c, None)]),
                ("2.0.0", vec![("c", "^2", &c, None)]),
            ],
        )
        .package(&b, [("1.0.0", vec![("c", "^1", &c, None)])])
        .package(&c, [("1.0.0", vec![]), ("2.0.0", vec![])]);
    let result = run(&catalog, [edge("a", "*", &a), edge("b", "*", &b)]);
    assert_eq!(result.chosen.len(), 3);
    tagged(&result, &a, "1.0.0");
    tagged(&result, &c, "1.0.0");
    assert_eq!(result.chosen[2].required_by.len(), 2);
    assert!(matches!(
        solve(
            &catalog,
            &problem([edge("a", "^2", &a), edge("b", "*", &b)])
        ),
        Err(SolveError::NoSolution(_))
    ));
}

#[test]
fn missing_candidate_produces_a_derivation_tree() {
    let a = src("a");
    assert!(matches!(
        solve(&FakeCatalog::default(), &problem([edge("a", "*", &a)])),
        Err(SolveError::NoSolution(_))
    ));
}

fn has_unavailable(tree: &DerivationTree<super::solve::Pkg, super::version::Set, Reason>) -> bool {
    match tree {
        DerivationTree::External(External::Custom(_, _, Reason::Unavailable { .. })) => true,
        DerivationTree::Derived(derived) => {
            has_unavailable(&derived.cause1) || has_unavailable(&derived.cause2)
        }
        _ => false,
    }
}

#[test]
fn retries_an_unavailable_candidate_and_explains_exhaustion() {
    let a = src("a");
    let catalog = FakeCatalog::default()
        .package(&a, [("1.0.0", vec![]), ("2.0.0", vec![])])
        .unavailable(&a, "2.0.0");
    tagged(&run(&catalog, [edge("a", "*", &a)]), &a, "1.0.0");
    let Err(SolveError::NoSolution(no_solution)) = solve(
        &catalog.unavailable(&a, "1.0.0"),
        &problem([edge("a", "*", &a)]),
    ) else {
        panic!("expected an explanation tree");
    };
    assert!(has_unavailable(&no_solution.tree));
}

#[test]
fn availability_budget_and_fatal_source_errors() {
    let a = src("a");
    let versions: Vec<_> = (1..=21).map(|i| format!("{i}.0.0")).collect();
    let mut catalog =
        FakeCatalog::default().package(&a, versions.iter().map(|v| (v.as_str(), vec![])));
    for version in &versions {
        catalog = catalog.unavailable(&a, version);
    }
    let request = problem([edge("a", "*", &a)]);
    assert!(
        matches!(solve(&catalog, &request), Err(SolveError::TooManyUnavailable { reasons, .. }) if reasons.len() == 21)
    );
    assert!(matches!(
        solve(&catalog.source_error(&a), &request),
        Err(SolveError::Catalog { .. })
    ));
}

#[test]
fn two_marketplaces_share_the_same_version_and_keep_both_contexts() {
    let (a, b, d, e) = (src("a"), src("b"), src("d"), src("e"));
    let mut first = src("shared");
    first.via_marketplace = Some("first".into());
    let mut second = first.clone();
    second.via_marketplace = Some("second".into());
    let catalog = FakeCatalog::default()
        .package(&a, [("1.0.0", vec![("shared", "*", &first, None)])])
        .package(&b, [("1.0.0", vec![("shared", "*", &second, None)])])
        .package(&first, [("1.0.0", vec![("d", "*", &d, None)])])
        .package(&second, [("1.0.0", vec![("e", "*", &e, None)])])
        .package(&d, [("1.0.0", vec![])])
        .package(&e, [("1.0.0", vec![])]);
    let result = run(&catalog, [edge("a", "*", &a), edge("b", "*", &b)]);
    assert_eq!(result.chosen.len(), 5);
    assert_eq!(result.chosen[4].edges.len(), 2);
    assert_eq!(
        result.chosen[4].source.via_marketplace.as_deref(),
        Some("first")
    );
}

#[test]
fn contextual_collision_backtracks_and_drops_the_unused_context() {
    let (a, x, y) = (src("a"), src("x"), src("y"));
    let mut first = src("shared");
    first.via_marketplace = Some("first".into());
    let mut second = first.clone();
    second.via_marketplace = Some("second".into());
    let catalog = FakeCatalog::default()
        .package(
            &a,
            [
                ("1.0.0", vec![]),
                ("2.0.0", vec![("shared", "*", &second, None)]),
            ],
        )
        .package(&first, [("1.0.0", vec![("leaf", "*", &x, None)])])
        .package(&second, [("1.0.0", vec![("leaf", "*", &y, None)])])
        .package(&x, [("1.0.0", vec![])])
        .package(&y, [("1.0.0", vec![])]);
    let result = run(&catalog, [edge("a", "*", &a), edge("shared", "*", &first)]);
    tagged(&result, &a, "1.0.0");
    assert_eq!(result.chosen.len(), 3);
    assert_eq!(result.chosen[1].edges.len(), 1);
}

#[test]
fn names_conflict_inside_the_solver_but_aliases_are_legal() {
    let (a, b, x, y) = (src("a"), src("b"), src("x"), src("y"));
    let catalog = FakeCatalog::default()
        .package(
            &a,
            [
                ("1.0.0", vec![("other", "*", &x, None)]),
                ("2.0.0", vec![("shared", "*", &y, None)]),
            ],
        )
        .package(&b, [("1.0.0", vec![("shared", "*", &x, None)])])
        .package(&x, [("1.0.0", vec![])])
        .package(&y, [("1.0.0", vec![])]);
    let result = run(&catalog, [edge("a", "*", &a), edge("b", "*", &b)]);
    tagged(&result, &a, "1.0.0");
    assert_eq!(result.chosen.len(), 3);
    assert_eq!(result.chosen[2].required_by.len(), 2);
}

#[test]
fn cycles_through_two_sources_are_legal_but_self_dependencies_fail() {
    let (a, b) = (src("a"), src("b"));
    let catalog = FakeCatalog::default()
        .package(&a, [("1.0.0", vec![("alias", "*", &b, None)])])
        .package(&b, [("1.0.0", vec![("a", "*", &a, None)])]);
    assert_eq!(run(&catalog, [edge("a", "*", &a)]).chosen.len(), 2);
    let catalog = catalog.package(&b, [("1.0.0", vec![("alias", "*", &b, None)])]);
    assert!(
        matches!(solve(&catalog, &problem([edge("a", "*", &a)])), Err(SolveError::SelfDependency { source }) if source == b.id)
    );
}

#[test]
fn untagged_packages_support_star_and_explicit_pins() {
    let a = src("a");
    let branch = Pin::Branch("work".into());
    let catalog = FakeCatalog::default()
        .tagless(&a, commit(5), vec![])
        .pin_commit(&a, branch.clone(), commit(7));
    assert_eq!(
        run(&catalog, [edge("a", "*", &a)]).chosen[0]
            .candidate
            .commit,
        commit(5)
    );
    assert!(matches!(
        solve(&catalog, &problem([edge("a", "^1", &a)])),
        Err(SolveError::NoSolution(_))
    ));
    for (pin, expected) in [(Pin::Rev(commit(6)), commit(6)), (branch, commit(7))] {
        let root = Edge {
            pin: Some(pin),
            ..edge("a", "*", &a)
        };
        assert_eq!(run(&catalog, [root]).chosen[0].candidate.commit, expected);
    }
}

#[test]
fn pins_on_tagged_commits_respect_version_constraints_and_other_pins() {
    let a = src("a");
    let catalog = FakeCatalog::default().package(&a, [("1.0.0", vec![]), ("2.0.0", vec![])]);
    let tagged_pin = Edge {
        pin: Some(Pin::Rev(commit(1))),
        ..edge("a", "^1", &a)
    };
    let same_commit = Edge {
        pin: Some(Pin::Tag("1.0.0".into())),
        ..edge("a", "*", &a)
    };
    let fixed_pin = Edge {
        pin: Some(Pin::Rev(commit(7))),
        ..edge("a", "*", &a)
    };
    tagged(
        &run(&catalog, [tagged_pin.clone(), same_commit]),
        &a,
        "1.0.0",
    );
    assert!(matches!(
        solve(&catalog, &problem([tagged_pin, fixed_pin])),
        Err(SolveError::NoSolution(_))
    ));
}

#[test]
fn star_skips_prereleases_and_an_explicit_requirement_allows_them() {
    let a = src("a");
    let catalog = FakeCatalog::default().package(&a, [("1.0.0", vec![]), ("2.0.0-rc.1", vec![])]);
    tagged(&run(&catalog, [edge("a", "*", &a)]), &a, "1.0.0");
    tagged(
        &run(&catalog, [edge("a", ">=2.0.0-rc.1", &a)]),
        &a,
        "2.0.0-rc.1",
    );
}

#[test]
fn upgrade_scope_and_ranges_control_lock_preference() {
    let (a, b) = (src("a"), src("b"));
    let versions = [("1.0.0", vec![]), ("2.0.0", vec![])];
    let catalog = FakeCatalog::default()
        .package(&a, versions.clone())
        .package(&b, versions);
    let mut request = problem([edge("a", "*", &a), edge("b", "*", &b)]);
    for package in [&a, &b] {
        request.locked.0.insert(
            package.id.clone(),
            LockedChoice {
                version: Some(Version::new(1, 0, 0)),
                commit: Some(commit(1)),
            },
        );
    }
    for (upgrade, left, right) in [
        (Upgrade::None, "1.0.0", "1.0.0"),
        (Upgrade::All, "2.0.0", "2.0.0"),
        (
            Upgrade::Sources(BTreeSet::from([a.id.clone()])),
            "2.0.0",
            "1.0.0",
        ),
    ] {
        request.upgrade = upgrade;
        let result = solve(&catalog, &request).unwrap();
        tagged(&result, &a, left);
        tagged(&result, &b, right);
    }
    request.upgrade = Upgrade::None;
    request.roots[0].req = "^2".parse().unwrap();
    tagged(&solve(&catalog, &request).unwrap(), &a, "2.0.0");
}

#[test]
fn changed_tag_and_default_keep_locked_commits() {
    let (a, b) = (src("a"), src("b"));
    let catalog = FakeCatalog::default()
        .package(&a, [("1.0.0", vec![])])
        .tagless(&b, commit(3), vec![]);
    let mut request = problem([edge("a", "*", &a), edge("b", "*", &b)]);
    request.locked.0.insert(
        a.id.clone(),
        LockedChoice {
            version: Some(Version::new(1, 0, 0)),
            commit: Some(commit(8)),
        },
    );
    request.locked.0.insert(
        b.id.clone(),
        LockedChoice {
            version: None,
            commit: Some(commit(9)),
        },
    );
    let result = solve(&catalog, &request).unwrap();
    assert_eq!(result.chosen[0].candidate.commit, commit(8));
    assert_eq!(result.chosen[1].candidate.commit, commit(9));
    assert!(
        matches!(result.warnings.as_slice(), [Warning::TagMoved { source, locked, now, .. }]
        if *source == a.id && *locked == commit(8) && *now == commit(1))
    );
}

#[test]
fn repeated_solves_and_reordered_roots_are_identical() {
    let (a, b, x) = (src("a"), src("b"), src("x"));
    let catalog = FakeCatalog::default()
        .package(&a, [("1.0.0", vec![("x", "*", &x, None)])])
        .package(&b, [("1.0.0", vec![("alias", "*", &x, None)])])
        .package(&x, [("1.0.0", vec![]), ("2.0.0", vec![])]);
    let roots = [edge("a", "*", &a), edge("b", "*", &b)];
    let wanted = format!("{:?}", run(&catalog, roots.clone()));
    for i in 0..20 {
        let mut roots = roots.clone();
        if i % 2 == 0 {
            roots.reverse();
        }
        assert_eq!(format!("{:?}", run(&catalog, roots)), wanted);
    }
}

#[test]
fn no_registry_diagnostic_points_to_explicit_sources() {
    let key = "owner/plugin".parse().unwrap();
    let diag: Diagnostic = NoRegistry.package(&key).unwrap_err().into();
    assert!(diag.headline.contains("no registry configured"));
    assert!(
        diag.help
            .iter()
            .any(|help| help.contains("git =") && help.contains("marketplace ="))
    );
}

mod oracle;

#[test]
fn an_unreadable_locked_commit_never_silently_accepts_the_moved_tag() {
    let a = src("a");
    let catalog = FakeCatalog::default()
        .package(&a, [("1.0.0", vec![])])
        .unavailable_commit(&a, commit(8));
    let mut request = problem([edge("a", "^1", &a)]);
    request.locked.0.insert(
        a.id.clone(),
        LockedChoice {
            version: Some(Version::new(1, 0, 0)),
            commit: Some(commit(8)),
        },
    );
    assert!(matches!(
        solve(&catalog, &request),
        Err(SolveError::NoSolution(_))
    ));
    request.roots[0].pin = Some(Pin::Rev(commit(1)));
    let pinned = solve(&catalog, &request).unwrap();
    tagged(&pinned, &a, "1.0.0");
    assert_eq!(pinned.chosen[0].candidate.commit, commit(1));
    assert!(pinned.warnings.is_empty());
}

#[test]
fn a_locked_commit_still_works_without_a_default_ref() {
    let a = src("a");
    let catalog = FakeCatalog::default().package(&a, []);
    let mut request = problem([edge("a", "*", &a)]);
    request.locked.0.insert(
        a.id.clone(),
        LockedChoice {
            version: None,
            commit: Some(commit(8)),
        },
    );
    let result = solve(&catalog, &request).unwrap();
    assert_eq!(result.chosen[0].candidate.v, V::Fixed(commit(8)));
    assert_eq!(result.chosen[0].candidate.commit, commit(8));
}
