use registry_worker::config::load_hosted;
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
    let mut audiences = Vec::new();
    let mut names = Vec::new();
    assert_eq!(expected_crons, ["0 4 * * *", "17 * * * *"]);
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
        assert_eq!(config["preview_urls"], false);
        assert_eq!(config["observability"]["enabled"], true);
        assert_eq!(config["observability"]["logs"]["invocation_logs"], false);
        assert_eq!(config["observability"]["head_sampling_rate"], 1);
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
        for key in [
            "ONLINE_KEY_SEED",
            "GITHUB_API_TOKEN",
            "OAUTH_CLIENT_SECRET",
            "KILL_SWITCH",
        ] {
            assert!(!vars.contains_key(key));
        }
        let overlay = vars["SERVICE_CONFIG_OVERLAY"].as_str().unwrap();
        names.push(vars.keys().cloned().collect::<Vec<_>>());
        audiences.push(
            load_hosted(env, overlay, None)
                .unwrap()
                .service
                .oidc_audience,
        );
    }
    assert_eq!(
        audiences,
        ["knacksack-registry-staging", "knacksack-registry"]
    );
    assert_eq!(names[0], names[1]);
}

fn overlay_secret_free(text: &str) -> bool {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use toml_edit::{Document, Item};

    let Ok(overlay) = Document::parse(text) else {
        return false;
    };
    let mut key_spans = Vec::new();
    for table in ["root_keys", "operator_keys"] {
        if let Some(entries) = overlay.get(table).and_then(Item::as_table_like) {
            for (_, item) in entries.iter() {
                if let Some(value) = item.as_value()
                    && let Some(encoded) = value.as_str()
                    && STANDARD.decode(encoded).is_ok_and(|key| key.len() == 32)
                    && let Some(span) = value.span()
                {
                    key_spans.push(span);
                }
            }
        }
    }
    // Mask only the parsed string values. Keep the original comments and every other byte.
    key_spans.sort_unstable_by_key(|span| span.start);
    let mut scanned = text.to_owned();
    for span in key_spans.into_iter().rev() {
        scanned.replace_range(span, " ");
    }
    secret_free(&Value::String(scanned))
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
            .split(|c: char| c.is_whitespace() || matches!(c, '\'' | '"' | ',' | '#'))
            .all(|part| !token_like(part) && !part.split('/').any(token_like)),
        Value::Object(fields) => fields.iter().all(|(key, value)| {
            if key == "SERVICE_CONFIG_OVERLAY" {
                value.as_str().is_some_and(overlay_secret_free)
            } else {
                secret_free(value)
            }
        }),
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

#[test]
fn filled_worker_overlays_accept_public_keys_but_still_detect_secrets() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use registry_worker::signer::SecretSigner;

    for (id, byte, audience) in [
        ("staging", 3, "knacksack-registry-staging"),
        ("production", 7, "knacksack-registry"),
    ] {
        let public_key = |value| {
            let signer =
                SecretSigner::from_base64("fixture", &STANDARD.encode([value; 32])).unwrap();
            STANDARD.encode(signer.public_key())
        };
        let root = public_key(byte);
        let operator = public_key(byte + 1);
        let overlay = format!(
            "deployment_id = '{id}'\noidc_audience = '{audience}'\ntransfer_threshold = 2\n[root_keys]\nroot = '{root}'\n[operator_keys]\noperator = '{operator}'\n"
        );
        let vars = serde_json::json!({"SERVICE_CONFIG_OVERLAY": &overlay});
        assert!(secret_free(&vars), "{id} public key overlay");
        let loaded = load_hosted(id, &overlay, None).unwrap();
        assert_eq!(loaded.service.root_keys["root"], root);
        assert_eq!(loaded.service.operator_keys["operator"], operator);

        let with_secret =
            format!("oidc_audience = '{root}'\n[operator_keys]\noperator = '{operator}'");
        assert!(!secret_free(
            &serde_json::json!({"SERVICE_CONFIG_OVERLAY": with_secret})
        ));
    }
}

#[test]
fn overlay_secret_scan_checks_comments_and_non_key_values() {
    let token = format!("ghp_{}", "x".repeat(36));
    for (context, overlay) in [
        ("comment", format!("#{token}\n")),
        ("root key", format!("[root_keys]\nroot = '{token}'\n")),
        (
            "inline comment in key table",
            format!(
                "[root_keys]\nroot = '{}' # {token}\n",
                base64::Engine::encode(&base64::engine::general_purpose::STANDARD, [7; 32])
            ),
        ),
        (
            "operator key",
            format!("[operator_keys]\noperator = '{token}'\n"),
        ),
    ] {
        assert!(
            !secret_free(&serde_json::json!({"SERVICE_CONFIG_OVERLAY": overlay})),
            "{context} concealed a token"
        );
    }
}
