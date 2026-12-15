use std::{
    collections::BTreeMap,
    str,
    sync::atomic::{AtomicBool, AtomicU8, Ordering},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signature as EdSignature, VerifyingKey};
use knacksack_index::registry::{
    KeysFile, Meta, PackageFile, PackageKey, ShortNameHint, Signature, Snapshot, Timestamp,
    YankKind,
};
use semver::Version;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{
    auth::Proof,
    config::ServiceConfig,
    store::{Etag, Expect, Store, StoreError},
    traits::{Clock, ServiceError, Signer, Status},
    verify::{Verified, publish_event},
};

const PACKAGES: &str = "v1/p/";
const HINTS: &str = "v1/s/";
const KEYS: &str = "v1/keys.json";
const SNAPSHOT: &str = "v1/snapshot.json";
const META: &str = "v1/meta.json";
type Object = (Vec<u8>, Etag);
const CONSISTENCY_UNCHECKED: u8 = 0;
const CONSISTENCY_VALID: u8 = 1;
const CONSISTENCY_INVALID: u8 = 2;
const TAKEDOWN_HEADROOM_BYTES: usize = 8 * 1024;

/// The adapter keeps one writer for the index. Public files use conditional
/// writes, and meta is the last write of every successful update.
pub struct IndexWriter<S, G, C> {
    store: S,
    signer: G,
    clock: C,
    ttl_hours: u64,
    max_package_file_bytes: usize,
    root_keys: BTreeMap<String, String>,
    busy: AtomicBool,
    consistency: AtomicU8,
    frozen: AtomicBool,
}

impl<S: Store, G: Signer, C: Clock> IndexWriter<S, G, C> {
    pub fn new(store: S, signer: G, clock: C, ttl_hours: u64) -> Self {
        Self {
            store,
            signer,
            clock,
            ttl_hours,
            max_package_file_bytes: ServiceConfig::default().max_package_file_bytes,
            root_keys: BTreeMap::new(),
            busy: AtomicBool::new(false),
            consistency: AtomicU8::new(CONSISTENCY_UNCHECKED),
            frozen: AtomicBool::new(false),
        }
    }

    /// Inspect the store on startup. A corrupt store opens frozen for operator repair.
    pub async fn open(store: S, signer: G, clock: C, cfg: &ServiceConfig) -> Self {
        let writer = Self::new(store, signer, clock, cfg.meta_ttl_hours).with_config(cfg);
        let _ = writer.check_consistency().await;
        writer
    }

    pub(crate) fn with_config(mut self, cfg: &ServiceConfig) -> Self {
        self.ttl_hours = cfg.meta_ttl_hours;
        self.max_package_file_bytes = cfg.max_package_file_bytes;
        self.root_keys.clone_from(&cfg.root_keys);
        self
    }

