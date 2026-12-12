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
    "1.0.0-rc.1",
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
    "^1.0.0-rc.1",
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
    pin: Option<SpecPin>,
    context: usize,
}

#[derive(Debug)]
enum SpecPin {
    Rev(usize),
    Branch(usize),
    Tag { commit: usize, tag: String },
}

impl SpecPin {
    fn commit(&self) -> usize {
        match self {
            Self::Rev(commit) | Self::Branch(commit) | Self::Tag { commit, .. } => *commit,
        }
    }

    fn pin(&self) -> Pin {
        match self {
            Self::Rev(id) => Pin::Rev(commit(*id)),
            Self::Branch(id) => Pin::Branch(id.to_string()),
            Self::Tag { tag, .. } => Pin::Tag(tag.clone()),
        }
    }
}

#[derive(Debug)]
struct Release {
    version: Option<Version>,
    edges: [Vec<SpecEdge>; 2],
    unavailable: bool,
}

const FIXED: usize = 6;

#[derive(Debug)]
struct Package {
    releases: Vec<Release>,
    locked: Option<usize>,
    upgrade: bool,
}

impl Package {
    fn version(&self, id: usize) -> Option<&Version> {
        self.releases.get(id - 1)?.version.as_ref()
    }
}

#[derive(Debug)]
struct Universe {
    packages: Vec<Package>,
    roots: Vec<SpecEdge>,
}

