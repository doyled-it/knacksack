use crate::{
    config::ServiceConfig,
    index::unavailable,
    state::State,
    traits::{ServiceError, Status},
};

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
) -> Result<(), ServiceError> {
    check_publish_limits(cfg, state, owner, established).await?;
    if state.incr(&owner_counter(owner), DAY).await > owner_cap(cfg, established) {
        return Err(owner_limit());
    }
    if state.incr(GLOBAL, DAY).await > cfg.global_daily_publishes {
        return Err(global_limit());
    }
    Ok(())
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
