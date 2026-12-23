//! Sandbox policy, profile generation, and launch for executable plugin parts.

/// Operating system sandbox capabilities.
pub(crate) mod capability;
pub(crate) mod command;
#[cfg(any(target_os = "linux", test))]
mod elf;
/// Child environment filtering and proxy settings.
#[cfg(any(target_os = "linux", target_os = "macos", test))]
pub(crate) mod env;
pub(crate) mod generation;
/// Proxy destination rules.
#[allow(dead_code)]
pub(crate) mod hosts;
#[cfg(target_os = "linux")]
mod landlock;
pub(crate) mod launch;
pub(crate) mod observed;
pub(crate) mod part;
pub(crate) const TEMP_COMPONENTS: [&str; 2] = ["sandbox", "tmp"];
pub(crate) const DENIAL_LOG_LIMIT: u64 = 256 * 1024;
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

/// Whether this kind has a launch form the sandbox can wrap.
/// This is kind-level only. An individual part still needs a supported command.
pub(crate) fn held(kind: crate::executable::PartKind) -> bool {
    use crate::executable::PartKind;
    match kind {
        PartKind::Hook | PartKind::Mcp | PartKind::Lsp | PartKind::Monitor | PartKind::Setting => {
            true
        }
        // Modules are loaded into the agent process and have no launch command.
        PartKind::Module => false,
    }
}

#[cfg(test)]
#[test]
fn sandbox_holds_command_bearing_part_kinds() {
    use crate::executable::PartKind;
    assert!(held(PartKind::Hook));
    assert!(held(PartKind::Mcp));
    assert!(held(PartKind::Lsp));
    assert!(held(PartKind::Monitor));
    assert!(!held(PartKind::Module));
    assert!(held(PartKind::Setting));
}
