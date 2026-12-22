use registry_service::config::ServiceConfig;

pub const BASE: &str = include_str!("../config/base.toml");

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConfigError {
    Base,
    Overlay,
}

pub fn load(
    base_toml: &str,
    overlay_toml: Option<&str>,
    kill_switch_var: Option<&str>,
) -> Result<ServiceConfig, ConfigError> {
    let mut config = ServiceConfig::parse(base_toml).map_err(|_| ConfigError::Base)?;
    if let Some(overlay) = overlay_toml {
        config =
            ServiceConfig::parse_overlay(base_toml, overlay).map_err(|_| ConfigError::Overlay)?;
    }
    apply_kill_switch(&mut config, kill_switch_var);
    config.transfer_threshold = config.transfer_threshold.max(2);
    Ok(config)
}

#[derive(Debug)]
pub struct HostedConfig {
    pub service: ServiceConfig,
    pub invalid_kill_switch: bool,
}

pub fn load_hosted(
    environment: &str,
    overlay: &str,
    kill_switch: Option<&str>,
) -> Result<HostedConfig, ConfigError> {
    let mut service = load(BASE, Some(overlay), None)?;
    let base = ServiceConfig::parse(BASE).map_err(|_| ConfigError::Base)?;
    if service.deployment_id != environment
        || service.oidc_audience.trim().is_empty()
        || (environment == "staging"
            && service.oidc_audience == ServiceConfig::default().oidc_audience)
        || (environment == "production" && weakens(&service, &base))
    {
        return Err(ConfigError::Overlay);
    }
    let invalid_kill_switch = apply_kill_switch(&mut service, kill_switch);
    Ok(HostedConfig {
        service,
        invalid_kill_switch,
    })
}

fn apply_kill_switch(config: &mut ServiceConfig, value: Option<&str>) -> bool {
    let Some(value) = value.filter(|value| !value.is_empty()) else {
        return false;
    };
    let off = ["0", "false", "off"]
        .iter()
        .any(|off| value.eq_ignore_ascii_case(off));
    config.kill_switch = !off;
    !off && !["1", "true", "on"]
        .iter()
        .any(|on| value.eq_ignore_ascii_case(on))
}

fn weakens(config: &ServiceConfig, base: &ServiceConfig) -> bool {
    let limits = &config.limits;
    let ceiling = &base.limits;
    config.hold_hours < base.hold_hours
        || config.min_account_age_days < base.min_account_age_days
        || config.meta_ttl_hours > base.meta_ttl_hours
        || config.publishes_per_owner_per_day > base.publishes_per_owner_per_day
        || config.publishes_per_new_owner_per_day > base.publishes_per_new_owner_per_day
        || config.global_daily_publishes > base.global_daily_publishes
        || config.owner_actions_per_day > base.owner_actions_per_day
        || limits.max_tarball_bytes > ceiling.max_tarball_bytes
        || limits.max_inflated_bytes > ceiling.max_inflated_bytes
        || limits.max_entries > ceiling.max_entries
        || limits.max_name_bytes > ceiling.max_name_bytes
        || limits.max_depth > ceiling.max_depth
}
