use base64::{Engine, engine::general_purpose::STANDARD};

use super::*;
use crate::{
    state::MemoryState,
    store::{Etag, Expect, MemoryStore, StoreError},
    test_support::{FakeGitHub, TestClock, block_on, keys_fixture, sample_publish},
    traits::Ed25519Signer,
};

struct RejectHint(MemoryStore);

impl Store for RejectHint {
    async fn get(&self, path: &str) -> Option<(Vec<u8>, Etag)> {
        self.0.get(path).await
    }
    async fn put(&self, path: &str, bytes: &[u8], expected: Expect) -> Result<Etag, StoreError> {
        if path.starts_with("v1/s/") {
            return Err(StoreError::Conflict);
        }
        self.0.put(path, bytes, expected).await
    }
    async fn list(&self, prefix: &str) -> Vec<String> {
        self.0.list(prefix).await
    }
}

#[test]
fn a_failed_append_leaves_no_workflow_pin_even_when_the_writer_freezes() {
    block_on(async {
        let (keys, signer, _) = keys_fixture();
        let store = RejectHint(MemoryStore::default());
        store
            .put("v1/keys.json", &keys, Expect::Absent)
            .await
            .unwrap();
        let clock = TestClock::default();
        let cfg = ServiceConfig::default();
        let writer = IndexWriter::open(store, signer, clock.clone(), &cfg).await;
        let service = Service::new(FakeGitHub::default(), writer, MemoryState::new(clock), cfg);
        let (mut verified, mut proof) = sample_publish();
        verified.record.publisher = Publisher::Oidc;
        proof.method = Publisher::Oidc;
        proof.workflow_ref = Some("team/repo/.github/workflows/publish.yml@refs/heads/main".into());
        assert_eq!(
            service.append(&verified, &proof).await.unwrap_err().kind,
            "index_cas_conflict"
        );
        assert!(service.writer().is_frozen());
        assert!(service.state.pinned_workflow(&verified.key).await.is_none());
    });
}

#[test]
fn busy_gate_authenticates_operator_requests_and_returns_retry_hints_for_both_routes() {
    block_on(async {
        let (keys, signer, _) = keys_fixture();
        let store = MemoryStore::default();
        store
            .put("v1/keys.json", &keys, Expect::Absent)
            .await
            .unwrap();
        let key = Ed25519Signer::new("operator", &[4; 32]);
        let cfg = ServiceConfig {
            operator_keys: [("operator".into(), STANDARD.encode(key.public_key()))].into(),
            ..Default::default()
        };
        let clock = TestClock::default();
        let writer = IndexWriter::open(store, signer, clock.clone(), &cfg).await;
        let (verified, proof) = sample_publish();
        writer.publish(&verified, &proof).await.unwrap();
        let deployment = cfg.deployment_id.clone();
        let service = Service::new(FakeGitHub::default(), writer, MemoryState::new(clock), cfg);
        let make_operator = |valid: bool| {
            let issued = service.writer().now();
            let request = OperatorRequest {
                action: "unfreeze".into(),
                issued_at: issued,
                nonce: "nonce".into(),
                body: "{}".into(),
                signatures: Vec::new(),
            };
            let value = if valid {
                STANDARD.encode(key.sign(request.signed_message(&deployment).as_bytes()))
            } else {
                "invalid".into()
            };
            Request {
                method: "POST".into(), path: "/v1/operator/unfreeze".into(),
                body: json!({"action":"unfreeze","issued_at":issued.to_string(),"nonce":"nonce","body":"{}","signatures":[{"key_id":"operator","value":value}]}).to_string().into_bytes(),
                ..Request::default()
            }
        };
        let guard = service.lock().unwrap();
        assert_eq!(service.handle(make_operator(false)).await.status, 403);
        assert!(!service.state.nonce_seen("nonce").await);
        let owner = Request {
            method: "POST".into(),
            path: "/v1/yank".into(),
            headers: [("X-GitHub-Token".into(), "device-token".into())].into(),
            body: json!({"key":"team/demo","version":"1.0.0"})
                .to_string()
                .into_bytes(),
        };
        for request in [make_operator(true), owner] {
            let response = service.handle(request).await;
            assert_eq!(response.status, 503);
            assert_eq!(response.headers["retry-after"], "1");
            let json: Value = serde_json::from_slice(&response.body).unwrap();
            assert_eq!(json["error"]["kind"], "service_busy");
            assert_eq!(json["error"]["retry_after_secs"], 1);
        }
        assert!(!service.state.nonce_seen("nonce").await);
        drop(guard);
        assert_eq!(service.handle(make_operator(true)).await.status, 200);
    });
}
