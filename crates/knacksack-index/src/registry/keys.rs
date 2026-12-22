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
        self.key(key_id).is_some_and(|key| key.valid_at(time))
    }

    pub fn latest_valid_key_expiry(&self, time: Timestamp) -> Option<Timestamp> {
        self.keys
            .values()
            .filter(|key| key.valid_at(time))
            .map(|key| key.not_after)
            .max()
    }
}

impl OnlineKey {
    fn valid_at(&self, time: Timestamp) -> bool {
        self.not_before <= time && time <= self.not_after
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

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey, Verifier};
    use serde_json::json;

    const EXPIRES: &str = "2026-06-01T00:00:00Z";
    const EXPIRED: &str = "2026-06-01T00:00:01Z";

    #[test]
    fn strict_verification_rejects_an_identity_key() {
        let mut identity = [0; 32];
        identity[0] = 1;
        let key = VerifyingKey::from_bytes(&identity).unwrap();
        let mut bytes = [0; 64];
        bytes[..32].copy_from_slice(&identity);
        let signature = EdSignature::from_bytes(&bytes);
        let message = "registry signature verification";
        assert!(key.verify(message.as_bytes(), &signature).is_ok());
        assert!(key.verify_strict(message.as_bytes(), &signature).is_err());
        assert!(!verifies_signature(&key, &STANDARD.encode(bytes), message));
    }

    fn signed_list() -> (KeysFile, VerifyingKey) {
        let root = SigningKey::from_bytes(&[17; 32]);
        let mut file = KeysFile::parse(
            &json!({
                "v": 1,
                "serial": 7,
                "expires_at": EXPIRES,
                "keys": [],
                "signature": { "key_id": "root", "value": "" }
            })
            .to_string(),
        )
        .unwrap();
        file.signature.value =
            STANDARD.encode(root.sign(file.signed_message().as_bytes()).to_bytes());
        (file, root.verifying_key())
    }

    #[test]
    fn verifies_keys_in_root_signature_expiry_and_serial_order() {
        let (file, root) = signed_list();
        let expired = EXPIRED.parse().unwrap();
        let fresh = EXPIRES.parse().unwrap();
        let mut tampered = file.clone();
        tampered.serial = 6;
        let error =
            |keys: &KeysFile, root, now| keys.verify(root, now, Some(8)).unwrap_err().to_string();
        assert_eq!(
            error(&tampered, None, expired),
            "no pinned root key matches the registry keys signature"
        );
        assert_eq!(
            error(&tampered, Some(&root), expired),
            "invalid registry root signature"
        );
        assert_eq!(
            error(&file, Some(&root), expired),
            "registry keys expired at 2026-06-01T00:00:00Z"
        );
        assert_eq!(
            error(&file, Some(&root), fresh),
            "registry keys serial 7 is older than previously seen serial 8"
        );
        assert!(file.verify(Some(&root), fresh, Some(7)).is_ok());
    }

    #[test]
    fn decodes_only_canonical_strong_public_keys() {
        let (_, root) = signed_list();
        let canonical = STANDARD.encode(root.as_bytes());
        assert_eq!(decode_public_key(&canonical), Some(root));
        assert!(decode_public_key(&STANDARD.encode([3; 31])).is_none());
        assert!(decode_public_key(canonical.trim_end_matches('=')).is_none());
        let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut noncanonical = canonical.into_bytes();
        let last_digit = noncanonical.len() - 2;
        let index = alphabet
            .iter()
            .position(|&byte| byte == noncanonical[last_digit])
            .unwrap();
        noncanonical[last_digit] = alphabet[index + 1];
        assert!(decode_public_key(std::str::from_utf8(&noncanonical).unwrap()).is_none());
        let mut identity = [0; 32];
        identity[0] = 1;
        assert!(decode_public_key(&STANDARD.encode(identity)).is_none());
    }

    #[test]
    fn rejects_a_signature_with_a_noncanonical_scalar() {
        let (file, root) = signed_list();
        let message = file.signed_message();
        assert!(verifies_signature(&root, &file.signature.value, &message));
        // Adding the Ed25519 subgroup order preserves the scalar modulo that order.
        const ORDER: [u8; 32] = [
            0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9,
            0xde, 0x14, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x10,
        ];
        let mut bytes = STANDARD.decode(file.signature.value).unwrap();
        let mut carry = false;
        for (byte, order) in bytes[32..].iter_mut().zip(ORDER) {
            let (sum, first_carry) = byte.overflowing_add(order);
            let (sum, second_carry) = sum.overflowing_add(u8::from(carry));
            *byte = sum;
            carry = first_carry || second_carry;
        }
        assert!(!carry);
        assert!(!verifies_signature(
            &root,
            &STANDARD.encode(bytes),
            &message
        ));
    }
}
