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
