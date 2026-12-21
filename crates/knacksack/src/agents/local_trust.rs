//! Machine-local confirmation of lock approvals.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use knacksack_index::{
    Agent,
    executable::{
        PartSource,
        applicability::{Runs, runs},
    },
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{checksum::Checksum, lock::Approval, source::SourceId};

use super::{
    AdapterError, ApprovedTrust, PartId,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hook: Option<HookHistory>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct HookHistory {
    id: String,
    checksum: Checksum,
}

impl LocalTrust {
    /// Whether this machine has confirmed any executable part from this exact source.
    pub(crate) fn source_confirmed(&self, source: &SourceId) -> bool {
        self.records
            .approvals
            .iter()
            .any(|record| record.source == source.as_str())
    }

    /// Load the machine's approval records. A corrupt file fails closed.
    pub fn open(state_dir: &Path) -> Result<Self, AdapterError> {
        let directory = state_dir.join("trust");
        let records = read_records(&directory.join(FILE_NAME))?;
        Ok(Self { directory, records })
    }

    /// Decide whether a lock approval requires confirmation on this machine.
    ///
    /// The key binds the package and source to the approval's identity and digests.
    /// Change this method alone to relax the local rule.
    pub fn local_approval_required(
        &self,
        package: &str,
        source: &SourceId,
        approval: &Approval,
        agent: Agent,
        part_source: PartSource,
    ) -> bool {
        if runs(agent, part_source) != Runs::Yes {
            return false;
        }
        let key = approval_key(package, source, approval);
        self.records
            .approvals
            .iter()
            .all(|record| record.key != key)
    }

    /// Enforce local confirmation for one already verified lock approval.
    pub fn require_confirmation(
        &self,
        package: &str,
        source: &SourceId,
        approval: &Approval,
        agent: Agent,
        part: &PartId,
    ) -> Result<(), AdapterError> {
        if self.local_approval_required(package, source, approval, agent, part.source) {
            return Err(AdapterError::LocalApprovalRequired {
                package: package.into(),
                part: part.clone(),
            });
        }
        Ok(())
    }

    /// Record a user's explicit confirmation of this exact hook and store tree.
    pub fn confirm_hook(&mut self, approved: &ApprovedTrust) -> Result<(), AdapterError> {
        self.persist_hook_confirmation(approved)
    }

    /// Resume a confirmation authorized by the scope's in-flight grant evidence.
    pub(crate) fn resume_hook(&mut self, approved: &ApprovedTrust) -> Result<(), AdapterError> {
        let (package, _) = approved
            .item
            .plugin_key
            .split_once('@')
            .expect("validated plugin key");
        if self.hook_confirmation_required(
            package,
            &approved.source,
            &approved.approval,
            &approved.item.store_checksum,
        ) {
            self.persist_hook_confirmation(approved)?;
        } else {
            approved
                .freshly_confirmed
                .replace(Some(self.directory.clone()));
        }
        Ok(())
    }

    fn persist_hook_confirmation(&mut self, approved: &ApprovedTrust) -> Result<(), AdapterError> {
        let (package, _) = approved
            .item
            .plugin_key
            .split_once('@')
            .expect("validated plugin key");
        self.record_key(
            package,
            &approved.source,
            hook_key(
                package,
                &approved.source,
                &approved.approval,
                &approved.item.store_checksum,
            ),
            Some(HookHistory {
                id: approved.approval.id.clone(),
                checksum: approved.item.store_checksum.clone(),
            }),
        )?;
        approved
            .freshly_confirmed
            .replace(Some(self.directory.clone()));
        Ok(())
    }

    /// Distinguish a first Codex confirmation from a change to previously accepted contents.
    pub(crate) fn confirmed_earlier_hook(
        &self,
        package: &str,
        source: &SourceId,
        approval: &Approval,
        checksum: &Checksum,
    ) -> bool {
        self.records.approvals.iter().any(|record| {
            record.package == package
                && record.source == source.as_str()
                && record
                    .hook
                    .as_ref()
                    .is_some_and(|hook| hook.id == approval.id && &hook.checksum != checksum)
        })
    }

    /// Check whether this exact hook and store checksum have been confirmed locally.
    pub fn hook_confirmation_required(
        &self,
        package: &str,
        source: &SourceId,
        approval: &Approval,
        store_checksum: &Checksum,
    ) -> bool {
        let key = hook_key(package, source, approval, store_checksum);
        self.records
            .approvals
            .iter()
            .all(|record| record.key != key)
    }

    pub(super) fn require_hook_confirmation(
        &self,
        package: &str,
        approved: &ApprovedTrust,
        reprompt: bool,
    ) -> Result<(), AdapterError> {
        if (reprompt && approved.freshly_confirmed.borrow().as_deref() != Some(&self.directory))
            || self.hook_confirmation_required(
                package,
                &approved.source,
                &approved.approval,
                &approved.item.store_checksum,
            )
        {
            return Err(AdapterError::LocalApprovalRequired {
                package: package.into(),
                part: approved.item.hook.clone(),
            });
        }
        Ok(())
    }

    /// Persist a local confirmation after the caller has obtained it.
    pub fn record(
        &mut self,
        package: &str,
        source: &SourceId,
        approval: &Approval,
    ) -> Result<(), AdapterError> {
        self.record_key(
            package,
            source,
            approval_key(package, source, approval),
            None,
        )
    }

    fn record_key(
        &mut self,
        package: &str,
        source: &SourceId,
        key: String,
        hook: Option<HookHistory>,
    ) -> Result<(), AdapterError> {
        if !knacksack_index::names::validate_package_name(package) {
            return Err(AdapterError::Conflict {
                message: format!("invalid package name {package:?}"),
            });
        }
        let _lock = ScopeLock::acquire(&self.directory, Duration::from_secs(30))?;
        let path = self.directory.join(FILE_NAME);
        let mut records = read_records(&path)?;
        let changed = if let Some(record) = records
            .approvals
            .iter_mut()
            .find(|record| record.key == key)
        {
            if record.hook.is_none() && hook.is_some() {
                record.hook = hook;
                true
            } else {
                false
            }
        } else {
            records.approvals.push(Record {
                key,
                package: package.into(),
                source: source.to_string(),
                confirmed_secs: timestamp(SystemTime::now()),
                hook,
            });
            records
                .approvals
                .sort_by(|left, right| left.key.cmp(&right.key));
            true
        };
        if changed {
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

fn hook_key(
    package: &str,
    source: &SourceId,
    approval: &Approval,
    store_checksum: &Checksum,
) -> String {
    let mut hash = Sha256::new();
    hash.update(b"knacksack-codex-hook-confirmation-v1\0");
    hash_field(&mut hash, &approval_key(package, source, approval));
    hash_field(&mut hash, &store_checksum.to_string());
    format!("{:x}", hash.finalize())
}

// Use a NUL-terminated domain tag followed by length-prefixed UTF-8 strings.
fn approval_key(package: &str, source: &SourceId, approval: &Approval) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"knacksack-local-approval-v2\0");
    hash_field(&mut hasher, package);
    hash_field(&mut hasher, source.as_str());
    hash_field(&mut hasher, approval.kind.as_str());
    hash_field(&mut hasher, &approval.id);
    hash_field(&mut hasher, &approval.digest.to_string());
    hash_field(&mut hasher, &approval.powers.to_string());
    format!("{:x}", hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lock::ApprovalKind;

    fn approval() -> Approval {
        Approval {
            kind: ApprovalKind::Hook,
            id: "hooks/hooks.json:session_start:0:0".into(),
            digest: format!("sha256:{}", "1".repeat(64)).parse().unwrap(),
            powers: format!("sha256:{}", "2".repeat(64)).parse().unwrap(),
        }
    }

    #[test]
    fn hook_query_and_enforcement_share_the_checksum_bound_record() {
        use crate::agents::TrustItem;
        let dir = tempfile::tempdir().unwrap();
        let source = SourceId::path("fixture").unwrap();
        let approval = approval();
        let mut local = LocalTrust::open(dir.path()).unwrap();
        let make = |byte: &str| ApprovedTrust {
            item: TrustItem {
                plugin_key: "demo@ks-global".into(),
                hook: PartId {
                    kind: approval.kind,
                    source: PartSource::PluginHook,
                    id: approval.id.clone(),
                },
                command: "true".into(),
                store_checksum: format!("sha256:{}", byte.repeat(64)).parse().unwrap(),
                needs_reprompt: false,
            },
            approval: approval.clone(),
            source: source.clone(),
            freshly_confirmed: Default::default(),
        };
        let old = make("a");
        let changed = make("b");
        let check = |local: &LocalTrust, item: &ApprovedTrust, required: bool| {
            assert_eq!(
                local.hook_confirmation_required(
                    "demo",
                    &source,
                    &approval,
                    &item.item.store_checksum
                ),
                required
            );
            assert_eq!(
                local
                    .require_hook_confirmation("demo", item, false)
                    .is_err(),
                required
            );
        };
        check(&local, &old, true);
        check(&local, &changed, true);
        local.confirm_hook(&old).unwrap();
        check(&local, &old, false);
        check(&local, &changed, true);
        local.confirm_hook(&changed).unwrap();
        check(&local, &old, false);
        check(&local, &changed, false);
    }

    #[test]
    fn records_only_the_confirmed_approval_and_preserves_concurrent_updates() {
        let dir = tempfile::tempdir().unwrap();
        let source = SourceId::path("fixture").unwrap();
        let first = approval();
        let second = Approval {
            kind: ApprovalKind::Mcp,
            ..first.clone()
        };
        let mut a = LocalTrust::open(dir.path()).unwrap();
        let mut b = LocalTrust::open(dir.path()).unwrap();
        assert!(a.local_approval_required(
            "demo",
            &source,
            &first,
            Agent::Claude,
            PartSource::PluginHook
        ));
        a.record("demo", &source, &first).unwrap();
        b.record("demo", &source, &second).unwrap();
        let persisted = LocalTrust::open(dir.path()).unwrap();
        assert!(!persisted.local_approval_required(
            "demo",
            &source,
            &first,
            Agent::Claude,
            PartSource::PluginHook
        ));
        assert!(!persisted.local_approval_required(
            "demo",
            &source,
            &second,
            Agent::Claude,
            PartSource::Mcp
        ));
        let changed = Approval {
            powers: first.digest.clone(),
            ..first
        };
        assert!(persisted.local_approval_required(
            "demo",
            &source,
            &changed,
            Agent::Claude,
            PartSource::PluginHook
        ));
    }

    #[test]
    fn confirmation_requires_the_same_package_and_source() {
        let state = tempfile::tempdir().unwrap();
        let source = SourceId::path("fixture").unwrap();
        let other_source = SourceId::path("other").unwrap();
        let approval = approval();
        let mut trust = LocalTrust::open(state.path()).unwrap();
        assert!(!trust.source_confirmed(&source));
        trust.record("one", &source, &approval).unwrap();
        let trust = LocalTrust::open(state.path()).unwrap();
        assert!(trust.source_confirmed(&source));
        assert!(!trust.source_confirmed(&other_source));
        assert!(!trust.local_approval_required(
            "one",
            &source,
            &approval,
            Agent::Claude,
            PartSource::PluginHook
        ));
        assert!(trust.local_approval_required(
            "two",
            &source,
            &approval,
            Agent::Claude,
            PartSource::PluginHook
        ));
        assert!(trust.local_approval_required(
            "one",
            &other_source,
            &approval,
            Agent::Claude,
            PartSource::PluginHook
        ));
    }

    #[test]
    fn corruption_is_an_error_and_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let mut trust = LocalTrust::open(dir.path()).unwrap();
        let path = dir.path().join("trust/local-approvals.json");
        std::fs::create_dir(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{").unwrap();
        assert!(
            LocalTrust::open(dir.path())
                .unwrap_err()
                .to_string()
                .contains("local-approvals.json")
        );
        assert!(
            trust
                .record("demo", &SourceId::path("fixture").unwrap(), &approval())
                .is_err()
        );
        assert_eq!(std::fs::read_to_string(path).unwrap(), "{");
    }

    #[test]
    fn invalid_package_cannot_create_an_unreadable_record() {
        let dir = tempfile::tempdir().unwrap();
        let mut trust = LocalTrust::open(dir.path()).unwrap();
        let source = SourceId::path("fixture").unwrap();
        assert!(trust.record("bad@name", &source, &approval()).is_err());
        assert!(LocalTrust::open(dir.path()).is_ok());
    }
}
