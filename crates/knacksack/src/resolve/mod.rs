//! Dependency resolution.

pub mod catalog;
pub mod model;
pub mod provider;
pub mod registry;
pub mod solve;
pub mod version;

#[cfg(test)]
mod solver_tests;
