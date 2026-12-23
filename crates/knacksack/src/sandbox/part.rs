//! Per-part sandbox status for reviews and diagnostics.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use serde::{Serialize, Serializer, ser::SerializeMap};

use crate::{
    agents::{
        Agent, ScopeId, build,
        marker::{Owned, OwnedPackage, Owner, OwnerIdentity},
        state::owner_path,
    },
    executable::{ExecPart, PartKind},
    lock::LockedPackage,
    powers::PowerTable,
    sync::{
        desired,
        session::{Skips, Stamp},
        trust::locked_part_runs_on,
    },
};

use super::{
    capability::{Capability, Enforcement, Mode, Os},
    generation::SandboxMode,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, Serialize)]
pub(crate) enum Run {
    On,
    Off,
    ProbeFailed,
    InstalledUnwrapped,
    InstalledWrapped,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, Serialize)]
pub(crate) enum Launch {
    Command,
    HeaderHelper,
    Agent,
    NotRun,
    UserConfig,
    Unknown,
}

impl Launch {
    pub(crate) fn for_part(part: &ExecPart, agent: Agent) -> Self {
        if !build::eligible_part(agent, part) {
            return Self::Agent;
        }
        match build::unwrapped_reason(agent, part) {
            Some(build::UnwrappedReason::UserConfigInEncodedCommand) => Self::UserConfig,
            None if part.kind == PartKind::Mcp && agent_address(part).is_some() => {
                Self::HeaderHelper
            }
            None => Self::Command,
        }
    }
}

