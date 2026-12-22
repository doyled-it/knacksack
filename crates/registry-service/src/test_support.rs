use std::{
    cell::Cell,
    future::Future,
    task::{Context, Waker},
};

use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use knacksack_index::registry::Timestamp;
use rsa::{
    Pkcs1v15Sign, RsaPrivateKey,
    pkcs8::DecodePrivateKey,
    sha2::{Digest, Sha256},
    traits::PublicKeyParts,
};
use serde_json::{Value, json};

use crate::traits::{
    CompareStatus, GhRepo, GhUser, GitHub, Jwks, RepoPermissions, ServiceError, Status,
};

pub const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

pub fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut cx = Context::from_waker(Waker::noop());
    loop {
        if let std::task::Poll::Ready(result) = future.as_mut().poll(&mut cx) {
            return result;
        }
        std::thread::yield_now();
    }
}

pub fn now() -> Timestamp {
    "2026-12-11T12:00:00Z".parse().unwrap()
}

#[derive(Clone)]
pub struct TestClock(std::rc::Rc<Cell<Timestamp>>);

impl Default for TestClock {
    fn default() -> Self {
        Self(std::rc::Rc::new(Cell::new(now())))
    }
}

impl crate::traits::Clock for TestClock {
    fn now(&self) -> Timestamp {
        self.0.get()
    }
}

impl TestClock {
    pub fn set(&self, time: Timestamp) {
        self.0.set(time);
    }
}

pub fn keys_fixture() -> (
    Vec<u8>,
    crate::traits::Ed25519Signer,
    ed25519_dalek::VerifyingKey,
) {
    use crate::traits::{Ed25519Signer, Signer};
    use knacksack_index::registry::KeysFile;
    let root = Ed25519Signer::new("test-root", &[1; 32]);
    let online = Ed25519Signer::new("test-online", &[2; 32]);
    let mut keys = json!({
        "v":1, "serial":1, "expires_at":"2027-01-01T00:00:00Z",
        "keys":[{"key_id":online.key_id(), "public":STANDARD.encode(online.public_key()), "not_before":"2026-01-01T00:00:00Z", "not_after":"2027-01-01T00:00:00Z"}],
        "signature":{"key_id":root.key_id(),"value":""},
    });
    let parsed = KeysFile::parse(&keys.to_string()).unwrap();
    keys["signature"]["value"] =
        json!(STANDARD.encode(root.sign(parsed.signed_message().as_bytes())));
    (
        keys.to_string().into_bytes(),
        online,
        ed25519_dalek::VerifyingKey::from_bytes(&root.public_key()).unwrap(),
    )
}

pub fn sample_publish() -> (crate::verify::Verified, crate::auth::Proof) {
    use crate::{auth::Proof, verify::Verified};
    use knacksack_index::registry::{PublishChecks, PublishRecord, Publisher};
    let proof = Proof {
        owner: "team".into(),
        owner_id: 11,
        repo_id: 22,
        repo: "team/repo".into(),
        method: Publisher::Device,
        workflow_ref: None,
        jti: None,
        expires_at: None,
        tag_ref: None,
        sha: None,
    };
    let record = PublishRecord {
        version: "1.0.0".parse().unwrap(),
        source: "git+https://github.com/team/repo".parse().unwrap(),
        commit: COMMIT.into(),
        tag: "v1.0.0".into(),
        checksum: format!("sha256:{}", "a".repeat(64)).parse().unwrap(),
        dependencies: Vec::new(),
        executables: Vec::new(),
        agents: Vec::new(),
        description: None,
        checks: PublishChecks {
            manifest_valid: true,
            flagged: Vec::new(),
        },
        publisher: proof.method,
        published_at: now(),
    };
    (
        Verified {
            key: "team/demo".parse().unwrap(),
            record,
            hold: false,
            flags: Vec::new(),
            workflow_to_pin: None,
        },
        proof,
    )
}

fn test_key() -> RsaPrivateKey {
    // This committed test key is public and must never be deployed.
    RsaPrivateKey::from_pkcs8_pem(include_str!("../tests/fixtures/test-rsa-private.pem")).unwrap()
}

