//! Add dependency declarations and reconcile the scope.

use crate::{
    ExitCode, Globals,
    cli::AddArgs,
    manifest::DependencySpec,
    sync::edit::{Add, Operation},
};

pub(super) fn run(globals: &Globals, args: AddArgs) -> ExitCode {
    let overrides = DependencySpec {
        git: args.git,
        subdir: args.subdir,
        marketplace: args.marketplace,
        registry: args.registry,
        path: args.path,
        rev: args.rev,
        branch: args.branch,
        tag: args.tag,
        without: args.without,
        agents: args.agent,
        ..Default::default()
    };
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
