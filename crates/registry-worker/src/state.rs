use std::collections::BTreeMap;

use knacksack_index::registry::{PackageKey, Timestamp};
use registry_service::{
    state::{Hold, State},
    traits::Clock,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

const PIN: &str = "pin/";
const JTI: &str = "jti/";
const NONCE: &str = "nonce/";
const HOLD: &str = "hold/";
const HOLD_FAILURE: &str = "holdfail/";
const COUNTER: &str = "ctr/";

/// Durable Object storage operations. Implementations must commit a batch atomically.
#[allow(async_fn_in_trait)]
pub trait KvBackend {
    async fn get(&self, key: &str) -> Option<String>;
    async fn put(&self, key: &str, value: String);
    async fn put_many(&self, values: BTreeMap<String, String>);
    async fn delete(&self, key: &str);
    async fn list(&self, prefix: &str) -> BTreeMap<String, String>;
}

pub struct DoState<K, C> {
    backend: K,
    clock: C,
}

#[derive(Serialize, Deserialize)]
struct Pin {
    path: String,
    provisional: bool,
}

#[derive(Serialize, Deserialize)]
struct Counter {
    window: i64,
    span: u64,
    count: u64,
}

impl<K: KvBackend, C: Clock> DoState<K, C> {
    pub fn new(backend: K, clock: C) -> Self {
        Self { backend, clock }
    }

    async fn get<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        self.backend.get(key).await.as_deref().map(decode)
    }

    async fn put(&self, key: &str, value: &impl Serialize) {
        self.backend.put(key, encode(value)).await;
    }

    async fn list<T: DeserializeOwned>(&self, prefix: &str) -> impl Iterator<Item = (String, T)> {
        self.backend
            .list(prefix)
            .await
            .into_iter()
            .map(|(key, value)| (key, decode(&value)))
    }

    async fn save_counters(&self, counters: BTreeMap<String, Counter>) {
        if !counters.is_empty() {
            self.backend
                .put_many(
                    counters
                        .into_iter()
                        .map(|(key, value)| (key, encode(&value)))
                        .collect(),
                )
                .await;
        }
    }

    // Claims and counter reservations await only DO storage calls. The input gate
    // keeps other events out during these read-modify-write sequences, and the
    // final storage call commits all counters in the reservation in one batch.
    async fn record_once(&self, key: &str, expires_at: Timestamp) -> bool {
        let now = self.clock.now();
        if expires_at <= now
            || self
                .get::<Timestamp>(key)
                .await
                .is_some_and(|expiry| expiry > now)
        {
            return false;
        }
        self.put(key, &expires_at).await;
        true
    }

    pub async fn sweep_expired(&self, now: Timestamp) {
        for prefix in [JTI, NONCE] {
            for (key, expires_at) in self.list::<Timestamp>(prefix).await {
                if expires_at <= now {
                    self.backend.delete(&key).await;
                }
            }
        }
        for (key, counter) in self.list::<Counter>(COUNTER).await {
            if counter.window < window_at(now, counter.span) {
                self.backend.delete(&key).await;
            }
        }
    }
}

impl<K: KvBackend, C: Clock> State for DoState<K, C> {
    async fn pinned_workflow(&self, key: &PackageKey) -> Option<String> {
        self.get::<Pin>(&format!("{PIN}{key}"))
            .await
            .map(|pin| pin.path)
    }

    async fn set_pinned_workflow(&self, key: &PackageKey, workflow: Option<&str>) {
        let key = format!("{PIN}{key}");
        if let Some(workflow) = workflow {
            self.put(
                &key,
                &Pin {
                    path: workflow.into(),
                    provisional: false,
                },
            )
            .await;
        } else {
            self.backend.delete(&key).await;
        }
    }

    async fn set_hold_workflow(&self, key: &PackageKey, workflow: &str) {
        let key = format!("{PIN}{key}");
        if self.get::<Pin>(&key).await.is_none() {
            self.put(
                &key,
                &Pin {
                    path: workflow.into(),
                    provisional: true,
                },
            )
            .await;
        }
    }

