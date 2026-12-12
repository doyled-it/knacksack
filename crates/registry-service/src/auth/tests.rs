use serde_json::json;

use super::*;
use crate::test_support::{
    COMMIT, FakeGitHub, block_on, claims, jwks, now, token_with, unsigned_input,
};

#[test]
fn accepts_github_rs256_and_canonicalizes_identity() {
    for event in ["push", "release", "workflow_dispatch"] {
        let mut claims = claims();
        claims["event_name"] = json!(event);
        let proof = verify_oidc(
            &token_with("test-key", &claims),
            &jwks(),
            &ServiceConfig::default(),
            now(),
        )
        .unwrap();
        assert_eq!(
            (proof.owner.as_str(), proof.owner_id, proof.repo_id),
            ("team", 11, 22)
        );
        assert_eq!(proof.repo, "team/repo");
        assert_eq!(proof.method, Publisher::Oidc);
        assert_eq!(
            proof.workflow_ref.as_deref(),
            claims["job_workflow_ref"].as_str()
        );
        assert_eq!(proof.jti.as_deref(), Some("test-token"));
        assert_eq!(proof.tag_ref.as_deref(), Some("refs/tags/v1.0.0"));
        assert_eq!(proof.sha.as_deref(), Some(COMMIT));
    }
}

#[test]
fn rejects_wrong_claims_after_signature_verification() {
    let at = now().unix_seconds();
    for (field, value) in [
        ("iss", json!("https://example.com")),
        ("aud", json!("wrong")),
        ("exp", json!(at)),
        ("nbf", json!(at + 61)),
        ("iat", json!(at - 601)),
        ("iat", json!(at + 61)),
        ("event_name", json!("pull_request")),
        ("event_name", json!("pull_request_target")),
        ("event_name", json!("schedule")),
        ("ref", json!("refs/heads/main")),
        ("ref", json!("refs/tags/")),
        ("repository_owner", json!("another")),
        ("repository_id", json!("0")),
        ("job_workflow_ref", json!("")),
        ("sha", json!("not-a-commit")),
        ("jti", json!("")),
    ] {
        let mut claims = claims();
        claims[field] = value;
        let error = verify_oidc(
            &token_with("test-key", &claims),
            &jwks(),
            &ServiceConfig::default(),
            now(),
        )
        .unwrap_err();
        assert_eq!(error.http_status(), 401, "{field}");
    }
}

#[test]
fn rejects_non_rs256_headers_before_signature_processing() {
    for header in [
        json!({"alg":"none","kid":"test-key"}),
        json!({"alg":"HS256","kid":"test-key"}),
        json!({"alg":"RS384","kid":"test-key"}),
        json!({"alg":"rs256","kid":"test-key"}),
        json!({"alg":"RS256","kid":"test-key","crit":["extension"],"extension":true}),
        json!({"alg":"RS256","kid":"test-key","b64":false}),
    ] {
        let input = unsigned_input(&header, &claims());
        let token = format!("{input}.AA");
        let error = verify_oidc(&token, &jwks(), &ServiceConfig::default(), now()).unwrap_err();
        assert_eq!(error.kind, "unsupported_oidc_algorithm");
    }
}

#[test]
fn allows_configured_future_skew_and_exact_maximum_token_age() {
    let at = now().unix_seconds();
    for (iat, nbf) in [(at - 600, at), (at + 60, at + 60)] {
        let mut claims = claims();
        claims["iat"] = json!(iat);
        claims["nbf"] = json!(nbf);
        claims["exp"] = json!(at + 120);
        let token = token_with("test-key", &claims);
        assert!(verify_oidc(&token, &jwks(), &ServiceConfig::default(), now()).is_ok());
    }
}

#[test]
fn rejects_duplicate_kids_and_ineligible_rsa_keys() {
    let token = token_with("test-key", &claims());
    let mut duplicate = jwks();
    duplicate.keys.extend(jwks().keys);
    let mut weak = jwks();
    let mut modulus = [0; 128];
    modulus[0] = 0x80;
    modulus[127] = 1;
    weak.keys[0].n = Some(URL_SAFE_NO_PAD.encode(modulus));
    let mut encryption_key = jwks();
    encryption_key.keys[0].key_use = Some("enc".into());
    let mut signing_only = jwks();
    signing_only.keys[0].key_ops = Some(vec!["sign".into()]);
    for keys in [duplicate, weak, encryption_key, signing_only] {
        let error = verify_oidc(&token, &keys, &ServiceConfig::default(), now()).unwrap_err();
        assert_eq!(error.kind, "unknown_oidc_key");
    }
}

#[test]
fn rejects_an_oversize_token_even_when_the_signature_is_valid() {
    let mut claims = claims();
    claims["padding"] = json!("x".repeat(MAX_TOKEN_BYTES));
    let token = token_with("test-key", &claims);
    assert!(token.len() > MAX_TOKEN_BYTES);
    let error = verify_oidc(&token, &jwks(), &ServiceConfig::default(), now()).unwrap_err();
    assert_eq!(error.kind, "malformed_oidc_token");
}

#[test]
fn rejects_tampered_payload_and_unknown_key() {
    let header = json!({"alg": "RS256", "kid": "test-key"});
    let mut claims = claims();
    let original = token_with("test-key", &claims);
    let (_, signature) = original.rsplit_once('.').unwrap();
    claims["repository_id"] = json!("55");
    let altered = format!("{}.{signature}", unsigned_input(&header, &claims));
    let unknown = token_with("unknown", &claims);
    for (token, kind) in [
        (altered, "invalid_oidc_signature"),
        (unknown, "unknown_oidc_key"),
    ] {
        assert_eq!(
            verify_oidc(&token, &jwks(), &ServiceConfig::default(), now())
                .unwrap_err()
                .kind,
            kind
        );
    }
}

#[test]
fn device_flow_uses_repo_owner_ids_and_requires_admin() {
    let mut gh = FakeGitHub::default();
    let proof = block_on(authorize_device(&gh, "device-token", "Team/Repo")).unwrap();
    assert_eq!(proof.method, Publisher::Device);
    assert_eq!(
        (proof.owner.as_str(), proof.owner_id, proof.repo_id),
        ("team", 11, 22)
    );
    assert!(proof.jti.is_none());
    gh.repo.permissions.admin = false;
    let error = block_on(authorize_device(&gh, "device-token", "team/repo")).unwrap_err();
    assert_eq!(error.http_status(), 403);
}

#[test]
fn device_flow_rejects_a_token_for_another_oauth_app_before_reading_the_repo() {
    let gh = FakeGitHub::default();
    let error = block_on(authorize_device(&gh, "other-app-token", "team/repo")).unwrap_err();
    assert_eq!(error.kind, "device_token_app_mismatch");
    assert_eq!(gh.calls.get(), 0);
}

#[test]
fn first_publish_requires_the_configured_owner_age() {
    let cfg = ServiceConfig::default();
    assert!(check_first_publish_age("2026-11-27T12:00:00Z".parse().unwrap(), now(), &cfg).is_ok());
    assert_eq!(
        check_first_publish_age("2026-11-27T12:00:01Z".parse().unwrap(), now(), &cfg)
            .unwrap_err()
            .kind,
        "owner_too_new"
    );
}
