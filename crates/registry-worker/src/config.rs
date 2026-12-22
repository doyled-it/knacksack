use registry_service::config::ServiceConfig;

pub const BASE: &str = include_str!("../config/base.toml");

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConfigError {
    Base,
    Overlay,
    KillSwitch,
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
    if let Some(value) = kill_switch_var.filter(|value| !value.is_empty()) {
        if ["1", "true", "on"]
            .iter()
            .any(|on| value.eq_ignore_ascii_case(on))
        {
            config.kill_switch = true;
        } else {
            return Err(ConfigError::KillSwitch);
        }
    }
    config.transfer_threshold = config.transfer_threshold.max(2);
    Ok(config)
}
