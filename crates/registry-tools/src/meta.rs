use std::{
    fs,
    path::{Path, PathBuf},
};

use clap::Args;
use knacksack_index::registry::{KeysFile, Meta, Snapshot, Timestamp};
use serde_json::json;

use crate::{DAY, Result, clock, parse_roots};

const HOUR: i64 = 3_600;

#[derive(Args)]
pub(crate) struct VerifyMetaArgs {
    #[arg(long)]
    meta: PathBuf,
    #[arg(long)]
    keys: PathBuf,
    /// File of ID:BASE64 lines or comma-separated ID:BASE64 pairs.
    #[arg(long, value_name = "FILE_OR_PINS")]
    root_keys: String,
    /// Previously verified metadata from the local mirror.
    #[arg(long)]
    previous: Option<PathBuf>,
    /// Previously verified key list from the local mirror.
    #[arg(long)]
    previous_keys: Option<PathBuf>,
    /// Also check this snapshot against the digest in the signed metadata.
    #[arg(long)]
    snapshot: Option<PathBuf>,
    #[arg(long, hide = true)]
    now: Option<Timestamp>,
    #[arg(long)]
    json: bool,
}

struct Freshness {
    meta_seconds: i64,
    age_seconds: i64,
    keys_seconds: i64,
    online_key_seconds: i64,
}

impl Freshness {
    fn warnings(&self) -> Vec<&'static str> {
        [
            (
                self.meta_seconds < 12 * HOUR,
                "meta.json expires in less than 12 hours",
            ),
            (
                self.age_seconds > 30 * HOUR,
                "meta.json is older than 30 hours",
            ),
            (
                self.keys_seconds < 21 * DAY,
                "keys.json expires in less than 21 days",
            ),
            (
                self.online_key_seconds < 30 * DAY,
                "the online key that signed meta.json expires in less than 30 days",
            ),
        ]
        .into_iter()
        .filter_map(|(warn, message)| warn.then_some(message))
        .collect()
    }
}

pub(crate) fn verify(args: VerifyMetaArgs) -> Result<u8> {
    let now = clock(args.now)?;
    let pins = parse_roots(&root_specs(&args.root_keys)?)?;
    let keys = read_parsed(&args.keys, KeysFile::parse)?;
    // Local baselines were verified when recorded and may have since expired.
    let previous_keys = args
        .previous_keys
        .as_deref()
        .map(|path| read_parsed(path, KeysFile::parse).map_err(previous_file_error))
        .transpose()?;
    keys.verify(
        pins.get(&keys.signature.key_id),
        now,
        previous_keys.as_ref().map(|previous| previous.serial),
    )
    .map_err(|error| file_error(&args.keys, error))?;
    if previous_keys.is_some_and(|previous| {
        previous.serial == keys.serial && previous.signed_message() != keys.signed_message()
    }) {
        return Err("keys.json serial reused with different content".into());
    }

    let meta = read_parsed(&args.meta, Meta::parse)?;
    let previous = args
        .previous
        .as_deref()
        .map(|path| read_parsed(path, Meta::parse).map_err(previous_file_error))
        .transpose()?;
    let previous_serial = previous.as_ref().map(|previous| previous.serial);
    meta.verify(&keys, now, previous_serial)
        .map_err(|error| file_error(&args.meta, error))?;
    meta.minimum_client()
        .map_err(|error| file_error(&args.meta, error))?;
    if previous.is_some_and(|previous| {
        previous.serial == meta.serial && previous.signed_message() != meta.signed_message()
    }) {
        return Err("meta.json serial reused with different content".into());
    }
    if let Some(path) = args.snapshot {
        let bytes = fs::read(&path).map_err(|error| file_error(&path, error))?;
        if !meta.matches_snapshot(&bytes) {
            // The mirror checker retries this specific diagnostic once.
            return Err(file_error(
                &path,
                "registry snapshot digest does not match metadata",
            ));
        }
        let text = std::str::from_utf8(&bytes).map_err(|error| file_error(&path, error))?;
        Snapshot::parse(text).map_err(|error| file_error(&path, error))?;
    }

    let signer_expiry = keys
        .key(&meta.signature.key_id)
        .expect("verified metadata has a listed signer")
        .not_after;
    let later_key_expiry = keys
        .latest_key_expiry()
        .filter(|expiry| *expiry > signer_expiry);
    let freshness = Freshness {
        meta_seconds: meta.expires_at.unix_seconds() - now.unix_seconds(),
        age_seconds: now.unix_seconds() - meta.generated_at.unix_seconds(),
        keys_seconds: keys.expires_at.unix_seconds() - now.unix_seconds(),
        online_key_seconds: signer_expiry.unix_seconds() - now.unix_seconds(),
    };
    let keys_days = freshness.keys_seconds / DAY;
    let warnings = freshness.warnings();
    if args.json {
        println!(
            "{}",
            json!({
                "serial": meta.serial,
                "previous_serial": previous_serial,
                "meta_expires_in_seconds": freshness.meta_seconds,
                "generated_at_age_seconds": freshness.age_seconds,
                "keys_expires_in_days": keys_days,
                "online_key_expires_in_seconds": freshness.online_key_seconds,
                "later_online_key_expires_at": later_key_expiry,
                "warnings": warnings,
            })
        );
    } else {
        println!("Registry serial {}", meta.serial);
        if let Some(previous) = previous_serial {
            println!("Registry serial is at least the previous serial {previous}");
        }
        println!("{} seconds until meta.json expires", freshness.meta_seconds);
        println!(
            "meta.json was generated {} seconds ago",
            freshness.age_seconds
        );
        println!("{keys_days} days left until keys.json expires");
        println!("The online key that signed meta.json expires at {signer_expiry}");
        if let Some(expiry) = later_key_expiry {
            println!("The key list includes an online key that expires later, at {expiry}");
        }
        for warning in &warnings {
            eprintln!("warning: {warning}");
        }
    }
    Ok(if warnings.is_empty() { 0 } else { 3 })
}

