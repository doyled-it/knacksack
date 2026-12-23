use knacksack_index::registry::Timestamp;

use super::{HoldPresence, State};

pub async fn replays_and_counters_expire(
    state: &impl State,
    now: Timestamp,
    set_time: impl FnOnce(Timestamp),
) {
    let expires_at = now.checked_add_seconds(1).unwrap();
    assert!(state.record_jti("first", expires_at).await);
    assert!(!state.record_jti("first", expires_at).await);
    assert!(state.record_nonce("first", expires_at).await);
    assert!(!state.record_nonce("first", expires_at).await);
    assert_eq!(state.incr("counter", 1).await, 1);
    assert_eq!(state.incr("counter", 1).await, 2);
    set_time(expires_at);
    assert!(!state.nonce_seen("first").await);
    assert_eq!(state.incr("counter", 1).await, 1);
    let next = expires_at.checked_add_seconds(1).unwrap();
    assert!(state.record_jti("first", next).await);
    assert!(state.record_nonce("first", next).await);
}

pub async fn reservation_is_atomic_and_refunds_only_its_original_window(
    state: &impl State,
    now: Timestamp,
    set_time: impl FnOnce(Timestamp),
) {
    let reserved = state
        .reserve_counters(&[("global", 1), ("owner", 1)], 10)
        .await
        .unwrap();
    assert_eq!(
        state
            .reserve_counters(&[("other", 1), ("global", 1)], 10)
            .await,
        Err(1)
    );
    assert_eq!(state.counter("other", 10).await, 0);
    set_time(now.checked_add_seconds(10).unwrap());
    state
        .reserve_counters(&[("global", 1), ("owner", 1)], 10)
        .await
        .unwrap();
    state
        .refund_counters(&["global", "owner"], 10, reserved)
        .await;
    assert_eq!(state.counter("global", 10).await, 1);
    assert_eq!(state.counter("owner", 10).await, 1);
}
pub fn hold_at(id: &str, release_at: Timestamp) -> super::Hold {
    use super::{Proof, Verified};
    use knacksack_index::{
        Agent, ApprovalKind,
        powers::PowerTable,
        registry::{ExecutableRecord, PublishChecks, PublishRecord, Publisher},
    };

    let digest = format!("sha256:{}", "a".repeat(64));
    let declared = PowerTable {
        net: vec!["example.org".into()],
        ..PowerTable::default()
    };
    super::Hold {
        id: id.into(),
        release_at,
        verified: Verified {
            key: "team/demo".parse().unwrap(),
            record: PublishRecord {
                version: "1.0.0".parse().unwrap(),
                source: "git+https://example.org/team/repo".parse().unwrap(),
                commit: "a".repeat(40),
                tag: "v1.0.0".into(),
                checksum: digest.parse().unwrap(),
                dependencies: Vec::new(),
                executables: vec![ExecutableRecord {
                    kind: ApprovalKind::Mcp,
                    id: "demo".into(),
                    digest: digest.parse().unwrap(),
                    powers: declared.digest(),
                    declared,
                }],
                agents: vec![Agent::Claude],
                description: None,
                checks: PublishChecks {
                    manifest_valid: true,
                    flagged: Vec::new(),
                },
                publisher: Publisher::Oidc,
                published_at: release_at,
            },
            hold: true,
            flags: Vec::new(),
            workflow_to_pin: Some("team/repo/.github/workflows/main.yml".into()),
        },
        proof: Proof {
            owner: "team".into(),
            owner_id: 11,
            repo_id: 22,
            repo: "team/repo".into(),
            method: Publisher::Oidc,
            workflow_ref: Some("team/repo/.github/workflows/main.yml".into()),
            jti: Some("example-claim".into()),
            expires_at: Some(release_at),
            tag_ref: Some("refs/tags/v1.0.0".into()),
            sha: Some("a".repeat(40)),
        },
    }
}

pub async fn hold_lifecycle(state: &impl State, now: Timestamp) {
    let first = hold_at("first", now);
    let second = hold_at("second", now);
    let past = hold_at(
        "yesterday",
        Timestamp::from_unix_seconds(now.unix_seconds() - 1).unwrap(),
    );
    let future = hold_at("later", now.checked_add_seconds(5).unwrap());
    let key = &first.verified.key;
    let workflow = "team/repo/.github/workflows/main.yml";

    state.set_hold_workflow(key, workflow).await;
    state.set_hold_workflow(key, "replacement").await;
    for sample in [&second, &future, &first, &past] {
        assert!(state.put_hold(sample.clone()).await);
    }
    assert!(!state.put_hold(hold_at("first", future.release_at)).await);
    assert_hold_presence(state, "team", HoldPresence::Yes).await;
    assert_hold_presence(state, "other", HoldPresence::No).await;
    assert_eq!(
        state.list_due(now).await,
        [past.clone(), first.clone(), second.clone()]
    );
    state.clear_hold_workflow_if_idle(key).await;
    assert_eq!(state.pinned_workflow(key).await.as_deref(), Some(workflow));
    assert_eq!(
        state.discard_hold("first", "rejected").await,
        Some(first.clone())
    );
    assert_eq!(state.discard_hold("first", "missing").await, None);
    assert_eq!(
        state.hold_failure("first").await.as_deref(),
        Some("rejected")
    );
    assert!(state.put_hold(first.clone()).await);
    assert_eq!(state.hold_failure("first").await, None);
    assert_eq!(state.remove_hold("first").await, Some(first.clone()));
    assert_eq!(state.remove_hold("second").await, Some(second));
    assert_eq!(state.remove_hold("later").await, Some(future));
    assert_eq!(state.remove_hold("yesterday").await, Some(past));
    assert_hold_presence(state, "team", HoldPresence::No).await;
    state.clear_hold_workflow_if_idle(key).await;
    assert_eq!(state.pinned_workflow(key).await, None);
    state.set_pinned_workflow(key, Some(workflow)).await;
    state.clear_hold_workflow_if_idle(key).await;
    assert_eq!(state.pinned_workflow(key).await.as_deref(), Some(workflow));
    state.set_pinned_workflow(key, None).await;
    assert_eq!(state.pinned_workflow(key).await, None);
}

pub async fn assert_hold_presence(state: &impl State, owner: &str, expected: HoldPresence) {
    assert_eq!(state.has_hold_for_owner(owner).await, expected);
}

pub async fn duplicate_keys_zero_caps_and_excess_refunds(state: &impl State) {
    assert_eq!(
        state
            .reserve_counters(&[("owner", 1), ("blocked", 0)], 10)
            .await,
        Err(1)
    );
    assert_eq!(state.counter("owner", 10).await, 0);
    let reserved = state
        .reserve_counters(&[("owner", 1), ("owner", 1)], 10)
        .await
        .unwrap();
    assert_eq!(state.counter("owner", 10).await, 2);
    state
        .refund_counters(&["owner", "owner", "owner"], 10, reserved)
        .await;
    assert_eq!(state.counter("owner", 10).await, 0);
}
