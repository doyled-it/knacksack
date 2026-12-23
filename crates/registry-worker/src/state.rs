use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};

use knacksack_index::registry::{PackageKey, Timestamp};
use registry_service::{
    state::{Hold, HoldPresence, State},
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
const HOLD_FAILURE_MAX_AGE: u64 = 30 * 86400;
const DEFAULT_HOLD_MAX_AGE: u64 = 7 * 86400;
const RECORD_VERSION: u8 = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KvError {
    Unavailable,
    InvalidRecord,
}

/// Durable Object storage operations. Implementations must commit a batch atomically.
#[allow(async_fn_in_trait)]
pub trait KvBackend {
    async fn get(&self, key: &str) -> Result<Option<String>, KvError>;
    async fn put(&self, key: &str, value: String) -> Result<(), KvError>;
    async fn put_many(&self, values: BTreeMap<String, String>) -> Result<(), KvError>;
    async fn delete(&self, key: &str) -> Result<(), KvError>;
    async fn list(&self, prefix: &str) -> Result<BTreeMap<String, String>, KvError>;
}

pub struct DoState<K, C> {
    backend: K,
    clock: C,
}

pub struct BackupExport {
    pub bytes: Vec<u8>,
    pub skipped_pins: usize,
    pub skipped_holds: usize,
}

#[derive(Serialize, Deserialize)]
struct Envelope<T> {
    v: u8,
    data: T,
}

#[derive(Serialize, Deserialize)]
struct Pin {
    path: String,
    provisional: bool,
    created_at: Timestamp,
}

#[derive(Serialize, Deserialize)]
struct HoldFailure {
    reason: String,
    recorded_at: Timestamp,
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

    async fn get<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>, KvError> {
        self.backend
            .get(key)
            .await?
            .as_deref()
            .map(decode)
            .transpose()
    }

    async fn put(&self, key: &str, value: &impl Serialize) -> Result<(), KvError> {
        self.backend.put(key, encode(value)?).await
    }

    async fn list<T: DeserializeOwned>(
        &self,
        prefix: &str,
    ) -> Result<impl Iterator<Item = (String, Result<T, KvError>)>, KvError> {
        Ok(self
            .backend
            .list(prefix)
            .await?
            .into_iter()
            .map(|(key, value)| (key, decode(&value))))
    }

    async fn save_counters(&self, counters: BTreeMap<String, Counter>) -> Result<(), KvError> {
        if counters.is_empty() {
            return Ok(());
        }
        let values = counters
            .into_iter()
            .map(|(key, value)| Ok((key, encode(&value)?)))
            .collect::<Result<_, KvError>>()?;
        self.backend.put_many(values).await
    }

    async fn count_corrupt<T: DeserializeOwned>(&self, prefix: &str) -> Result<usize, KvError> {
        Ok(self
            .list::<T>(prefix)
            .await?
            .filter(|(_, record)| record.is_err())
            .count())
    }

    /// Export decodable workflow pins and holds without replay identifiers.
    pub async fn export_backup(&self) -> Result<BackupExport, KvError> {
        #[derive(Serialize)]
        struct Backup {
            v: u8,
            pins: BTreeMap<String, Pin>,
            holds: BTreeMap<String, Hold>,
            skipped_pins: usize,
            skipped_holds: usize,
        }

        let (pins, skipped_pins) = self.backup_records(PIN).await?;
        let (mut holds, skipped_holds) = self.backup_records::<Hold>(HOLD).await?;
        for hold in holds.values_mut() {
            hold.proof.jti = None;
        }
        let bytes = serde_json::to_vec(&Backup {
            v: 1,
            pins,
            holds,
            skipped_pins,
            skipped_holds,
        })
        .map_err(|_| KvError::InvalidRecord)?;
        Ok(BackupExport {
            bytes,
            skipped_pins,
            skipped_holds,
        })
    }

    async fn backup_records<T: DeserializeOwned>(
        &self,
        prefix: &str,
    ) -> Result<(BTreeMap<String, T>, usize), KvError> {
        let mut records = BTreeMap::new();
        let mut skipped = 0;
        for (key, result) in self.list::<T>(prefix).await? {
            match result {
                Ok(record) => {
                    records.insert(key[prefix.len()..].to_owned(), record);
                }
                Err(_) => skipped += 1,
            }
        }
        Ok((records, skipped))
    }

    /// Count distinct unreadable records currently stored. A storage read error
    /// leaves the count unavailable.
    pub async fn corrupt_records(&self) -> Result<usize, KvError> {
        Ok(self.count_corrupt::<Hold>(HOLD).await?
            + self.count_corrupt::<Pin>(PIN).await?
            + self.count_corrupt::<Counter>(COUNTER).await?
            + self.count_corrupt::<HoldFailure>(HOLD_FAILURE).await?
            + self.count_corrupt::<Timestamp>(JTI).await?
            + self.count_corrupt::<Timestamp>(NONCE).await?)
    }

    // Claims and counter reservations await only DO storage calls. The input
    // gate keeps other events out of read-modify-write sequences, and one
    // storage batch commits all counters in a reservation.
    async fn record_once(&self, key: &str, expires_at: Timestamp) -> bool {
        let now = self.clock.now();
        if expires_at <= now || self.replay_seen(key, now).await {
            return false;
        }
        self.put(key, &expires_at).await.is_ok()
    }

    async fn replay_seen(&self, key: &str, now: Timestamp) -> bool {
        match self.get::<Timestamp>(key).await {
            Ok(expiry) => expiry.is_some_and(|expiry| expiry > now),
            Err(_) => true,
        }
    }

    async fn hold_presence(&self, matches: impl Fn(&Hold) -> bool) -> HoldPresence {
        let Ok(holds) = self.list::<Hold>(HOLD).await else {
            return HoldPresence::Unknown;
        };
        let mut presence = HoldPresence::No;
        for (_, record) in holds {
            match record {
                Ok(hold) if matches(&hold) => return HoldPresence::Yes,
                Ok(_) => {}
                Err(_) => presence = HoldPresence::Unknown,
            }
        }
        presence
    }

    async fn sweep<T: DeserializeOwned>(&self, prefix: &str, expired: impl Fn(&str, T) -> bool) {
        if let Ok(records) = self.list::<T>(prefix).await {
            for (key, record) in records {
                if record.is_ok_and(|value| expired(&key, value)) {
                    let _ = self.backend.delete(&key).await;
                }
            }
        }
    }

    pub async fn sweep_expired(&self, now: Timestamp) {
        self.sweep_expired_with_hold_max_age(now, DEFAULT_HOLD_MAX_AGE)
            .await;
    }

    /// Sweep with the service's configured hold age, in seconds.
    pub async fn sweep_expired_with_hold_max_age(&self, now: Timestamp, hold_max_age_secs: u64) {
        for prefix in [JTI, NONCE] {
            self.sweep::<Timestamp>(prefix, |_, expiry| expiry <= now)
                .await;
        }
        self.sweep::<Counter>(COUNTER, |_, counter| {
            counter.window < window_at(now, counter.span)
        })
        .await;
        self.sweep::<HoldFailure>(HOLD_FAILURE, |_, failure| {
            older_than(failure.recorded_at, HOLD_FAILURE_MAX_AGE, now)
        })
        .await;

        // A corrupt hold may belong to any package, so it protects every
        // provisional pin until the hold record is repaired.
        let Ok(holds) = self.list::<Hold>(HOLD).await else {
            return;
        };
        let Ok(active) = holds
            .map(|(_, hold)| hold.map(|hold| hold.verified.key))
            .collect::<Result<BTreeSet<_>, _>>()
        else {
            return;
        };
        self.sweep::<Pin>(PIN, |key, pin| {
            pin.provisional
                && older_than(pin.created_at, hold_max_age_secs, now)
                && key
                    .strip_prefix(PIN)
                    .and_then(|key| key.parse::<PackageKey>().ok())
                    .is_some_and(|key| !active.contains(&key))
        })
        .await;
    }

    async fn load_counter(&self, key: &str, window: i64, span: u64) -> Result<Counter, KvError> {
        Ok(self
            .get::<Counter>(key)
            .await?
            .filter(|counter| counter.window == window)
            .unwrap_or(Counter {
                window,
                span,
                count: 0,
            }))
    }
}

impl<K: KvBackend, C: Clock> State for DoState<K, C> {
    async fn pinned_workflow(&self, key: &PackageKey) -> Option<String> {
        match self.get::<Pin>(&format!("{PIN}{key}")).await {
            Ok(pin) => pin.map(|pin| pin.path),
            // An empty pin cannot authorize an OIDC workflow.
            Err(_) => Some(String::new()),
        }
    }

    async fn set_pinned_workflow(&self, key: &PackageKey, workflow: Option<&str>) {
        let key = format!("{PIN}{key}");
        if let Some(workflow) = workflow {
            let _ = self
                .put(
                    &key,
                    &Pin {
                        path: workflow.into(),
                        provisional: false,
                        created_at: self.clock.now(),
                    },
                )
                .await;
        } else {
            let _ = self.backend.delete(&key).await;
        }
    }

    async fn set_hold_workflow(&self, key: &PackageKey, workflow: &str) {
        let key = format!("{PIN}{key}");
        if matches!(self.get::<Pin>(&key).await, Ok(None)) {
            let _ = self
                .put(
                    &key,
                    &Pin {
                        path: workflow.into(),
                        provisional: true,
                        created_at: self.clock.now(),
                    },
                )
                .await;
        }
    }

    async fn clear_hold_workflow_if_idle(&self, key: &PackageKey) {
        let pin = format!("{PIN}{key}");
        if matches!(self.get::<Pin>(&pin).await, Ok(Some(pin)) if pin.provisional)
            && self.hold_presence(|hold| hold.verified.key == *key).await == HoldPresence::No
        {
            let _ = self.backend.delete(&pin).await;
        }
    }

    async fn record_jti(&self, jti: &str, expires_at: Timestamp) -> bool {
        self.record_once(&replay_key(JTI, jti), expires_at).await
    }

    async fn put_hold(&self, hold: Hold) -> bool {
        let key = format!("{HOLD}{}", hold.id);
        if !matches!(self.backend.get(&key).await, Ok(None)) {
            return false;
        }
        self.backend
            .delete(&format!("{HOLD_FAILURE}{}", hold.id))
            .await
            .is_ok()
            && self.put(&key, &hold).await.is_ok()
    }

    async fn list_due(&self, now: Timestamp) -> Vec<Hold> {
        let Ok(holds) = self.list::<Hold>(HOLD).await else {
            return Vec::new();
        };
        let mut due: Vec<_> = holds
            .filter_map(|(_, hold)| hold.ok())
            .filter(|hold| hold.release_at <= now)
            .collect();
        due.sort_by(|a, b| (a.release_at, &a.id).cmp(&(b.release_at, &b.id)));
        due
    }

    async fn remove_hold(&self, id: &str) -> Option<Hold> {
        let key = format!("{HOLD}{id}");
        let hold = self.get(&key).await.ok()??;
        self.backend.delete(&key).await.ok()?;
        Some(hold)
    }

    async fn has_hold_for_owner(&self, owner: &str) -> HoldPresence {
        self.hold_presence(|hold| hold.verified.key.owner == owner)
            .await
    }

    async fn discard_hold(&self, id: &str, reason: &str) -> Option<Hold> {
        let key = format!("{HOLD}{id}");
        let hold = self.get(&key).await.ok()??;
        self.put(
            &format!("{HOLD_FAILURE}{id}"),
            &HoldFailure {
                reason: reason.into(),
                recorded_at: self.clock.now(),
            },
        )
        .await
        .ok()?;
        self.backend.delete(&key).await.ok()?;
        Some(hold)
    }

    async fn hold_failure(&self, id: &str) -> Option<String> {
        self.get::<HoldFailure>(&format!("{HOLD_FAILURE}{id}"))
            .await
            .ok()?
            .map(|failure| failure.reason)
    }

    async fn counter(&self, key: &str, window_secs: u64) -> u64 {
        let window = window_at(self.clock.now(), window_secs);
        self.load_counter(&counter_key(key, window_secs), window, window_secs)
            .await
            .map_or(u64::MAX, |counter| counter.count)
    }

    async fn incr(&self, key: &str, window_secs: u64) -> u64 {
        let key = counter_key(key, window_secs);
        let window = window_at(self.clock.now(), window_secs);
        let Ok(mut counter) = self.load_counter(&key, window, window_secs).await else {
            return u64::MAX;
        };
        counter.count = counter.count.saturating_add(1);
        self.put(&key, &counter)
            .await
            .map_or(u64::MAX, |()| counter.count)
    }

    async fn reserve_counters(
        &self,
        counters: &[(&str, u64)],
        window_secs: u64,
    ) -> Result<Timestamp, usize> {
        let now = self.clock.now();
        let window = window_at(now, window_secs);
        let mut updates = BTreeMap::<String, (Counter, u64)>::new();
        for (index, &(key, cap)) in counters.iter().enumerate() {
            let (counter, increment) = match updates.entry(counter_key(key, window_secs)) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => {
                    let counter = self
                        .load_counter(entry.key(), window, window_secs)
                        .await
                        .map_err(|_| index)?;
                    entry.insert((counter, 0))
                }
            };
            if counter.count >= cap {
                return Err(index);
            }
            *increment += 1;
        }
        let values = updates
            .into_iter()
            .map(|(key, (mut counter, increment))| {
                counter.count = counter.count.saturating_add(increment);
                (key, counter)
            })
            .collect();
        self.save_counters(values).await.map_err(|_| 0_usize)?;
        Ok(now)
    }

    async fn refund_counters(&self, counters: &[&str], window_secs: u64, reserved_at: Timestamp) {
        let window = window_at(reserved_at, window_secs);
        let mut updates = BTreeMap::<String, Counter>::new();
        for key in counters {
            let counter = match updates.entry(counter_key(key, window_secs)) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => match self.get::<Counter>(entry.key()).await {
                    Ok(Some(counter)) if counter.window == window => entry.insert(counter),
                    Ok(_) => continue,
                    Err(_) => return,
                },
            };
            counter.count = counter.count.saturating_sub(1);
        }
        let _ = self.save_counters(updates).await;
    }

    async fn record_nonce(&self, nonce: &str, expires_at: Timestamp) -> bool {
        self.record_once(&replay_key(NONCE, nonce), expires_at)
            .await
    }

    async fn nonce_seen(&self, nonce: &str) -> bool {
        self.replay_seen(&replay_key(NONCE, nonce), self.clock.now())
            .await
    }
}

