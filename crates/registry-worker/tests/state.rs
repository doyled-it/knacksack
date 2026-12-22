use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
};

use knacksack_index::registry::Timestamp;
use registry_service::{
    auth::Proof,
    state::{Hold, State},
    traits::Clock,
    verify::Verified,
};
use registry_worker::state::{DoState, KvBackend, KvError};

mod support;
use support::run;

#[derive(Default)]
struct MemoryKv(RefCell<BTreeMap<String, String>>, Cell<usize>);

impl KvBackend for &MemoryKv {
    async fn get(&self, key: &str) -> Result<Option<String>, KvError> {
        Ok(self.0.borrow().get(key).cloned())
    }

    async fn put(&self, key: &str, value: String) -> Result<(), KvError> {
        self.0.borrow_mut().insert(key.into(), value);
        Ok(())
    }

    async fn put_many(&self, values: BTreeMap<String, String>) -> Result<(), KvError> {
        self.1.set(self.1.get() + 1);
        self.0.borrow_mut().extend(values);
        Ok(())
    }

    async fn delete(&self, key: &str) -> Result<(), KvError> {
        self.0.borrow_mut().remove(key);
        Ok(())
    }

    async fn list(&self, prefix: &str) -> Result<BTreeMap<String, String>, KvError> {
        Ok(self
            .0
            .borrow()
            .iter()
            .filter(|(key, _)| key.starts_with(prefix))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect())
    }
}

struct TestClock(Cell<Timestamp>);

impl Clock for &TestClock {
    fn now(&self) -> Timestamp {
        self.0.get()
    }
}

fn now() -> Timestamp {
    Timestamp::from_unix_seconds(1_700_000_000).unwrap()
}

#[test]
fn replays_and_counters_expire() {
    let backend = MemoryKv::default();
    let clock = TestClock(Cell::new(now()));
    let state = DoState::new(&backend, &clock);
    run(conformance::replays_and_counters_expire(
        &state,
        now(),
        |time| clock.0.set(time),
    ));
}

#[test]
fn reservation_is_atomic_and_refunds_only_its_original_window() {
    let backend = MemoryKv::default();
    let clock = TestClock(Cell::new(now()));
    let state = DoState::new(&backend, &clock);
    run(
        conformance::reservation_is_atomic_and_refunds_only_its_original_window(
            &state,
            now(),
            |time| clock.0.set(time),
        ),
    );
}

#[test]
fn sweeping_removes_only_expired_entries_and_new_instances_see_the_rest() {
    run(async {
        let backend = MemoryKv::default();
        let clock = TestClock(Cell::new(now()));
        let state = DoState::new(&backend, &clock);
        let expired = now().checked_add_seconds(1).unwrap();
        let live = now().checked_add_seconds(10).unwrap();
        state.record_jti("expired", expired).await;
        state.record_nonce("expired", expired).await;
        state.record_jti("live", live).await;
        state.record_nonce("live", live).await;
        state.incr("count", 1).await;
        state.incr("count", 10).await;
        let key = "team/demo".parse().unwrap();
        state
            .set_pinned_workflow(&key, Some("team/repo/.github/workflows/main.yml"))
            .await;
        clock.0.set(expired);
        state.sweep_expired(expired).await;
        let resumed = DoState::new(&backend, &clock);
        assert_eq!(backend.0.borrow().len(), 4);
        assert!(!resumed.record_jti("live", live).await);
        assert!(resumed.nonce_seen("live").await);
        assert!(!resumed.nonce_seen("expired").await);
        assert_eq!(resumed.counter("count", 10).await, 1);
        assert_eq!(resumed.counter("count", 1).await, 0);
        assert_eq!(
            resumed.pinned_workflow(&key).await.as_deref(),
            Some("team/repo/.github/workflows/main.yml")
        );
    });
}

#[path = "../../registry-service/src/state/conformance.rs"]
mod conformance;

#[test]
fn durable_hold_lifecycle() {
    let backend = MemoryKv::default();
    let clock = TestClock(Cell::new(now()));
    run(conformance::hold_lifecycle(
        &DoState::new(&backend, &clock),
        now(),
    ));
}

#[test]
fn durable_duplicate_keys_zero_caps_and_excess_refunds() {
    let backend = MemoryKv::default();
    let clock = TestClock(Cell::new(now()));
    run(conformance::duplicate_keys_zero_caps_and_excess_refunds(
        &DoState::new(&backend, &clock),
    ));
}

