use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::{RegistryError, Timestamp, check_version, strict};
use crate::checksum::Checksum;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct Meta {
    pub index_version: u64,
    pub serial: u64,
    pub generated_at: Timestamp,
    pub expires_at: Timestamp,
    pub cooling_days: u32,
    pub min_client: String,
    pub root_digest: Checksum,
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
        Ok(serde_json::from_value(value)?)
    }

    pub fn signed_message(&self) -> String {
        format!(
            "knacksack-index-v1\nserial={}\ngenerated_at={}\nexpires_at={}\ncooling_days={}\nroot_digest={}\n",
            self.serial, self.generated_at, self.expires_at, self.cooling_days, self.root_digest,
        )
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

pub fn root_digest(files: &[(String, Vec<u8>)]) -> Result<Checksum, RegistryError> {
    let mut ordered: Vec<_> = files.iter().collect();
    ordered.sort_unstable_by(|(left, _), (right, _)| left.as_bytes().cmp(right.as_bytes()));
    let mut hasher = Sha256::new();
    hasher.update(b"knacksack-index-root-v1\0");
    let mut previous = None;
    for (path, bytes) in ordered {
        let relative = path
            .strip_prefix("v1/p/")
            .or_else(|| path.strip_prefix("v1/s/"));
        if relative.is_none_or(|relative| {
            relative.contains(['\\', '\0', '\n', '\r'])
                || relative
                    .split('/')
                    .any(|part| matches!(part, "" | "." | ".."))
        }) {
            return Err(RegistryError::invalid(format!(
                "invalid registry index path {path:?}: expected a file under v1/p/ or v1/s/"
            )));
        }
        if previous == Some(path) {
            return Err(RegistryError::invalid(format!(
                "duplicate registry index path {path:?}"
            )));
        }
        previous = Some(path);
        hasher.update(path.as_bytes());
        hasher.update(b"\0");
        hasher.update(format!("{:x}\n", Sha256::digest(bytes)).as_bytes());
    }
    Ok(format!("sha256:{:x}", hasher.finalize())
        .parse()
        .expect("SHA-256 formats as a valid checksum"))
}
