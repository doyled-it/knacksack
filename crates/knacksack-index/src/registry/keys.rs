use std::{collections::BTreeMap, fmt::Write};

use serde::Deserialize;

use super::{RegistryError, Signature, Timestamp, strict};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct KeysFile {
    pub serial: u64,
    pub expires_at: Timestamp,
    pub signature: Signature,
    keys: BTreeMap<String, OnlineKey>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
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

    pub fn key_ids(&self) -> impl Iterator<Item = &str> {
        self.keys.keys().map(String::as_str)
    }

    pub fn key(&self, key_id: &str) -> Option<&OnlineKey> {
        self.keys.get(key_id)
    }

    pub fn key_valid_at(&self, key_id: &str, time: Timestamp) -> bool {
        self.key(key_id)
            .is_some_and(|key| key.not_before <= time && time <= key.not_after)
    }
}
