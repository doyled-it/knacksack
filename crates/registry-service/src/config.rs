use std::collections::BTreeMap;

use serde::Deserialize;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct ServiceConfig {
    pub oidc_audience: String,
    pub hold_hours: u64,
    pub hold_max_age_days: u64,
    pub min_account_age_days: u64,
    pub limits: TarballLimits,
    pub publishes_per_owner_per_day: u64,
    pub publishes_per_new_owner_per_day: u64,
    pub owner_actions_per_day: u64,
    pub global_daily_publishes: u64,
    pub kill_switch: bool,
    pub reserved_names: Vec<String>,
    pub protected_names: Vec<String>,
    pub allowed_lookalikes: Vec<String>,
    pub token_max_age_secs: u64,
    pub clock_skew_secs: u64,
    pub meta_ttl_hours: u64,
    pub operator_keys: BTreeMap<String, String>,
    pub transfer_threshold: usize,
    pub max_package_file_bytes: usize,
    pub deployment_id: String,
    pub root_keys: BTreeMap<String, String>,
}

impl ServiceConfig {
    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }

    /// Merge configuration tables before applying the normal service schema.
    pub fn parse_overlay(base: &str, overlay: &str) -> Result<Self, toml::de::Error> {
        fn merge(base: &mut toml::Table, overlay: toml::Table) {
            for (key, value) in overlay {
                match (base.get_mut(&key), value) {
                    (Some(toml::Value::Table(base)), toml::Value::Table(new)) => merge(base, new),
                    (_, value) => {
                        base.insert(key, value);
                    }
                }
            }
        }

        let mut base = toml::from_str(base)?;
        merge(&mut base, toml::from_str(overlay)?);
        toml::Value::Table(base).try_into()
    }
}

impl Default for ServiceConfig {
    fn default() -> Self {
        Self {
            oidc_audience: "knacksack-registry".into(),
            hold_hours: 24,
            hold_max_age_days: 7,
            min_account_age_days: 14,
            limits: TarballLimits::default(),
            publishes_per_owner_per_day: 20,
            publishes_per_new_owner_per_day: 5,
            owner_actions_per_day: 50,
            global_daily_publishes: 500,
            kill_switch: false,
            reserved_names: Vec::new(),
            protected_names: Vec::new(),
            allowed_lookalikes: Vec::new(),
            token_max_age_secs: 600,
            clock_skew_secs: 60,
            meta_ttl_hours: 48,
            operator_keys: BTreeMap::new(),
            transfer_threshold: 2,
            max_package_file_bytes: 1024 * 1024,
            deployment_id: "production".into(),
            root_keys: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct TarballLimits {
    pub max_tarball_bytes: usize,
    pub max_inflated_bytes: u64,
    pub max_entries: usize,
    pub max_name_bytes: usize,
    pub max_depth: usize,
}

impl Default for TarballLimits {
    fn default() -> Self {
        Self {
            max_tarball_bytes: 20 * 1024 * 1024,
            max_inflated_bytes: 50 * 1024 * 1024,
            max_entries: 5000,
            max_name_bytes: 255,
            max_depth: 16,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_config_uses_defaults() {
        let cfg = ServiceConfig::parse("").unwrap();
        assert_eq!(cfg, ServiceConfig::default());
        assert!(!cfg.oidc_audience.is_empty());
        assert_eq!(cfg.hold_hours, 24);
        assert_eq!(cfg.min_account_age_days, 14);
        assert_eq!(cfg.publishes_per_owner_per_day, 20);
        assert_eq!(cfg.publishes_per_new_owner_per_day, 5);
        assert_eq!(cfg.global_daily_publishes, 500);
        assert!(!cfg.kill_switch);
        assert_eq!(cfg.token_max_age_secs, 600);
        assert_eq!(cfg.clock_skew_secs, 60);
        assert_eq!(cfg.meta_ttl_hours, 48);
        assert_eq!(
            cfg.limits,
            TarballLimits {
                max_tarball_bytes: 20 * 1024 * 1024,
                max_inflated_bytes: 50 * 1024 * 1024,
                max_entries: 5000,
                max_name_bytes: 255,
                max_depth: 16,
            }
        );
    }

    #[test]
    fn partial_limits_and_operator_policy_load_from_toml() {
        let cfg = ServiceConfig::parse(
            r#"oidc_audience = "custom"
kill_switch = true
reserved_names = ["downloads"]
protected_names = ["trusted/tool"]
allowed_lookalikes = ["trusted/tools"]
[limits]
max_entries = 10
"#,
        )
        .unwrap();
        assert_eq!(cfg.oidc_audience, "custom");
        assert!(cfg.kill_switch);
        assert_eq!(cfg.reserved_names, ["downloads"]);
        assert_eq!(cfg.protected_names, ["trusted/tool"]);
        assert_eq!(cfg.allowed_lookalikes, ["trusted/tools"]);
        assert_eq!(cfg.limits.max_entries, 10);
        assert_eq!(cfg.limits.max_depth, TarballLimits::default().max_depth);
        assert!(ServiceConfig::parse("kill_swtich = true").is_err());
    }
}
