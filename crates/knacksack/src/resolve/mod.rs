//! Dependency resolution.

pub mod catalog;
pub mod directory;
mod explain;
pub mod git_catalog;
pub mod model;
pub mod provider;
pub mod registry;
pub mod solve;
pub mod version;

pub use explain::{explain, warning_diagnostic};

#[cfg(test)]
mod solver_tests;
