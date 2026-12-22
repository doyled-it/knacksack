use std::{collections::BTreeMap, fmt::Write};

use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signature as EdSignature, VerifyingKey};
use serde::{Deserialize, Serialize};

use super::{RegistryError, Signature, Timestamp, strict};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct KeysFile {
    pub serial: u64,
    pub expires_at: Timestamp,
    pub signature: Signature,
    keys: BTreeMap<String, OnlineKey>,
}

#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
pub struct OnlineKey {
    pub key_id: String,
    pub public: String,
    pub not_before: Timestamp,
    pub not_after: Timestamp,
}

impl KeysFile {
    pub fn parse(text: &str) -> Result<Self, RegistryError> {
        #[derive(Deserialize)]
        struct Fields {
            serial: u64,
            expires_at: Timestamp,
            keys: Vec<OnlineKey>,
            signature: Signature,
        }

        let value = strict::json(text)?;
        strict::check_version_field(&value, "v")?;
        let fields: Fields = serde_json::from_value(value)?;
        let mut keys = BTreeMap::new();
        for key in fields.keys {
            if key.not_after < key.not_before {
                return Err(RegistryError::invalid(format!(
                    "key {:?} expires before it becomes valid",
                    key.key_id
                )));
            }
            // These delimiters separate fields and records in the signed message.
            if key.key_id.contains([',', '\n', '\r']) || key.public.contains([',', '\n', '\r']) {
                return Err(RegistryError::invalid(
                    "invalid delimiter in the signing key",
                ));
            }
            let id = key.key_id.clone();
            if keys.insert(id.clone(), key).is_some() {
                return Err(RegistryError::invalid(format!(
                    "duplicate signing key {id:?}"
                )));
            }
        }
        Ok(Self {
            serial: fields.serial,
            expires_at: fields.expires_at,
            signature: fields.signature,
            keys,
        })
    }

    pub fn signed_message(&self) -> String {
        let mut message = format!(
            "knacksack-keys-v1\nserial={}\nexpires_at={}\n",
            self.serial, self.expires_at
        );
        for key in self.keys.values() {
            writeln!(
                message,
                "key={},{},{},{}",
                key.key_id, key.public, key.not_before, key.not_after
            )
            .expect("writing to a string succeeds");
        }
        message
    }

    /// Check the root signature, expiry and optional previously accepted serial.
    pub fn verify(
        &self,
        root: Option<&VerifyingKey>,
        now: Timestamp,
        highest_seen_serial: Option<u64>,
    ) -> Result<(), RegistryError> {
        let root = root.ok_or_else(|| {
            RegistryError::invalid("no pinned root key matches the registry keys signature")
        })?;
        if !verifies_signature(root, &self.signature.value, &self.signed_message()) {
            return Err(RegistryError::invalid("invalid registry root signature"));
        }
        if now > self.expires_at {
            return Err(RegistryError::invalid(format!(
                "registry keys expired at {}",
                self.expires_at
            )));
        }
        if let Some(highest) = highest_seen_serial.filter(|highest| self.serial < *highest) {
            return Err(RegistryError::invalid(format!(
                "registry keys serial {} is older than previously seen serial {highest}",
                self.serial
            )));
        }
        Ok(())
    }

    pub fn key(&self, key_id: &str) -> Option<&OnlineKey> {
        self.keys.get(key_id)
    }

    pub fn key_valid_at(&self, key_id: &str, time: Timestamp) -> bool {
        self.key(key_id)
            .is_some_and(|key| key.not_before <= time && time <= key.not_after)
    }
}

pub fn decode_public_key(value: &str) -> Option<VerifyingKey> {
    let bytes = STANDARD.decode(value).ok()?.try_into().ok()?;
    VerifyingKey::from_bytes(&bytes)
        .ok()
        .filter(|key| !key.is_weak())
}

pub fn verifies_signature(key: &VerifyingKey, value: &str, message: &str) -> bool {
    STANDARD
        .decode(value)
        .ok()
        .and_then(|bytes| EdSignature::from_slice(&bytes).ok())
        .is_some_and(|signature| key.verify_strict(message.as_bytes(), &signature).is_ok())
}
