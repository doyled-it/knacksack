//! Git access through the system git: remotes, cache repos, commit reader.

pub mod cache;
pub mod process;
pub mod reader;
pub mod remote;

pub use cache::{CacheRepo, Commit, RefSpec, TagRef};
pub use process::{Git, GitEnv, GitError};
pub use reader::{Limits, ReadError, read_entries};
pub(crate) use reader::{blob_fingerprints, list_blobs};
pub use remote::FetchUrl;

#[cfg(test)]
pub(crate) mod testutil;

#[cfg(test)]
mod tests;
