use base64::{Engine, engine::general_purpose::STANDARD};
use std::cell::Cell;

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

struct ConflictingStore {
    memory: MemoryStore,
    reject_prefix: Cell<Option<&'static str>>,
}

impl Store for ConflictingStore {
    async fn get(&self, path: &str) -> Option<(Vec<u8>, Etag)> {
        self.memory.get(path).await
    }
    async fn put(&self, path: &str, bytes: &[u8], expected: Expect) -> Result<Etag, StoreError> {
        if self
            .reject_prefix
            .get()
            .is_some_and(|prefix| path.starts_with(prefix))
        {
            return Err(StoreError::Conflict);
        }
        self.memory.put(path, bytes, expected).await
    }
    async fn list(&self, prefix: &str) -> Vec<String> {
        self.memory.list(prefix).await
    }
}

fn device_request(path: &str, body: Value) -> Request {
    Request {
        method: "POST".into(),
        path: path.into(),
        headers: [("X-GitHub-Token".into(), "device-token".into())].into(),
        body: body.to_string().into_bytes(),
    }
}

fn package_archive() -> Vec<u8> {
    use flate2::{Compression, write::GzEncoder};
    let manifest = b"[package]\nname='demo'\nversion='1.0.0'\n";
    let mut archive = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::default()));
    let mut header = tar::Header::new_gnu();
    header.set_size(manifest.len() as u64);
    header.set_mode(0o644);
    archive
        .append_data(&mut header, "root/ks.toml", &manifest[..])
        .unwrap();
    archive.into_inner().unwrap().finish().unwrap()
}

#[test]
fn partial_publish_keeps_quota_reserved_when_the_writer_freezes() {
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
        let github = FakeGitHub {
            archive: package_archive(),
            ..Default::default()
        };
        let service = Service::new(github, writer, MemoryState::new(clock), cfg);
        let response = service
            .handle(device_request(
                "/v1/publish",
                json!({"repo":"team/repo","tag":"v1.0.0","commit":crate::test_support::COMMIT}),
            ))
            .await;
        assert_eq!(response.status, 503);
        assert!(service.writer().is_frozen());
        assert_eq!(service.state.counter("publish:global", 86_400).await, 1);
        assert_eq!(service.state.counter("publish:owner:team", 86_400).await, 1);
    });
}

#[test]
fn owner_action_refunds_its_slot_after_file_cap_cas_conflict_and_freeze() {
    block_on(async {
        let (keys, signer, _) = keys_fixture();
        let store = ConflictingStore {
            memory: MemoryStore::default(),
            reject_prefix: Cell::new(None),
        };
        store
            .put("v1/keys.json", &keys, Expect::Absent)
            .await
            .unwrap();
        let clock = TestClock::default();
        let cfg = ServiceConfig {
            max_package_file_bytes: 8_192 + 1_000,
            owner_actions_per_day: 1,
            ..Default::default()
        };
        let writer = IndexWriter::open(store, signer, clock.clone(), &cfg).await;
        let (verified, proof) = sample_publish();
        writer.publish(&verified, &proof).await.unwrap();
        let service = Service::new(FakeGitHub::default(), writer, MemoryState::new(clock), cfg);
        let test_action = |path: &str, reason: &str| {
            service.handle(device_request(
                path,
                json!({"key":"team/demo","version":"1.0.0","reason":reason}),
            ))
        };
        let body = |response: Response| serde_json::from_slice::<Value>(&response.body).unwrap();
        assert_eq!(
            body(test_action("/v1/yank", &"x".repeat(500)).await)["error"]["kind"],
            "package_file_too_large"
        );
        assert_eq!(service.state.counter("action:owner:team", 86_400).await, 0);
        service.writer().store().reject_prefix.set(Some("v1/p/"));
        assert_eq!(
            body(test_action("/v1/unyank", "").await)["error"]["kind"],
            "index_cas_conflict"
        );
        assert_eq!(service.state.counter("action:owner:team", 86_400).await, 0);
        service
            .writer()
            .store()
            .put("v1/s/demo.json", b"corrupt", Expect::Any)
            .await
            .unwrap();
        assert!(service.writer().check_consistency().await.is_err());
        assert_eq!(
            body(test_action("/v1/yank", "").await)["error"]["kind"],
            "index_frozen"
        );
        assert_eq!(service.state.counter("action:owner:team", 86_400).await, 0);
    });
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
