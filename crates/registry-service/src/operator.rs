use std::collections::BTreeSet;

use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::Signature;
use knacksack_index::registry::Timestamp;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    config::ServiceConfig,
    index::public_key,
    state::State,
    traits::{ServiceError, Status},
};

const WINDOW: u64 = 600;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OperatorRequest {
    pub action: String,
    pub issued_at: Timestamp,
    pub nonce: String,
    pub body: String,
    pub signatures: Vec<OperatorSignature>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OperatorSignature {
    pub key_id: String,
    pub value: String,
}

impl OperatorRequest {
    pub fn signed_message(&self, deployment_id: &str) -> String {
        format!(
            "knacksack-operator-v1\n{}\n{}\n{}\n{}\n{}\n",
            deployment_id,
            self.action,
            self.issued_at,
            self.nonce,
            self.body_sha256()
        )
    }

    pub fn body_sha256(&self) -> String {
        format!("{:x}", Sha256::digest(self.body.as_bytes()))
    }
}

pub fn supported_action(action: &str) -> bool {
    matches!(
        action,
        "malware-yank"
            | "delist"
            | "redact"
            | "transfer"
            | "reject-hold"
            | "unfreeze"
            | "clear-pin"
    )
}

pub fn valid_nonce(nonce: &str) -> bool {
    !nonce.is_empty()
        && nonce.len() <= 128
        && nonce
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

pub async fn authorize_operator(
    request: &OperatorRequest,
    action: &str,
    cfg: &ServiceConfig,
    state: &impl State,
    now: Timestamp,
) -> Result<(), ServiceError> {
    let expiry = verify_operator(request, action, cfg, now)?;
    record_operator_nonce(state, &request.nonce, expiry).await
}

pub(crate) fn verify_operator(
    request: &OperatorRequest,
    action: &str,
    cfg: &ServiceConfig,
    now: Timestamp,
) -> Result<Timestamp, ServiceError> {
    if request.action != action || !supported_action(action) {
        return Err(ServiceError::new(
            "invalid_operator_action",
            Status::BadRequest,
            "operator action does not match the route",
        ));
    }
    if !valid_nonce(&request.nonce) {
        return Err(ServiceError::new(
            "invalid_nonce",
            Status::BadRequest,
            "operator nonce must use ASCII letters, digits, hyphens or underscores",
        ));
    }
    if request
        .issued_at
        .unix_seconds()
        .abs_diff(now.unix_seconds())
        > WINDOW
    {
        return Err(ServiceError::new(
            "expired_operator_request",
            Status::Unauthorized,
            "operator request is outside the ten-minute window",
        ));
    }
    let threshold = if matches!(action, "transfer" | "redact") {
        cfg.transfer_threshold.max(2)
    } else {
        1
    };
    let unauthorized = || {
        ServiceError::new(
            "operator_signatures",
            Status::Forbidden,
            "operator action requires distinct valid signatures",
        )
    };
    if request.signatures.len() < threshold || request.signatures.len() > cfg.operator_keys.len() {
        return Err(unauthorized());
    }
    let message = request.signed_message(&cfg.deployment_id);
    let mut verified = BTreeSet::new();
    let mut public_keys = BTreeSet::new();
    for signature in &request.signatures {
        if !verified.insert(&signature.key_id) {
            return Err(unauthorized());
        }
        let key = cfg
            .operator_keys
            .get(&signature.key_id)
            .and_then(|value| public_key(value))
            .ok_or_else(unauthorized)?;
        if !public_keys.insert(*key.as_bytes()) {
            return Err(unauthorized());
        }
        let bytes = STANDARD
            .decode(&signature.value)
            .map_err(|_| unauthorized())?;
        let signature = Signature::from_slice(&bytes).map_err(|_| unauthorized())?;
        key.verify_strict(message.as_bytes(), &signature)
            .map_err(|_| unauthorized())?;
    }
    // The last second of the acceptance window still needs replay protection.
    request
        .issued_at
        .checked_add_seconds(WINDOW + 1)
        .ok_or_else(unauthorized)
}

pub(crate) fn replayed_nonce() -> ServiceError {
    ServiceError::new(
        "replayed_nonce",
        Status::Conflict,
        "operator nonce was already used",
    )
}

pub(crate) async fn record_operator_nonce(
    state: &impl State,
    nonce: &str,
    expiry: Timestamp,
) -> Result<(), ServiceError> {
    if !state.record_nonce(nonce, expiry).await {
        return Err(replayed_nonce());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        state::MemoryState,
        test_support::{TestClock, block_on, now},
        traits::{Ed25519Signer, Signer},
    };

    #[test]
    fn signed_envelope_covers_exact_body_text() {
        let request = OperatorRequest {
            action: "unfreeze".into(),
            issued_at: now(),
            nonce: "example".into(),
            body: "{}".into(),
            signatures: Vec::new(),
        };
        assert_eq!(
            request.signed_message("test-deployment"),
            concat!(
                "knacksack-operator-v1\ntest-deployment\nunfreeze\n2026-12-11T12:00:00Z\nexample\n",
                "44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a\n"
            )
        );
    }

    #[test]
    fn aliases_for_the_same_operator_key_do_not_meet_transfer_threshold() {
        block_on(async {
            let state = MemoryState::new(TestClock::default());
            let signer = Ed25519Signer::new("one", &[5; 32]);
            let public = STANDARD.encode(signer.public_key());
            let mut cfg = ServiceConfig::default();
            cfg.operator_keys.insert("one".into(), public.clone());
            cfg.operator_keys.insert("alias".into(), public);
            let mut request = OperatorRequest {
                action: "transfer".into(),
                issued_at: now(),
                nonce: "attempt".into(),
                body: "{}".into(),
                signatures: Vec::new(),
            };
            let value =
                STANDARD.encode(signer.sign(request.signed_message(&cfg.deployment_id).as_bytes()));
            request.signatures = ["one", "alias"]
                .into_iter()
                .map(|key_id| OperatorSignature {
                    key_id: key_id.into(),
                    value: value.clone(),
                })
                .collect();
            let err = authorize_operator(&request, "transfer", &cfg, &state, now())
                .await
                .unwrap_err();
            assert_eq!(err.kind, "operator_signatures");
        });
    }

    #[test]
    fn deployment_window_and_nonce_lifetime_apply_to_signed_requests() {
        block_on(async {
            let clock = TestClock::default();
            let state = MemoryState::new(clock.clone());
            let key = Ed25519Signer::new("one", &[5; 32]);
            let cfg = ServiceConfig {
                operator_keys: [("one".into(), STANDARD.encode(key.public_key()))].into(),
                deployment_id: "trusted-deployment".into(),
                transfer_threshold: 1,
                ..ServiceConfig::default()
            };
            let sign = |action: &str, deployment: &str| {
                let mut request = OperatorRequest {
                    action: action.into(),
                    issued_at: now(),
                    nonce: "nonce".into(),
                    body: "{}".into(),
                    signatures: Vec::new(),
                };
                let value =
                    STANDARD.encode(key.sign(request.signed_message(deployment).as_bytes()));
                request.signatures.push(OperatorSignature {
                    key_id: "one".into(),
                    value,
                });
                request
            };
            let wrong = sign("unfreeze", "other-deployment");
            assert_eq!(
                authorize_operator(&wrong, "unfreeze", &cfg, &state, now())
                    .await
                    .unwrap_err()
                    .kind,
                "operator_signatures"
            );
            assert!(!state.nonce_seen("nonce").await);
            for action in ["transfer", "redact"] {
                assert_eq!(
                    authorize_operator(
                        &sign(action, &cfg.deployment_id),
                        action,
                        &cfg,
                        &state,
                        now()
                    )
                    .await
                    .unwrap_err()
                    .kind,
                    "operator_signatures"
                );
            }
            let request = sign("unfreeze", &cfg.deployment_id);
            let boundary = now().checked_add_seconds(600).unwrap();
            clock.set(boundary);
            assert!(
                authorize_operator(&request, "unfreeze", &cfg, &state, boundary)
                    .await
                    .is_ok()
            );
            assert_eq!(
                authorize_operator(&request, "unfreeze", &cfg, &state, boundary)
                    .await
                    .unwrap_err()
                    .kind,
                "replayed_nonce"
            );
            let expired = now().checked_add_seconds(601).unwrap();
            clock.set(expired);
            assert!(!state.nonce_seen("nonce").await);
            assert_eq!(
                authorize_operator(&request, "unfreeze", &cfg, &state, expired)
                    .await
                    .unwrap_err()
                    .kind,
                "expired_operator_request"
            );
        });
    }
}
