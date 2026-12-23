use std::{borrow::Cow, fmt};

use ed25519_dalek::{Signer as _, SigningKey};
use knacksack_index::registry::Timestamp;
use serde::Deserialize;

#[allow(async_fn_in_trait)]
pub trait GitHub {
    /// Return locally available GitHub OIDC keys. Load and refresh them outside request handling.
    fn jwks(&self) -> Result<Cow<'_, Jwks>, ServiceError>;
    /// Confirm that the registry OAuth app issued the device token. Adapters must never log the token.
    async fn token_app_matches(&self, token: &str) -> bool;
    async fn repo(&self, token: Option<&str>, full_name: &str) -> Result<GhRepo, ServiceError>;
    async fn user(&self, token: &str) -> Result<GhUser, ServiceError>;
    /// Return the commit SHA after peeling annotated tags.
    async fn resolve_tag(&self, repo: &str, tag: &str) -> Result<String, ServiceError>;
    /// Compare the head commit against the repository's default branch as base.
    async fn compare(
        &self,
        repo: &str,
        base_branch: &str,
        head_sha: &str,
    ) -> Result<CompareStatus, ServiceError>;
    /// Enforce the compressed size cap while downloading the archive.
    async fn tarball(
        &self,
        repo: &str,
        sha: &str,
        max_bytes: usize,
    ) -> Result<Vec<u8>, ServiceError>;
}

#[derive(Clone, Debug, Deserialize)]
pub struct Jwks {
    pub keys: Vec<Jwk>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Jwk {
    pub kid: Option<String>,
    pub kty: String,
    pub alg: Option<String>,
    #[serde(rename = "use")]
    pub key_use: Option<String>,
    pub key_ops: Option<Vec<String>>,
    pub n: Option<String>,
    pub e: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GhRepo {
    pub id: u64,
    pub owner_id: u64,
    pub owner_login: String,
    pub owner_created_at: Timestamp,
    pub default_branch: String,
    pub permissions: RepoPermissions,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RepoPermissions {
    pub admin: bool,
    pub push: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GhUser {
    pub id: u64,
    pub login: String,
    pub created_at: Timestamp,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CompareStatus {
    Identical,
    Behind,
    Ahead,
    Diverged,
}

pub trait Clock {
    fn now(&self) -> Timestamp;
}

pub trait Signer {
    fn key_id(&self) -> &str;
    fn sign(&self, message: &[u8]) -> Vec<u8>;
}

pub struct Ed25519Signer {
    key_id: String,
    key: SigningKey,
}

impl Ed25519Signer {
    pub fn new(key_id: impl Into<String>, seed: &[u8; 32]) -> Self {
        Self {
            key_id: key_id.into(),
            key: SigningKey::from_bytes(seed),
        }
    }

    pub fn public_key(&self) -> [u8; 32] {
        self.key.verifying_key().to_bytes()
    }
}

impl Signer for Ed25519Signer {
    fn key_id(&self) -> &str {
        &self.key_id
    }

    fn sign(&self, message: &[u8]) -> Vec<u8> {
        self.key.sign(message).to_bytes().to_vec()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u16)]
pub enum Status {
    BadRequest = 400,
    Unauthorized = 401,
    Forbidden = 403,
    NotFound = 404,
    MethodNotAllowed = 405,
    Conflict = 409,
    Unprocessable = 422,
    RateLimited = 429,
    Unavailable = 503,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ServiceError {
    pub kind: &'static str,
    pub message: String,
    status: Status,
}

impl ServiceError {
    pub fn new(kind: &'static str, status: Status, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            status,
        }
    }

    pub fn http_status(&self) -> u16 {
        self.status as u16
    }
}

impl fmt::Display for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ServiceError {}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::Signature;

    #[test]
    fn ed25519_signer_signs_the_original_bytes() {
        let signer = Ed25519Signer::new("test", &[7; 32]);
        let key = ed25519_dalek::VerifyingKey::from_bytes(&signer.public_key()).unwrap();
        let signature = Signature::from_slice(&signer.sign(b"original")).unwrap();
        assert_eq!(signer.key_id(), "test");
        assert!(key.verify_strict(b"original", &signature).is_ok());
        assert!(key.verify_strict(b"changed", &signature).is_err());
    }

    #[test]
    fn service_status_has_a_stable_http_mapping() {
        assert_eq!(
            [
                Status::BadRequest,
                Status::Unauthorized,
                Status::Forbidden,
                Status::Conflict,
                Status::Unprocessable,
                Status::RateLimited,
                Status::Unavailable,
            ]
            .map(|status| ServiceError::new("example", status, "example message").http_status()),
            [400, 401, 403, 409, 422, 429, 503]
        );
    }
}
