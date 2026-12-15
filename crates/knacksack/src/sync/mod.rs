//! Synchronise one scope and inspect its locked package graph.

pub mod desired;
pub(crate) mod diff;
pub mod edit;
pub mod engine;
pub mod graph;
pub(crate) mod notices;
pub mod session;
pub mod transport;
pub mod trust;

#[cfg(test)]
mod tests;