    async fn clear_hold_workflow_if_idle(&self, key: &PackageKey) {
        let pin_key = format!("{PIN}{key}");
        if self
            .get::<Pin>(&pin_key)
            .await
            .is_some_and(|pin| pin.provisional)
            && !self
                .list::<Hold>(HOLD)
                .await
                .any(|(_, hold)| hold.verified.key == *key)
        {
            self.backend.delete(&pin_key).await;
        }
    }

    async fn record_jti(&self, jti: &str, expires_at: Timestamp) -> bool {
        self.record_once(&replay_key(JTI, jti), expires_at).await
    }

    async fn put_hold(&self, hold: Hold) -> bool {
        let key = format!("{HOLD}{}", hold.id);
        if self.backend.get(&key).await.is_some() {
            return false;
        }
        self.backend
            .delete(&format!("{HOLD_FAILURE}{}", hold.id))
            .await;
        self.put(&key, &hold).await;
        true
    }

    async fn list_due(&self, now: Timestamp) -> Vec<Hold> {
        let mut holds: Vec<_> = self
            .list::<Hold>(HOLD)
            .await
            .map(|(_, hold)| hold)
            .filter(|hold| hold.release_at <= now)
            .collect();
        holds.sort_by(|a, b| (a.release_at, &a.id).cmp(&(b.release_at, &b.id)));
        holds
    }

    async fn remove_hold(&self, id: &str) -> Option<Hold> {
        let key = format!("{HOLD}{id}");
        let hold = self.get(&key).await?;
        self.backend.delete(&key).await;
        Some(hold)
    }

    async fn has_hold_for_owner(&self, owner: &str) -> bool {
        self.list::<Hold>(HOLD)
            .await
            .any(|(_, hold)| hold.verified.key.owner == owner)
    }

    async fn discard_hold(&self, id: &str, reason: &str) -> Option<Hold> {
        let key = format!("{HOLD}{id}");
        let hold = self.get(&key).await?;
        self.put(&format!("{HOLD_FAILURE}{id}"), &reason).await;
        self.backend.delete(&key).await;
        Some(hold)
    }

    async fn hold_failure(&self, id: &str) -> Option<String> {
        self.get(&format!("{HOLD_FAILURE}{id}")).await
    }

    async fn counter(&self, key: &str, window_secs: u64) -> u64 {
        let window = window_at(self.clock.now(), window_secs);
        self.get::<Counter>(&counter_key(key, window_secs))
            .await
            .filter(|counter| counter.window == window)
            .map_or(0, |counter| counter.count)
    }

    async fn incr(&self, key: &str, window_secs: u64) -> u64 {
        let key = counter_key(key, window_secs);
        let window = window_at(self.clock.now(), window_secs);
        let mut counter = self
            .get::<Counter>(&key)
            .await
            .filter(|counter| counter.window == window)
            .unwrap_or(Counter {
                window,
                span: window_secs,
                count: 0,
            });
        counter.count = counter.count.saturating_add(1);
        self.put(&key, &counter).await;
        counter.count
    }

