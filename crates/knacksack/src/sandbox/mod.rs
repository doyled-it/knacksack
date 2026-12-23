//! Pure policy and profile generation for executable plugin parts.

// PR 2 wires the sandbox modules into the launcher.
#![allow(dead_code)]

/// Operating system sandbox capabilities.
pub(crate) mod capability;
/// Child environment filtering and proxy settings.
pub(crate) mod env;
/// Proxy destination rules.
pub(crate) mod hosts;
/// Resolution of declared powers into a launch policy.
pub(crate) mod policy;
/// macOS Seatbelt profiles and launcher arguments.
pub(crate) mod seatbelt;

#[cfg(test)]
mod tests;
