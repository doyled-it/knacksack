use std::{
    cell::RefCell,
    collections::BTreeMap,
    future::Future,
    task::{Context, Poll, Waker},
};

use registry_service::store::{Etag, Expect, Store, StoreError};
use registry_worker::store::{ObjectBackend, ObjectPage, Precondition, R2Store};

#[derive(Default)]
struct MemoryObjects(RefCell<BTreeMap<String, (Vec<u8>, Etag)>>);

impl ObjectBackend for MemoryObjects {
    async fn get(&self, key: &str) -> Option<(Vec<u8>, Etag)> {
        self.0.borrow().get(key).cloned()
    }

    async fn put(
        &self,
        key: &str,
        bytes: &[u8],
        condition: Option<Precondition<'_>>,
    ) -> Option<Etag> {
        let mut objects = self.0.borrow_mut();
        let current = objects.get(key).map(|(_, tag)| tag.0.as_str());
        let matches = match condition {
            None => true,
            Some(Precondition::Absent) => current.is_none(),
            Some(Precondition::Match(etag)) => Some(etag) == current,
        };
        if !matches {
            return None;
        }
        let etag = Etag(format!("{bytes:?}"));
        objects.insert(key.into(), (bytes.into(), etag.clone()));
        Some(etag)
    }

    async fn list_page(&self, prefix: &str, cursor: Option<&str>) -> ObjectPage {
        let objects = self.0.borrow();
        let mut matching = objects.keys().filter(|key| {
            key.starts_with(prefix) && cursor.is_none_or(|cursor| key.as_str() > cursor)
        });
        let keys: Vec<_> = matching.by_ref().take(2).cloned().collect();
        let truncated = matching.next().is_some();
        ObjectPage {
            cursor: keys.last().cloned(),
            keys,
            truncated,
        }
    }
}

fn run<F: Future>(future: F) -> F::Output {
    match std::pin::pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("in-memory test unexpectedly suspended"),
    }
}

#[test]
fn absence_and_exact_etag_are_atomic() {
    run(async {
        let store = R2Store::new(MemoryObjects::default());
        assert_eq!(store.get("p/x").await, None);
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
        let etag = store.put("p/x", b"three", Expect::Any).await.unwrap();
        assert_eq!(store.get("p/x").await, Some((b"three".to_vec(), etag)));
    });
}

#[test]
fn listing_follows_truncated_pages_only() {
    run(async {
        let store = R2Store::new(MemoryObjects::default());
        for key in ["p/e", "p/a", "q/a", "p/b", "p/d", "p/c"] {
            store.put(key, b"", Expect::Any).await.unwrap();
        }
        assert_eq!(store.list("p/").await, ["p/a", "p/b", "p/c", "p/d", "p/e"]);
        assert!(store.list("missing/").await.is_empty());
    });
}
