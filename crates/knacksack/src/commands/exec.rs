use crate::{ExitCode, cli::ExecArgs, output::sanitize, sandbox::launch};

pub(super) fn run(args: ExecArgs) -> ExitCode {
    let cause = match launch::start(
        &args.powers,
        &args.part,
        args.command_b64.as_deref(),
        args.expand_agent_tokens,
        args.argv,
        args.plugin_dir,
    ) {
        // The supervisor has already reaped the child and stopped its proxy.
        Ok(outcome) => {
            if let Some(error) = outcome.supervision_error {
                eprintln!(
                    "ks exec: cannot supervise {} inside the sandbox: {}.",
                    sanitize::text(&args.part),
                    sanitize::text(&error)
                );
            }
            std::process::exit(outcome.code);
        }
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
