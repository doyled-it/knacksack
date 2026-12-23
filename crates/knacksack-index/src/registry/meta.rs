use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::{
    KeysFile, RegistryError, Timestamp, check_version, decode_public_key, strict,
    verifies_signature,
};
use crate::checksum::Checksum;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct Meta {
    pub index_version: u64,
    pub serial: u64,
    pub generated_at: Timestamp,
    pub expires_at: Timestamp,
    pub cooling_days: u32,
    pub min_client: String,
    pub snapshot_digest: Checksum,
    pub signature: Signature,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct Signature {
    pub key_id: String,
    pub value: String,
}

impl Meta {
    pub fn parse(text: &str) -> Result<Self, RegistryError> {
        let value = strict::json(text)?;
        strict::check_version_field(&value, "index_version")?;
        let meta: Self = serde_json::from_value(value)?;
        if meta.min_client.contains(['\n', '\r']) {
            return Err(RegistryError::invalid(
                "minimum client version must occupy one signed line",
            ));
        }
        Ok(meta)
    }

    pub fn signed_message(&self) -> String {
        format!(
            "knacksack-index-v1\nserial={}\ngenerated_at={}\nexpires_at={}\ncooling_days={}\nmin_client={}\nsnapshot_digest={}\n",
            self.serial,
            self.generated_at,
            self.expires_at,
            self.cooling_days,
            self.min_client,
            self.snapshot_digest,
        )
    }

    /// Verify metadata against a key list already authenticated by the caller.
    pub fn verify(
        &self,
        keys: &KeysFile,
        now: Timestamp,
        highest_seen_serial: Option<u64>,
    ) -> Result<(), RegistryError> {
        let signer = &self.signature.key_id;
        let key = keys.key(signer).ok_or_else(|| {
            RegistryError::invalid("registry keys file does not list the metadata signing key")
        })?;
        if !keys.key_valid_at(signer, self.generated_at) {
            return Err(RegistryError::invalid(format!(
                "registry online key is not valid at {}",
                self.generated_at
            )));
        }
        let key = decode_public_key(&key.public)
            .ok_or_else(|| RegistryError::invalid("invalid registry online public key"))?;
        if !verifies_signature(&key, &self.signature.value, &self.signed_message()) {
            return Err(RegistryError::invalid(
                "invalid registry metadata signature",
            ));
        }
        self.check_fresh(now, highest_seen_serial)?;
        if self.expires_at < self.generated_at {
            return Err(RegistryError::invalid(
                "registry snapshot expires before it was generated",
            ));
        }
        Ok(())
    }

    pub fn minimum_client(&self) -> Result<Version, RegistryError> {
        Version::parse(&self.min_client)
            .map_err(|_| RegistryError::invalid("registry min_client is not a semantic version"))
    }

    /// Match the exact snapshot bytes served by the registry.
    pub fn matches_snapshot(&self, bytes: &[u8]) -> bool {
        Checksum::from_digest(Sha256::digest(bytes).into()) == self.snapshot_digest
    }

    pub fn check_fresh(
        &self,
        now: Timestamp,
        highest_seen_serial: Option<u64>,
    ) -> Result<(), RegistryError> {
        check_version(self.index_version)?;
        if now > self.expires_at {
            return Err(RegistryError::invalid(format!(
                "registry snapshot expired at {}",
                self.expires_at
            )));
        }
        if let Some(highest) = highest_seen_serial.filter(|&highest| self.serial < highest) {
            return Err(RegistryError::invalid(format!(
                "registry serial {} is older than previously seen serial {highest}",
                self.serial
            )));
        }
        if self.generated_at.unix_seconds() - now.unix_seconds() > 86_400 {
            return Err(RegistryError::invalid(
                "registry snapshot was generated more than one day ahead of the local clock",
            ));
        }
        Ok(())
    }
}