    pub fn last_consistency(&self) -> &'static str {
        match self.consistency.load(Ordering::Acquire) {
            CONSISTENCY_VALID => "consistent",
            CONSISTENCY_INVALID => "inconsistent",
            _ => "unchecked",
        }
    }

    pub fn store(&self) -> &S {
        &self.store
    }

    pub fn now(&self) -> Timestamp {
        self.clock.now()
    }

    pub fn is_frozen(&self) -> bool {
        self.frozen.load(Ordering::Acquire)
    }

    pub async fn package_keys(&self) -> Result<Vec<PackageKey>, ServiceError> {
        self.store
            .list(PACKAGES)
            .await
            .iter()
            .map(|path| key_from_path(path).ok_or_else(|| self.freeze()))
            .collect()
    }

    pub async fn package(&self, key: &PackageKey) -> Result<Option<PackageFile>, ServiceError> {
        let path = package_path(key)?;
        self.store
            .get(&path)
            .await
            .map(|(bytes, _)| self.parse_package(key, &bytes))
            .transpose()
    }

    pub async fn publish(&self, verified: &Verified, proof: &Proof) -> Result<(), ServiceError> {
        self.ensure_writable()?;
        let repo = format!("git+https://github.com/{}", proof.repo);
        if verified.key.owner != proof.owner
            || proof.owner_id == 0
            || proof.repo_id == 0
            || verified.record.publisher != proof.method
            || verified.record.source.as_str().split('?').next() != Some(&repo)
        {
            return Err(forbidden_identity());
        }
        self.change(&verified.key, Event::Publish(verified, proof))
            .await
    }

    pub(crate) async fn check_publish_capacity(
        &self,
        verified: &Verified,
        proof: &Proof,
    ) -> Result<(), ServiceError> {
        let _guard = self.begin_write()?;
        let head = self.head_for_write().await?;
        self.prepare_package_write(
            &head.snapshot,
            &verified.key,
            Event::Publish(verified, proof),
            self.now(),
        )
        .await?;
        Ok(())
    }

    pub async fn yank(
        &self,
        key: &PackageKey,
        version: &Version,
        reason: &str,
        proof: &Proof,
    ) -> Result<(), ServiceError> {
        self.change(key, Event::Yank(version, reason, Some(proof)))
            .await
    }

    pub async fn unyank(
        &self,
        key: &PackageKey,
        version: &Version,
        proof: &Proof,
    ) -> Result<(), ServiceError> {
        self.change(key, Event::Unyank(version, proof)).await
    }

    pub async fn malware_yank(
        &self,
        key: &PackageKey,
        version: &Version,
        reason: &str,
    ) -> Result<(), ServiceError> {
        self.change(key, Event::Yank(version, reason, None)).await
    }

    pub async fn delist(&self, key: &PackageKey, reason: &str) -> Result<(), ServiceError> {
        self.change(key, Event::Delist(reason)).await
    }

    pub async fn transfer(
        &self,
        key: &PackageKey,
        owner_id: u64,
        repo_id: u64,
        reason: &str,
    ) -> Result<(), ServiceError> {
        self.change(key, Event::Transfer(owner_id, repo_id, reason))
            .await
    }

    pub async fn redact(&self, path: &str, bytes: &[u8]) -> Result<(), ServiceError> {
        self.ensure_writable()?;
        let key = key_from_path(path).ok_or_else(|| {
            ServiceError::new(
                "invalid_package_path",
                Status::BadRequest,
                "redaction requires a registry package path",
            )
        })?;
        self.change(&key, Event::Redact(bytes)).await
    }

    pub async fn resign(&self) -> Result<(), ServiceError> {
        let _guard = self.begin_write()?;
        self.inspect_consistency().await?;
        let now = self.now();
        let head = self.head().await?;
        self.apply(head, Vec::new(), now).await
    }

    pub async fn check_consistency(&self) -> Result<(), ServiceError> {
        let _guard = self.enter()?;
        self.inspect_consistency().await
    }

    pub async fn unfreeze(&self) -> Result<(), ServiceError> {
        let _guard = self.enter()?;
        self.inspect_consistency().await?;
        self.frozen.store(false, Ordering::Release);
        Ok(())
    }

    async fn change(&self, key: &PackageKey, event: Event<'_>) -> Result<(), ServiceError> {
        let _guard = self.begin_write()?;
        let head = self.head_for_write().await?;
        let now = self.now();
        let (package_write, new_file) = self
            .prepare_package_write(&head.snapshot, key, event, now)
            .await?;
        let hint_path = format!("{HINTS}{}.json", key.name);
        let old_hint = self.read_indexed(&head.snapshot, &hint_path).await?;
        let mut candidates = if let Some((bytes, _)) = &old_hint {
            self.parse_hint(&key.name, bytes)?.candidates
        } else {
            Vec::new()
        };
        candidates.retain(|candidate| candidate != key);
        if !new_file.delisted && !new_file.versions.is_empty() {
            candidates.push(key.clone());
        }
        candidates.sort();
        let hint = json!({
            "v": 1, "short": key.name,
            "candidates": candidates.iter().map(|key| json!({"owner": key.owner, "name": key.name})).collect::<Vec<_>>()
        }).to_string().into_bytes();
        self.apply(
            head,
            vec![package_write, Write::new(hint_path, old_hint, hint)],
            now,
        )
        .await
    }

    async fn head_for_write(&self) -> Result<Head, ServiceError> {
        if self.consistency.load(Ordering::Acquire) == CONSISTENCY_UNCHECKED {
            self.inspect_consistency().await?;
        }
        self.head().await
    }

    async fn prepare_package_write(
        &self,
        snapshot: &Snapshot,
        key: &PackageKey,
        event: Event<'_>,
        now: Timestamp,
    ) -> Result<(Write, PackageFile), ServiceError> {
        let path = package_path(key)?;
        let old = self.read_indexed(snapshot, &path).await?;
        let file = old
            .as_ref()
            .map(|(bytes, _)| self.parse_package(key, bytes))
            .transpose()?;
        let is_redaction = matches!(event, Event::Redact(_));
        let limit = match event {
            Event::Yank(_, _, None) | Event::Delist(_) | Event::Transfer(..) => None,
            Event::Redact(_) => Some(self.max_package_file_bytes),
            _ => Some(
                self.max_package_file_bytes
                    .saturating_sub(TAKEDOWN_HEADROOM_BYTES),
            ),
        };
        let bytes = event.apply(
            key,
            file.as_ref(),
            old.as_ref().map(|object| object.0.as_slice()),
            now,
        )?;
        if limit.is_some_and(|limit| bytes.len() > limit) {
            return Err(ServiceError::new(
                "package_file_too_large",
                Status::Unprocessable,
                "registry package file exceeds its configured byte limit",
            ));
        }
        if is_redaction {
            check_redaction(
                &old.as_ref()
                    .expect("redaction requires an existing package file")
                    .0,
                &bytes,
            )?;
        }
        let new_file = parse_package(key, &bytes).map_err(|error| {
            ServiceError::new("invalid_package_event", Status::Unprocessable, error)
        })?;

        Ok((Write::new(path, old, bytes), new_file))
    }

    fn enter(&self) -> Result<Gate<'_>, ServiceError> {
        Gate::acquire(&self.busy, "index_busy")
    }

    fn begin_write(&self) -> Result<Gate<'_>, ServiceError> {
        let gate = self.enter()?;
        self.ensure_writable()?;
        Ok(gate)
    }

    pub(crate) fn ensure_writable(&self) -> Result<(), ServiceError> {
        if self.is_frozen() {
            return Err(unavailable(
                "index_frozen",
                "registry index is frozen for repair",
            ));
        }
        Ok(())
    }

    fn freeze(&self) -> ServiceError {
        self.frozen.store(true, Ordering::Release);
        self.consistency
            .store(CONSISTENCY_INVALID, Ordering::Release);
        unavailable(
            "index_inconsistent",
            "registry index files disagree with their snapshot",
        )
    }

    async fn head(&self) -> Result<Head, ServiceError> {
        let snapshot = self.store.get(SNAPSHOT).await;
        let meta = self.store.get(META).await;
        let (index, record) = match (&snapshot, &meta) {
            (None, None) => (
                Snapshot::parse(r#"{"v":1,"files":{}}"#).expect("empty v1 snapshot"),
                None,
            ),
            (Some((bytes, _)), Some((metadata, _))) => {
                let parsed = str::from_utf8(bytes)
                    .ok()
                    .and_then(|text| Snapshot::parse(text).ok())
                    .ok_or_else(|| self.freeze())?;
                let record = str::from_utf8(metadata)
                    .ok()
                    .and_then(|text| Meta::parse(text).ok())
                    .ok_or_else(|| self.freeze())?;
                if record.snapshot_digest.to_string()
                    != format!("sha256:{:x}", Sha256::digest(bytes))
                {
                    return Err(self.freeze());
                }
                (parsed, Some(record))
            }
            _ => return Err(self.freeze()),
        };
        Ok(Head {
            snapshot: index,
            old_snapshot: snapshot,
            previous: record,
            old_meta: meta,
        })
    }

    async fn inspect_consistency(&self) -> Result<(), ServiceError> {
        let head = self.head().await?;
        let mut rebuilt = Snapshot::parse(r#"{"v":1,"files":{}}"#).expect("empty v1 snapshot");
        let mut paths = self.store.list(PACKAGES).await;
        paths.extend(self.store.list(HINTS).await);
        for path in paths {
            let (bytes, _) = self
                .read_indexed(&head.snapshot, &path)
                .await?
                .ok_or_else(|| self.freeze())?;
            if let Some(key) = key_from_path(&path) {
                self.parse_package(&key, &bytes)?;
            } else if let Some(short) = path
                .strip_prefix(HINTS)
                .and_then(|name| name.strip_suffix(".json"))
            {
                self.parse_hint(short, &bytes)?;
            } else {
                return Err(self.freeze());
            }
            rebuilt
                .replace_file(&path, &bytes)
                .map_err(|_| self.freeze())?;
        }
        if rebuilt != head.snapshot {
            return Err(self.freeze());
        }
        self.consistency.store(CONSISTENCY_VALID, Ordering::Release);
        Ok(())
    }

    fn parse_package(&self, key: &PackageKey, bytes: &[u8]) -> Result<PackageFile, ServiceError> {
        parse_package(key, bytes).map_err(|_| self.freeze())
    }

    fn parse_hint(&self, short: &str, bytes: &[u8]) -> Result<ShortNameHint, ServiceError> {
        str::from_utf8(bytes)
            .ok()
            .and_then(|text| ShortNameHint::parse(text).ok())
            .filter(|hint| {
                hint.short == short && hint.candidates.iter().all(|key| key.name == short)
            })
            .ok_or_else(|| self.freeze())
    }

    async fn read_indexed(
        &self,
        snapshot: &Snapshot,
        path: &str,
    ) -> Result<Option<Object>, ServiceError> {
        let object = self.store.get(path).await;
        let valid = match &object {
            Some((bytes, _)) => snapshot.check_file(path, bytes).is_ok(),
            None => !snapshot.contains(path),
        };
        if !valid {
            return Err(self.freeze());
        }
        Ok(object)
    }

    async fn apply(
        &self,
        mut head: Head,
        mut writes: Vec<Write>,
        now: Timestamp,
    ) -> Result<(), ServiceError> {
        let keys = self
            .store
            .get(KEYS)
            .await
            .and_then(|(bytes, _)| {
                str::from_utf8(&bytes)
                    .ok()
                    .and_then(|text| KeysFile::parse(text).ok())
            })
            .ok_or_else(|| {
                unavailable(
                    "keys_unavailable",
                    "registry signing key list is unavailable or malformed",
                )
            })?;
        let key_id = self.signer.key_id();
        if now >= keys.expires_at {
            return Err(unavailable(
                "keys_expired",
                "the registry key list has expired",
            ));
        }
        if !self.root_keys.is_empty() {
            let valid = self
                .root_keys
                .get(&keys.signature.key_id)
                .and_then(|key| public_key(key))
                .zip(
                    STANDARD
                        .decode(&keys.signature.value)
                        .ok()
                        .and_then(|bytes| EdSignature::from_slice(&bytes).ok()),
                )
                .is_some_and(|(root, signature)| {
                    root.verify_strict(keys.signed_message().as_bytes(), &signature)
                        .is_ok()
                });
            if !valid {
                return Err(unavailable(
                    "invalid_keys_signature",
                    "registry key list is not signed by a configured root key",
                ));
            }
        }
        let public = keys
            .key(key_id)
            .filter(|_| keys.key_valid_at(key_id, now))
            .and_then(|key| public_key(&key.public))
            .ok_or_else(|| {
                unavailable(
                    "signing_key_unavailable",
                    "the active signing key is not valid in the registry key list",
                )
            })?;
        for write in &writes {
            head.snapshot
                .replace_file(&write.path, &write.bytes)
                .map_err(|_| self.freeze())?;
        }
        let (snapshot, snapshot_digest) =
            head.snapshot.canonical_bytes().map_err(|_| self.freeze())?;
        if head
            .previous
            .as_ref()
            .is_some_and(|previous| now < previous.generated_at)
        {
            return Err(unavailable(
                "invalid_index_time",
                "service time precedes the prior index generation",
            ));
        }
        let serial = head
            .previous
            .as_ref()
            .map_or(Some(1), |meta| meta.serial.checked_add(1))
            .ok_or_else(|| {
                unavailable(
                    "index_serial_exhausted",
                    "registry index serial is exhausted",
                )
            })?;
        let expires_at = index_expiry(now, self.ttl_hours)?;
        let mut meta = Meta {
            index_version: 1,
            serial,
            generated_at: now,
            expires_at,
            cooling_days: 7,
            min_client: "0.1.0".into(),
            snapshot_digest,
            signature: Signature {
                key_id: key_id.into(),
                value: String::new(),
            },
        };
        let message = meta.signed_message();
        let signature = self.signer.sign(message.as_bytes());
        if !EdSignature::from_slice(&signature)
            .ok()
            .is_some_and(|sig| public.verify_strict(message.as_bytes(), &sig).is_ok())
        {
            return Err(unavailable(
                "invalid_index_signature",
                "the signer does not match the listed public key",
            ));
        }
        meta.signature.value = STANDARD.encode(signature);
        let metadata = json!({
            "index_version": meta.index_version, "serial": meta.serial, "generated_at": now.to_string(),
            "expires_at": expires_at.to_string(), "cooling_days": meta.cooling_days, "min_client": meta.min_client,
            "snapshot_digest": meta.snapshot_digest, "signature": {"key_id": meta.signature.key_id, "value": meta.signature.value}
        }).to_string().into_bytes();
        writes.push(Write::new(
            SNAPSHOT.into(),
            head.old_snapshot,
            snapshot.into_bytes(),
        ));
        writes.push(Write::new(META.into(), head.old_meta, metadata));

        let mut dirty = Dirty {
            frozen: &self.frozen,
            active: false,
        };
        let mut retried = false;
        for write in &writes {
            if write.old.as_ref().is_some_and(|obj| obj.0 == write.bytes) {
                continue;
            }
            let previous = dirty.active;
            dirty.active = true;
            if self.put_retry(write, &mut retried).await.is_err() {
                dirty.active = previous;
                return Err(unavailable(
                    "index_cas_conflict",
                    "registry index changed during a conditional write",
                ));
            }
        }
        dirty.active = false;
        Ok(())
    }

    async fn put_retry(&self, write: &Write, retried: &mut bool) -> Result<Etag, StoreError> {
        match self
            .store
            .put(&write.path, &write.bytes, expected(write.old.as_ref()))
            .await
        {
            Err(StoreError::Conflict) if !*retried => {
                *retried = true;
                let current = self.store.get(&write.path).await;
                if current.as_ref().map(|(bytes, _)| bytes)
                    != write.old.as_ref().map(|(bytes, _)| bytes)
                {
                    return Err(StoreError::Conflict);
                }
                self.store
                    .put(&write.path, &write.bytes, expected(current.as_ref()))
                    .await
            }
            result => result,
        }
    }
}

struct Head {
    snapshot: Snapshot,
    old_snapshot: Option<Object>,
    previous: Option<Meta>,
    old_meta: Option<Object>,
}

struct Write {
    path: String,
    old: Option<Object>,
    bytes: Vec<u8>,
}

impl Write {
    fn new(path: String, old: Option<Object>, bytes: Vec<u8>) -> Self {
        Self { path, old, bytes }
    }
}

fn expected(object: Option<&Object>) -> Expect {
    object.map_or(Expect::Absent, |(_, etag)| Expect::Etag(etag.clone()))
}

struct Dirty<'a> {
    frozen: &'a AtomicBool,
    active: bool,
}

