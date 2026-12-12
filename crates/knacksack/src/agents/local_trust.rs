//! Machine-local confirmation of lock approvals.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{lock::Approval, source::SourceId};

use super::{
    AdapterError,
    marker::{hash_field, timestamp},
    state::{ScopeLock, write_json},
};

const FILE_NAME: &str = "local-approvals.json";

/// The approvals confirmed on this machine.
#[derive(Debug)]
pub struct LocalTrust {
    directory: PathBuf,
    records: Records,
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Records {
    approvals: Vec<Record>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Record {
    key: String,
    package: String,
    source: String,
    confirmed_secs: i64,
}

impl LocalTrust {
    /// Load the machine's approval records. A corrupt file fails closed.
    pub fn open(state_dir: &Path) -> Result<Self, AdapterError> {
        let directory = state_dir.join("trust");
        let records = read_records(&directory.join(FILE_NAME))?;
        Ok(Self { directory, records })
    }

    /// Decide whether a lock approval requires confirmation on this machine.
    ///
    /// Package and source are display metadata. The key follows the approval's
    /// identity and digests. Change this method alone to relax the local rule.
    pub fn local_approval_required(
        &self,
        _package: &str,
        _source: &SourceId,
        approval: &Approval,
    ) -> bool {
        let key = approval_key(approval);
        self.records
            .approvals
            .iter()
            .all(|record| record.key != key)
    }

    /// Persist a local confirmation after the caller has obtained it.
    pub fn record(
        &mut self,
        package: &str,
        source: &SourceId,
        approval: &Approval,
    ) -> Result<(), AdapterError> {
        if !knacksack_index::names::validate_package_name(package) {
            return Err(AdapterError::Conflict {
                message: format!("invalid package name {package:?}"),
            });
        }
        let _lock = ScopeLock::acquire(&self.directory, Duration::from_secs(30))?;
        let path = self.directory.join(FILE_NAME);
        let mut records = read_records(&path)?;
        let key = approval_key(approval);
        if records.approvals.iter().all(|record| record.key != key) {
            records.approvals.push(Record {
                key,
                package: package.into(),
                source: source.to_string(),
                confirmed_secs: timestamp(SystemTime::now()),
            });
            records
                .approvals
                .sort_by(|left, right| left.key.cmp(&right.key));
            write_json(&path, &records)?;
        }
        self.records = records;
        Ok(())
    }
}

fn read_records(path: &Path) -> Result<Records, AdapterError> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Records::default()),
        Err(error) => return Err(AdapterError::io(path, error)),
    };
    let invalid = |message| AdapterError::Unparsable {
        file: path.to_owned(),
        message,
    };
    let records: Records =
        serde_json::from_slice(&bytes).map_err(|error| invalid(error.to_string()))?;
    let mut keys = BTreeSet::new();
    for record in &records.approvals {
        let key = &record.key;
        if key.len() != 64
            || !key
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
            || !keys.insert(key)
            || !knacksack_index::names::validate_package_name(&record.package)
            || record.source.parse::<SourceId>().is_err()
        {
            return Err(invalid("invalid or duplicate local approval record".into()));
        }
    }
    Ok(records)
}

// Use a NUL-terminated domain tag, then four length-prefixed UTF-8 strings:
// the kind, id, canonical executable digest, and canonical powers digest.
fn approval_key(approval: &Approval) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"knacksack-local-approval-v1\0");
    hash_field(&mut hasher, approval.kind.as_str());
    hash_field(&mut hasher, &approval.id);
    hash_field(&mut hasher, &approval.digest.to_string());
    hash_field(&mut hasher, &approval.powers.to_string());
    format!("{:x}", hasher.finalize())
}
