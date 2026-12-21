//! Add dependency declarations and reconcile the scope.

use crate::{
    ExitCode, Globals,
    cli::AddArgs,
    sync::edit::{Add, Operation},
};

pub(super) fn run(globals: &Globals, args: AddArgs) -> ExitCode {
    let overrides = args.overrides();
    super::sync::run_operation(
        globals,
        "add",
        Operation::Add(Add {
            specs: &args.pkg,
            overrides: &overrides,
        }),
        &[],
        false,
        args.trust,
        args.skip_registry_check,
    )
}
