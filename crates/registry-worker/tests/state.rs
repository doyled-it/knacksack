use std::cell::Cell;

use knacksack_index::registry::Timestamp;
use registry_service::{
    auth::Proof,
    state::{Hold, HoldPresence, State},
    traits::Clock,
    verify::Verified,
};
use registry_worker::state::DoState;

mod support;
use support::run;

#[path = "support/kv.rs"]
mod kv;
use kv::MemoryKv;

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
        assert_eq!(backend.records.borrow().len(), 4);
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
        assert_eq!(backend.batches.get(), 0);
        assert!(backend.records.borrow().is_empty());
        state
            .reserve_counters(&[("owner", 1), ("global", 1)], 10)
            .await
            .unwrap();
        assert_eq!(backend.batches.get(), 1);
        assert_eq!(backend.records.borrow().len(), 2);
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
            serde_json::from_str::<serde_json::Value>(&backend.records.borrow()["hold/valid"])
                .unwrap()["v"],
            1
        );
        backend.records.borrow_mut().extend([
            ("hold/broken".into(), "not JSON".into()),
            ("hold/future".into(), unknown.clone()),
            ("ctr/1/broken".into(), "not JSON".into()),
        ]);
        assert_eq!(
            state.list_due(now()).await.as_slice(),
            std::slice::from_ref(&valid)
        );
        assert_eq!(state.has_hold_for_owner("team").await, HoldPresence::Yes);
        assert_eq!(state.remove_hold("valid").await, Some(valid.clone()));
        assert_eq!(state.remove_hold("broken").await, None);
        assert_eq!(state.discard_hold("future", "rejected").await, None);
        conformance::assert_hold_presence(&state, "team", HoldPresence::Unknown).await;
        conformance::assert_hold_presence(&state, "other", HoldPresence::Unknown).await;
        assert!(state.list_due(now()).await.is_empty());
        assert_eq!(state.reserve_counters(&[("broken", 3)], 1).await, Err(0));
        state.clear_hold_workflow_if_idle(key).await;
        assert!(state.pinned_workflow(key).await.is_some());
        state
            .sweep_expired(now().checked_add_seconds(31 * 86400).unwrap())
            .await;
        assert!(state.pinned_workflow(key).await.is_some());
        assert_eq!(state.corrupt_records().await, Ok(3));
        assert_eq!(backend.records.borrow()["hold/broken"], "not JSON");
        assert_eq!(backend.records.borrow()["hold/future"], unknown);
        assert_eq!(backend.records.borrow()["ctr/1/broken"], "not JSON");
    });
}

#[test]
fn unavailable_hold_list_is_unknown_and_protects_provisional_pins() {
    run(async {
        let backend = MemoryKv::default();
        let clock = TestClock(Cell::new(now()));
        let state = DoState::new(&backend, &clock);
        let key = "team/demo".parse().unwrap();
        state.set_hold_workflow(&key, "workflow").await;
        backend.fail_hold_list.set(true);
        conformance::assert_hold_presence(&state, "team", HoldPresence::Unknown).await;
        assert!(state.list_due(now()).await.is_empty());
        state.clear_hold_workflow_if_idle(&key).await;
        state
            .sweep_expired(now().checked_add_seconds(8 * 86400).unwrap())
            .await;
        assert_eq!(
            state.pinned_workflow(&key).await.as_deref(),
            Some("workflow")
        );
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

#[test]
fn backup_contains_only_typed_pins_and_holds_without_replay_identifiers() {
    run(async {
        let backend = MemoryKv::default();
        let clock = TestClock(Cell::new(now()));
        let state = DoState::new(&backend, &clock);
        let mut hold = conformance::hold_at("backup", now());
        let pin_key = format!("pin/{}", hold.verified.key);
        hold.proof.jti = Some("private-replay-id".into());
        state
            .set_hold_workflow(&hold.verified.key, "workflow")
            .await;
        assert!(state.put_hold(hold).await);
        assert!(
            state
                .record_jti("private-token-id", now().checked_add_seconds(300).unwrap())
                .await
        );
        assert!(
            state
                .record_nonce("private-nonce", now().checked_add_seconds(60).unwrap())
                .await
        );
        state.incr("private-counter", 60).await;

        let backup = state.export_backup().await.unwrap();
        let text = String::from_utf8(backup.bytes).unwrap();
        for omitted in [
            "private-replay-id",
            "private-token-id",
            "private-nonce",
            "private-counter",
        ] {
            assert!(!text.contains(omitted));
        }
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(json.as_object().unwrap().len(), 5);
        assert_eq!(json["skipped_pins"], 0);
        assert_eq!(json["skipped_holds"], 0);
        assert_eq!(json["v"], 1);
        assert_eq!(json["pins"].as_object().unwrap().len(), 1);
        assert_eq!(json["holds"]["backup"]["id"], "backup");
        assert_eq!(
            json["holds"]["backup"]["proof"]["jti"],
            serde_json::Value::Null
        );
        backend
            .records
            .borrow_mut()
            .insert("hold/bad".into(), "unreadable".into());
        let backup = state.export_backup().await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&backup.bytes).unwrap();
        assert_eq!(json["skipped_pins"], 0);
        assert_eq!(json["skipped_holds"], 1);
        assert_eq!(json["holds"]["backup"]["id"], "backup");
        assert!(json["holds"].get("bad").is_none());
        assert_eq!(state.corrupt_records().await, Ok(1));
        assert_eq!(
            backend.records.borrow_mut().remove("hold/bad").as_deref(),
            Some("unreadable")
        );

        let mut pin: serde_json::Value =
            serde_json::from_str(&backend.records.borrow()[&pin_key]).unwrap();
        pin["v"] = serde_json::json!(2);
        let unknown = pin.to_string();
        backend
            .records
            .borrow_mut()
            .insert(pin_key.clone(), unknown.clone());
        let backup = state.export_backup().await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&backup.bytes).unwrap();
        assert_eq!(json["skipped_pins"], 1);
        assert_eq!(json["skipped_holds"], 0);
        assert_eq!(json["holds"]["backup"]["id"], "backup");
        assert!(json["pins"].as_object().unwrap().is_empty());
        assert_eq!(state.corrupt_records().await, Ok(1));
        assert_eq!(backend.records.borrow()[&pin_key], unknown);
    });
}
