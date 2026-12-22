use registry_service::traits::Clock;
use registry_worker::clock::{FixedClock, timestamp_from_millis};

#[test]
fn unix_milliseconds_round_down_to_seconds() {
    for (millis, seconds) in [(1_700_000_000_999.0, 1_700_000_000), (0.0, 0), (-1.0, -1)] {
        let timestamp = timestamp_from_millis(millis).unwrap();
        assert_eq!(timestamp.unix_seconds(), seconds);
        assert_eq!(FixedClock::new(timestamp).now(), timestamp);
    }
}

#[test]
fn invalid_js_dates_do_not_become_timestamps() {
    for millis in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 8.64e15] {
        assert_eq!(timestamp_from_millis(millis), None);
    }
}
