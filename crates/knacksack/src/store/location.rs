//! Platform defaults and the cache directory override.

use std::path::PathBuf;

use super::StoreError;

pub(super) const CACHE_HELP: &str = "set KNACKSACK_CACHE_DIR to an absolute path";

/// Process settings that affect the cache location.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct StoreEnv {
    pub knacksack_cache_dir: Option<PathBuf>,
    pub home: Option<PathBuf>,
    pub local_app_data: Option<PathBuf>,
    pub is_windows: bool,
    pub is_macos: bool,
}

impl StoreEnv {
    pub fn from_process() -> Self {
        Self {
            knacksack_cache_dir: std::env::var_os("KNACKSACK_CACHE_DIR").map(PathBuf::from),
            home: std::env::home_dir(),
            local_app_data: std::env::var_os("LOCALAPPDATA").map(PathBuf::from),
            is_windows: cfg!(windows),
            is_macos: cfg!(target_os = "macos"),
        }
    }
}

/// Resolve the cache location using only the supplied environment.
pub fn cache_dir(env: &StoreEnv) -> Result<PathBuf, StoreError> {
    if let Some(dir) = env
        .knacksack_cache_dir
        .as_ref()
        .filter(|path| !path.as_os_str().is_empty())
    {
        return if dir.is_absolute() {
            Ok(dir.clone())
        } else {
            Err(StoreError::new("KNACKSACK_CACHE_DIR must be absolute")
                .cause(format!("KNACKSACK_CACHE_DIR is {dir:?}"))
                .help(CACHE_HELP))
        };
    }

    let (base, variable, suffix) = if env.is_windows {
        (&env.local_app_data, "LOCALAPPDATA", "knacksack/cache")
    } else if env.is_macos {
        (&env.home, "home directory", "Library/Caches/knacksack")
    } else {
        (&env.home, "home directory", ".cache/knacksack")
    };
    let base = base
        .as_ref()
        .filter(|path| path.is_absolute())
        .ok_or_else(|| {
            StoreError::new("cannot locate the knacksack cache directory")
                .cause(format!("{variable} is unavailable or relative"))
                .help(CACHE_HELP)
        })?;
    Ok(base.join(suffix))
}