    async fn reserve_counters(
        &self,
        counters: &[(&str, u64)],
        window_secs: u64,
    ) -> Result<Timestamp, usize> {
        let now = self.clock.now();
        let window = window_at(now, window_secs);
        let mut updates = BTreeMap::<String, Counter>::new();
        for (index, &(key, cap)) in counters.iter().enumerate() {
            let key = counter_key(key, window_secs);
            let counter = match updates.entry(key) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    let value = self
                        .get::<Counter>(entry.key())
                        .await
                        .filter(|counter| counter.window == window)
                        .unwrap_or(Counter {
                            window,
                            span: window_secs,
                            count: 0,
                        });
                    entry.insert(value)
                }
            };
            if counter.count >= cap {
                return Err(index);
            }
        }
        for &(key, _) in counters {
            let counter = updates
                .get_mut(&counter_key(key, window_secs))
                .expect("loaded counter");
            counter.count = counter.count.saturating_add(1);
        }
        self.save_counters(updates).await;
        Ok(now)
    }

    async fn refund_counters(&self, counters: &[&str], window_secs: u64, reserved_at: Timestamp) {
        let window = window_at(reserved_at, window_secs);
        let mut updates = BTreeMap::<String, Counter>::new();
        for key in counters {
            let key = counter_key(key, window_secs);
            let counter = match updates.entry(key) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    let Some(counter) = self
                        .get::<Counter>(entry.key())
                        .await
                        .filter(|counter| counter.window == window)
                    else {
                        continue;
                    };
                    entry.insert(counter)
                }
            };
            counter.count = counter.count.saturating_sub(1);
        }
        self.save_counters(updates).await;
    }

    async fn record_nonce(&self, nonce: &str, expires_at: Timestamp) -> bool {
        self.record_once(&replay_key(NONCE, nonce), expires_at)
            .await
    }

    async fn nonce_seen(&self, nonce: &str) -> bool {
        self.get::<Timestamp>(&replay_key(NONCE, nonce))
            .await
            .is_some_and(|expiry| expiry > self.clock.now())
    }
}

fn counter_key(key: &str, span: u64) -> String {
    format!("{COUNTER}{span}/{key}")
}

fn window_at(now: Timestamp, span: u64) -> i64 {
    now.unix_seconds()
        .div_euclid(i64::try_from(span).unwrap_or(i64::MAX).max(1))
}

fn replay_key(prefix: &str, id: &str) -> String {
    // Signed token IDs can exceed the storage key length limit.
    format!("{prefix}{:x}", Sha256::digest(id))
}

fn encode(value: &impl Serialize) -> String {
    serde_json::to_string(value)
        .unwrap_or_else(|_| panic!("Unable to encode private registry state"))
}

fn decode<T: DeserializeOwned>(value: &str) -> T {
    serde_json::from_str(value)
        .unwrap_or_else(|_| panic!("Unable to decode private registry state"))
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
mod wasm {
    use super::*;
    use worker::{
        durable::{ListOptions, Storage},
        js_sys::{Array, Object, Reflect},
        wasm_bindgen::JsValue,
    };

    fn required<T>(result: worker::Result<T>) -> T {
        result.unwrap_or_else(|_| panic!("Durable Object storage operation failed"))
    }

    impl KvBackend for Storage {
        async fn get(&self, key: &str) -> Option<String> {
            required(Storage::get(self, key).await)
        }

        async fn put(&self, key: &str, value: String) {
            required(Storage::put(self, key, value).await);
        }

        async fn put_many(&self, values: BTreeMap<String, String>) {
            let entries = Object::new();
            for (key, value) in values {
                assert!(
                    Reflect::set(
                        &entries,
                        &JsValue::from_str(&key),
                        &JsValue::from_str(&value)
                    )
                    .unwrap_or(false),
                    "Unable to encode Durable Object storage batch"
                );
            }
            required(self.put_multiple_raw(entries).await);
        }

        async fn delete(&self, key: &str) {
            required(Storage::delete(self, key).await);
        }

        async fn list(&self, prefix: &str) -> BTreeMap<String, String> {
            let matches = required(
                self.list_with_options(ListOptions::new().prefix(prefix))
                    .await,
            );
            matches
                .entries()
                .into_iter()
                .map(|entry| {
                    let entry =
                        Array::from(&entry.unwrap_or_else(|_| {
                            panic!("Unable to read Durable Object storage entry")
                        }));
                    let key = entry
                        .get(0)
                        .as_string()
                        .expect("Durable Object storage key must be a string");
                    let value = entry
                        .get(1)
                        .as_string()
                        .expect("Durable Object storage value must be a string");
                    (key, value)
                })
                .collect()
        }
    }
}