impl Universe {
    fn random(rng: &mut Rng) -> Self {
        let size = 1 + rng.below(5);
        let mut packages: Vec<_> = (0..size)
            .map(|_| {
                let mut indices = BTreeSet::new();
                let count = 1 + rng.below(4);
                while indices.len() < count {
                    indices.insert(rng.below(VERSIONS.len()));
                }
                let mut releases: Vec<_> = indices
                    .into_iter()
                    .map(|index| Release {
                        version: Some(VERSIONS[index].parse().unwrap()),
                        edges: Default::default(),
                        unavailable: rng.below(9) == 0,
                    })
                    .collect();
                if rng.below(5) == 0 {
                    releases.truncate(1);
                    releases[0].version = None;
                }
                Package {
                    locked: (rng.below(3) == 0).then(|| 1 + rng.below(releases.len())),
                    upgrade: rng.below(3) == 0,
                    releases,
                }
            })
            .collect();
        let versions: Vec<Vec<_>> = packages
            .iter()
            .map(|package| package.releases.iter().map(|r| r.version.clone()).collect())
            .collect();
        let make_edge = |rng: &mut Rng, target: usize| {
            let pin = (rng.below(5) == 0).then(|| {
                let id = 1 + rng.below(versions[target].len());
                match (rng.below(3), &versions[target][id - 1]) {
                    (0, Some(version)) => SpecPin::Tag {
                        commit: id,
                        tag: version.to_string(),
                    },
                    (1, _) => SpecPin::Branch(id),
                    _ => SpecPin::Rev(id),
                }
            });
            SpecEdge {
                target,
                name: if rng.below(4) == 0 {
                    NAMES[rng.below(NAMES.len())]
                } else {
                    NAMES[target]
                },
                req: REQS[rng.below(REQS.len())].parse().unwrap(),
                pin,
                context: usize::from(rng.below(5) == 0),
            }
        };
        for (parent, package) in packages.iter_mut().enumerate() {
            for release in &mut package.releases {
                for edges in &mut release.edges {
                    for target in 0..size {
                        if target != parent && rng.below(8) == 0 {
                            edges.push(make_edge(rng, target));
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
        if rng.below(5) == 0 {
            let spec = SpecEdge {
                target: first,
                name: NAMES[first],
                context: 1 - roots[0].context,
                req: VersionReq::STAR,
                pin: Some(SpecPin::Branch(FIXED)),
            };
            if rng.below(2) == 0 {
                roots[0].req = VersionReq::STAR;
                roots[0].pin = None;
            } else if let Some(version) = &versions[first][0] {
                roots[0].req = VersionReq::STAR;
                roots[0].pin = Some(SpecPin::Tag {
                    commit: 1,
                    tag: version.to_string(),
                });
            }
            roots.push(spec);
        }
        Self { packages, roots }
    }

    fn fixture(&self, sources: &[[SourceRef; 2]]) -> (FakeCatalog, Problem) {
        let mut catalog = FakeCatalog::default();
        let mut locked = Locked::default();
        let mut upgrades = BTreeSet::new();
        for (i, package) in self.packages.iter().enumerate() {
            for (context, source) in sources[i].iter().enumerate() {
                let releases: Vec<_> = package
                    .releases
                    .iter()
                    .map(|release| {
                        let version = release.version.as_ref().map(Version::to_string);
                        let reqs: Vec<_> = release.edges[context]
                            .iter()
                            .map(|edge| edge.req.to_string())
                            .collect();
                        (version, reqs)
                    })
                    .collect();
                let deps = |j: usize| {
                    package.releases[j].edges[context]
                        .iter()
                        .zip(&releases[j].1)
                        .map(|(edge, req)| {
                            (
                                edge.name,
                                req.as_str(),
                                &sources[edge.target][edge.context],
                                edge.pin.as_ref().map(SpecPin::pin),
                            )
                        })
                        .collect()
                };
                if releases[0].0.is_none() {
                    catalog = catalog.tagless(source, commit(1), deps(0));
                } else {
                    catalog = catalog.package(
                        source,
                        releases
                            .iter()
                            .enumerate()
                            .map(|(j, (version, _))| (version.as_deref().unwrap(), deps(j))),
                    );
                }
            }
            let source = &sources[i][0];
            for id in 1..=package.releases.len() {
                if package.releases[id - 1].unavailable {
                    catalog = catalog.unavailable_commit(source, commit(id));
                }
                catalog = catalog.pin_commit(source, SpecPin::Branch(id).pin(), commit(id));
            }
            catalog = catalog.pin_commit(source, SpecPin::Branch(FIXED).pin(), commit(FIXED));
            if let Some(id) = package.locked {
                locked.0.insert(
                    source.id.clone(),
                    LockedChoice {
                        version: package.version(id).cloned(),
                        commit: Some(commit(id)),
                        ..LockedChoice::default()
                    },
                );
            }
            if package.upgrade {
                upgrades.insert(source.id.clone());
            }
        }
        let roots = self
            .roots
            .iter()
            .map(|spec| Edge {
                name: spec.name.into(),
                req: spec.req.clone(),
                source: sources[spec.target][spec.context].clone(),
                pin: spec.pin.as_ref().map(SpecPin::pin),
                without: Vec::new(),
                agents: Vec::new(),
            })
            .collect();
        (
            catalog,
            Problem {
                roots,
                locked,
                upgrade: Upgrade::Sources(upgrades),
            },
        )
    }

    fn edges(&self) -> impl Iterator<Item = &SpecEdge> {
        self.roots
            .iter()
            .chain(self.packages.iter().flat_map(|package| {
                package
                    .releases
                    .iter()
                    .flat_map(|release| release.edges.iter().flatten())
            }))
    }

    fn pinned_commit(&self, edge: &SpecEdge) -> Option<usize> {
        let pin = edge.pin.as_ref()?;
        let package = &self.packages[edge.target];
        match pin {
            SpecPin::Rev(_) => Some(pin.commit()),
            SpecPin::Branch(_) | SpecPin::Tag { .. } if !package.upgrade => {
                package.locked.or_else(|| Some(pin.commit()))
            }
            _ => Some(pin.commit()),
        }
    }

    // Zero is absence. Positive choices are the fixture's commit numbers.
    fn satisfies(&self, choices: &[usize]) -> Option<BTreeSet<(usize, usize)>> {
        let mut names = BTreeMap::new();
        let mut visited = BTreeSet::new();
        let mut pending: Vec<_> = self.roots.iter().collect();
        while let Some(edge) = pending.pop() {
            let choice = choices[edge.target];
            if choice == 0
                || self
                    .pinned_commit(edge)
                    .is_some_and(|commit| commit != choice)
            {
                return None;
            }
            if names
                .insert(edge.name, edge.target)
                .is_some_and(|previous| previous != edge.target)
            {
                return None;
            }
            let release = self.packages[edge.target].releases.get(choice - 1);
            if release.is_some_and(|release| release.unavailable) {
                return None;
            }
            let version = release.and_then(|release| release.version.as_ref());
            if !version.map_or_else(|| edge.req == VersionReq::STAR, |v| edge.req.matches(v)) {
                return None;
            }
            if visited.insert((edge.target, edge.context))
                && let Some(release) = release
            {
                pending.extend(&release.edges[edge.context]);
            }
        }
        choices
            .iter()
            .enumerate()
            .all(|(i, &choice)| {
                (choice != 0) == (visited.contains(&(i, 0)) || visited.contains(&(i, 1)))
            })
            .then_some(visited)
    }

    fn domain(&self, package: usize) -> impl Iterator<Item = usize> {
        let fixed = self
            .roots
            .iter()
            .any(|edge| edge.target == package && self.pinned_commit(edge) == Some(FIXED));
        (0..=self.packages[package].releases.len()).chain(fixed.then_some(FIXED))
    }

    fn search(&self, choices: &mut Vec<usize>) -> bool {
        if choices.len() == self.packages.len() {
            return self.satisfies(choices).is_some();
        }
        for choice in self.domain(choices.len()) {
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
    let sources: Vec<_> = NAMES[..5]
        .iter()
        .map(|name| {
            ["first", "second"].map(|market| SourceRef {
                via_marketplace: Some(market.into()),
                ..src(name)
            })
        })
        .collect();
    let (mut successes, mut failures) = (0, 0);
    let (mut collisions, mut pins, mut locks) = (0, 0, 0);
    for case in 0..1_800 {
        let universe = Universe::random(&mut rng);
        let mut names = BTreeMap::new();
        collisions += usize::from(universe.edges().any(|edge| {
            names
                .insert(edge.name, edge.target)
                .is_some_and(|prior| prior != edge.target)
        }));
        pins += usize::from(universe.edges().any(|edge| edge.pin.is_some()));
        locks += usize::from(
            universe
                .packages
                .iter()
                .any(|package| package.locked.is_some()),
        );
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
                        .position(|contexts| contexts[0].id == node.source.id)
                        .unwrap();
                    let choice = (1..=FIXED)
                        .find(|&j| commit(j) == node.candidate.commit)
                        .unwrap();
                    let expected = universe.packages[i]
                        .version(choice)
                        .map_or_else(|| V::Fixed(commit(choice)), |v| V::Tagged(v.clone()));
                    assert_eq!(node.candidate.v, expected, "case {case}: wrong version");
                    assert_eq!(choices[i], 0, "case {case}: source appears twice");
                    choices[i] = choice;
                }
                let active = universe.satisfies(&choices).unwrap_or_else(|| {
                    panic!("case {case}: {universe:?}: invalid solution {result:?}")
                });
                for node in &result.chosen {
                    let i = sources
                        .iter()
                        .position(|contexts| contexts[0].id == node.source.id)
                        .unwrap();
                    let context = sources[i]
                        .iter()
                        .position(|source| source.via_marketplace == node.source.via_marketplace)
                        .unwrap();
                    assert!(
                        active.contains(&(i, context)),
                        "case {case}: context is inactive"
                    );
                }
                // In a one-package universe, another package's decision
                // cannot affect which of the valid choices is preferred.
                if let [package] = universe.packages.as_slice() {
                    let expected = universe
                        .domain(0)
                        .filter(|choice| universe.satisfies(&[*choice]).is_some())
                        .max_by_key(|&choice| {
                            (!package.upgrade && package.locked == Some(choice), choice)
                        });
                    assert_eq!(Some(choices[0]), expected, "case {case}: lock preference");
                }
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
    assert!(
        successes >= 100 && failures >= 100,
        "{successes} successes and {failures} failures"
    );
    assert!(
        collisions >= 30 && pins >= 30 && locks >= 30,
        "{collisions} collisions, {pins} pins, {locks} locks"
    );
}