impl Drop for Dirty<'_> {
    fn drop(&mut self) {
        if self.active {
            self.frozen.store(true, Ordering::Release);
        }
    }
}

pub(crate) struct Gate<'a>(&'a AtomicBool);

impl<'a> Gate<'a> {
    pub(crate) fn acquire(flag: &'a AtomicBool, kind: &'static str) -> Result<Self, ServiceError> {
        flag.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| Self(flag))
            .map_err(|_| unavailable(kind, "another registry write is in progress"))
    }
}

impl Drop for Gate<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

enum Event<'a> {
    Publish(&'a Verified, &'a Proof),
    Yank(&'a Version, &'a str, Option<&'a Proof>),
    Unyank(&'a Version, &'a Proof),
    Delist(&'a str),
    Transfer(u64, u64, &'a str),
    Redact(&'a [u8]),
}

impl Event<'_> {
    fn apply(
        self,
        key: &PackageKey,
        file: Option<&PackageFile>,
        old: Option<&[u8]>,
        now: Timestamp,
    ) -> Result<Vec<u8>, ServiceError> {
        let mut data = old.unwrap_or_default().to_vec();
        if let Self::Publish(verified, proof) = self {
            crate::text::check_record(&verified.record)?;
            if let Some(file) = file {
                authorize_package(file, proof)?;
                if file.version(&verified.record.version).is_some() {
                    return Err(ServiceError::new(
                        "version_already_published",
                        Status::Conflict,
                        "this package version is already published",
                    ));
                }
            } else {
                append(
                    &mut data,
                    json!({"v":1,"type":"identity","owner":key.owner,"name":key.name,"owner_id":proof.owner_id,"repo_id":proof.repo_id,"created_at":now.to_string()}),
                );
            }
            append(&mut data, publish_event(&verified.record, now));
            return Ok(data);
        }
        let file = file.ok_or_else(|| {
            ServiceError::new(
                "unknown_package",
                Status::Unprocessable,
                "package is absent from the registry",
            )
        })?;
        let at = now.to_string();
        if let Self::Yank(_, reason, _) | Self::Delist(reason) | Self::Transfer(_, _, reason) = self
        {
            check_reason(reason)?;
        }
        let line = match self {
            Self::Publish(..) => unreachable!(),
            Self::Yank(version, reason, proof) => {
                if let Some(proof) = proof {
                    authorize_package(file, proof)?;
                }
                json!({"v":1,"type":"yank","version":version,"kind":if proof.is_some() {"yank"} else {"malware"},"reason":reason,"at":at})
            }
            Self::Unyank(version, proof) => {
                authorize_package(file, proof)?;
                if file
                    .version(version)
                    .is_some_and(|state| state.yank == Some(YankKind::Malware))
                {
                    return Err(ServiceError::new(
                        "malware_yank",
                        Status::Forbidden,
                        "a malware yank cannot be reversed",
                    ));
                }
                json!({"v":1,"type":"unyank","version":version,"at":at})
            }
            Self::Delist(reason) => json!({"v":1,"type":"delist","reason":reason,"at":at}),
            Self::Transfer(owner_id, repo_id, reason) => {
                if owner_id == 0 || repo_id == 0 {
                    return Err(ServiceError::new(
                        "invalid_transfer",
                        Status::BadRequest,
                        "transfer requires nonzero GitHub IDs",
                    ));
                }
                json!({"v":1,"type":"transfer","owner_id":owner_id,"repo_id":repo_id,"reason":reason,"at":at})
            }
            Self::Redact(bytes) => return Ok(bytes.to_vec()),
        };
        append(&mut data, line);
        Ok(data)
    }
}

pub(crate) fn check_reason(reason: &str) -> Result<(), ServiceError> {
    crate::text::check_text(reason, "reason")?;
    if reason.chars().count() > 500 {
        return Err(ServiceError::new(
            "reason_too_long",
            Status::Unprocessable,
            "reason must be at most 500 characters",
        ));
    }
    Ok(())
}

fn check_redaction(old: &[u8], replacement: &[u8]) -> Result<(), ServiceError> {
    let invalid = || {
        ServiceError::new(
            "invalid_redaction",
            Status::Forbidden,
            "redaction may only change free text in existing registry events",
        )
    };
    let old = str::from_utf8(old).map_err(|_| invalid())?;
    let replacement = str::from_utf8(replacement).map_err(|_| invalid())?;
    let mut old_lines = old.lines();
    let mut replacement_lines = replacement.lines();
    loop {
        match (old_lines.next(), replacement_lines.next()) {
            (None, None) => return Ok(()),
            (Some(before), Some(after)) => {
                let mut before: Value = serde_json::from_str(before).map_err(|_| invalid())?;
                let mut after: Value = serde_json::from_str(after).map_err(|_| invalid())?;
                if let Some(reason) = after.get("reason").and_then(Value::as_str) {
                    check_reason(reason)?;
                }
                if after["type"] == "publish" {
                    crate::text::check_description(after["description"].as_str())?;
                    for flag in after["checks"]["flagged"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                    {
                        crate::text::check_text(flag, "registry flag")?;
                    }
                    for (section, property, field) in [
                        ("dependencies", "name", "dependency name"),
                        ("executables", "id", "executable ID"),
                    ] {
                        for id in after[section]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|entry| entry[property].as_str())
                        {
                            crate::text::check_entry_text(id, field)?;
                        }
                    }
                }
                remove_free_text(&mut before);
                remove_free_text(&mut after);
                if before != after {
                    return Err(invalid());
                }
            }
            _ => return Err(invalid()),
        }
    }
}

fn remove_free_text(line: &mut Value) {
    let Some(fields) = line.as_object_mut() else {
        return;
    };
    match fields.get("type").and_then(Value::as_str) {
        Some("publish") => {
            fields.remove("description");
            fields.remove("flagged");
            if let Some(checks) = fields.get_mut("checks").and_then(Value::as_object_mut) {
                checks.remove("flagged");
            }
        }
        Some("yank" | "transfer" | "delist") => {
            fields.remove("reason");
        }
        _ => {}
    }
}

fn append(bytes: &mut Vec<u8>, line: Value) {
    if !bytes.is_empty() && bytes.last() != Some(&b'\n') {
        bytes.push(b'\n');
    }
    bytes.extend_from_slice(line.to_string().as_bytes());
    bytes.push(b'\n');
}

pub(crate) fn authorize_package(file: &PackageFile, proof: &Proof) -> Result<(), ServiceError> {
    if file.key.owner != proof.owner || file.latest_ids() != (proof.owner_id, proof.repo_id) {
        return Err(forbidden_identity());
    }
    Ok(())
}

fn forbidden_identity() -> ServiceError {
    ServiceError::new(
        "package_identity_mismatch",
        Status::Forbidden,
        "publisher proof does not match the registry identity",
    )
}

fn key_from_path(path: &str) -> Option<PackageKey> {
    path.strip_prefix(PACKAGES)?
        .strip_suffix(".jsonl")?
        .parse()
        .ok()
}

fn package_path(key: &PackageKey) -> Result<String, ServiceError> {
    let text = key.to_string();
    if text.parse::<PackageKey>().ok().as_ref() != Some(key) {
        return Err(ServiceError::new(
            "invalid_package_key",
            Status::BadRequest,
            "expected a registry owner/package key",
        ));
    }
    Ok(format!("{PACKAGES}{text}.jsonl"))
}

fn parse_package(key: &PackageKey, bytes: &[u8]) -> Result<PackageFile, String> {
    let text = str::from_utf8(bytes).map_err(|_| "package file must use UTF-8")?;
    PackageFile::parse(key, text).map_err(|error| error.to_string())
}

pub(crate) fn public_key(value: &str) -> Option<VerifyingKey> {
    let bytes = STANDARD.decode(value).ok()?;
    VerifyingKey::from_bytes(&bytes.try_into().ok()?).ok()
}

pub(crate) fn index_expiry(now: Timestamp, hours: u64) -> Result<Timestamp, ServiceError> {
    hours
        .checked_mul(3600)
        .and_then(|seconds| now.checked_add_seconds(seconds))
        .ok_or_else(|| unavailable("invalid_index_time", "registry timestamp is out of range"))
}

pub(crate) fn unavailable(kind: &'static str, message: &'static str) -> ServiceError {
    ServiceError::new(kind, Status::Unavailable, message)
}

#[cfg(test)]
mod tests;