pub fn jwks() -> Jwks {
    let key = test_key();
    serde_json::from_value(json!({"keys": [{
        "kid": "test-key", "kty": "RSA", "alg": "RS256", "use": "sig",
        "n": URL_SAFE_NO_PAD.encode(key.n().to_bytes_be()),
        "e": URL_SAFE_NO_PAD.encode(key.e().to_bytes_be())
    }]}))
    .unwrap()
}

pub fn claims() -> Value {
    let at = now().unix_seconds();
    json!({
        "iss": "https://token.actions.githubusercontent.com",
        "aud": "knacksack-registry", "exp": at + 60, "nbf": at - 30, "iat": at - 30,
        "event_name": "push", "ref": "refs/tags/v1.0.0",
        "repository": "Team/Repo", "repository_id": "22",
        "repository_owner": "Team", "repository_owner_id": "11",
        "job_workflow_ref": "Team/Repo/.github/workflows/publish.yml@refs/heads/main",
        "sha": COMMIT, "jti": "test-token"
    })
}

pub fn unsigned_input(header: &Value, claims: &Value) -> String {
    format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(header.to_string()),
        URL_SAFE_NO_PAD.encode(claims.to_string())
    )
}

pub fn token_with(kid: &str, claims: &Value) -> String {
    let input = unsigned_input(&json!({"alg": "RS256", "kid": kid}), claims);
    let signature = test_key()
        .sign(
            Pkcs1v15Sign::new::<Sha256>(),
            &Sha256::digest(input.as_bytes()),
        )
        .unwrap();
    format!("{input}.{}", URL_SAFE_NO_PAD.encode(signature))
}

pub struct FakeGitHub {
    pub oidc_keys: Jwks,
    pub repo: GhRepo,
    pub commit: String,
    pub comparison: CompareStatus,
    pub archive: Vec<u8>,
    pub calls: Cell<usize>,
}

impl Default for FakeGitHub {
    fn default() -> Self {
        Self {
            oidc_keys: jwks(),
            repo: GhRepo {
                id: 22,
                owner_id: 11,
                owner_login: "Team".into(),
                owner_created_at: "2020-01-01T00:00:00Z".parse().unwrap(),
                default_branch: "main".into(),
                permissions: RepoPermissions {
                    admin: true,
                    push: true,
                },
            },
            commit: COMMIT.into(),
            comparison: CompareStatus::Behind,
            archive: Vec::new(),
            calls: Cell::new(0),
        }
    }
}

impl GitHub for FakeGitHub {
    fn jwks(&self) -> Result<std::borrow::Cow<'_, Jwks>, ServiceError> {
        Ok(std::borrow::Cow::Borrowed(&self.oidc_keys))
    }

    async fn token_app_matches(&self, token: &str) -> bool {
        token == "device-token"
    }

    async fn repo(&self, token: Option<&str>, full_name: &str) -> Result<GhRepo, ServiceError> {
        self.calls.set(self.calls.get() + 1);
        assert!(token.is_none_or(|token| token == "device-token"));
        assert_eq!(full_name, "team/repo");
        Ok(self.repo.clone())
    }

    async fn user(&self, token: &str) -> Result<GhUser, ServiceError> {
        assert_eq!(token, "device-token");
        Ok(GhUser {
            id: 33,
            login: "admin".into(),
            created_at: self.repo.owner_created_at,
        })
    }

    async fn resolve_tag(&self, repo: &str, _tag: &str) -> Result<String, ServiceError> {
        assert_eq!(repo, "team/repo");
        Ok(self.commit.clone())
    }

    async fn compare(
        &self,
        repo: &str,
        base_branch: &str,
        head_sha: &str,
    ) -> Result<CompareStatus, ServiceError> {
        assert_eq!((repo, base_branch, head_sha), ("team/repo", "main", COMMIT));
        Ok(self.comparison)
    }

    async fn tarball(
        &self,
        repo: &str,
        sha: &str,
        max_bytes: usize,
    ) -> Result<Vec<u8>, ServiceError> {
        assert_eq!((repo, sha), ("team/repo", COMMIT));
        if self.archive.len() > max_bytes {
            return Err(ServiceError::new(
                "tarball_size",
                Status::Unprocessable,
                "archive exceeds byte limit",
            ));
        }
        Ok(self.archive.clone())
    }
}
