//! Sandbox policy, profile generation, and launch for executable plugin parts.

// Capability and proxy helpers are also used by the upcoming backends.
#![allow(dead_code)]

/// Operating system sandbox capabilities.
pub(crate) mod capability;
mod command;
/// Child environment filtering and proxy settings.
pub(crate) mod env;
/// Proxy destination rules.
pub(crate) mod hosts;
pub(crate) mod launch;
/// Resolution of declared powers into a launch policy.
pub(crate) mod policy;
/// macOS Seatbelt profiles and launcher arguments.
pub(crate) mod seatbelt;

#[cfg(test)]
mod command_tests;
#[cfg(test)]
mod tests;
