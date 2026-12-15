//! Dependency resolution.

pub mod catalog;
pub mod composite;
pub mod directory;
mod explain;
pub mod git_catalog;
pub mod lockgen;
pub mod model;
pub mod path_catalog;
pub mod provider;
pub mod recheck;
pub mod registry;
pub mod registry_catalog;
pub(crate) mod registry_status;
pub mod solve;
pub mod version;

pub use explain::{explain, warning_diagnostic};

#[cfg(test)]
mod solver_tests;
