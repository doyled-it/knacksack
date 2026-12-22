//! Sandbox policy, profile generation, and launch for executable plugin parts.

/// Operating system sandbox capabilities.
#[cfg(any(target_os = "linux", target_os = "macos", test))]
pub(crate) mod capability;
mod command;
#[cfg(any(target_os = "linux", test))]
mod elf;
/// Child environment filtering and proxy settings.
#[cfg(any(target_os = "linux", target_os = "macos", test))]
pub(crate) mod env;
/// Proxy destination rules.
#[allow(dead_code)]
pub(crate) mod hosts;
#[cfg(target_os = "linux")]
mod landlock;
pub(crate) mod launch;
/// Resolution of declared powers into a launch policy.
#[cfg(any(target_os = "linux", target_os = "macos", test))]
pub(crate) mod policy;
#[cfg(target_os = "macos")]
mod proxy;
/// macOS Seatbelt profiles and launcher arguments.
#[cfg(any(target_os = "macos", test))]
pub(crate) mod seatbelt;

#[cfg(test)]
mod command_tests;
#[cfg(test)]
mod tests;
