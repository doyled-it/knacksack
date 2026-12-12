use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use knacksack_index::registry::{PackageKey, Publisher, Timestamp};
use rsa::{
    BigUint, Pkcs1v15Sign, RsaPublicKey,
    sha2::{Digest, Sha256},
    traits::PublicKeyParts,
};
use serde::{Deserialize, de::DeserializeOwned};

use crate::{
    config::ServiceConfig,
    traits::{GitHub, Jwk, Jwks, ServiceError, Status},
};

const ISSUER: &str = "https://token.actions.githubusercontent.com";
const MAX_TOKEN_BYTES: usize = 16 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Proof {
    pub owner: String,
    pub owner_id: u64,
    pub repo_id: u64,
    pub repo: String,
    pub method: Publisher,
    pub workflow_ref: Option<String>,
    pub jti: Option<String>,
    pub expires_at: Option<Timestamp>,
    pub tag_ref: Option<String>,
    pub sha: Option<String>,
}

impl Proof {
    pub(crate) fn workflow_path(&self) -> Option<&str> {
        self.workflow_ref
            .as_deref()
            .map(workflow_path)
            .filter(|path| !path.trim().is_empty())
    }
}

/// Normalize both a GitHub claim and a pin written before path-only pinning.
pub(crate) fn workflow_path(reference: &str) -> &str {
    if let Some((path, _)) = reference.split_once("@refs/") {
        return path;
    }
    if reference.ends_with(".yml") || reference.ends_with(".yaml") {
        return reference;
    }
    reference
        .rsplit_once('@')
        .map_or(reference, |(path, _)| path)
}

#[derive(Deserialize)]
struct Header {
    alg: String,
    kid: Option<String>,
    crit: Option<Vec<String>>,
    b64: Option<bool>,
}

#[derive(Deserialize)]
struct Claims {
    iss: String,
    aud: String,
    exp: i64,
    nbf: i64,
    iat: i64,
    event_name: String,
    #[serde(rename = "ref")]
    tag_ref: String,
    repository: String,
    repository_id: String,
    repository_owner: String,
    repository_owner_id: String,
    job_workflow_ref: String,
    sha: String,
    jti: String,
}

pub fn verify_oidc(
    token: &str,
    jwks: &Jwks,
    cfg: &ServiceConfig,
    now: Timestamp,
) -> Result<Proof, ServiceError> {
    let malformed = || unauthorized("malformed_oidc_token", "invalid GitHub OIDC token");
    if token.len() > MAX_TOKEN_BYTES {
        return Err(malformed());
    }
    let (message, signature) = token.rsplit_once('.').ok_or_else(malformed)?;
    let (header, payload) = message.split_once('.').ok_or_else(malformed)?;
    let header: Header = decode_json(header).ok_or_else(malformed)?;
    if header.alg != "RS256" || header.crit.is_some() || header.b64 == Some(false) {
        return Err(unauthorized(
            "unsupported_oidc_algorithm",
            "OIDC tokens must use RS256 without critical extensions",
        ));
    }
    let kid = header
        .kid
        .filter(|kid| !kid.is_empty())
        .ok_or_else(malformed)?;
    let mut matches = jwks
        .keys
        .iter()
        .filter(|key| key.kid.as_deref() == Some(&kid));
    let key = matches
        .next()
        .filter(|_| matches.next().is_none())
        .and_then(rsa_key)
        .ok_or_else(|| unauthorized("unknown_oidc_key", "no usable GitHub OIDC key matches kid"))?;
    let signature = URL_SAFE_NO_PAD.decode(signature).map_err(|_| malformed())?;
    if signature.len() != key.size()
        || key
            .verify(
                Pkcs1v15Sign::new::<Sha256>(),
                &Sha256::digest(message.as_bytes()),
                &signature,
            )
            .is_err()
    {
        return Err(unauthorized(
            "invalid_oidc_signature",
            "GitHub OIDC signature verification failed",
        ));
    }
    let claims: Claims = decode_json(payload).ok_or_else(malformed)?;
    claims.proof(cfg, now)
}

fn decode_json<T: DeserializeOwned>(segment: &str) -> Option<T> {
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(segment).ok()?).ok()
}

/// Read an unverified replay hint. This can reject a request early but cannot authorize it.
pub(crate) fn peek_jti(token: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct ReplayHint {
        jti: String,
    }
    if token.len() > MAX_TOKEN_BYTES {
        return None;
    }
    let (payload, _) = token.split_once('.')?.1.split_once('.')?;
    decode_json::<ReplayHint>(payload).map(|claims| claims.jti)
}

fn rsa_key(key: &Jwk) -> Option<RsaPublicKey> {
    if key.kty != "RSA"
        || key.alg.as_deref().is_some_and(|alg| alg != "RS256")
        || key.key_use.as_deref().is_some_and(|use_| use_ != "sig")
        || key
            .key_ops
            .as_ref()
            .is_some_and(|ops| !ops.iter().any(|op| op == "verify"))
    {
        return None;
    }
    let n = BigUint::from_bytes_be(&URL_SAFE_NO_PAD.decode(key.n.as_ref()?).ok()?);
    let e = BigUint::from_bytes_be(&URL_SAFE_NO_PAD.decode(key.e.as_ref()?).ok()?);
    if n.bits() < 2048 {
        return None;
    }
    RsaPublicKey::new(n, e).ok()
}

