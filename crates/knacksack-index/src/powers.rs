//! Declared powers as the registry index records them.
//!
//! A `PowerTable` is the canonical form of a hook or MCP server's declared powers:
//! every list is present, strictly ascending in UTF-8 byte order (so distinct). Its
//! digest is the v1 powers digest from docs/lock.md, which the lock approvals and the
//! index records both use.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::checksum::Checksum;

/// Most entries in one list of a table.
pub const MAX_POWER_ENTRIES: usize = 32;
/// Longest entry, in bytes.
pub const MAX_POWER_ENTRY_BYTES: usize = 128;
/// Most entry bytes in one table, summed over all five lists.
pub const MAX_POWER_TABLE_BYTES: usize = 4096;

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PowerTable {
    pub fs: FsTable,
    pub net: Vec<String>,
    pub env: Vec<String>,
    pub exec: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FsTable {
    pub read: Vec<String>,
    pub write: Vec<String>,
}

impl PowerTable {
    /// Build the canonical table from lists in any order, with duplicates.
    pub fn canonical(
        read: &[String],
        write: &[String],
        net: &[String],
        env: &[String],
        exec: &[String],
    ) -> Self {
        let sorted = |list: &[String]| {
            list.iter()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .cloned()
                .collect()
        };
        Self {
            fs: FsTable {
                read: sorted(read),
                write: sorted(write),
            },
            net: sorted(net),
            env: sorted(env),
            exec: sorted(exec),
        }
    }

    /// The five lists with their field names, in digest order.
    pub fn lists(&self) -> [(&'static str, &[String]); 5] {
        [
            ("fs.read", &self.fs.read),
            ("fs.write", &self.fs.write),
            ("net", &self.net),
            ("env", &self.env),
            ("exec", &self.exec),
        ]
    }

    pub fn is_empty(&self) -> bool {
        self.lists().iter().all(|(_, list)| list.is_empty())
    }

    /// Check canonical order and the size caps. It does not judge text, because the
    /// output boundary sanitizes and a stricter parser would turn lines that were
    /// published earlier into invalid files.
    pub fn check_shape(&self) -> Result<(), String> {
        let mut total = 0;
        for (field, list) in self.lists() {
            if list.len() > MAX_POWER_ENTRIES {
                return Err(format!(
                    "powers {field} has more than {MAX_POWER_ENTRIES} entries"
                ));
            }
            for entry in list {
                if entry.is_empty() {
                    return Err(format!("powers {field} has an empty entry"));
                }
                if entry.len() > MAX_POWER_ENTRY_BYTES {
                    return Err(format!(
                        "powers {field} has an entry longer than {MAX_POWER_ENTRY_BYTES} bytes"
                    ));
                }
                total += entry.len();
            }
            if list.windows(2).any(|pair| pair[0] >= pair[1]) {
                return Err(format!(
                    "powers {field} must be sorted by UTF-8 bytes without duplicates"
                ));
            }
        }
        if total > MAX_POWER_TABLE_BYTES {
            return Err(format!(
                "powers entries exceed {MAX_POWER_TABLE_BYTES} bytes in total"
            ));
        }
        Ok(())
    }

    /// Hash the table in the v1 powers domain.
    pub fn digest(&self) -> Checksum {
        let mut hasher = Sha256::new();
        hasher.update(b"knacksack-powers-v1\0");
        for (name, list) in self.lists() {
            // The digest treats a list as a set, so hash each distinct entry once.
            let values: BTreeSet<_> = list.iter().collect();
            hasher.update(name);
            hasher.update((values.len() as u64).to_be_bytes());
            for value in values {
                hasher.update((value.len() as u64).to_be_bytes());
                hasher.update(value);
            }
        }
        Checksum::try_from(format!("sha256:{:x}", hasher.finalize()))
            .expect("SHA-256 renders as 64 lowercase hex digits")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).into()).collect()
    }

    #[test]
    fn digest_matches_the_wire_vector_for_any_order_or_duplicates() {
        let table = PowerTable::canonical(&strings(&["z", "a", "a"]), &[], &[], &[], &[]);
        assert_eq!(table.fs.read, ["a", "z"]);
        let expected = "sha256:8a7fffd93f8b9377ff1cb5f9bdb98c2fa62142a653097d917cfbc588cabaf8c8";
        assert_eq!(table.digest().to_string(), expected);
        let unsorted = PowerTable {
            fs: FsTable {
                read: strings(&["z", "a", "a"]),
                write: vec![],
            },
            ..PowerTable::default()
        };
        assert_eq!(unsorted.digest().to_string(), expected);
    }

    #[test]
    fn canonical_sorts_by_utf8_bytes() {
        // U+FF5E sorts before U+10000 in UTF-8 and after it in UTF-16.
        let table = PowerTable::canonical(&[], &[], &strings(&["\u{10000}", "\u{ff5e}"]), &[], &[]);
        assert_eq!(table.net, ["\u{ff5e}", "\u{10000}"]);
    }

    #[test]
    fn shape_rejects_unsorted_duplicate_and_oversized_tables() {
        let ok = PowerTable::canonical(&[], &[], &strings(&["a.example", "b.example"]), &[], &[]);
        assert!(ok.check_shape().is_ok());
        let mut unsorted = ok.clone();
        unsorted.net.reverse();
        assert!(unsorted.check_shape().unwrap_err().contains("sorted"));
        let mut duplicate = ok.clone();
        duplicate.net = strings(&["a", "a"]);
        assert!(duplicate.check_shape().unwrap_err().contains("duplicates"));
        let mut empty = ok.clone();
        empty.net = strings(&["", "a"]);
        assert!(empty.check_shape().unwrap_err().contains("empty"));
        let mut long = ok.clone();
        long.exec = vec!["x".repeat(MAX_POWER_ENTRY_BYTES + 1)];
        assert!(long.check_shape().unwrap_err().contains("longer"));
        let mut many = ok.clone();
        many.env = (0..=MAX_POWER_ENTRIES)
            .map(|i| format!("V{i:03}"))
            .collect();
        assert!(many.check_shape().unwrap_err().contains("more than"));
        let mut huge = PowerTable::default();
        for (list, name) in [
            (&mut huge.net, 'n'),
            (&mut huge.env, 'e'),
            (&mut huge.exec, 'x'),
        ] {
            *list = (0..MAX_POWER_ENTRIES)
                .map(|i| format!("{name}{i:03}{}", "y".repeat(MAX_POWER_ENTRY_BYTES - 4)))
                .collect();
        }
        assert!(huge.check_shape().unwrap_err().contains("in total"));
    }

    #[test]
    fn records_reject_unknown_and_missing_keys() {
        let ok = r#"{"fs":{"read":[],"write":[]},"net":[],"env":[],"exec":[]}"#;
        assert!(serde_json::from_str::<PowerTable>(ok).unwrap().is_empty());
        for bad in [
            r#"{"fs":{"read":[],"write":[]},"net":[],"env":[]}"#,
            r#"{"fs":{"read":[]},"net":[],"env":[],"exec":[]}"#,
            r#"{"fs":{"read":[],"write":[]},"net":[],"env":[],"exec":[],"extra":[]}"#,
        ] {
            assert!(serde_json::from_str::<PowerTable>(bad).is_err(), "{bad}");
        }
    }
}
