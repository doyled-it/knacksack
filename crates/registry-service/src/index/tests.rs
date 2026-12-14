use super::*;
use crate::{
    store::MemoryStore,
    test_support::{TestClock, block_on, keys_fixture, sample_publish},
};

struct ConflictingStore {
    inner: MemoryStore,
    hint_conflicts: std::cell::Cell<usize>,
    written: std::cell::RefCell<Vec<String>>,
}

impl Store for ConflictingStore {
    async fn get(&self, path: &str) -> Option<(Vec<u8>, Etag)> {
        self.inner.get(path).await
    }

    async fn put(&self, path: &str, bytes: &[u8], expect: Expect) -> Result<Etag, StoreError> {
        if path.starts_with(HINTS) && self.hint_conflicts.get() != 0 {
            self.hint_conflicts.set(self.hint_conflicts.get() - 1);
            return Err(StoreError::Conflict);
        }
        let tag = self.inner.put(path, bytes, expect).await?;
        self.written.borrow_mut().push(path.to_owned());
        Ok(tag)
    }

    async fn list(&self, prefix: &str) -> Vec<String> {
        self.inner.list(prefix).await
    }
}

#[test]
fn retries_one_conflict_and_writes_meta_last() {
    block_on(async {
        let (keys, online, _) = keys_fixture();
        let store = ConflictingStore {
            inner: MemoryStore::default(),
            hint_conflicts: 1.into(),
            written: Default::default(),
        };
        store.inner.put(KEYS, &keys, Expect::Absent).await.unwrap();
        let writer = IndexWriter::new(store, online, TestClock::default(), 48);
        let (verified, proof) = sample_publish();
        writer.publish(&verified, &proof).await.unwrap();
        assert_eq!(
            *writer.store().written.borrow(),
            ["v1/p/team/demo.jsonl", "v1/s/demo.json", SNAPSHOT, META]
        );
        assert_eq!(writer.store().hint_conflicts.get(), 0);
        writer.check_consistency().await.unwrap();
    });
}

#[test]
fn freezes_after_a_second_conflict_leaves_a_partial_index() {
    block_on(async {
        let (keys, online, _) = keys_fixture();
        let store = ConflictingStore {
            inner: MemoryStore::default(),
            hint_conflicts: 2.into(),
            written: Default::default(),
        };
        store.inner.put(KEYS, &keys, Expect::Absent).await.unwrap();
        let writer = IndexWriter::new(store, online, TestClock::default(), 48);
        let (verified, proof) = sample_publish();
        assert_eq!(
            writer.publish(&verified, &proof).await.unwrap_err().kind,
            "index_cas_conflict"
        );
        assert_eq!(writer.store().get(META).await, None);
        assert_eq!(writer.resign().await.unwrap_err().kind, "index_frozen");
    });
}

#[test]
fn stored_index_round_trips_and_meta_is_signed_by_the_listed_key() {
    block_on(async {
        let store = MemoryStore::default();
        let (keys, online, root) = keys_fixture();
        store.put(KEYS, &keys, Expect::Absent).await.unwrap();
        let writer = IndexWriter::new(store, online, TestClock::default(), 48);
        let (verified, proof) = sample_publish();
        writer.publish(&verified, &proof).await.unwrap();
        writer.check_consistency().await.unwrap();
        let store = writer.store();
        let (blob, _) = store.get(META).await.unwrap();
        let meta = Meta::parse(str::from_utf8(&blob).unwrap()).unwrap();
        assert_eq!(meta.serial, 1);
        assert_eq!(meta.cooling_days, 7);
        assert_eq!(
            meta.expires_at.unix_seconds() - meta.generated_at.unix_seconds(),
            48 * 3600
        );
        let (bytes, _) = store.get(KEYS).await.unwrap();
        assert_eq!(bytes, keys);
        let keys = KeysFile::parse(str::from_utf8(&bytes).unwrap()).unwrap();
        let sig = |value: &str| {
            ed25519_dalek::Signature::from_slice(&STANDARD.decode(value).unwrap()).unwrap()
        };
        root.verify_strict(
            keys.signed_message().as_bytes(),
            &sig(&keys.signature.value),
        )
        .unwrap();
        let online = public_key(&keys.key(&meta.signature.key_id).unwrap().public).unwrap();
        online
            .verify_strict(
                meta.signed_message().as_bytes(),
                &sig(&meta.signature.value),
            )
            .unwrap();
        let mut tampered = meta.clone();
        tampered.min_client = "0.0.1".into();
        assert!(
            online
                .verify_strict(
                    tampered.signed_message().as_bytes(),
                    &sig(&meta.signature.value)
                )
                .is_err()
        );
        let (blob, _) = store.get(SNAPSHOT).await.unwrap();
        let snapshot = Snapshot::parse(str::from_utf8(&blob).unwrap()).unwrap();
        let path = "v1/p/team/demo.jsonl";
        let (package, _) = store.get(path).await.unwrap();
        snapshot.check_file(path, &package).unwrap();
        let package = PackageFile::parse(&verified.key, str::from_utf8(&package).unwrap()).unwrap();
        assert_eq!(package.latest_ids(), (11, 22));
        assert_eq!(
            package
                .versions
                .values()
                .next()
                .unwrap()
                .record
                .published_at,
            meta.generated_at
        );
        let (hint, _) = store.get("v1/s/demo.json").await.unwrap();
        snapshot.check_file("v1/s/demo.json", &hint).unwrap();
        assert_eq!(
            ShortNameHint::parse(str::from_utf8(&hint).unwrap())
                .unwrap()
                .candidates,
            [verified.key]
        );
        writer.resign().await.unwrap();
        let (blob, _) = store.get(META).await.unwrap();
        assert_eq!(
            Meta::parse(str::from_utf8(&blob).unwrap()).unwrap().serial,
            2
        );
    });
}