fn counter_key(key: &str, span: u64) -> String {
    format!("{COUNTER}{span}/{key}")
}

fn window_at(now: Timestamp, span: u64) -> i64 {
    now.unix_seconds()
        .div_euclid(i64::try_from(span).unwrap_or(i64::MAX).max(1))
}

fn older_than(created: Timestamp, max_age_secs: u64, now: Timestamp) -> bool {
    created
        .checked_add_seconds(max_age_secs)
        .is_some_and(|expires| expires < now)
}

fn replay_key(prefix: &str, id: &str) -> String {
    // Signed token IDs can exceed the storage key length limit.
    format!("{prefix}{:x}", Sha256::digest(id))
}

fn encode(value: &impl Serialize) -> Result<String, KvError> {
    serde_json::to_string(&Envelope {
        v: RECORD_VERSION,
        data: value,
    })
    .map_err(|_| KvError::InvalidRecord)
}

fn decode<T: DeserializeOwned>(value: &str) -> Result<T, KvError> {
    let envelope: Envelope<T> = serde_json::from_str(value).map_err(|_| KvError::InvalidRecord)?;
    if envelope.v != RECORD_VERSION {
        return Err(KvError::InvalidRecord);
    }
    Ok(envelope.data)
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
mod wasm {
    use super::*;
    use worker::{
        durable::{ListOptions, Storage},
        js_sys::{Array, Object, Reflect},
        wasm_bindgen::JsValue,
    };

    impl KvBackend for Storage {
        async fn get(&self, key: &str) -> Result<Option<String>, KvError> {
            Storage::get(self, key)
                .await
                .map_err(|_| KvError::Unavailable)
        }

        async fn put(&self, key: &str, value: String) -> Result<(), KvError> {
            Storage::put(self, key, value)
                .await
                .map_err(|_| KvError::Unavailable)
        }

        async fn put_many(&self, values: BTreeMap<String, String>) -> Result<(), KvError> {
            let entries = Object::new();
            for (key, value) in values {
                if !Reflect::set(
                    &entries,
                    &JsValue::from_str(&key),
                    &JsValue::from_str(&value),
                )
                .map_err(|_| KvError::Unavailable)?
                {
                    return Err(KvError::Unavailable);
                }
            }
            self.put_multiple_raw(entries)
                .await
                .map_err(|_| KvError::Unavailable)
        }

        async fn delete(&self, key: &str) -> Result<(), KvError> {
            Storage::delete(self, key)
                .await
                .map(|_| ())
                .map_err(|_| KvError::Unavailable)
        }

        async fn list(&self, prefix: &str) -> Result<BTreeMap<String, String>, KvError> {
            let records = self
                .list_with_options(ListOptions::new().prefix(prefix))
                .await
                .map_err(|_| KvError::Unavailable)?;
            records
                .entries()
                .into_iter()
                .map(|entry| {
                    let entry = Array::from(&entry.map_err(|_| KvError::Unavailable)?);
                    let key = entry.get(0).as_string().ok_or(KvError::Unavailable)?;
                    // Non-string storage values are also undecodable. Keep them in
                    // the result so one damaged value cannot hide other records.
                    let value = entry.get(1).as_string().unwrap_or_default();
                    Ok((key, value))
                })
                .collect()
        }
    }
}
