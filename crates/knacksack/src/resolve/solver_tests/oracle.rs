//! Exhaustive assignment checks for seeded small resolver inputs.

use std::collections::BTreeMap;

use semver::VersionReq;

use super::*;

const VERSIONS: &[&str] = &[
    "0.0.2",
    "0.0.3",
    "0.2.0",
    "0.2.4",
    "0.3.0",
    "1.0.0",
    "1.2.0",
    "2.0.0-rc.1",
    "2.0.0",
];
const REQS: &[&str] = &[
    "*",
    "*",
    "^0.0.3",
    "^0.2",
    "^1",
    "^2",
    "~0.2",
    "1.*",
    ">=1, <3",
    ">=2.0.0-rc.1",
];
const NAMES: &[&str] = &["alpha", "beta", "gamma", "delta", "epsilon", "shared"];

struct Rng(u64);

impl Rng {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit as u64) as usize
    }
}

#[derive(Debug)]
struct SpecEdge {
    target: usize,
    name: &'static str,
    req: VersionReq,
    pin: Option<usize>,
}

#[derive(Debug)]
struct Release {
    version: Version,
    edges: Vec<SpecEdge>,
}

#[derive(Debug)]
struct Universe {
    packages: Vec<Vec<Release>>,
    roots: Vec<SpecEdge>,
}

impl Universe {
    fn random(rng: &mut Rng) -> Self {
        let size = 1 + rng.below(5);
        let mut packages: Vec<Vec<_>> = (0..size)
            .map(|_| {
                let mut indices = BTreeSet::new();
                let count = 1 + rng.below(4);
                while indices.len() < count {
                    indices.insert(rng.below(VERSIONS.len()));
                }
                indices
                    .into_iter()
                    .map(|index| Release {
                        version: VERSIONS[index].parse().unwrap(),
                        edges: Vec::new(),
                    })
                    .collect()
            })
            .collect();
        let counts: Vec<_> = packages.iter().map(Vec::len).collect();
        let make_edge = |rng: &mut Rng, target: usize| SpecEdge {
            target,
            name: if rng.below(4) == 0 {
                NAMES[rng.below(NAMES.len())]
            } else {
                NAMES[target]
            },
            req: REQS[rng.below(REQS.len())].parse().unwrap(),
            pin: (rng.below(5) == 0).then(|| 1 + rng.below(counts[target])),
        };
        for (parent, releases) in packages.iter_mut().enumerate() {
            for release in releases {
                for target in 0..size {
                    if target != parent && rng.below(6) == 0 {
                        release.edges.push(make_edge(rng, target));
                        if rng.below(8) == 0 {
                            release.edges.push(make_edge(rng, target));
                        }
                    }
                }
            }
        }
        let first = rng.below(size);
        let mut roots = vec![make_edge(rng, first)];
        for target in 0..size {
            if rng.below(4) == 0 {
                roots.push(make_edge(rng, target));
            }
        }
        Self { packages, roots }
    }

    fn fixture(&self, sources: &[SourceRef]) -> (FakeCatalog, Problem) {
        let catalog = self.packages.iter().enumerate().fold(
            FakeCatalog::default(),
            |catalog, (i, releases)| {
                let versions: Vec<_> = releases
                    .iter()
                    .map(|release| release.version.to_string())
                    .collect();
                let requirements: Vec<Vec<_>> = releases
                    .iter()
                    .map(|release| {
                        release
                            .edges
                            .iter()
                            .map(|edge| edge.req.to_string())
                            .collect()
                    })
                    .collect();
                let releases = releases.iter().zip(&versions).zip(&requirements).map(
                    |((release, version), requirements)| {
                        let edges = release
                            .edges
                            .iter()
                            .zip(requirements)
                            .map(|(edge, req)| {
                                (
                                    edge.name,
                                    req.as_str(),
                                    &sources[edge.target],
                                    edge.pin.map(|pin| Pin::Rev(commit(pin))),
                                )
                            })
                            .collect();
                        (version.as_str(), edges)
                    },
                );
                catalog.package(&sources[i], releases)
            },
        );
        let roots = self.roots.iter().map(|spec| Edge {
            name: spec.name.into(),
            req: spec.req.clone(),
            source: sources[spec.target].clone(),
            pin: spec.pin.map(|pin| Pin::Rev(commit(pin))),
            without: Vec::new(),
            agents: Vec::new(),
        });
        (catalog, problem(roots))
    }

    // Zero is absence. Positive values select a release and its fake commit.
    fn satisfies(&self, choices: &[usize]) -> bool {
        let mut names = BTreeMap::new();
        let mut visited = BTreeSet::new();
        let mut pending: Vec<_> = self.roots.iter().collect();
        while let Some(edge) = pending.pop() {
            let choice = choices[edge.target];
            if choice == 0 || edge.pin.is_some_and(|pin| pin != choice) {
                return false;
            }
            let release = &self.packages[edge.target][choice - 1];
            if !edge.req.matches(&release.version) {
                return false;
            }
            if names
                .insert(edge.name, edge.target)
                .is_some_and(|previous| previous != edge.target)
            {
                return false;
            }
            if visited.insert(edge.target) {
                pending.extend(&release.edges);
            }
        }
        visited.len() == choices.iter().filter(|c| **c > 0).count()
    }

    fn search(&self, choices: &mut Vec<usize>) -> bool {
        let Some(releases) = self.packages.get(choices.len()) else {
            return self.satisfies(choices);
        };
        for choice in 0..=releases.len() {
            choices.push(choice);
            let found = self.search(choices);
            choices.pop();
            if found {
                return true;
            }
        }
        false
    }
}

#[test]
fn seeded_pubgrub_results_agree_with_exhaustive_search() {
    let mut rng = Rng(0x3e9e_7b1a_7ac5_d999);
    let sources: Vec<_> = NAMES[..5].iter().map(|name| src(name)).collect();
    let mut successes = 0;
    let mut failures = 0;
    for case in 0..1_800 {
        let universe = Universe::random(&mut rng);
        let (catalog, problem) = universe.fixture(&sources);
        let expected = universe.search(&mut Vec::new());
        match solve(&catalog, &problem) {
            Ok(result) => {
                assert!(
                    expected,
                    "case {case}: {universe:?}: unexpected solution {result:?}"
                );
                let mut choices = vec![0; universe.packages.len()];
                for node in &result.chosen {
                    let i = sources
                        .iter()
                        .position(|source| source.id == node.source.id)
                        .unwrap();
                    let version = universe.packages[i]
                        .iter()
                        .position(|r| V::Tagged(r.version.clone()) == node.candidate.v)
                        .unwrap();
                    assert_eq!(
                        node.candidate.commit,
                        commit(version + 1),
                        "case {case}: wrong commit"
                    );
                    assert_eq!(choices[i], 0, "case {case}: source appears twice");
                    choices[i] = version + 1;
                }
                assert!(
                    universe.satisfies(&choices),
                    "case {case}: {universe:?}: invalid solution {result:?}"
                );
                successes += 1;
            }
            Err(SolveError::NoSolution(_)) => {
                assert!(
                    !expected,
                    "case {case}: {universe:?}: solver missed a solution"
                );
                failures += 1;
            }
            Err(error) => panic!("case {case}: {universe:?}: unexpected error {error:?}"),
        }
    }
    assert!(successes >= 100 && failures >= 100);
}
