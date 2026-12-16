//! Content-addressed package store and safe extraction.

pub mod clean;
mod extract;
pub mod location;
pub mod policy;

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use crate::checksum::Checksum;
use crate::{ExitCode, output::diagnostic::Diagnostic};

pub use location::{StoreEnv, cache_dir};
pub use policy::{Limits, NamePolicy};

/// A package store shared by projects and scopes.
#[derive(Clone, Debug)]
pub struct Store {
    root: PathBuf,
}

impl Store {
    /// Open a store at the given cache directory, without creating it.
    pub fn open(cache_dir: impl AsRef<Path>) -> Result<Self, StoreError> {
        let cache_dir = cache_dir.as_ref();
        if let Some(problem) = location::path_problem(cache_dir) {
            return Err(StoreError::new(
                format!("package cache directory must be {problem}"),
                format!("cache directory: {}", cache_dir.display()),
                location::CACHE_HELP,
            ));
        }
        Ok(Self {
            root: cache_dir.join("store").join("v1"),
        })
    }

    /// Locate a tree by checksum, whether or not it has been fetched.
    pub fn tree_path(&self, checksum: &Checksum) -> PathBuf {
        let digest = checksum.to_string();
        let hex = &digest["sha256:".len()..];
        self.root.join("trees").join(&hex[..2]).join(hex)
    }

    /// The published tree directory is the marker for a cached package.
    pub fn contains(&self, checksum: &Checksum) -> bool {
        is_tree(&self.tree_path(checksum))
    }
}

fn is_tree(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|meta| meta.is_dir())
}

#[derive(Debug)]
pub struct StoreError {
    headline: String,
    causes: Vec<String>,
    help: Vec<String>,
}

impl StoreError {
    fn new(headline: impl Into<String>, cause: impl Into<String>, help: impl Into<String>) -> Self {
        Self {
            headline: headline.into(),
            causes: vec![cause.into()],
            help: vec![help.into()],
        }
    }

    fn io(action: &str, path: &Path, error: io::Error) -> Self {
        Self::new(
            format!("cannot {action} {}", path.display()),
            error.to_string(),
            "check cache permissions and free space, or set KNACKSACK_CACHE_DIR to a writable directory",
        )
    }
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.headline)?;
        for cause in &self.causes {
            write!(f, ": {cause}")?;
        }
        Ok(())
    }
}

impl std::error::Error for StoreError {}

impl From<StoreError> for Diagnostic {
    fn from(error: StoreError) -> Self {
        Self {
            headline: error.headline,
            causes: error.causes,
            help: error.help,
            code: ExitCode::Failure,
        }
    }
}

#[cfg(test)]
mod tests;
