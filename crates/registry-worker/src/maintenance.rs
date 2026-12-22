use std::cell::Cell;

use knacksack_index::registry::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub(crate) const BACKUP_PREFIX: &str = "_state/";

#[derive(Deserialize, Serialize)]
pub(crate) struct CronFailure {
    pub kind: String,
    pub at: Timestamp,
}

pub(crate) fn writer_health(
    frozen: bool,
    last_consistency: &str,
    paused: bool,
    failure: Option<&CronFailure>,
) -> (u16, Value) {
    let mut body = json!({
        "status": if frozen { "error" } else { "ok" },
        "frozen": frozen,
        "last_consistency": last_consistency,
        "kill_switch": paused,
        "last_cron_failure": failure.map(|failure| &failure.kind),
        "last_cron_failure_at": failure.map(|failure| failure.at),
    });
    if frozen {
        body["error"] = json!({
            "kind": "index_frozen",
            "message": "registry index is frozen for repair",
        });
    }
    (if frozen { 503 } else { 200 }, body)
}

// A scheduled run may overlap a retry or another maintenance job.
#[derive(Default)]
pub(crate) struct CronRuns {
    hourly: Cell<bool>,
    daily: Cell<bool>,
}

impl CronRuns {
    pub(crate) fn hourly(&self) -> Option<CronGuard<'_>> {
        CronGuard::enter(&self.hourly)
    }

    pub(crate) fn daily(&self) -> Option<CronGuard<'_>> {
        CronGuard::enter(&self.daily)
    }
}

pub(crate) struct CronGuard<'a>(&'a Cell<bool>);

impl<'a> CronGuard<'a> {
    fn enter(running: &'a Cell<bool>) -> Option<Self> {
        if running.replace(true) {
            None
        } else {
            Some(Self(running))
        }
    }
}

impl Drop for CronGuard<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

pub(crate) fn resign_due(now: Timestamp, generated_at: Option<Timestamp>) -> bool {
    generated_at.is_none_or(|time| now.unix_seconds() - time.unix_seconds() > 86_400)
}

pub(crate) fn old_backups(mut keys: Vec<String>) -> Vec<String> {
    keys.retain(|key| {
        key.strip_prefix(BACKUP_PREFIX)
            .and_then(|suffix| suffix.strip_suffix(".json"))
            .filter(|date| date.len() == 10)
            .is_some_and(|date| format!("{date}T00:00:00Z").parse::<Timestamp>().is_ok())
    });
    keys.sort_unstable();
    keys.truncate(keys.len().saturating_sub(14));
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daily_and_hourly_guard_independent_runs() {
        let runs = CronRuns::default();
        let _hourly = runs.hourly().unwrap();
        assert!(runs.hourly().is_none());
        let daily = runs.daily().unwrap();
        assert!(runs.daily().is_none());
        drop(daily);
        assert!(runs.daily().is_some());
    }

    #[test]
    fn retention_removes_old_dates_and_preserves_all_other_objects() {
        let mut keys: Vec<_> = (1..=16)
            .rev()
            .map(|day| format!("_state/2026-12-{day:02}.json"))
            .collect();
        keys.extend(
            [
                "v1/meta.json",
                "_state/keep.json",
                "_state/2026-02-30.json",
                "_state/2025-01-01.json.bak",
                "_state/nested/2025-01-01.json",
            ]
            .map(str::to_owned),
        );
        assert_eq!(
            old_backups(keys),
            ["_state/2026-12-01.json", "_state/2026-12-02.json"]
        );
    }
}

#[cfg(test)]
#[test]
fn hourly_resign_retries_missing_and_old_metadata_only() {
    let now = "2026-12-22T00:00:00Z".parse().unwrap();
    assert!(resign_due(now, None));
    assert!(!resign_due(
        now,
        Some("2026-12-21T00:00:00Z".parse().unwrap())
    ));
    assert!(resign_due(
        now,
        Some("2026-12-20T23:59:59Z".parse().unwrap())
    ));
}

#[cfg(test)]
#[test]
fn health_reports_pause_and_persisted_failure_time_without_changing_frozen_status() {
    let failure = CronFailure {
        kind: "cron_interrupted".into(),
        at: "2026-12-21T10:17:00Z".parse().unwrap(),
    };
    let (status, body) = writer_health(false, "ok", true, Some(&failure));
    assert_eq!(status, 200);
    assert_eq!(body["status"], "ok");
    assert_eq!(body["kill_switch"], true);
    assert_eq!(body["last_cron_failure"], "cron_interrupted");
    assert_eq!(body["last_cron_failure_at"], "2026-12-21T10:17:00Z");

    let (status, body) = writer_health(true, "frozen", false, None);
    assert_eq!(status, 503);
    assert_eq!(body["error"]["kind"], "index_frozen");
    assert_eq!(body["kill_switch"], false);
    assert!(body["last_cron_failure_at"].is_null());
}
