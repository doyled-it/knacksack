//! Registry index records, package identities, and checksums.

mod types;

pub mod checksum;
pub mod executable;
pub mod names;
pub mod registry;
pub mod source;

pub use types::{Agent, ApprovalKind};
