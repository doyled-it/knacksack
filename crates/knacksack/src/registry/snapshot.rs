use std::collections::{BTreeMap, btree_map::Entry};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{RegistryError, VERSION, strict};
use crate::checksum::Checksum;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Snapshot {
    v: u64,
    files: BTreeMap<String, SnapshotFile>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct SnapshotFile {
    sha256: String,
    len: u64,
}

impl Snapshot {
    pub fn parse(text: &str) -> Result<Self, RegistryError> {
        let value = strict::json(text)?;
        strict::check_version_field(&value, "v")?;
        let snapshot: Self = serde_json::from_value(value)?;
        for (path, file) in &snapshot.files {
            check_path(path)?;
            if file.sha256.len() != 64
                || !file
                    .sha256
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            {
                return Err(RegistryError::invalid(format!(
                    "invalid snapshot SHA-256 for {path:?}"
                )));
            }
        }
        Ok(snapshot)
    }

    pub fn build(files: &[(String, Vec<u8>)]) -> Result<(String, Checksum), RegistryError> {
        let mut ordered = BTreeMap::new();
        for (path, bytes) in files {
            check_path(path)?;
            match ordered.entry(path.clone()) {
                Entry::Vacant(slot) => {
                    slot.insert(SnapshotFile {
                        sha256: format!("{:x}", Sha256::digest(bytes)),
                        len: bytes.len() as u64,
                    });
                }
                Entry::Occupied(_) => {
                    return Err(RegistryError::invalid(format!(
                        "duplicate registry index path {path:?}"
                    )));
                }
            }
        }
        let text = serde_json::to_string(&Self {
            v: VERSION,
            files: ordered,
        })?;
        let digest = format!("sha256:{:x}", Sha256::digest(text.as_bytes()))
            .parse()
            .expect("SHA-256 formats as a valid checksum");
        Ok((text, digest))
    }

    pub fn check_file(&self, path: &str, bytes: &[u8]) -> Result<(), RegistryError> {
        let file = self
            .files
            .get(path)
            .ok_or_else(|| RegistryError::SnapshotUnlisted { path: path.into() })?;
        if file.len != bytes.len() as u64 || file.sha256 != format!("{:x}", Sha256::digest(bytes)) {
            return Err(RegistryError::SnapshotMismatch { path: path.into() });
        }
        Ok(())
    }
}

fn check_path(path: &str) -> Result<(), RegistryError> {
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
    Ok(())
}
