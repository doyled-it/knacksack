//! Remove direct dependencies and reconcile the pruned lock.

use crate::{ExitCode, Globals, agents::Agent, sync::edit::Operation};

pub(super) fn run(
    globals: &Globals,
    names: &[String],
    agents: &[Agent],
    trust: bool,
    skip_registry_check: bool,
) -> ExitCode {
    super::sync::run_operation(
        globals,
        "remove",
        Operation::Remove(names),
        agents,
        false,
        trust,
        skip_registry_check,
    )
}
