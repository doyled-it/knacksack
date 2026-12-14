//! Registry index records, package identities, and checksums.

mod types;

pub mod checksum;
pub mod executable;
pub mod names;
pub mod powers;
pub mod registry;
pub mod source;
pub mod text;

pub use types::{Agent, ApprovalKind};
