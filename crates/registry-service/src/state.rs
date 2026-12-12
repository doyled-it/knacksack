use std::{collections::BTreeMap, sync::Mutex};

use knacksack_index::registry::{PackageKey, Timestamp};

use crate::{auth::Proof, traits::Clock, verify::Verified};

#[derive(Clone, Debug)]
pub struct Hold {
    pub id: String,
    pub release_at: Timestamp,
    pub verified: Verified,
    pub proof: Proof,
}

/// Private service data. The HTTP service only exposes individual hold receipts.
#[allow(async_fn_in_trait)]
pub trait State {
    async fn pinned_workflow(&self, key: &PackageKey) -> Option<String>;
    async fn set_pinned_workflow(&self, key: &PackageKey, workflow: Option<&str>);
    async fn record_jti(&self, jti: &str, expires_at: Timestamp) -> bool;
    async fn put_hold(&self, hold: Hold) -> bool;
    async fn list_due(&self, now: Timestamp) -> Vec<Hold>;
    async fn remove_hold(&self, id: &str) -> bool;
    async fn counter(&self, key: &str, window_secs: u64) -> u64;
    async fn incr(&self, key: &str, window_secs: u64) -> u64;
    async fn record_nonce(&self, nonce: &str, expires_at: Timestamp) -> bool;
}

pub struct MemoryState<C> {
    clock: C,
    inner: Mutex<Data>,
}

#[derive(Default)]
struct Data {
    pinned: BTreeMap<PackageKey, String>,
    jtis: BTreeMap<String, Timestamp>,
    nonces: BTreeMap<String, Timestamp>,
    holds: BTreeMap<String, Hold>,
    counters: BTreeMap<(String, u64), Counter>,
}

struct Counter {
    start: i64,
    count: u64,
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
            .cloned()
    }

    async fn set_pinned_workflow(&self, key: &PackageKey, workflow: Option<&str>) {
        let mut inner = self.inner.lock().expect("memory state lock");
        if let Some(workflow) = workflow {
            inner.pinned.insert(key.clone(), workflow.into());
        } else {
            inner.pinned.remove(key);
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
        if let Entry::Vacant(entry) = inner.holds.entry(hold.id.clone()) {
            entry.insert(hold);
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

    async fn remove_hold(&self, id: &str) -> bool {
        self.inner
            .lock()
            .expect("memory state lock")
            .holds
            .remove(id)
            .is_some()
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
mod tests {
    use super::*;
    use crate::test_support::{TestClock, block_on, now};

    #[test]
    fn replays_and_counters_expire() {
        block_on(async {
            let clock = TestClock::default();
            let state = MemoryState::new(clock.clone());
            let expires_at = now().checked_add_seconds(1).unwrap();
            assert!(state.record_jti("first", expires_at).await);
            assert!(!state.record_jti("first", expires_at).await);
            assert!(state.record_nonce("first", expires_at).await);
            assert!(!state.record_nonce("first", expires_at).await);
            assert_eq!(state.incr("counter", 1).await, 1);
            assert_eq!(state.incr("counter", 1).await, 2);
            clock.set(expires_at);
            assert_eq!(state.incr("counter", 1).await, 1);
            let next = expires_at.checked_add_seconds(1).unwrap();
            assert!(state.record_jti("first", next).await);
            assert!(state.record_nonce("first", next).await);
        });
    }
}
