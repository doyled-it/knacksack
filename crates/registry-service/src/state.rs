use std::{collections::BTreeMap, sync::Mutex};

use knacksack_index::registry::{PackageKey, Timestamp};
use serde::{Deserialize, Serialize};

use crate::{auth::Proof, traits::Clock, verify::Verified};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Hold {
    pub id: String,
    pub release_at: Timestamp,
    pub verified: Verified,
    pub proof: Proof,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HoldPresence {
    Yes,
    No,
    /// Unreadable state may contain a matching hold.
    Unknown,
}

/// Private service data. The HTTP service only exposes individual hold receipts.
#[allow(async_fn_in_trait)]
pub trait State {
    async fn pinned_workflow(&self, key: &PackageKey) -> Option<String>;
    async fn set_pinned_workflow(&self, key: &PackageKey, workflow: Option<&str>);
    async fn set_hold_workflow(&self, key: &PackageKey, workflow: &str);
    /// Clear a pin created by a hold only when this key has no remaining holds.
    async fn clear_hold_workflow_if_idle(&self, key: &PackageKey);
    /// Atomically claim a verified token until it expires.
    async fn record_jti(&self, jti: &str, expires_at: Timestamp) -> bool;
    async fn put_hold(&self, hold: Hold) -> bool;
    async fn list_due(&self, now: Timestamp) -> Vec<Hold>;
    async fn remove_hold(&self, id: &str) -> Option<Hold>;
    async fn has_hold_for_owner(&self, owner: &str) -> HoldPresence;
    async fn discard_hold(&self, id: &str, reason: &str) -> Option<Hold>;
    async fn hold_failure(&self, id: &str) -> Option<String>;
    async fn counter(&self, key: &str, window_secs: u64) -> u64;
    async fn incr(&self, key: &str, window_secs: u64) -> u64;
    /// Reserve all requested counters in one operation or return the index of the exhausted counter.
    /// After checking caps, increment the counter once per occurrence of each key.
    async fn reserve_counters(
        &self,
        counters: &[(&str, u64)],
        window_secs: u64,
    ) -> Result<Timestamp, usize>;
    async fn refund_counters(&self, counters: &[&str], window_secs: u64, reserved_at: Timestamp);
    async fn record_nonce(&self, nonce: &str, expires_at: Timestamp) -> bool;
    async fn nonce_seen(&self, nonce: &str) -> bool;
}

pub struct MemoryState<C> {
    clock: C,
    inner: Mutex<Data>,
}

#[derive(Default)]
struct Data {
    pinned: BTreeMap<PackageKey, WorkflowPin>,
    jtis: BTreeMap<String, Timestamp>,
    nonces: BTreeMap<String, Timestamp>,
    holds: BTreeMap<String, Hold>,
    hold_failures: BTreeMap<String, String>,
    counters: BTreeMap<(String, u64), Counter>,
}

struct Counter {
    start: i64,
    count: u64,
}

struct WorkflowPin {
    path: String,
    provisional: bool,
}

impl<C> MemoryState<C> {
    pub fn new(clock: C) -> Self {
        Self {
            clock,
            inner: Mutex::default(),
        }
    }
}

impl<C: Clock> State for MemoryState<C> {
    async fn pinned_workflow(&self, key: &PackageKey) -> Option<String> {
        self.inner
            .lock()
            .expect("memory state lock")
            .pinned
            .get(key)
            .map(|pin| pin.path.clone())
    }

    async fn set_pinned_workflow(&self, key: &PackageKey, workflow: Option<&str>) {
        let mut inner = self.inner.lock().expect("memory state lock");
        if let Some(workflow) = workflow {
            inner.pinned.insert(
                key.clone(),
                WorkflowPin {
                    path: workflow.into(),
                    provisional: false,
                },
            );
        } else {
            inner.pinned.remove(key);
        }
    }

    async fn set_hold_workflow(&self, key: &PackageKey, workflow: &str) {
        let mut data = self.inner.lock().expect("memory state lock");
        data.pinned
            .entry(key.clone())
            .or_insert_with(|| WorkflowPin {
                path: workflow.into(),
                provisional: true,
            });
    }

    async fn clear_hold_workflow_if_idle(&self, key: &PackageKey) {
        let mut data = self.inner.lock().expect("memory state lock");
        if data.pinned.get(key).is_some_and(|pin| pin.provisional)
            && !data.holds.values().any(|hold| hold.verified.key == *key)
        {
            data.pinned.remove(key);
        }
    }

    async fn record_jti(&self, jti: &str, expires_at: Timestamp) -> bool {
        record_once(
            &mut self.inner.lock().expect("memory state lock").jtis,
            jti,
            expires_at,
            self.clock.now(),
        )
    }

    async fn put_hold(&self, hold: Hold) -> bool {
        use std::collections::btree_map::Entry;
        let mut inner = self.inner.lock().expect("memory state lock");
        let id = hold.id.clone();
        if let Entry::Vacant(entry) = inner.holds.entry(hold.id.clone()) {
            entry.insert(hold);
            inner.hold_failures.remove(&id);
            true
        } else {
            false
        }
    }

    async fn list_due(&self, now: Timestamp) -> Vec<Hold> {
        let mut holds: Vec<_> = self
            .inner
            .lock()
            .expect("memory state lock")
            .holds
            .values()
            .filter(|hold| hold.release_at <= now)
            .cloned()
            .collect();
        holds.sort_by(|a, b| (a.release_at, &a.id).cmp(&(b.release_at, &b.id)));
        holds
    }

    async fn remove_hold(&self, id: &str) -> Option<Hold> {
        self.inner
            .lock()
            .expect("memory state lock")
            .holds
            .remove(id)
    }

    async fn has_hold_for_owner(&self, owner: &str) -> HoldPresence {
        if self
            .inner
            .lock()
            .expect("memory state lock")
            .holds
            .values()
            .any(|hold| hold.verified.key.owner == owner)
        {
            HoldPresence::Yes
        } else {
            HoldPresence::No
        }
    }

    async fn discard_hold(&self, id: &str, reason: &str) -> Option<Hold> {
        let mut data = self.inner.lock().expect("memory state lock");
        let hold = data.holds.remove(id)?;
        data.hold_failures.insert(id.into(), reason.into());
        Some(hold)
    }

    async fn hold_failure(&self, id: &str) -> Option<String> {
        self.inner
            .lock()
            .expect("memory state lock")
            .hold_failures
            .get(id)
            .cloned()
    }

    async fn counter(&self, key: &str, window_secs: u64) -> u64 {
        let start = window(self.clock.now().unix_seconds(), window_secs);
        self.inner
            .lock()
            .expect("memory state lock")
            .counters
            .get(&(key.into(), window_secs))
            .filter(|counter| counter.start == start)
            .map_or(0, |counter| counter.count)
    }

    async fn incr(&self, key: &str, window_secs: u64) -> u64 {
        let now = self.clock.now().unix_seconds();
        let mut inner = self.inner.lock().expect("memory state lock");
        inner
            .counters
            .retain(|(_, seconds), entry| entry.start == window(now, *seconds));
        let counter = inner
            .counters
            .entry((key.into(), window_secs))
            .or_insert(Counter {
                start: window(now, window_secs),
                count: 0,
            });
        counter.count = counter.count.saturating_add(1);
        counter.count
    }

    async fn record_nonce(&self, nonce: &str, expires_at: Timestamp) -> bool {
        record_once(
            &mut self.inner.lock().expect("memory state lock").nonces,
            nonce,
            expires_at,
            self.clock.now(),
        )
    }

    async fn nonce_seen(&self, nonce: &str) -> bool {
        self.inner
            .lock()
            .expect("memory state lock")
            .nonces
            .get(nonce)
            .is_some_and(|expiry| *expiry > self.clock.now())
    }

    async fn reserve_counters(
        &self,
        counters: &[(&str, u64)],
        window_secs: u64,
    ) -> Result<Timestamp, usize> {
        let now = self.clock.now();
        let start = window(now.unix_seconds(), window_secs);
        let mut data = self.inner.lock().expect("memory state lock");
        data.counters
            .retain(|(_, span), counter| counter.start == window(now.unix_seconds(), *span));
        for (index, &(key, cap)) in counters.iter().enumerate() {
            if data
                .counters
                .get(&(key.into(), window_secs))
                .map_or(0, |counter| counter.count)
                >= cap
            {
                return Err(index);
            }
        }
        for &(key, _) in counters {
            data.counters
                .entry((key.into(), window_secs))
                .or_insert(Counter { start, count: 0 })
                .count += 1;
        }
        Ok(now)
    }

    async fn refund_counters(&self, counters: &[&str], window_secs: u64, reserved_at: Timestamp) {
        let start = window(reserved_at.unix_seconds(), window_secs);
        let mut data = self.inner.lock().expect("memory state lock");
        for key in counters {
            if let Some(counter) = data
                .counters
                .get_mut(&(key.to_string(), window_secs))
                .filter(|counter| counter.start == start)
            {
                counter.count = counter.count.saturating_sub(1);
            }
        }
    }
}

fn window(now: i64, seconds: u64) -> i64 {
    now.div_euclid(i64::try_from(seconds).unwrap_or(i64::MAX).max(1))
}

fn record_once(
    entries: &mut BTreeMap<String, Timestamp>,
    key: &str,
    expires_at: Timestamp,
    now: Timestamp,
) -> bool {
    entries.retain(|_, expiry| *expiry > now);
    if expires_at <= now || entries.contains_key(key) {
        return false;
    }
    entries.insert(key.into(), expires_at);
    true
}

#[cfg(test)]
mod conformance;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{TestClock, block_on, now, sample_publish};

    #[test]
    fn replays_and_counters_expire() {
        let clock = TestClock::default();
        let state = MemoryState::new(clock.clone());
        block_on(conformance::replays_and_counters_expire(
            &state,
            now(),
            |time| clock.set(time),
        ));
    }

    #[test]
    fn reservation_is_atomic_and_refunds_only_its_original_window() {
        let clock = TestClock::default();
        let state = MemoryState::new(clock.clone());
        block_on(
            conformance::reservation_is_atomic_and_refunds_only_its_original_window(
                &state,
                now(),
                |time| clock.set(time),
            ),
        );
    }

    #[test]
    fn memory_hold_lifecycle() {
        block_on(conformance::hold_lifecycle(
            &MemoryState::new(TestClock::default()),
            now(),
        ));
    }

    #[test]
    fn memory_duplicate_keys_zero_caps_and_excess_refunds() {
        block_on(conformance::duplicate_keys_zero_caps_and_excess_refunds(
            &MemoryState::new(TestClock::default()),
        ));
    }

    #[test]
    fn private_hold_round_trips_through_json() {
        use knacksack_index::{
            Agent, ApprovalKind,
            powers::PowerTable,
            registry::{DependencyRecord, ExecutableRecord, Publisher},
        };

        let (mut verified, mut proof) = sample_publish();
        verified.hold = true;
        verified.workflow_to_pin = Some("team/repo/.github/workflows/publish.yml".into());
        verified.record.agents.push(Agent::Claude);
        verified.record.dependencies.push(DependencyRecord {
            name: "another".into(),
            req: "^1".parse().unwrap(),
            source: "git+https://example.org/team/another".parse().unwrap(),
        });
        let declared = PowerTable {
            env: vec!["EXAMPLE".into()],
            ..PowerTable::default()
        };
        verified.record.executables.push(ExecutableRecord {
            kind: ApprovalKind::Mcp,
            id: "example".into(),
            digest: verified.record.checksum.clone(),
            powers: declared.digest(),
            declared,
        });
        proof.method = Publisher::Oidc;
        proof.jti = Some("test-claim".into());
        proof.expires_at = Some(now());
        let hold = Hold {
            id: "held".into(),
            release_at: now().checked_add_seconds(30).unwrap(),
            verified,
            proof,
        };
        let decoded: Hold = serde_json::from_slice(&serde_json::to_vec(&hold).unwrap()).unwrap();
        assert_eq!(decoded, hold);
    }
}
