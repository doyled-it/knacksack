use std::fmt;

use knacksack_index::registry::PackageKey;

use crate::config::ServiceConfig;

const RESERVED_NAMES: &[&str] = &[
    "ks",
    "knacksack",
    "registry",
    "official",
    "admin",
    "root",
    "claude",
    "codex",
    "anthropic",
    "openai",
    "github",
    "index",
    "api",
];

#[derive(Debug, Eq, PartialEq)]
pub enum NameError {
    Reserved(String),
    Protected(String),
    Lookalike(PackageKey),
}

impl fmt::Display for NameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Reserved(name) => write!(f, "package name {name:?} is reserved"),
            Self::Protected(name) => write!(f, "package name is protected by {name:?}"),
            Self::Lookalike(existing) => write!(f, "package name is too similar to {existing}"),
        }
    }
}

impl std::error::Error for NameError {}

pub fn check_new_name(
    key: &PackageKey,
    existing: &[PackageKey],
    cfg: &ServiceConfig,
) -> Result<(), NameError> {
    let skeleton = key.name_skeleton();
    if RESERVED_NAMES.contains(&skeleton.as_str())
        || cfg
            .reserved_names
            .iter()
            .any(|name| name.replace(['-', '_', '.'], "") == skeleton)
    {
        return Err(NameError::Reserved(key.name.clone()));
    }
    for protected in &cfg.protected_names {
        let (owner, name) = protected.split_once('/').unwrap_or(("", protected));
        if owner != key.owner && name.replace(['-', '_', '.'], "") == skeleton {
            return Err(NameError::Protected(protected.clone()));
        }
    }

    let qualified = key.to_string();
    let allowed = cfg.allowed_lookalikes.contains(&qualified);
    let folded = fold(&skeleton);
    for prior in existing.iter().filter(|prior| *prior != key) {
        let prior_skeleton = prior.name_skeleton();
        let matches = if prior.owner == key.owner {
            prior_skeleton == skeleton
        } else {
            !allowed
                && (prior_skeleton == skeleton
                    || fold(&prior_skeleton) == folded
                    || (skeleton.len() >= 5
                        && prior_skeleton.len() >= 5
                        && differs_by_one_edit(skeleton.as_bytes(), prior_skeleton.as_bytes())))
        };
        if matches {
            return Err(NameError::Lookalike(prior.clone()));
        }
    }
    Ok(())
}

fn fold(skeleton: &str) -> String {
    skeleton
        .replace('0', "o")
        .replace(['1', 'i'], "l")
        .replace("rn", "m")
        .replace("vv", "w")
}

fn differs_by_one_edit(left: &[u8], right: &[u8]) -> bool {
    let (short, long) = if left.len() <= right.len() {
        (left, right)
    } else {
        (right, left)
    };
    let first = short
        .iter()
        .zip(long)
        .position(|(a, b)| a != b)
        .unwrap_or(short.len());
    match long.len() - short.len() {
        0 if first < short.len() => {
            short[first + 1..] == long[first + 1..]
                || (short.get(first + 1) == Some(&long[first])
                    && long.get(first + 1) == Some(&short[first])
                    && short[first + 2..] == long[first + 2..])
        }
        1 => short[first..] == long[first + 1..],
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(s: &str) -> PackageKey {
        s.parse().unwrap()
    }

    #[test]
    fn refuses_reserved_and_protected_names() {
        let cfg = ServiceConfig {
            reserved_names: vec!["downloads".into()],
            protected_names: vec!["trusted/widget".into()],
            allowed_lookalikes: vec!["imposter/widget".into()],
            ..ServiceConfig::default()
        };
        for name in ["me/k-s", "me/downloads", "imposter/widget"] {
            assert!(check_new_name(&key(name), &[], &cfg).is_err(), "{name}");
        }
        assert!(check_new_name(&key("trusted/widget"), &[], &cfg).is_ok());
    }

    #[test]
    fn refuses_skeleton_collisions_across_and_within_owners() {
        let existing = [key("team/log-viewer")];
        for name in ["team/log_viewer", "other/logviewer"] {
            assert!(
                check_new_name(&key(name), &existing, &ServiceConfig::default())
                    .unwrap_err()
                    .to_string()
                    .contains("team/log-viewer")
            );
        }
    }

    #[test]
    fn checks_confusables_and_single_edits_across_owners() {
        let cfg = ServiceConfig::default();
        for (prior, candidate) in [
            ("toolkit", "t00lkit"),
            ("mellow", "rnel1ovv"),
            ("viewer", "veiwer"),
            ("viewer", "viewers"),
            ("viewers", "viewer"),
            ("viewer", "viewzr"),
        ] {
            let existing = [key(&format!("team/{prior}"))];
            assert!(check_new_name(&key(&format!("other/{candidate}")), &existing, &cfg).is_err());
            assert!(check_new_name(&key(&format!("team/{candidate}")), &existing, &cfg).is_ok());
        }
        assert!(check_new_name(&key("other/ax"), &[key("team/az")], &cfg).is_ok());
    }

    #[test]
    fn allowlist_is_scoped_to_one_package() {
        let cfg = ServiceConfig {
            allowed_lookalikes: vec!["other/veiwer".into()],
            ..ServiceConfig::default()
        };
        let existing = [key("team/viewer")];
        assert!(check_new_name(&key("other/veiwer"), &existing, &cfg).is_ok());
        assert!(check_new_name(&key("third/veiwer"), &existing, &cfg).is_err());
    }
}
