use registry_service::store::{Etag, Expect, Store, StoreError};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Precondition<'a> {
    Absent,
    Match(&'a str),
}

pub struct ObjectPage {
    pub keys: Vec<String>,
    pub truncated: bool,
    pub cursor: Option<String>,
}

#[allow(async_fn_in_trait)]
pub trait ObjectBackend {
    async fn get(&self, key: &str) -> Option<(Vec<u8>, Etag)>;
    /// Returns None when a conditional write is rejected.
    async fn put(
        &self,
        key: &str,
        bytes: &[u8],
        condition: Option<Precondition<'_>>,
    ) -> Option<Etag>;
    async fn list_page(&self, prefix: &str, cursor: Option<&str>) -> ObjectPage;
}

pub struct R2Store<B> {
    backend: B,
}

impl<B: ObjectBackend> R2Store<B> {
    pub fn new(backend: B) -> Self {
        Self { backend }
    }
}

impl<B: ObjectBackend> Store for R2Store<B> {
    async fn get(&self, path: &str) -> Option<(Vec<u8>, Etag)> {
        if path.is_empty() {
            return None;
        }
        self.backend.get(path).await
    }

    async fn put(&self, path: &str, bytes: &[u8], expect: Expect) -> Result<Etag, StoreError> {
        if path.is_empty() {
            return Err(StoreError::InvalidKey);
        }
        let condition = match &expect {
            Expect::Absent => Some(Precondition::Absent),
            Expect::Etag(etag) => Some(Precondition::Match(&etag.0)),
            Expect::Any => None,
        };
        let result = self.backend.put(path, bytes, condition).await;
        assert!(
            condition.is_some() || result.is_some(),
            "R2 returned no object for an unconditional put"
        );
        result.ok_or(StoreError::Conflict)
    }

    async fn list(&self, prefix: &str) -> Vec<String> {
        let mut keys = Vec::new();
        let mut cursor = None;
        loop {
            let page = self.backend.list_page(prefix, cursor.as_deref()).await;
            keys.extend(page.keys);
            if !page.truncated {
                return keys;
            }
            assert!(
                page.cursor.is_some() && page.cursor != cursor,
                "R2 listing cursor did not advance"
            );
            cursor = page.cursor;
        }
    }
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
mod wasm {
    use super::*;
    use worker::{Bucket, Conditional};

    // Store has no transport error variant. Abort on backend failure so missing
    // data and failed preconditions still mean what the index writer expects.
    fn required<T>(result: worker::Result<T>) -> T {
        result.unwrap_or_else(|_| panic!("R2 operation failed"))
    }

    impl ObjectBackend for Bucket {
        async fn get(&self, key: &str) -> Option<(Vec<u8>, Etag)> {
            let object = required(Bucket::get(self, key).execute().await)?;
            let etag = Etag(object.etag());
            let body = object
                .body()
                .expect("R2 get returned an object without a body");
            Some((required(body.bytes().await), etag))
        }

        async fn put(
            &self,
            key: &str,
            bytes: &[u8],
            condition: Option<Precondition<'_>>,
        ) -> Option<Etag> {
            let mut put = Bucket::put(self, key, bytes.to_vec());
            if let Some(condition) = condition {
                put = put.only_if(match condition {
                    Precondition::Absent => Conditional {
                        etag_does_not_match: Some("*".into()),
                        ..Conditional::default()
                    },
                    Precondition::Match(etag) => Conditional {
                        etag_matches: Some(etag.into()),
                        ..Conditional::default()
                    },
                });
            }
            required(put.execute().await).map(|object| Etag(object.etag()))
        }

        async fn list_page(&self, prefix: &str, cursor: Option<&str>) -> ObjectPage {
            let mut list = self.list().prefix(prefix);
            if let Some(cursor) = cursor {
                list = list.cursor(cursor);
            }
            let page = required(list.execute().await);
            ObjectPage {
                keys: page.objects().iter().map(|object| object.key()).collect(),
                truncated: page.truncated(),
                cursor: page.cursor(),
            }
        }
    }
}
