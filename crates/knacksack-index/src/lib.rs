//! Registry index records, package identities, and checksums.

mod strict_json;
mod types;

pub mod checksum;
pub mod code;
pub mod executable;
pub mod manifest;
pub mod marketplace_url;
pub mod names;
pub mod powers;
pub mod registry;
pub mod source;
pub mod text;

pub use types::{Agent, ApprovalKind};
