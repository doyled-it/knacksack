use std::{fmt, str::FromStr};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

use super::RegistryError;

const DAY: i64 = 86_400;

/// A UTC timestamp with whole-second precision and a four-digit calendar year.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Timestamp(i64);

impl Timestamp {
    pub fn unix_seconds(self) -> i64 {
        self.0
    }

    pub fn from_unix_seconds(seconds: i64) -> Option<Self> {
        let first = days_from_civil(0, 1, 1) * DAY;
        let end = days_from_civil(10_000, 1, 1) * DAY;
        (first..end).contains(&seconds).then_some(Self(seconds))
    }

    pub fn checked_add_seconds(self, seconds: u64) -> Option<Self> {
        self.0
            .checked_add(i64::try_from(seconds).ok()?)
            .and_then(Self::from_unix_seconds)
    }
}

impl FromStr for Timestamp {
    type Err = RegistryError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let parse = || -> Option<Self> {
            let [
                y1,
                y2,
                y3,
                y4,
                b'-',
                m1,
                m2,
                b'-',
                d1,
                d2,
                b'T',
                h1,
                h2,
                b':',
                n1,
                n2,
                b':',
                s1,
                s2,
                b'Z',
            ] = text.as_bytes()
            else {
                return None;
            };
            let year = decimal(&[*y1, *y2, *y3, *y4])?;
            let month = decimal(&[*m1, *m2])?;
            let day = decimal(&[*d1, *d2])?;
            let hour = decimal(&[*h1, *h2])?;
            let minute = decimal(&[*n1, *n2])?;
            let second = decimal(&[*s1, *s2])?;
            if !(1..=month_length(year, month)).contains(&day)
                || hour > 23
                || minute > 59
                || second > 59
            {
                return None;
            }
            Some(Self(
                days_from_civil(year, month, day) * DAY + hour * 3600 + minute * 60 + second,
            ))
        };
        parse().ok_or_else(|| RegistryError::invalid(format!("invalid UTC timestamp {text:?}")))
    }
}

fn decimal(bytes: &[u8]) -> Option<i64> {
    bytes.iter().try_fold(0, |value, &byte| {
        byte.is_ascii_digit()
            .then(|| value * 10 + i64::from(byte - b'0'))
    })
}

fn month_length(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => 0,
    }
}

// Use March-based Gregorian years and 400-year eras, offset to the Unix epoch.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let month = (month + 9) % 12;
    let day_of_year = (153 * month + 2) / 5 + day - 1;
    era * 146_097 + year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year - 719_468
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let march_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * march_month + 2) / 5 + 1;
    let month = (march_month + 2) % 12 + 1;
    (year_of_era + era * 400 + i64::from(month <= 2), month, day)
}

impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (year, month, day) = civil_from_days(self.0.div_euclid(DAY));
        let seconds = self.0.rem_euclid(DAY);
        let (hour, minute, second) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
        write!(
            f,
            "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z"
        )
    }
}

impl Serialize for Timestamp {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Timestamp {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(de::Error::custom)
    }
}

pub fn effective_now(local: Timestamp, generated_at: Timestamp) -> Timestamp {
    local.max(generated_at)
}

pub fn cooling_elapsed(created_at: Timestamp, effective_now: Timestamp, cooling_days: u32) -> bool {
    effective_now.0 - created_at.0 >= i64::from(cooling_days) * DAY
}
