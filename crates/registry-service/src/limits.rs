use crate::{
    config::ServiceConfig,
    index::unavailable,
    state::State,
    traits::{ServiceError, Status},
};
use knacksack_index::registry::Timestamp;

const DAY: u64 = 86_400;
const GLOBAL: &str = "publish:global";

pub fn check_kill_switch(cfg: &ServiceConfig) -> Result<(), ServiceError> {
    if cfg.kill_switch {
        return Err(unavailable(
            "publish_disabled",
            "registry publishing is paused",
        ));
    }
    Ok(())
}

pub async fn check_publish_limits(
    cfg: &ServiceConfig,
    state: &impl State,
    owner: &str,
    established: bool,
) -> Result<(), ServiceError> {
    check_kill_switch(cfg)?;
    if state.counter(GLOBAL, DAY).await >= cfg.global_daily_publishes {
        return Err(global_limit());
    }
    if state.counter(&owner_counter(owner), DAY).await >= owner_cap(cfg, established) {
        return Err(owner_limit());
    }
    Ok(())
}

/// Reserve quota only after authenticating the owner. The service serializes reservations.
pub async fn reserve_publish(
    cfg: &ServiceConfig,
    state: &impl State,
    owner: &str,
    established: bool,
) -> Result<Timestamp, ServiceError> {
    check_kill_switch(cfg)?;
    state
        .reserve_counters(
            &[
                (GLOBAL, cfg.global_daily_publishes),
                (&owner_counter(owner), owner_cap(cfg, established)),
            ],
            DAY,
        )
        .await
        .map_err(|index| {
            if index == 0 {
                global_limit()
            } else {
                owner_limit()
            }
        })
}

pub async fn refund_publish(state: &impl State, owner: &str, reserved_at: Timestamp) {
    state
        .refund_counters(&[GLOBAL, &owner_counter(owner)], DAY, reserved_at)
        .await;
}

pub async fn check_owner_actions(
    cfg: &ServiceConfig,
    state: &impl State,
    owner: &str,
) -> Result<(), ServiceError> {
    check_kill_switch(cfg)?;
    if state.counter(&action_counter(owner), DAY).await >= cfg.owner_actions_per_day {
        return Err(owner_action_limit());
    }
    Ok(())
}

pub async fn reserve_owner_action(
    cfg: &ServiceConfig,
    state: &impl State,
    owner: &str,
) -> Result<Timestamp, ServiceError> {
    state
        .reserve_counters(&[(&action_counter(owner), cfg.owner_actions_per_day)], DAY)
        .await
        .map_err(|_| owner_action_limit())
}

pub async fn refund_owner_action(state: &impl State, owner: &str, reserved_at: Timestamp) {
    state
        .refund_counters(&[&action_counter(owner)], DAY, reserved_at)
        .await;
}

fn action_counter(owner: &str) -> String {
    format!("action:owner:{owner}")
}

fn owner_action_limit() -> ServiceError {
    ServiceError::new(
        "owner_action_limit",
        Status::RateLimited,
        "daily owner yank and unyank limit reached",
    )
}

fn owner_counter(owner: &str) -> String {
    format!("publish:owner:{owner}")
}

fn owner_cap(cfg: &ServiceConfig, established: bool) -> u64 {
    if established {
        cfg.publishes_per_owner_per_day
    } else {
        cfg.publishes_per_new_owner_per_day
    }
}

fn global_limit() -> ServiceError {
    ServiceError::new(
        "global_publish_limit",
        Status::RateLimited,
        "daily registry publish limit reached",
    )
}

fn owner_limit() -> ServiceError {
    ServiceError::new(
        "owner_publish_limit",
        Status::RateLimited,
        "daily GitHub owner publish limit reached",
    )
}