#[test]
fn index_rejects_unsafe_event_text_before_writing() {
    block_on(async {
        use knacksack_index::{
            ApprovalKind,
            registry::{DependencyRecord, ExecutableRecord},
        };
        let store = MemoryStore::default();
        let (keys, online, _) = keys_fixture();
        store.put(KEYS, &keys, Expect::Absent).await.unwrap();
        let writer = IndexWriter::new(store, online, TestClock::default(), 48);
        let (verified, proof) = sample_publish();
        for field in ["description", "flag", "dependency", "executable"] {
            let mut publish = verified.clone();
            let record = &mut publish.record;
            match field {
                "description" => record.description = Some("hidden\u{e0049}text".into()),
                "flag" => record.checks.flagged.push("unsafe\tflag".into()),
                "dependency" => record.dependencies.push(DependencyRecord {
                    name: "bad\x1bname".into(),
                    source: record.source.clone(),
                    req: "*".parse().unwrap(),
                }),
                "executable" => record.executables.push(ExecutableRecord {
                    kind: ApprovalKind::Hook,
                    id: "bad\nname".into(),
                    digest: record.checksum.clone(),
                    powers: record.checksum.clone(),
                    declared: Default::default(),
                }),
                _ => unreachable!(),
            }
            assert_eq!(
                writer.publish(&publish, &proof).await.unwrap_err().kind,
                "invalid_text",
                "{field}"
            );
            assert!(writer.store().get(META).await.is_none());
        }
        writer.publish(&verified, &proof).await.unwrap();
        assert_eq!(
            writer
                .yank(
                    &verified.key,
                    &verified.record.version,
                    "unsafe\u{85}reason",
                    &proof
                )
                .await
                .unwrap_err()
                .kind,
            "invalid_text",
        );
        assert_eq!(
            writer
                .delist(&verified.key, "unsafe\u{200f}reason")
                .await
                .unwrap_err()
                .kind,
            "invalid_text"
        );
        assert_eq!(
            writer
                .transfer(&verified.key, 3, 4, "unsafe\treason")
                .await
                .unwrap_err()
                .kind,
            "invalid_text"
        );
    });
}

#[test]
fn missing_signing_key_prevents_public_writes() {
    block_on(async {
        let store = MemoryStore::default();
        let (_, online, _) = keys_fixture();
        let writer = IndexWriter::new(store, online, TestClock::default(), 48);
        let (verified, proof) = sample_publish();
        assert_eq!(
            writer
                .publish(&verified, &proof)
                .await
                .unwrap_err()
                .http_status(),
            503
        );
        assert!(writer.store().list("v1/p/").await.is_empty());
        assert!(writer.store().get(META).await.is_none());
    });
}

