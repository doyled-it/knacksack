//! Agent proof coverage and per-machine warning history.

use std::{
    cmp::Ordering,
    collections::BTreeSet,
    fs::{self, File},
    io::Read,
    path::Path,
    time::Duration,
};

use semver::Version;
use serde::{Deserialize, Serialize};

use super::{
    Agent, VersionSupport,
    state::{ScopeLock, atomic_write},
};

const SCHEMA: u8 = 1;
const MAX_HISTORY_BYTES: u64 = 16 * 1024;

fn tested(agent: Agent) -> &'static [Version] {
    static CLAUDE: [Version; 2] = [Version::new(2, 1, 345), Version::new(2, 1, 347)];
    static CODEX: [Version; 1] = [Version::new(0, 170, 0)];
    match agent {
        Agent::Claude => &CLAUDE,
        Agent::Codex => &CODEX,
    }
}

pub(super) fn parse(raw: &str) -> Option<Version> {
    raw.split_whitespace().find_map(|token| {
        let token = token.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.');
        let token = token.strip_prefix(['v', 'V']).unwrap_or(token);
        token.trim_end_matches('.').parse().ok()
    })
}

pub(super) fn support(agent: Agent, version: Option<&Version>) -> VersionSupport {
    let Some(version) = version else {
        return VersionSupport::Unknown;
    };
    let tested = tested(agent);
    if tested
        .iter()
        .any(|known| version.cmp_precedence(known) == Ordering::Equal)
    {
        VersionSupport::Tested
    } else if version.pre.is_empty()
        && tested
            .iter()
            .any(|known| series(version) == series(known) && version.patch > known.patch)
    {
        VersionSupport::CoveredPatch
    } else {
        VersionSupport::Untested
    }
}

/// Render the exact proof versions for an agent.
pub(crate) fn tested_cause(agent: Agent) -> String {
    let versions = tested(agent)
        .iter()
        .map(Version::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    format!("tested versions: {versions}")
}

type Series = (u64, u64);

fn series(version: &Version) -> Series {
    (version.major, version.minor)
}

#[derive(Deserialize, Serialize)]
struct History {
    schema: u8,
    seen: BTreeSet<Series>,
}

impl History {
    fn read(path: &Path) -> Option<Self> {
        let metadata = fs::symlink_metadata(path).ok()?;
        if !metadata.is_file() || metadata.len() > MAX_HISTORY_BYTES {
            return None;
        }
        let mut bytes = Vec::new();
        File::open(path)
            .ok()?
            .take(MAX_HISTORY_BYTES + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() as u64 > MAX_HISTORY_BYTES {
            return None;
        }
        let history: Self = serde_json::from_slice(&bytes).ok()?;
        (history.schema == SCHEMA).then_some(history)
    }
}

/// Decide whether to show an uncovered version and record a new series on full sync.
pub(crate) fn report_warning(state: &Path, agent: Agent, raw: &str, remember: bool) -> bool {
    let Some(version) = parse(raw) else {
        return true;
    };
    let band = series(&version);
    let versions = tested(agent);
    if versions
        .iter()
        .all(|known| version.cmp_precedence(known) == Ordering::Less)
        || versions.iter().any(|known| series(known) == band)
    {
        return true;
    }

    let directory = state.join("version-warnings");
    let path = directory.join(format!("{}.json", agent.as_str()));
    if !remember {
        return History::read(&path).is_none_or(|history| !history.seen.contains(&band));
    }
    let Ok(_guard) = ScopeLock::acquire(&directory, Duration::from_millis(250)) else {
        return true;
    };
    let mut history = History::read(&path).unwrap_or_else(|| History {
        schema: SCHEMA,
        seen: BTreeSet::new(),
    });
    if !history.seen.insert(band) {
        return false;
    }
    if let Ok(bytes) = serde_json::to_vec(&history)
        && bytes.len() as u64 <= MAX_HISTORY_BYTES
    {
        let _ = atomic_write(&path, &bytes);
    }
    true
}
