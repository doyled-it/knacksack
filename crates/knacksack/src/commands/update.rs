//! Refresh eligible versions and apply the resulting lock.

use crate::{
    ExitCode, Globals, agents::Agent, resolve::lockgen::UpgradeSpec, sync::edit::Operation,
};

pub(super) fn run(
    globals: &Globals,
    name: Option<String>,
    agents: &[Agent],
    dry_run: bool,
    trust: bool,
    skip_registry_check: bool,
) -> ExitCode {
    let upgrade = name.map_or(UpgradeSpec::All, |name| UpgradeSpec::Names(vec![name]));
    super::sync::run_operation(
        globals,
        "update",
        Operation::Update(upgrade),
        agents,
        dry_run,
        trust,
        skip_registry_check,
    )
}
