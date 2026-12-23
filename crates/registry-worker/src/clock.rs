use knacksack_index::registry::Timestamp;
use registry_service::traits::Clock;

/// Convert a JS date in milliseconds to a whole-second timestamp.
pub fn timestamp_from_millis(milliseconds: f64) -> Option<Timestamp> {
    if !milliseconds.is_finite() {
        return None;
    }
    Timestamp::from_unix_seconds((milliseconds / 1_000.0).floor() as i64)
}

#[derive(Clone, Copy, Debug)]
pub struct FixedClock(Timestamp);

impl FixedClock {
    pub fn new(time: Timestamp) -> Self {
        Self(time)
    }
}

impl Clock for FixedClock {
    fn now(&self) -> Timestamp {
        self.0
    }
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub use wasm::JsClock;

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
mod wasm {
    use super::*;

    #[derive(Clone, Copy, Debug, Default)]
    pub struct JsClock;

    impl Clock for JsClock {
        fn now(&self) -> Timestamp {
            timestamp_from_millis(worker::js_sys::Date::now())
                .expect("JS clock is outside the supported range")
        }
    }
}
