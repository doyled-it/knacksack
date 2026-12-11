//! Content-addressed package store and safe extraction.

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
        if !cache_dir.is_absolute() {
            return Err(StoreError::new("package cache directory must be absolute")
                .cause(format!("cache directory: {cache_dir:?}"))
                .help(location::CACHE_HELP));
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
    fn new(headline: impl Into<String>) -> Self {
        Self {
            headline: headline.into(),
            causes: Vec::new(),
            help: Vec::new(),
        }
    }

    fn cause(mut self, cause: impl Into<String>) -> Self {
        self.causes.push(cause.into());
        self
    }

    fn help(mut self, help: impl Into<String>) -> Self {
        self.help.push(help.into());
        self
    }

    fn io(action: &str, path: &Path, error: io::Error) -> Self {
        Self::new(format!("cannot {action} {path:?}")).cause(error.to_string())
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
