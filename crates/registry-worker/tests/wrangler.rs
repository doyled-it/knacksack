use registry_worker::config::{BASE, load};
use serde_json::Value;

#[test]
fn wrangler_declares_the_same_bindings_and_cron_jobs_in_both_environments() {
    use registry_worker::router::CRONS;

    // JSONC in this file uses only standalone line comments.
    let text = include_str!("../wrangler.jsonc")
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    let config: Value = serde_json::from_str(&text).unwrap();
    assert!(secret_free(&config));
    assert_eq!(config["compatibility_date"], "2026-12-01");
    assert_eq!(
        config["main"],
        "../../docs/superpowers/registry-live/build/index.js"
    );
    assert_eq!(
        config["build"]["command"],
        "worker-build --release --no-opt --out-dir ../../docs/superpowers/registry-live/build -- --locked"
    );
    let expected_crons: Vec<_> = CRONS.into_iter().map(|(cron, _)| cron).collect();
    let mut deployments = Vec::new();
    assert!(config.get("routes").is_none());
    for (env, worker, bucket) in [
        (
            "staging",
            "knacksack-registry-staging",
            "knacksack-registry-staging",
        ),
        (
            "production",
            "knacksack-registry",
            "knacksack-registry-production",
        ),
    ] {
        let config = &config["env"][env];
        assert_eq!(config["name"], worker);
        assert!(config.get("routes").is_none());
        assert!(config.get("route").is_none());
        assert_eq!(config["workers_dev"], false);
        assert_eq!(config["observability"]["enabled"], false);
        assert_eq!(
            config["r2_buckets"],
            serde_json::json!([{"binding": "INDEX", "bucket_name": bucket}])
        );
        assert_eq!(
            config["durable_objects"]["bindings"],
            serde_json::json!([{"name": "WRITER", "class_name": "Writer"}])
        );
        assert_eq!(
            config["migrations"],
            serde_json::json!([{"tag": "v1", "new_sqlite_classes": ["Writer"]}])
        );
        assert_eq!(
            config["triggers"]["crons"],
            serde_json::json!(expected_crons)
        );
        let vars = config["vars"].as_object().unwrap();
        for key in ["ONLINE_KEY_SEED", "GITHUB_API_TOKEN", "OAUTH_CLIENT_SECRET"] {
            assert!(!vars.contains_key(key));
        }
        let overlay = vars["SERVICE_CONFIG_OVERLAY"].as_str().unwrap();
        assert_eq!(overlay, format!("deployment_id = '{env}'"));
        deployments.push(load(BASE, Some(overlay), None).unwrap().deployment_id);
    }
    assert_eq!(deployments, ["staging", "production"]);
}

fn secret_free(value: &Value) -> bool {
    fn token_like(value: &str) -> bool {
        let unpadded = value.trim_end_matches('=');
        unpadded.len() >= 32
            && value.len() - unpadded.len() <= 2
            && unpadded
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"+/_-".contains(&byte))
    }

    match value {
        Value::String(text) => text
            .split(|c: char| c.is_whitespace() || matches!(c, '\'' | '"' | ','))
            .all(|part| !token_like(part) && !part.split('/').any(token_like)),
        Value::Object(fields) => fields.values().all(secret_free),
        Value::Array(values) => values.iter().all(secret_free),
        _ => true,
    }
}

#[test]
fn config_secret_check_flags_token_shaped_values() {
    assert!(!secret_free(&serde_json::json!(
        "0123456789ABCDEF0123456789ABCDEF"
    )));
    assert!(!secret_free(
        &serde_json::json!({"name": "key = 'ABCdefghijkLMnopqrsTUVwx/yz_0123-456789='"})
    ));
    assert!(secret_free(&serde_json::json!(
        "../../docs/superpowers/registry-live/build/index.js"
    )));
}
