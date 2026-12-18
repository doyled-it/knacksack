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
    // The 0.170.0 proof covers hook events, marketplace listing, and scoped plugin listing.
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

/// List the exact proof versions for an agent.
pub(crate) fn tested_versions(agent: Agent) -> String {
    tested(agent)
        .iter()
        .map(Version::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

pub(super) fn tested_cause(agent: Agent) -> String {
    format!("tested versions: {}", tested_versions(agent))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_agent_version_output() {
        for (raw, expected) in [
            ("v2.1.347", Some("2.1.347")),
            ("codex-cli 0.170.0", Some("0.170.0")),
            ("2.1.348 (Claude Code)", Some("2.1.348")),
            ("2.1.348-rc.1", Some("2.1.348-rc.1")),
            ("0.170.0+build.4", Some("0.170.0+build.4")),
            ("version unavailable", None),
            ("", None),
        ] {
            assert_eq!(
                parse(raw),
                expected.map(|value| value.parse().unwrap()),
                "{raw:?}"
            );
        }
    }

    #[test]
    fn covers_exact_versions_and_newer_stable_patches() {
        for (raw, expected) in [
            ("2.1.347", VersionSupport::Tested),
            ("2.1.348", VersionSupport::CoveredPatch),
            ("2.1.346", VersionSupport::CoveredPatch),
            ("2.1.344", VersionSupport::Untested),
            ("2.1.348-rc.1", VersionSupport::Untested),
        ] {
            assert_eq!(
                support(Agent::Claude, parse(raw).as_ref()),
                expected,
                "{raw}"
            );
        }
    }

    fn history_path(state: &Path) -> std::path::PathBuf {
        let directory = state.join("version-warnings");
        fs::create_dir_all(&directory).unwrap();
        directory.join("claude.json")
    }

    #[test]
    fn remembers_first_warning_for_each_series_including_prereleases() {
        let state = tempfile::tempdir().unwrap();
        for (first, second) in [("3.0.0", "3.0.1"), ("2.1.348-rc.1", "2.1.348-rc.2")] {
            assert!(report_warning(state.path(), Agent::Claude, first, true));
            assert!(!report_warning(state.path(), Agent::Claude, second, true));
        }
        assert_eq!(
            History::read(&history_path(state.path())).unwrap().seen,
            [(2, 1), (3, 0)].into()
        );
        for _ in 0..2 {
            assert!(report_warning(state.path(), Agent::Claude, "2.1.344", true));
        }
    }

    #[test]
    fn ignores_wrong_schema_and_oversized_histories() {
        let state = tempfile::tempdir().unwrap();
        let path = history_path(state.path());
        let wrong_schema = br#"{"schema":2,"seen":[[3,0]]}"#;
        let mut oversized = br#"{"schema":1,"seen":[[3,0]]}"#.to_vec();
        oversized.resize(MAX_HISTORY_BYTES as usize + 1, b' ');
        for bytes in [wrong_schema.as_slice(), &oversized] {
            fs::write(&path, bytes).unwrap();
            assert!(report_warning(state.path(), Agent::Claude, "3.0.0", false));
            assert_eq!(fs::read(&path).unwrap(), bytes);
        }
    }

    #[cfg(unix)]
    #[test]
    fn ignores_symlinked_history() {
        let state = tempfile::tempdir().unwrap();
        let target = state.path().join("target.json");
        let bytes = br#"{"schema":1,"seen":[[3,0]]}"#;
        fs::write(&target, bytes).unwrap();
        std::os::unix::fs::symlink(&target, history_path(state.path())).unwrap();
        assert!(report_warning(state.path(), Agent::Claude, "3.0.0", true));
        assert_eq!(fs::read(target).unwrap(), bytes);
    }

    #[test]
    fn warns_anyway_if_another_handle_holds_the_history_lock() {
        let state = tempfile::tempdir().unwrap();
        let path = history_path(state.path());
        assert!(report_warning(state.path(), Agent::Claude, "3.0.0", true));
        let bytes = fs::read(&path).unwrap();
        let guard = ScopeLock::acquire(path.parent().unwrap(), Duration::ZERO).unwrap();
        assert!(report_warning(state.path(), Agent::Claude, "3.0.0", true));
        assert_eq!(fs::read(path).unwrap(), bytes);
        drop(guard);
        assert!(!report_warning(state.path(), Agent::Claude, "3.0.0", true));
    }
}