impl Claims {
    fn proof(self, cfg: &ServiceConfig, now: Timestamp) -> Result<Proof, ServiceError> {
        let invalid = || {
            unauthorized(
                "invalid_oidc_claims",
                "GitHub OIDC claims do not authorize publishing",
            )
        };
        let now = now.unix_seconds();
        let too_far_ahead = |claim: i64| claim > now && claim.abs_diff(now) > cfg.clock_skew_secs;
        if self.iss != ISSUER
            || self.aud != cfg.oidc_audience
            || self.exp <= now
            || too_far_ahead(self.nbf)
            || too_far_ahead(self.iat)
            || (self.iat < now && now.abs_diff(self.iat) > cfg.token_max_age_secs)
            || !matches!(
                self.event_name.as_str(),
                "push" | "release" | "workflow_dispatch"
            )
            || self
                .tag_ref
                .strip_prefix("refs/tags/")
                .is_none_or(str::is_empty)
            || self.job_workflow_ref.trim().is_empty()
            || self.jti.trim().is_empty()
            || !valid_commit(&self.sha)
        {
            return Err(invalid());
        }
        let (owner, repo) = canonical_repo(&self.repository).ok_or_else(invalid)?;
        if !owner.eq_ignore_ascii_case(&self.repository_owner) {
            return Err(invalid());
        }
        Ok(Proof {
            owner,
            owner_id: github_id(&self.repository_owner_id).ok_or_else(invalid)?,
            repo_id: github_id(&self.repository_id).ok_or_else(invalid)?,
            repo,
            method: Publisher::Oidc,
            workflow_ref: Some(self.job_workflow_ref),
            jti: Some(self.jti),
            expires_at: Some(Timestamp::from_unix_seconds(self.exp).ok_or_else(invalid)?),
            tag_ref: Some(self.tag_ref),
            sha: Some(self.sha),
        })
    }
}

pub async fn authorize_device(
    gh: &impl GitHub,
    token: &str,
    repo_full_name: &str,
) -> Result<Proof, ServiceError> {
    let (owner, repo) = canonical_repo(repo_full_name).ok_or_else(|| {
        ServiceError::new(
            "invalid_repo",
            Status::BadRequest,
            "expected a GitHub owner/repository name",
        )
    })?;
    if token.is_empty() {
        return Err(unauthorized(
            "missing_device_token",
            "a GitHub device token is required",
        ));
    }
    if !gh.token_app_matches(token).await {
        return Err(unauthorized(
            "device_token_app_mismatch",
            "the GitHub device token must belong to the registry OAuth app",
        ));
    }
    let details = gh.repo(Some(token), &repo).await?;
    if !details.permissions.admin {
        return Err(ServiceError::new(
            "admin_required",
            Status::Forbidden,
            "GitHub repository admin permission is required",
        ));
    }
    let user = gh.user(token).await?;
    if details.id == 0
        || details.owner_id == 0
        || user.id == 0
        || !owner.eq_ignore_ascii_case(&details.owner_login)
    {
        return Err(ServiceError::new(
            "repo_identity_mismatch",
            Status::Forbidden,
            "GitHub repository identity does not match the request",
        ));
    }
    Ok(Proof {
        owner,
        owner_id: details.owner_id,
        repo_id: details.id,
        repo,
        method: Publisher::Device,
        workflow_ref: None,
        jti: None,
        expires_at: None,
        tag_ref: None,
        sha: None,
    })
}

pub fn check_first_publish_age(
    owner_created_at: Timestamp,
    now: Timestamp,
    cfg: &ServiceConfig,
) -> Result<(), ServiceError> {
    let age = u64::try_from(now.unix_seconds() - owner_created_at.unix_seconds()).ok();
    if age.is_none_or(|age| age / 86_400 < cfg.min_account_age_days) {
        return Err(ServiceError::new(
            "owner_too_new",
            Status::Forbidden,
            format!(
                "GitHub owner must be at least {} days old to publish a new package",
                cfg.min_account_age_days
            ),
        ));
    }
    Ok(())
}

pub(crate) fn canonical_repo(full_name: &str) -> Option<(String, String)> {
    let (owner, repo) = full_name.split_once('/')?;
    if repo.is_empty()
        || repo.len() > 100
        || matches!(repo, "." | "..")
        || repo.to_ascii_lowercase().ends_with(".git")
        || !repo
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return None;
    }
    let owner = owner.to_ascii_lowercase();
    format!("{owner}/repo").parse::<PackageKey>().ok()?;
    Some((owner, full_name.to_ascii_lowercase()))
}

pub(crate) fn valid_commit(sha: &str) -> bool {
    sha.len() == 40
        && sha
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn github_id(id: &str) -> Option<u64> {
    id.parse().ok().filter(|&id| id != 0)
}

fn unauthorized(kind: &'static str, message: &'static str) -> ServiceError {
    ServiceError::new(kind, Status::Unauthorized, message)
}

#[cfg(test)]
mod tests;
