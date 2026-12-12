//! Versions and version sets for the dependency solver.

use std::{fmt, ops::Bound::Included};

use semver::{Comparator, Op, Prerelease, Version, VersionReq};

use crate::git::Commit;

/// The lowercase Git object ID, or a placeholder for a local path package.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct CommitId(String);

impl CommitId {
    const PATH_PLACEHOLDER: &str = "0000000000000000000000000000000000000000";

    /// Local path packages use a fixed solver version and omit the lock commit.
    pub fn path_placeholder() -> Self {
        Self(Self::PATH_PLACEHOLDER.to_owned())
    }

    pub fn is_path_placeholder(&self) -> bool {
        self.0 == Self::PATH_PLACEHOLDER
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&Commit> for CommitId {
    fn from(commit: &Commit) -> Self {
        Self(commit.as_str().to_owned())
    }
}

/// A solver version. Every tagged version sorts before every fixed commit.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum V {
    Tagged(Version),
    Fixed(CommitId),
}

impl fmt::Display for V {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Tagged(version) => version.fmt(f),
            Self::Fixed(commit) => write!(f, "commit {}", &commit.as_str()[..7]),
        }
    }
}

pub type Set = pubgrub::Ranges<V>;

pub fn singleton(version: V) -> Set {
    Set::singleton(version)
}

/// The interval constraints of a requirement. The result is exact for stable
/// versions. Use `range_for_candidates` to constrain prerelease candidates.
pub fn range_of(req: &VersionReq) -> Set {
    if req.comparators.is_empty() {
        return Set::full();
    }

    req.comparators
        .iter()
        .fold(Set::strictly_lower_than(first_fixed()), |set, cmp| {
            set.intersection(&comparator_range(cmp))
        })
}

/// Cores for which this requirement explicitly mentions a prerelease.
pub fn prerelease_cores(req: &VersionReq) -> Vec<(u64, u64, u64)> {
    req.comparators
        .iter()
        .filter_map(|cmp| match (cmp.minor, cmp.patch) {
            (Some(minor), Some(patch)) if !cmp.pre.is_empty() => Some((cmp.major, minor, patch)),
            _ => None,
        })
        .collect()
}

/// Whether a tagged version can be considered given the named prerelease cores.
pub fn candidate_allowed(v: &Version, cores: &[(u64, u64, u64)]) -> bool {
    v.pre.is_empty() || cores.contains(&(v.major, v.minor, v.patch))
}

/// Convert an edge requirement for the child's tagged candidate list.
/// Broad intervals can include prereleases that individual comparators reject.
pub fn range_for_candidates(req: &VersionReq, candidates: &[Version]) -> Set {
    let range = range_of(req);
    let excluded: Set = candidates
        .iter()
        .filter(|v| !v.pre.is_empty() && !req.matches(v))
        .map(|v| V::Tagged(v.clone()))
        .filter(|v| range.contains(v))
        .map(|v| (Included(v.clone()), Included(v)))
        .collect();
    range.intersection(&excluded.complement())
}

/// Parse a bare, v-prefixed, or package-prefixed version tag.
pub fn parse_tag(tag: &str, package_name: Option<&str>) -> Option<Version> {
    let version = package_name
        .and_then(|name| tag.strip_prefix(name)?.strip_prefix("--v"))
        .or_else(|| tag.strip_prefix('v'))
        .unwrap_or(tag)
        .parse::<Version>()
        .ok()?;
    version.build.is_empty().then_some(version)
}

fn first_fixed() -> V {
    V::Fixed(CommitId("0000000000000000000000000000000000000000".into()))
}

fn comparator_range(cmp: &Comparator) -> Set {
    let core = [cmp.major, cmp.minor.unwrap_or(0), cmp.patch.unwrap_or(0)];
    let depth = match (cmp.minor, cmp.patch) {
        (_, Some(_)) => 3,
        (Some(_), None) => 2,
        (None, None) => 1,
    };
    let start = || {
        if depth < 3 {
            first_at(core)
        } else {
            tagged_at(core, cmp.pre.clone())
        }
    };
    let end = || {
        if cmp.pre.is_empty() {
            next_prefix(core, depth)
        } else {
            // Appending .0 yields the next prerelease precedence, after every
            // build-metadata spelling of the comparator's prerelease.
            let next = Prerelease::new(&format!("{}.0", cmp.pre)).expect("valid prerelease");
            tagged_at(core, next)
        }
    };

    match cmp.op {
        Op::Exact | Op::Wildcard => Set::between(start(), end()),
        Op::Greater => Set::higher_than(end()),
        Op::GreaterEq => Set::higher_than(start()),
        Op::Less => Set::strictly_lower_than(start()),
        Op::LessEq => Set::strictly_lower_than(end()),
        Op::Tilde => Set::between(start(), next_prefix(core, depth.min(2))),
        Op::Caret => {
            let upper_depth = if cmp.major != 0 || depth == 1 {
                1
            } else if core[1] != 0 || depth == 2 {
                2
            } else {
                3
            };
            Set::between(start(), next_prefix(core, upper_depth))
        }
        _ => Set::empty(),
    }
}

fn first_at(core: [u64; 3]) -> V {
    tagged_at(core, Prerelease::new("0").expect("valid prerelease"))
}

fn tagged_at([major, minor, patch]: [u64; 3], pre: Prerelease) -> V {
    let mut version = Version::new(major, minor, patch);
    version.pre = pre;
    V::Tagged(version)
}

fn next_prefix(mut core: [u64; 3], depth: usize) -> V {
    // Carry into the previous component at u64::MAX. Beyond the last core,
    // the first possible fixed commit bounds all tagged versions.
    for index in (0..depth).rev() {
        if let Some(next) = core[index].checked_add(1) {
            core[index] = next;
            core[index + 1..].fill(0);
            return first_at(core);
        }
    }
    first_fixed()
}

#[cfg(test)]
mod tests;