fn root_specs(input: &str) -> Result<Vec<String>> {
    let path = Path::new(input);
    let roots: Vec<String> = if path.is_file() || !input.contains(':') {
        fs::read_to_string(path)
            .map_err(|error| file_error(path, error))?
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(str::to_owned)
            .collect()
    } else {
        input.split(',').map(|pin| pin.trim().to_owned()).collect()
    };
    if roots.is_empty() {
        return Err("at least one pinned root public key is required".into());
    }
    Ok(roots)
}

fn file_error(path: &Path, cause: impl std::fmt::Display) -> Box<dyn std::error::Error> {
    let name = path.file_name().unwrap_or(path.as_os_str());
    format!("{name:?}: {}", cause.to_string().escape_debug()).into()
}

fn previous_file_error(error: Box<dyn std::error::Error>) -> Box<dyn std::error::Error> {
    format!("previous {error}").into()
}

fn read_parsed<T>(
    path: &Path,
    parse: impl FnOnce(&str) -> std::result::Result<T, knacksack_index::registry::RegistryError>,
) -> Result<T> {
    let text = fs::read_to_string(path).map_err(|error| file_error(path, error))?;
    parse(&text).map_err(|error| file_error(path, error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warns_only_past_the_strict_freshness_thresholds() {
        let limits = Freshness {
            meta_seconds: 12 * HOUR,
            age_seconds: 30 * HOUR,
            keys_seconds: 21 * DAY,
            online_key_seconds: 30 * DAY,
        };
        assert!(limits.warnings().is_empty());
        assert_eq!(
            Freshness {
                meta_seconds: limits.meta_seconds - 1,
                ..limits
            }
            .warnings(),
            ["meta.json expires in less than 12 hours"]
        );
        assert_eq!(
            Freshness {
                age_seconds: limits.age_seconds + 1,
                ..limits
            }
            .warnings(),
            ["meta.json is older than 30 hours"]
        );
        assert_eq!(
            Freshness {
                keys_seconds: limits.keys_seconds - 1,
                ..limits
            }
            .warnings(),
            ["keys.json expires in less than 21 days"]
        );
        assert_eq!(
            Freshness {
                online_key_seconds: limits.online_key_seconds - 1,
                ..limits
            }
            .warnings(),
            ["the online key that signed meta.json expires in less than 30 days"]
        );
    }
}
