use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
};

use knacksack_index::registry::Timestamp;
use registry_service::{
    state::{Hold, State},
    traits::Clock,
};
use registry_worker::state::{DoState, KvBackend};

mod support;
use support::run;

#[derive(Default)]
struct MemoryKv(RefCell<BTreeMap<String, String>>);

impl KvBackend for &MemoryKv {
    async fn get(&self, key: &str) -> Option<String> {
        self.0.borrow().get(key).cloned()
    }

    async fn put(&self, key: &str, value: String) {
        self.0.borrow_mut().insert(key.into(), value);
    }

    async fn put_many(&self, values: BTreeMap<String, String>) {
        self.0.borrow_mut().extend(values);
    }

    async fn delete(&self, key: &str) {
        self.0.borrow_mut().remove(key);
    }

    async fn list(&self, prefix: &str) -> BTreeMap<String, String> {
        self.0
            .borrow()
            .iter()
            .filter(|(key, _)| key.starts_with(prefix))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect()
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

fn hold(id: &str, delay: u64) -> Hold {
    serde_json::from_value(serde_json::json!({
        "id": id,
        "release_at": now().checked_add_seconds(delay).unwrap().to_string(),
        "verified": {
            "key": {"owner": "team", "name": "demo"},
            "record": {
                "version": "1.0.0",
                "source": "git+https://example.org/team/repo",
                "commit": "a".repeat(40),
                "tag": "v1.0.0",
                "checksum": format!("sha256:{}", "a".repeat(64)),
                "dependencies": [],
                "executables": [],
                "agents": ["claude"],
                "checks": {"manifest_valid": true, "flagged": []},
                "publisher": "oidc",
                "published_at": now().to_string()
            },
            "hold": true,
            "flags": []
        },
        "proof": {
            "owner": "team", "owner_id": 11, "repo_id": 22,
            "repo": "team/repo", "method": "oidc",
            "workflow_ref": "team/repo/.github/workflows/main.yml"
        }
    }))
    .unwrap()
}

#[test]
fn holds_and_provisional_pins_survive_restarts_and_keep_due_order() {
    run(async {
        let backend = MemoryKv::default();
        let clock = TestClock(Cell::new(now()));
        let state = DoState::new(&backend, &clock);
        let first = hold("first", 0);
        let second = hold("second", 0);
        let future = hold("later", 5);
        let key = &first.verified.key;
        let workflow = "team/repo/.github/workflows/main.yml";

        state.set_hold_workflow(key, workflow).await;
        state.set_hold_workflow(key, "replacement").await;
        for sample in [&second, &future, &first] {
            assert!(state.put_hold(sample.clone()).await);
        }
        assert!(!state.put_hold(hold("first", 9)).await);

        let resumed = DoState::new(&backend, &clock);
        assert!(resumed.has_hold_for_owner("team").await);
        assert_eq!(
            resumed.list_due(now()).await,
            [first.clone(), second.clone()]
        );
        resumed.clear_hold_workflow_if_idle(key).await;
        assert_eq!(
            resumed.pinned_workflow(key).await.as_deref(),
            Some(workflow)
        );
        assert_eq!(
            resumed.discard_hold("first", "rejected").await,
            Some(first.clone())
        );
        assert_eq!(resumed.discard_hold("first", "missing").await, None);
        assert_eq!(
            resumed.hold_failure("first").await.as_deref(),
            Some("rejected")
        );
        assert!(resumed.put_hold(first.clone()).await);
        assert_eq!(resumed.hold_failure("first").await, None);
        assert_eq!(resumed.remove_hold("first").await, Some(first.clone()));
        assert_eq!(resumed.remove_hold("second").await, Some(second));
        assert_eq!(resumed.remove_hold("later").await, Some(future));
        assert!(!resumed.has_hold_for_owner("team").await);
        resumed.clear_hold_workflow_if_idle(key).await;
        assert_eq!(resumed.pinned_workflow(key).await, None);
        resumed.set_pinned_workflow(key, Some(workflow)).await;
        resumed.clear_hold_workflow_if_idle(key).await;
        assert_eq!(
            resumed.pinned_workflow(key).await.as_deref(),
            Some(workflow)
        );
        resumed.set_pinned_workflow(key, None).await;
        assert_eq!(resumed.pinned_workflow(key).await, None);
    });
}