#[test]
fn reservation_commits_one_backend_batch() {
    run(async {
        let backend = MemoryKv::default();
        let clock = TestClock(Cell::new(now()));
        let state = DoState::new(&backend, &clock);
        assert_eq!(
            state
                .reserve_counters(&[("owner", 1), ("global", 0)], 10)
                .await,
            Err(1)
        );
        assert_eq!(backend.1.get(), 0);
        assert!(backend.0.borrow().is_empty());
        state
            .reserve_counters(&[("owner", 1), ("global", 1)], 10)
            .await
            .unwrap();
        assert_eq!(backend.1.get(), 1);
        assert_eq!(backend.0.borrow().len(), 2);
    });
}

#[test]
fn malformed_and_unknown_version_records_remain_in_storage_and_fail_closed() {
    run(async {
        let backend = MemoryKv::default();
        let clock = TestClock(Cell::new(now()));
        let state = DoState::new(&backend, &clock);
        let valid = conformance::hold_at("valid", now());
        let key = &valid.verified.key;
        state
            .set_hold_workflow(key, "team/repo/.github/workflows/main.yml")
            .await;
        assert!(state.put_hold(valid.clone()).await);
        let unknown = serde_json::json!({"v": 2, "data": valid}).to_string();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&backend.0.borrow()["hold/valid"]).unwrap()["v"],
            1
        );
        backend.0.borrow_mut().extend([
            ("hold/broken".into(), "not JSON".into()),
            ("hold/future".into(), unknown.clone()),
            ("ctr/1/broken".into(), "not JSON".into()),
        ]);
        assert_eq!(
            state.list_due(now()).await.as_slice(),
            std::slice::from_ref(&valid)
        );
        assert_eq!(state.remove_hold("valid").await, Some(valid.clone()));
        assert_eq!(state.remove_hold("broken").await, None);
        assert_eq!(state.discard_hold("future", "rejected").await, None);
        assert!(state.has_hold_for_owner("team").await);
        assert!(state.has_hold_for_owner("other").await);
        assert_eq!(state.reserve_counters(&[("broken", 3)], 1).await, Err(0));
        state.clear_hold_workflow_if_idle(key).await;
        assert!(state.pinned_workflow(key).await.is_some());
        state
            .sweep_expired(now().checked_add_seconds(31 * 86400).unwrap())
            .await;
        assert!(state.pinned_workflow(key).await.is_some());
        assert_eq!(state.corrupt_records().await, Ok(3));
        assert_eq!(backend.0.borrow()["hold/broken"], "not JSON");
        assert_eq!(backend.0.borrow()["hold/future"], unknown);
        assert_eq!(backend.0.borrow()["ctr/1/broken"], "not JSON");
    });
}

#[test]
fn sweep_retires_old_hold_failures_and_only_idle_provisional_pins() {
    run(async {
        let backend = MemoryKv::default();
        let clock = TestClock(Cell::new(now()));
        let state = DoState::new(&backend, &clock);
        let failed = conformance::hold_at("failed", now());
        let active = conformance::hold_at("active", now());
        let idle = "team/idle".parse().unwrap();
        let permanent = "team/permanent".parse().unwrap();
        state.set_hold_workflow(&idle, "idle-path").await;
        state
            .set_hold_workflow(&active.verified.key, "active-path")
            .await;
        state
            .set_pinned_workflow(&permanent, Some("permanent-path"))
            .await;
        state.put_hold(failed.clone()).await;
        state.discard_hold("failed", "reason").await.unwrap();
        state.put_hold(active.clone()).await;

        state
            .sweep_expired_with_hold_max_age(now().checked_add_seconds(6).unwrap(), 7)
            .await;
        assert!(state.pinned_workflow(&idle).await.is_some());
        state
            .sweep_expired_with_hold_max_age(now().checked_add_seconds(8).unwrap(), 7)
            .await;
        assert!(state.pinned_workflow(&idle).await.is_none());
        assert!(state.pinned_workflow(&active.verified.key).await.is_some());
        assert!(state.pinned_workflow(&permanent).await.is_some());
        state
            .sweep_expired(now().checked_add_seconds(30 * 86400).unwrap())
            .await;
        assert_eq!(
            state.hold_failure("failed").await.as_deref(),
            Some("reason")
        );
        state
            .sweep_expired(now().checked_add_seconds(30 * 86400 + 1).unwrap())
            .await;
        assert_eq!(state.hold_failure("failed").await, None);
        assert_eq!(state.list_due(now()).await, [active]);
    });
}
