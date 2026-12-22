use std::fmt;

use knacksack_index::registry::Timestamp;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CronJob {
    Daily,
    Hourly,
}

impl fmt::Display for CronJob {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Daily => "daily",
            Self::Hourly => "hourly",
        })
    }
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CronFailure {
    pub job: CronJob,
    pub kind: String,
    pub at: Timestamp,
}

impl CronFailure {
    pub fn cleared_by(&self, job: CronJob, at: Timestamp) -> bool {
        self.job == job && self.at <= at
    }

    #[cfg(any(test, all(target_arch = "wasm32", target_os = "unknown")))]
    pub(crate) fn cleared_by_resign(&self, at: Timestamp) -> bool {
        matches!(self.kind.as_str(), "keys_unavailable" | "resign_failed")
            && self.cleared_by(CronJob::Daily, at)
    }
}

#[cfg(any(test, all(target_arch = "wasm32", target_os = "unknown")))]
pub(crate) fn latest_failure(
    jobs: impl IntoIterator<Item = (CronJob, Option<CronFailure>, Option<Timestamp>)>,
) -> Option<CronFailure> {
    jobs.into_iter()
        .filter_map(|(job, failure, success)| {
            failure.filter(|failure| {
                failure.job == job && !success.is_some_and(|at| failure.cleared_by(job, at))
            })
        })
        .max_by_key(|failure| failure.at)
}

#[cfg(any(test, all(target_arch = "wasm32", target_os = "unknown")))]
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RefreshOutcome {
    Refreshed,
    Skipped,
    Failed(&'static str),
}

#[cfg(any(test, all(target_arch = "wasm32", target_os = "unknown")))]
impl RefreshOutcome {
    pub(crate) fn from_result(result: Result<(), &'static str>) -> Self {
        match result {
            Ok(()) => Self::Refreshed,
            Err("jwks_refresh_busy") => Self::Skipped,
            Err(kind) => Self::Failed(kind),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latest_failure_uses_only_its_own_jobs_success() {
        let at: Timestamp = "2026-12-22T04:00:00Z".parse().unwrap();
        let next = at.checked_add_seconds(1).unwrap();
        let failure = |job, at| CronFailure {
            job,
            kind: "index_busy".into(),
            at,
        };
        let latest = |daily_ok, hourly_ok| {
            latest_failure([
                (CronJob::Daily, Some(failure(CronJob::Daily, at)), daily_ok),
                (
                    CronJob::Hourly,
                    Some(failure(CronJob::Hourly, next)),
                    hourly_ok,
                ),
            ])
        };
        assert_eq!(latest(None, None).unwrap().job, CronJob::Hourly);
        assert_eq!(latest(None, Some(next)).unwrap().job, CronJob::Daily);
        assert_eq!(latest(Some(next), Some(at)).unwrap().job, CronJob::Hourly);
        assert_eq!(latest(Some(at), Some(next)), None);
        assert_eq!(latest_failure([(CronJob::Daily, None, None)]), None);
    }

    #[test]
    fn resign_heals_only_daily_resign_failures_at_or_before_success() {
        let at: Timestamp = "2026-12-22T04:00:00Z".parse().unwrap();
        let next = at.checked_add_seconds(1).unwrap();
        for (job, kind, healed) in [
            (CronJob::Daily, "keys_unavailable", true),
            (CronJob::Daily, "resign_failed", true),
            (CronJob::Daily, "backup_failed", false),
            (CronJob::Hourly, "resign_failed", false),
        ] {
            let failure = CronFailure {
                job,
                kind: kind.into(),
                at: next,
            };
            assert!(!failure.cleared_by_resign(at));
            assert_eq!(failure.cleared_by_resign(next), healed);
        }
    }

    #[test]
    fn jwks_refresh_busy_skips_the_attempt_without_recording_failure() {
        assert_eq!(
            RefreshOutcome::from_result(Ok(())),
            RefreshOutcome::Refreshed
        );
        assert_eq!(
            RefreshOutcome::from_result(Err("jwks_refresh_busy")),
            RefreshOutcome::Skipped
        );
        assert_eq!(
            RefreshOutcome::from_result(Err("github_unavailable")),
            RefreshOutcome::Failed("github_unavailable")
        );
    }

    #[test]
    fn same_job_success_clears_only_failures_no_newer_than_the_success() {
        let at: Timestamp = "2026-12-22T04:00:00Z".parse().unwrap();
        let next = at.checked_add_seconds(1).unwrap();
        for (job, other) in [
            (CronJob::Daily, CronJob::Hourly),
            (CronJob::Hourly, CronJob::Daily),
        ] {
            let failure = CronFailure {
                job,
                kind: "index_busy".into(),
                at: next,
            };
            assert!(!failure.cleared_by(job, at));
            assert!(failure.cleared_by(job, next));
            assert!(!failure.cleared_by(other, next));
        }
    }
}
