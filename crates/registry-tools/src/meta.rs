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
        ]
        .into_iter()
        .filter_map(|(warn, message)| warn.then_some(message))
        .collect()
    }
}

pub(crate) fn verify(args: VerifyMetaArgs) -> Result<u8> {
    let now = clock(args.now)?;
    let pins = parse_roots(&root_specs(&args.root_keys)?)?;
    let keys =
        KeysFile::parse(&fs::read_to_string(&args.keys)?).map_err(|_| "malformed keys.json")?;
    keys.verify(pins.get(&keys.signature.key_id), now, None)?;

    let meta = Meta::parse(&fs::read_to_string(&args.meta)?).map_err(|_| "malformed meta.json")?;
    let previous_serial = args
        .previous
        .as_deref()
        .map(read_previous_serial)
        .transpose()?;
    meta.verify(&keys, now, previous_serial)?;
    meta.minimum_client()?;
    if let Some(path) = args.snapshot {
        let bytes = fs::read(path)?;
        if !meta.matches_snapshot(&bytes) {
            return Err("registry snapshot digest does not match metadata".into());
        }
        let text = std::str::from_utf8(&bytes).map_err(|_| "malformed snapshot.json")?;
        Snapshot::parse(text).map_err(|_| "malformed snapshot.json")?;
    }

    let freshness = Freshness {
        meta_seconds: meta.expires_at.unix_seconds() - now.unix_seconds(),
        age_seconds: now.unix_seconds() - meta.generated_at.unix_seconds(),
        keys_seconds: keys.expires_at.unix_seconds() - now.unix_seconds(),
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
        for warning in &warnings {
            eprintln!("warning: {warning}");
        }
    }
    Ok(if warnings.is_empty() { 0 } else { 3 })
}

fn root_specs(input: &str) -> Result<Vec<String>> {
    let path = Path::new(input);
    let roots: Vec<String> = if path.is_file() || !input.contains(':') {
        fs::read_to_string(path)?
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

fn read_previous_serial(path: &Path) -> Result<u64> {
    // The local copy was verified when it was recorded and may have since expired.
    let meta =
        Meta::parse(&fs::read_to_string(path)?).map_err(|_| "malformed previous meta.json")?;
    Ok(meta.serial)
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
    }
}
