//! Per-part sandbox status for reviews and diagnostics.

use serde::Serialize;

use crate::powers::PowerTable;

use super::capability::{Capability, Enforcement, Mode, Os};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Run {
    On,
    Off,
    ProbeFailed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Launch {
    Command,
    Agent,
    UserConfig,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PartMode {
    Enforced,
    Partial,
    None,
    Off,
    Unsandboxed,
    DeclaredOnly,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Reason {
    Disabled,
    ProbeFailed,
    NoLandlock,
    NoSeatbelt,
    UnsupportedPlatform,
    NoTable,
    AgentLaunch,
    UserConfigInEncodedCommand,
    CommandFormUnavailable,
    LinuxHostAllowlist,
    LinuxTcpUnavailable,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct State {
    pub mode: PartMode,
    pub not_enforced: Vec<&'static str>,
    pub reason: Option<Reason>,
}

pub(crate) fn state(
    capability: Capability,
    run: Run,
    launch: Launch,
    table: Option<&PowerTable>,
) -> State {
    use PartMode::{DeclaredOnly, Enforced, Off, Partial, Unsandboxed};
    use Reason::*;

    let unrestricted = |mode, reason| State {
        mode,
        not_enforced: vec!["fs", "exec", "env", "net"],
        reason: Some(reason),
    };
    match launch {
        Launch::Agent => return unrestricted(DeclaredOnly, AgentLaunch),
        Launch::UserConfig => return unrestricted(DeclaredOnly, UserConfigInEncodedCommand),
        Launch::Unknown if table.is_some() => {
            return unrestricted(DeclaredOnly, CommandFormUnavailable);
        }
        Launch::Unknown | Launch::Command => {}
    }
    let Some(table) = table else {
        return unrestricted(Unsandboxed, NoTable);
    };
    match run {
        Run::Off => return unrestricted(Off, Disabled),
        Run::ProbeFailed => return unrestricted(Off, ProbeFailed),
        Run::On => {}
    }
    let enforcement = Enforcement::for_capability(&capability);
    if enforcement.fs == Mode::NotEnforced {
        let reason = match capability.os {
            Os::Linux => NoLandlock,
            Os::Macos => NoSeatbelt,
            Os::Windows | Os::Other => UnsupportedPlatform,
        };
        return unrestricted(PartMode::None, reason);
    }

    let (network, reason) = if !table.net.is_empty() {
        (enforcement.net_when_declared, LinuxHostAllowlist)
    } else {
        (enforcement.net_when_none, LinuxTcpUnavailable)
    };
    let net_open = network == Mode::NotEnforced;
    let not_enforced: Vec<_> = [
        ("fs", enforcement.fs == Mode::NotEnforced),
        ("exec", enforcement.exec == Mode::NotEnforced),
        ("env", enforcement.env == Mode::NotEnforced),
        ("net", net_open),
        ("udp", enforcement.udp_open),
        ("unix_sockets", enforcement.fs_sockets_open),
        ("truncate", enforcement.truncate_open),
        ("exec_ceiling", enforcement.exec_by_name_only),
    ]
    .into_iter()
    .filter_map(|(power, open)| open.then_some(power))
    .collect();
    State {
        mode: if not_enforced.is_empty() {
            Enforced
        } else {
            Partial
        },
        not_enforced,
        reason: net_open.then_some(reason),
    }
}
