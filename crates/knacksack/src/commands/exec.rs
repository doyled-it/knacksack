use crate::{ExitCode, cli::ExecArgs, output::sanitize, sandbox::launch};

pub(super) fn run(args: ExecArgs) -> ExitCode {
    let cause = match launch::start(
        &args.powers,
        &args.part,
        args.command_b64.as_deref(),
        args.argv,
        args.plugin_dir,
    ) {
        // The supervisor has already reaped the child and stopped its proxy.
        Ok(code) => std::process::exit(code),
        Err(cause) => cause,
    };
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
