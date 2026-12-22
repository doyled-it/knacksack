use knacksack_index::registry::Timestamp;

use super::State;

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
