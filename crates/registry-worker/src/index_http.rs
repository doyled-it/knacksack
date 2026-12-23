pub(crate) fn page_cache_key(origin: &str, path: &str) -> String {
    format!("{origin}{path}")
}

pub(crate) fn cache_control(key: &str) -> &'static str {
    match key {
        "v1/health" => "public, max-age=30",
        "v1/meta.json" | "v1/snapshot.json" => "public, max-age=60",
        _ => "public, max-age=300",
    }
}

pub(crate) fn content_type(key: &str) -> &'static str {
    match key.rsplit_once('.').map(|(_, extension)| extension) {
        Some("json") => "application/json; charset=utf-8",
        Some("jsonl") => "application/x-ndjson; charset=utf-8",
        _ => "text/plain; charset=utf-8",
    }
}

pub(crate) fn etag_matches(validators: &str, etag: &str) -> bool {
    validators.split(',').map(str::trim).any(|validator| {
        validator == "*" || validator.strip_prefix("W/").unwrap_or(validator) == etag
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_files_use_the_right_content_and_cache_headers() {
        assert_eq!(cache_control("v1/health"), "public, max-age=30");
        assert_eq!(cache_control("v1/meta.json"), "public, max-age=60");
        assert_eq!(cache_control("v1/snapshot.json"), "public, max-age=60");
        assert_eq!(cache_control("v1/keys.json"), "public, max-age=300");
        assert_eq!(
            content_type("v1/meta.json"),
            "application/json; charset=utf-8"
        );
        assert_eq!(
            content_type("v1/p/owner/package.jsonl"),
            "application/x-ndjson; charset=utf-8"
        );
        assert_eq!(content_type("v1/notes"), "text/plain; charset=utf-8");
    }

    #[test]
    fn page_cache_keys_use_only_the_origin_and_canonical_path() {
        assert_eq!(
            page_cache_key("https://example.org", "/v1/health"),
            "https://example.org/v1/health"
        );
        assert_ne!(
            page_cache_key("https://example.org", "/v1/health"),
            page_cache_key("https://staging.example.org", "/v1/health"),
        );
        assert_ne!(
            page_cache_key("https://example.org", "/v1/health"),
            page_cache_key("https://example.org", "/status"),
        );
    }

    #[test]
    fn health_cache_contract_binds_the_origin_and_path_to_a_short_ttl() {
        let key = page_cache_key("https://example.org", "/v1/health");
        assert_eq!(key, "https://example.org/v1/health");
        assert_eq!(
            cache_control(key.strip_prefix("https://example.org/").unwrap()),
            "public, max-age=30"
        );
    }

    #[test]
    fn if_none_match_accepts_wildcards_lists_and_weak_comparisons() {
        for validators in ["*", "\"same\"", "\"other\", W/\"same\""] {
            assert!(etag_matches(validators, "\"same\""));
        }
        assert!(!etag_matches("same", "\"same\""));
        assert!(!etag_matches("\"different\"", "\"same\""));
    }
}