#[test]
fn corrupted_index_stays_frozen_until_repaired_and_unfrozen() {
    block_on(async {
        let store = MemoryStore::default();
        let (keys, online, _) = keys_fixture();
        store.put(KEYS, &keys, Expect::Absent).await.unwrap();
        let writer = IndexWriter::new(store, online, TestClock::default(), 48);
        let (verified, proof) = sample_publish();
        writer.publish(&verified, &proof).await.unwrap();
        let path = "v1/p/team/demo.jsonl";
        let (original, _) = writer.store().get(path).await.unwrap();
        writer
            .store()
            .put(path, b"corrupt", Expect::Any)
            .await
            .unwrap();
        assert_eq!(
            writer.check_consistency().await.unwrap_err().kind,
            "index_inconsistent"
        );
        assert_eq!(writer.resign().await.unwrap_err().kind, "index_frozen");
        assert_eq!(
            writer.redact("invalid", b"").await.unwrap_err().kind,
            "index_frozen"
        );
        assert!(writer.unfreeze().await.is_err());
        writer
            .store()
            .put(path, &original, Expect::Any)
            .await
            .unwrap();
        assert_eq!(writer.resign().await.unwrap_err().kind, "index_frozen");
        writer.unfreeze().await.unwrap();
        writer.resign().await.unwrap();
    });
}

#[test]
fn writer_authorizes_both_yank_operations() {
    block_on(async {
        let (keys, online, _) = keys_fixture();
        let store = MemoryStore::default();
        store.put(KEYS, &keys, Expect::Absent).await.unwrap();
        let writer = IndexWriter::new(store, online, TestClock::default(), 48);
        let (verified, mut proof) = sample_publish();
        writer.publish(&verified, &proof).await.unwrap();
        writer
            .yank(&verified.key, &verified.record.version, "ordinary", &proof)
            .await
            .unwrap();
        proof.owner_id += 1;
        assert_eq!(
            writer
                .yank(
                    &verified.key,
                    &verified.record.version,
                    "wrong owner",
                    &proof
                )
                .await
                .unwrap_err()
                .kind,
            "package_identity_mismatch"
        );
        assert_eq!(
            writer
                .unyank(&verified.key, &verified.record.version, &proof)
                .await
                .unwrap_err()
                .kind,
            "package_identity_mismatch"
        );
    });
}

#[test]
fn open_checks_consistency_and_enforces_a_configured_package_cap() {
    block_on(async {
        let (keys, online, _) = keys_fixture();
        let store = MemoryStore::default();
        store.put(KEYS, &keys, Expect::Absent).await.unwrap();
        let cfg = crate::config::ServiceConfig {
            max_package_file_bytes: 8_192 + 1_000,
            ..Default::default()
        };
        let writer = IndexWriter::open(store, online, TestClock::default(), &cfg).await;
        assert_eq!(writer.last_consistency(), "consistent");
        let (verified, proof) = sample_publish();
        writer.publish(&verified, &proof).await.unwrap();
        let reason = "a".repeat(501);
        assert_eq!(
            writer
                .yank(&verified.key, &verified.record.version, &reason, &proof)
                .await
                .unwrap_err()
                .kind,
            "reason_too_long"
        );
        assert_eq!(
            writer
                .transfer(&verified.key, 2, 3, &reason)
                .await
                .unwrap_err()
                .kind,
            "reason_too_long"
        );
        assert_eq!(
            writer
                .delist(&verified.key, &reason)
                .await
                .unwrap_err()
                .kind,
            "reason_too_long"
        );
        let old = writer.store().get("v1/p/team/demo.jsonl").await.unwrap().0;
        assert_eq!(
            writer
                .yank(
                    &verified.key,
                    &verified.record.version,
                    &"a".repeat(500),
                    &proof
                )
                .await
                .unwrap_err()
                .kind,
            "package_file_too_large"
        );
        assert_eq!(
            writer.store().get("v1/p/team/demo.jsonl").await.unwrap().0,
            old
        );
    });
}

#[test]
fn reserves_headroom_for_owner_appends_and_exempts_operator_takedowns() {
    block_on(async {
        let (keys, online, _) = keys_fixture();
        let store = MemoryStore::default();
        store.put(KEYS, &keys, Expect::Absent).await.unwrap();
        let cap = 9_000;
        let cfg = crate::config::ServiceConfig {
            max_package_file_bytes: cap,
            ..Default::default()
        };
        let writer = IndexWriter::open(store, online, TestClock::default(), &cfg).await;
        let (mut verified, proof) = sample_publish();
        writer.publish(&verified, &proof).await.unwrap();
        let reason = "a".repeat(500);
        let path = "v1/p/team/demo.jsonl";
        while writer.store().get(path).await.unwrap().0.len() < cap - 400 {
            writer.delist(&verified.key, &reason).await.unwrap();
        }
        let version = verified.record.version.clone();
        for result in [
            writer.yank(&verified.key, &version, "owner", &proof).await,
            writer.unyank(&verified.key, &version, &proof).await,
        ] {
            assert_eq!(result.unwrap_err().kind, "package_file_too_large");
        }
        verified.record.version = "2.0.0".parse().unwrap();
        assert_eq!(
            writer.publish(&verified, &proof).await.unwrap_err().kind,
            "package_file_too_large"
        );
        writer
            .malware_yank(&verified.key, &version, &reason)
            .await
            .unwrap();
        writer.delist(&verified.key, &reason).await.unwrap();
        writer
            .transfer(&verified.key, 33, 44, &reason)
            .await
            .unwrap();
        assert!(writer.store().get(path).await.unwrap().0.len() > cap);
        writer.check_consistency().await.unwrap();
    });
}

