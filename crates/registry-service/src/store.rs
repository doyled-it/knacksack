use std::{collections::BTreeMap, sync::Mutex};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Etag(pub String);

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Expect {
    Absent,
    Etag(Etag),
    Any,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StoreError {
    Conflict,
    /// The backend rejects the object key before attempting a write.
    InvalidKey,
}

#[allow(async_fn_in_trait)]
pub trait Store {
    async fn get(&self, path: &str) -> Option<(Vec<u8>, Etag)>;
    async fn put(&self, path: &str, bytes: &[u8], expect: Expect) -> Result<Etag, StoreError>;
    async fn list(&self, prefix: &str) -> Vec<String>;
}

#[derive(Default)]
pub struct MemoryStore {
    inner: Mutex<Objects>,
}

#[derive(Default)]
struct Objects {
    objects: BTreeMap<String, (Vec<u8>, Etag)>,
    generation: u128,
}

impl Store for MemoryStore {
    async fn get(&self, path: &str) -> Option<(Vec<u8>, Etag)> {
        self.inner
            .lock()
            .expect("memory store lock")
            .objects
            .get(path)
            .cloned()
    }

    async fn put(&self, path: &str, bytes: &[u8], expect: Expect) -> Result<Etag, StoreError> {
        let mut inner = self.inner.lock().expect("memory store lock");
        let actual = inner.objects.get(path).map(|(_, etag)| etag);
        let matched = match expect {
            Expect::Absent => actual.is_none(),
            Expect::Etag(expected) => actual == Some(&expected),
            Expect::Any => true,
        };
        if !matched {
            return Err(StoreError::Conflict);
        }
        inner.generation += 1;
        let tag = Etag(inner.generation.to_string());
        inner
            .objects
            .insert(path.into(), (bytes.to_vec(), tag.clone()));
        Ok(tag)
    }

    async fn list(&self, prefix: &str) -> Vec<String> {
        self.inner
            .lock()
            .expect("memory store lock")
            .objects
            .range(prefix.to_owned()..)
            .take_while(|(path, _)| path.starts_with(prefix))
            .map(|(path, _)| path.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::block_on;

    #[test]
    fn tests_absence_and_exact_etag_atomically() {
        block_on(async {
            let store = MemoryStore::default();
            let first = store.put("p/x", b"one", Expect::Absent).await.unwrap();
            assert_eq!(
                store.put("p/x", b"two", Expect::Absent).await,
                Err(StoreError::Conflict)
            );
            let second = store
                .put("p/x", b"two", Expect::Etag(first.clone()))
                .await
                .unwrap();
            assert_ne!(first, second);
            assert_eq!(
                store.put("p/x", b"three", Expect::Etag(first)).await,
                Err(StoreError::Conflict)
            );
            assert_eq!(store.get("p/x").await, Some((b"two".to_vec(), second)));
            assert_eq!(store.list("p/").await, ["p/x"]);
        });
    }
}
