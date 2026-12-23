use crate::{ExitCode, cli::ExecArgs, output::sanitize, sandbox::launch};

pub(super) fn run(args: ExecArgs) -> ExitCode {
    let Err(cause) = launch::start(
        &args.powers,
        &args.part,
        args.command_b64.as_deref(),
        args.argv,
        args.plugin_dir,
    );
    eprintln!(
        "ks exec: cannot start {} inside the sandbox: {}. The command was not run.",
        sanitize::text(&args.part),
        sanitize::text(&cause)
    );
    if args.blocking {
        ExitCode::Usage
    } else {
        ExitCode::CannotExecute
    }
}