pub(crate) fn agent_address(part: &ExecPart) -> Option<&str> {
    part.definitions
        .iter()
        .find_map(|(_, definition)| match part.kind {
            PartKind::Hook if definition["hook"]["type"] == "http" => {
                definition["hook"]["url"].as_str()
            }
            PartKind::Mcp => definition["url"].as_str(),
            _ => None,
        })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PartMode {
    Enforced,
    Partial,
    HelperOnly,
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
    WrappedWithoutLandlock,
    NoSeatbelt,
    WrappedWithoutSeatbelt,
    UnsupportedPlatform,
    NoTable,
    AgentLaunch,
    AgentDoesNotRun,
    UserConfigInEncodedCommand,
    CommandFormUnavailable,
    InstalledUnwrapped,
    LinuxHostAllowlist,
    LinuxTcpUnavailable,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct State {
    pub mode: PartMode,
    pub not_enforced: Vec<&'static str>,
    pub reason: Option<Reason>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct States(pub BTreeMap<&'static str, State>);

impl States {
    pub(crate) fn add_json_fields(&self, fields: &mut serde_json::Value) {
        let serde_json::Value::Object(status) =
            serde_json::to_value(self).expect("sandbox states serialize")
        else {
            unreachable!("sandbox states serialize as an object")
        };
        fields
            .as_object_mut()
            .expect("executable fields are an object")
            .extend(status);
    }
}

impl Serialize for States {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let common = self
            .0
            .values()
            .next()
            .filter(|first| self.0.values().all(|state| state == *first));
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("sandbox", &common)?;
        if common.is_none() && !self.0.is_empty() {
            map.serialize_entry("sandbox_by_agent", &self.0)?;
        }
        map.end()
    }
}

pub(crate) fn state(
    capability: Capability,
    run: Run,
    launch: Launch,
    table: Option<&PowerTable>,
) -> State {
    state_for_declaration(
        capability,
        run,
        launch,
        table.map(|table| !table.net.is_empty()),
    )
}

pub(crate) fn state_for_declaration(
    capability: Capability,
    run: Run,
    launch: Launch,
    declares_hosts: Option<bool>,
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
        Launch::NotRun => return unrestricted(DeclaredOnly, AgentDoesNotRun),
        Launch::UserConfig => return unrestricted(DeclaredOnly, UserConfigInEncodedCommand),
        Launch::Unknown => {
            return unrestricted(DeclaredOnly, CommandFormUnavailable);
        }
        Launch::Command | Launch::HeaderHelper => {}
    }
    let Some(declares_hosts) = declares_hosts else {
        return unrestricted(Unsandboxed, NoTable);
    };
    match run {
        Run::Off => return unrestricted(Off, Disabled),
        Run::ProbeFailed => return unrestricted(Off, ProbeFailed),
        Run::On | Run::InstalledUnwrapped | Run::InstalledWrapped => {}
    }
    let enforcement = Enforcement::for_capability(&capability);
    if enforcement.fs == Mode::NotEnforced {
        let reason = match capability.os {
            Os::Linux if run == Run::InstalledWrapped => WrappedWithoutLandlock,
            Os::Linux => NoLandlock,
            Os::Macos if run == Run::InstalledWrapped => WrappedWithoutSeatbelt,
            Os::Macos => NoSeatbelt,
            Os::Windows | Os::Other => UnsupportedPlatform,
        };
        return unrestricted(PartMode::None, reason);
    }
    if run == Run::InstalledUnwrapped {
        return unrestricted(DeclaredOnly, InstalledUnwrapped);
    }

    let (network, reason) = if declares_hosts {
        (enforcement.net_when_declared, LinuxHostAllowlist)
    } else {
        (enforcement.net_when_none, LinuxTcpUnavailable)
    };
    let helper_only = launch == Launch::HeaderHelper;
    let net_open = network == Mode::NotEnforced;
    let not_enforced: Vec<_> = [
        ("fs", enforcement.fs == Mode::NotEnforced),
        ("exec", enforcement.exec == Mode::NotEnforced),
        ("env", enforcement.env == Mode::NotEnforced),
        ("net", net_open || helper_only),
        ("udp", enforcement.udp_open),
        ("unix_sockets", enforcement.fs_sockets_open),
        ("truncate", enforcement.truncate_open),
        ("exec_ceiling", enforcement.exec_by_name_only),
    ]
    .into_iter()
    .filter_map(|(power, open)| open.then_some(power))
    .collect();
    State {
        mode: if helper_only {
            PartMode::HelperOnly
        } else if not_enforced.is_empty() {
            Enforced
        } else {
            Partial
        },
        not_enforced,
        reason: net_open.then_some(reason),
    }
}

pub(crate) struct ScopeStatus {
    pub capability: Capability,
    pub project: bool,
    pub disabled: bool,
    skipped: Skips,
    probe_failures: BTreeMap<String, BTreeSet<String>>,
    pub owners: [(Agent, Owned); 2],
}

impl ScopeStatus {
    pub(crate) fn read(state_dir: &Path, scope: &ScopeId, stamp: Option<&Stamp>) -> Self {
        Self {
            capability: Capability::detect(),
            project: scope.root().is_some(),
            disabled: stamp.is_some_and(|stamp| stamp.sandbox_mode == SandboxMode::Off),
            skipped: stamp.map(|stamp| stamp.skipped.clone()).unwrap_or_default(),
            probe_failures: stamp.map(Stamp::probe_failures).unwrap_or_default(),
            owners: [Agent::Claude, Agent::Codex].map(|agent| {
                let owner = Owner::read(
                    &owner_path(state_dir, agent, scope),
                    &OwnerIdentity::new(agent, scope),
                )
                .ok()
                .flatten();
                (agent, owner)
            }),
        }
    }

    pub(crate) fn run(&self, package: &LockedPackage, agent: Agent) -> Run {
        match self
            .installed(package, agent)
            .map(|installed| installed.sandbox)
        {
            Some(SandboxMode::Enforced) => Run::InstalledWrapped,
            Some(SandboxMode::Off) if self.disabled => Run::Off,
            Some(SandboxMode::Off)
                if self
                    .probe_failures
                    .get(agent.as_str())
                    .is_some_and(|packages| packages.contains(&package.name)) =>
            {
                Run::ProbeFailed
            }
            Some(SandboxMode::Off | SandboxMode::None) => Run::InstalledUnwrapped,
            None => Run::On,
        }
    }

    pub(crate) fn installed(&self, package: &LockedPackage, agent: Agent) -> Option<&OwnedPackage> {
        self.owners
            .iter()
            .find(|(target, _)| *target == agent)?
            .1
            .as_ref()?
            .packages
            .iter()
            .find(|installed| {
                installed.name == package.name
                    && installed.source == package.source
                    && installed.store_checksum == package.checksum
            })
    }

    pub(crate) fn runs(&self, package: &LockedPackage, part: &ExecPart, agent: Agent) -> bool {
        desired::targets(package, agent)
            && locked_part_runs_on(part, agent)
            && !self
                .skipped
                .get(agent.as_str())
                .is_some_and(|skips| skips.contains_key(&package.name))
            && !(self.project && agent == Agent::Codex && part.kind == PartKind::Mcp)
    }

    pub(crate) fn states(
        &self,
        package: &LockedPackage,
        part: &ExecPart,
        table: Option<&PowerTable>,
    ) -> States {
        States(
            [Agent::Claude, Agent::Codex]
                .into_iter()
                .filter(|&agent| self.runs(package, part, agent))
                .map(|agent| {
                    let launch = Launch::for_part(part, agent);
                    (
                        agent.as_str(),
                        state(self.capability, self.run(package, agent), launch, table),
                    )
                })
                .collect(),
        )
    }
}
