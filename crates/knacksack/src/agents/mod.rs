//! Agent adapters: install locked packages into Claude Code and Codex.
//!
//! Design: docs/proof/agent-assumptions.md and the agents epic design. One
//! `Adapter` trait is implemented per agent. The shared pieces live here.

pub mod build;
pub mod env;
pub mod marker;
pub mod parts;
pub mod state;
pub mod types;

pub use types::{PartId, Parts};
