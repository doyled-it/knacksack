/// Operating system families that affect sandbox enforcement.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Os {
    /// macOS with the Seatbelt sandbox available on supported systems.
    Macos,
    /// Linux with optional Landlock support.
    Linux,
    /// Windows.
    Windows,
    /// Any other operating system.
    Other,
}

impl Os {
    /// Operating system selected at compile time.
    pub(super) fn current() -> Self {
        match std::env::consts::OS {
            "macos" => Self::Macos,
            "linux" => Self::Linux,
            "windows" => Self::Windows,
            _ => Self::Other,
        }
    }
}

/// Sandbox features available to the launcher.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Capability {
    /// Operating system family.
    pub os: Os,
    /// Available Landlock ABI, if present.
    pub landlock_abi: Option<u8>,
    /// Whether the macOS Seatbelt launcher is available.
    pub sandbox_exec: bool,
}

impl Capability {
    /// Detect the sandbox support available to this process.
    pub fn detect() -> Self {
        #[cfg(target_os = "linux")]
        let landlock_abi = {
            use landlock::{ABI, RestrictSelf};

            // With no flags or no_new_privs request, this only queries support.
            RestrictSelf::default()
                .no_new_privs(false)
                .apply()
                .ok()
                .map(|status| ABI::from(status.landlock) as u8)
                .filter(|&abi| abi > 0)
        };
        #[cfg(not(target_os = "linux"))]
        let landlock_abi = None;
        #[cfg(target_os = "macos")]
        let sandbox_exec = std::path::Path::new(super::seatbelt::SANDBOX_EXEC).is_file();
        #[cfg(not(target_os = "macos"))]
        let sandbox_exec = false;

        Self {
            os: Os::current(),
            landlock_abi,
            sandbox_exec,
        }
    }
}

/// Whether a kind of power is enforced.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    /// The launcher can restrict this power.
    Enforced,
    /// The launcher cannot restrict this power.
    NotEnforced,
}

/// Enforcement available for each kind of declared power.
/// Landlock matches TCP ports, not hosts, so on Linux declared hosts are not enforced and file
/// access leaves local unix sockets reachable.
/// Linux limits which programs start directly. A part that can run code can start other programs.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Enforcement {
    /// Filesystem read and write enforcement.
    pub fs: Mode,
    /// Program execution enforcement.
    pub exec: Mode,
    /// Environment filtering.
    pub env: Mode,
    /// Whether the launcher can enforce a declared host allowlist.
    pub net_when_declared: Mode,
    /// Whether the launcher can block connections without a network declaration.
    pub net_when_none: Mode,
    /// Whether UDP stays open under the platform's sandbox.
    pub udp_open: bool,
    /// Whether filesystem Unix sockets stay open under the platform's sandbox.
    pub fs_sockets_open: bool,
    /// Whether the Linux filesystem rules leave truncation unrestricted.
    pub truncate_open: bool,
    /// Whether execution grants describe which programs can start directly.
    pub exec_by_name_only: bool,
}

#[allow(dead_code)]
impl Enforcement {
    /// Compute available enforcement from the platform and sandbox features.
    pub fn for_capability(capability: &Capability) -> Self {
        use Mode::{Enforced, NotEnforced};
        let (fs, env, net_when_declared, net_when_none) =
            match (capability.os, capability.landlock_abi) {
                (Os::Macos, _) if capability.sandbox_exec => {
                    (Enforced, Enforced, Enforced, Enforced)
                }
                (Os::Linux, Some(4..)) => (Enforced, Enforced, NotEnforced, Enforced),
                (Os::Linux, Some(1..=3)) => (Enforced, Enforced, NotEnforced, NotEnforced),
                (Os::Linux, _) => (NotEnforced, Enforced, NotEnforced, NotEnforced),
                _ => (NotEnforced, NotEnforced, NotEnforced, NotEnforced),
            };
        Self {
            fs,
            exec: fs,
            env,
            net_when_declared,
            net_when_none,
            udp_open: capability.os == Os::Linux,
            fs_sockets_open: capability.os == Os::Linux,
            truncate_open: matches!(
                (capability.os, capability.landlock_abi),
                (Os::Linux, Some(1 | 2))
            ),
            exec_by_name_only: capability.os == Os::Linux,
        }
    }

    /// Whether all four kinds can be enforced for every declaration.
    pub fn is_full(&self) -> bool {
        self.modes().iter().all(|&(_, mode)| mode == Mode::Enforced)
            && self.net_when_none == Mode::Enforced
    }

    /// Whether none of the four kinds have enforcement.
    pub fn is_none(&self) -> bool {
        self.modes()
            .iter()
            .all(|&(_, mode)| mode == Mode::NotEnforced)
            && self.net_when_none == Mode::NotEnforced
    }

    /// Return powers that lack enforcement for some declarations in display order.
    pub fn not_enforced(&self) -> Vec<&'static str> {
        self.modes()
            .into_iter()
            .filter_map(|(name, mode)| (mode == Mode::NotEnforced).then_some(name))
            .collect()
    }

    fn modes(&self) -> [(&'static str, Mode); 4] {
        [
            ("fs", self.fs),
            ("exec", self.exec),
            ("env", self.env),
            ("net", self.net_when_declared),
        ]
    }
}