#[test]
fn configured_roots_verify_keys_files_and_reject_expired_or_invalid_keys() {
    block_on(async {
        let (keys, online, root) = keys_fixture();
        let store = MemoryStore::default();
        store.put(KEYS, &keys, Expect::Absent).await.unwrap();
        let cfg = crate::config::ServiceConfig {
            root_keys: [("test-root".into(), STANDARD.encode(root.as_bytes()))].into(),
            ..Default::default()
        };
        let clock = TestClock::default();
        let writer = IndexWriter::open(store, online, clock.clone(), &cfg).await;
        writer.resign().await.unwrap();
        let mut changed: Value = serde_json::from_slice(&keys).unwrap();
        changed["serial"] = json!(2);
        writer
            .store()
            .put(KEYS, changed.to_string().as_bytes(), Expect::Any)
            .await
            .unwrap();
        assert_eq!(
            writer.resign().await.unwrap_err().kind,
            "invalid_keys_signature"
        );
        writer.store().put(KEYS, &keys, Expect::Any).await.unwrap();
        clock.set("2027-01-01T00:00:00Z".parse().unwrap());
        assert_eq!(writer.resign().await.unwrap_err().kind, "keys_expired");
    });
}

#[test]
fn open_freezes_an_inconsistent_store_before_the_first_request() {
    block_on(async {
        let (_, online, _) = keys_fixture();
        let store = MemoryStore::default();
        store
            .put("v1/p/team/demo.jsonl", b"untracked", Expect::Absent)
            .await
            .unwrap();
        let writer =
            IndexWriter::open(store, online, TestClock::default(), &Default::default()).await;
        assert!(writer.is_frozen());
        assert_eq!(writer.last_consistency(), "inconsistent");
    });
}

#[test]
fn redaction_preserves_order_identity_fields_and_all_non_text_event_data() {
    block_on(async {
        let (keys, online, _) = keys_fixture();
        let store = MemoryStore::default();
        store.put(KEYS, &keys, Expect::Absent).await.unwrap();
        let writer = IndexWriter::new(store, online, TestClock::default(), 48);
        let (verified, proof) = sample_publish();
        writer.publish(&verified, &proof).await.unwrap();
        writer
            .malware_yank(&verified.key, &verified.record.version, "malware")
            .await
            .unwrap();
        writer.delist(&verified.key, "delisted").await.unwrap();
        let path = "v1/p/team/demo.jsonl";
        let (original, _) = writer.store().get(path).await.unwrap();
        let lines: Vec<Value> = str::from_utf8(&original)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let encode = |lines: &[Value]| {
            lines
                .iter()
                .map(Value::to_string)
                .collect::<Vec<_>>()
                .join("\n")
        };
        for change in 0..10 {
            let mut modified = lines.clone();
            match change {
                0 => {
                    let mut injected = modified[1].clone();
                    injected["version"] = json!("2.0.0");
                    modified.push(injected);
                }
                1 => modified.truncate(1),
                2 => {
                    modified.remove(2);
                }
                3 => {
                    modified.remove(3);
                }
                4 => modified[0]["created_at"] = json!("2020-01-01T00:00:00Z"),
                5 => modified[1]["tag"] = json!("different"),
                6 => modified.swap(2, 3),
                7 => modified[1]["checks"]["manifest_valid"] = json!(false),
                8 => modified[2]["kind"] = json!("yank"),
                _ => modified[2]["at"] = json!("2020-01-02T00:00:00Z"),
            }
            assert_eq!(
                writer
                    .redact(path, encode(&modified).as_bytes())
                    .await
                    .unwrap_err()
                    .kind,
                "invalid_redaction",
                "case {change}"
            );
            assert_eq!(writer.store().get(path).await.unwrap().0, original);
        }
        let mut cleaned = lines;
        cleaned[1]["description"] = json!("clean");
        cleaned[1]["checks"]["flagged"] = json!(["clean flag"]);
        cleaned[2]["reason"] = json!("clean");
        writer
            .redact(path, encode(&cleaned).as_bytes())
            .await
            .unwrap();
    });
}
