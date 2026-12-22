use registry_worker::config::{BASE, ConfigError, load};

#[test]
fn embedded_config_applies_hosted_limits_and_library_defaults() {
    let cfg = load(BASE, None, None).unwrap();
    assert_eq!(cfg.limits.max_tarball_bytes, 8 * 1024 * 1024);
    assert_eq!(cfg.limits.max_inflated_bytes, 24 * 1024 * 1024);
    assert_eq!(cfg.limits.max_entries, 2000);
    assert_eq!(cfg.hold_hours, 24);
    assert_eq!(cfg.min_account_age_days, 14);
    assert_eq!(cfg.publishes_per_owner_per_day, 20);
    assert_eq!(cfg.publishes_per_new_owner_per_day, 5);
    assert_eq!(cfg.global_daily_publishes, 500);
    assert_eq!(cfg.owner_actions_per_day, 50);
    assert_eq!(cfg.meta_ttl_hours, 48);
    assert_eq!(cfg.transfer_threshold, 2);
}

#[test]
fn overlay_merges_tables_and_rejects_unknown_or_invalid_fields() {
    let cfg = load(
        BASE,
        Some("deployment_id='staging'\ntransfer_threshold=1\n[limits]\nmax_entries=99"),
        None,
    )
    .unwrap();
    assert_eq!(cfg.deployment_id, "staging");
    assert_eq!(cfg.transfer_threshold, 2);
    assert_eq!(cfg.limits.max_entries, 99);
    assert_eq!(cfg.limits.max_tarball_bytes, 8 * 1024 * 1024);
    for overlay in [
        "not valid TOML",
        "unknown=true",
        "[limits]\nmissing=1",
        "hold_hours='1'",
    ] {
        assert_eq!(load(BASE, Some(overlay), None), Err(ConfigError::Overlay));
    }
    assert_eq!(load("invalid", None, None), Err(ConfigError::Base));
}

#[test]
fn kill_switch_only_accepts_explicit_enable_values() {
    for value in ["1", "TRUE", "true", "oN", "on"] {
        assert!(
            load(BASE, Some("kill_switch=false"), Some(value))
                .unwrap()
                .kill_switch
        );
    }
    for value in ["0", "false", "off", "yes", " true ", " "] {
        assert_eq!(load(BASE, None, Some(value)), Err(ConfigError::KillSwitch));
    }
    for value in [None, Some("")] {
        assert!(
            load(BASE, Some("kill_switch=true"), value)
                .unwrap()
                .kill_switch
        );
        assert!(!load(BASE, None, value).unwrap().kill_switch);
    }
}
