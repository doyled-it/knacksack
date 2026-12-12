use std::collections::BTreeSet;

use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::Signature;
use knacksack_index::registry::Timestamp;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::{
    config::ServiceConfig,
    index::public_key,
    state::State,
    traits::{ServiceError, Status},
};

const WINDOW: u64 = 600;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OperatorRequest {
    pub action: String,
    pub issued_at: Timestamp,
    pub nonce: String,
    pub body: String,
    pub signatures: Vec<OperatorSignature>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OperatorSignature {
    pub key_id: String,
    pub value: String,
}

impl OperatorRequest {
    pub fn signed_message(&self) -> String {
        format!(
            "knacksack-operator-v1\n{}\n{}\n{}\n{:x}\n",
            self.action,
            self.issued_at,
            self.nonce,
            Sha256::digest(self.body.as_bytes())
        )
    }
}

pub async fn authorize_operator(
    request: &OperatorRequest,
    action: &str,
    cfg: &ServiceConfig,
    state: &impl State,
    now: Timestamp,
) -> Result<(), ServiceError> {
    if request.action != action
        || !matches!(
            action,
            "malware-yank" | "delist" | "redact" | "transfer" | "reject-hold" | "unfreeze"
        )
    {
        return Err(ServiceError::new(
            "invalid_operator_action",
            Status::BadRequest,
            "operator action does not match the route",
        ));
    }
    if request.nonce.is_empty()
        || request.nonce.len() > 128
        || !request
            .nonce
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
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
    let threshold = if action == "transfer" {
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
    let message = request.signed_message();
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
    let expiry = request
        .issued_at
        .checked_add_seconds(WINDOW + 1)
        .ok_or_else(unauthorized)?;
    if !state.record_nonce(&request.nonce, expiry).await {
        return Err(ServiceError::new(
            "replayed_nonce",
            Status::Conflict,
            "operator nonce was already used",
        ));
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
            request.signed_message(),
            concat!(
                "knacksack-operator-v1\nunfreeze\n2026-12-11T12:00:00Z\nexample\n",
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
            let value = STANDARD.encode(signer.sign(request.signed_message().as_bytes()));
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
}
