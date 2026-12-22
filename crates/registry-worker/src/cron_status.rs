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
}

#[cfg(test)]
mod tests {
    use super::*;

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
