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
fn kill_switch_treats_invalid_values_as_enabled_and_accepts_explicit_off() {
    for value in ["1", "TRUE", "true", "oN", "on"] {
        assert!(
            load(BASE, Some("kill_switch=false"), Some(value))
                .unwrap()
                .kill_switch
        );
    }
    for value in ["0", "FALSE", "off"] {
        assert!(
            !load(BASE, Some("kill_switch=true"), Some(value))
                .unwrap()
                .kill_switch
        );
    }
    for value in ["yes", " true ", " "] {
        assert!(load(BASE, None, Some(value)).unwrap().kill_switch);
        let loaded = registry_worker::config::load_hosted("production", "", Some(value)).unwrap();
        assert!(loaded.invalid_kill_switch);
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

#[test]
fn production_refuses_weaker_overlay_limits_than_staging() {
    use registry_worker::config::load_hosted;
    for overlay in [
        "hold_hours=23",
        "hold_max_age_days=6",
        "max_package_file_bytes=1048577",
        "token_max_age_secs=601",
        "clock_skew_secs=61",
        "allowed_lookalikes=['example/demo']",
        "min_account_age_days=13",
        "meta_ttl_hours=49",
        "publishes_per_owner_per_day=21",
        "publishes_per_new_owner_per_day=6",
        "owner_actions_per_day=51",
        "global_daily_publishes=501",
        "[limits]\nmax_tarball_bytes=8388609",
        "[limits]\nmax_inflated_bytes=25165825",
        "[limits]\nmax_entries=2001",
        "[limits]\nmax_name_bytes=256",
        "[limits]\nmax_depth=17",
    ] {
        assert_eq!(
            load_hosted("production", overlay, None).unwrap_err(),
            ConfigError::Overlay
        );
        let staging = format!(
            "deployment_id='staging'\noidc_audience='knacksack-registry-staging'\n{overlay}"
        );
        assert!(load_hosted("staging", &staging, None).is_ok(), "{overlay}");
    }
    assert!(
        load_hosted(
            "production",
            "hold_hours=25\n[limits]\nmax_entries=1999",
            None
        )
        .is_ok()
    );
}

#[test]
fn hosted_config_binds_the_deployment_and_separates_staging_audience() {
    use registry_worker::config::load_hosted;
    for (env, overlay) in [
        ("production", "deployment_id='staging'"),
        (
            "staging",
            "deployment_id='production'\noidc_audience='knacksack-registry-staging'",
        ),
        ("staging", "deployment_id='staging'"),
        ("production", "oidc_audience=' '"),
        ("production", "oidc_audience='knacksack-registry-staging'"),
    ] {
        assert_eq!(
            load_hosted(env, overlay, None).unwrap_err(),
            ConfigError::Overlay
        );
    }
    assert!(
        load_hosted(
            "staging",
            "deployment_id='staging'\noidc_audience='knacksack-registry-staging'",
            None
        )
        .is_ok()
    );
}
