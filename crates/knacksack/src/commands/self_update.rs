use std::env;
use std::error::Error;
use std::io::{self, IsTerminal, Write};
use std::path::Path;

use anstream::AutoStream;
use semver::Version;
use serde_json::{Map, Value, json};

use crate::output::{diagnostic::Diagnostic, json::success_document, status::Status, theme::Theme};
use crate::{ExitCode, Globals};

mod install;
mod release;

use install::{InstallKind, Stage, StageError};
use release::{Release, ReleaseAsset};

const CURRENT: &str = env!("CARGO_PKG_VERSION");
const RETRY: &str = "run `ks self update` to try again";
const SWAP_HELP: &str = "close other programs that use the installed binaries and run `ks self update` again, or install both binaries from https://github.com/doyled-it/knacksack/releases/latest";
const MANUAL: &str =
    "install both binaries from https://github.com/doyled-it/knacksack/releases/latest";

pub(super) fn run(check: bool, globals: &Globals) -> ExitCode {
    match update(check, globals) {
        Ok(result) => {
            if globals.json {
                let _ = writeln!(
                    io::stdout().lock(),
                    "{}",
                    success_document(Some(result.fields))
                );
            } else {
                print_status(globals, &result.status);
            }
            ExitCode::Success
        }
        Err(diagnostic) => super::report(globals, &diagnostic, None),
    }
}

fn update(check: bool, globals: &Globals) -> Result<Outcome, Diagnostic> {
    let exe = env::current_exe()
        .and_then(|path| path.canonicalize())
        .map_err(|err| failure("could not locate the installed executable", err, MANUAL))?;
    if install::installed_name(&exe).is_none() || in_cargo_build_tree(&exe) {
        let script = if cfg!(windows) {
            "install.ps1"
        } else {
            "install.sh"
        };
        return Err(failure(
            "this executable is not a knacksack install target",
            exe.display(),
            &format!(
                "reinstall with the `{script}` install script from https://github.com/doyled-it/knacksack/releases/latest"
            ),
        ));
    }
    update_installed(&exe, check, globals)
}

#[cfg(unix)]
fn refresh_launcher(exe: &Path, globals: &Globals) {
    use crate::{
        agents::{
            AdapterError,
            state::{StateEnv, state_dir},
        },
        sandbox::generation::{Launcher, launcher_recorded},
    };
    let refresh = || -> Result<(), AdapterError> {
        let state = state_dir(&StateEnv::from_process())?;
        if launcher_recorded(&state)? {
            Launcher::inspect(&state, exe)?.refresh()?;
        }
        Ok(())
    };
    if let Err(error) = refresh() {
        let warning =
            Diagnostic::warning("updated knacksack but could not refresh the sandbox launcher")
                .cause(error.to_string())
                .help("check the launcher directory and its permissions, then run ks sync");
        let (theme, colour) = Theme::stderr_with_stream_colour(globals);
        let _ = warning.render(&mut AutoStream::new(io::stderr().lock(), colour), &theme);
    }
}

fn update_installed(exe: &Path, check: bool, globals: &Globals) -> Result<Outcome, Diagnostic> {
    let dir = exe.parent().ok_or_else(|| {
        failure(
            "could not locate the install directory",
            exe.display(),
            MANUAL,
        )
    })?;
    let manager = match install::kind_from_environment(exe) {
        InstallKind::Cargo => Some(("Cargo", "cargo install knacksack --force")),
        InstallKind::Homebrew => Some(("Homebrew", "brew upgrade knacksack")),
        InstallKind::Standalone => None,
    };
    if let Some((manager, command)) = manager {
        return Ok(Outcome::new(
            "managed_install",
            None,
            Status::new("Installed").summary(format!("with {manager}. Run `{command}` to upgrade")),
        )
        .field("manager", json!(manager))
        .field("upgrade_command", json!(command)));
    }

    let current = Version::parse(CURRENT).expect("Cargo supplies a valid package version");
    let release = Release::new();
    if io::stderr().is_terminal() {
        print_status(
            globals,
            &Status::new("Checking").summary("for a knacksack update"),
        );
    }
    let latest = release
        .latest()
        .map_err(|err| release_failure("could not check for a knacksack update", err.as_ref()))?;
    if !release::is_newer(&current, &latest) {
        if !check {
            if Stage::exists(dir) && staging(exe)?.restored {
                return Ok(Outcome::new(
                    "recovered",
                    Some(&latest),
                    Status::new("Restored")
                        .summary("the interrupted install. Run `ks self update` again"),
                ));
            }
            #[cfg(windows)]
            install::clean_old_if_idle(exe);
        }
        return Ok(Outcome::new(
            "up_to_date",
            Some(&latest),
            Status::new("Already up to date"),
        ));
    }
    if check {
        return Ok(Outcome::new(
            "update_available",
            Some(&latest),
            Status::new("Update").summary(format!("available for knacksack {CURRENT} to {latest}")),
        ));
    }

    install_latest(exe, &release, &latest)?;
    #[cfg(unix)]
    refresh_launcher(exe, globals);
    Ok(Outcome::new(
        "updated",
        Some(&latest),
        Status::new("Updated").summary(format!("knacksack {CURRENT} to {latest}")),
    ))
}

fn in_cargo_build_tree(exe: &Path) -> bool {
    exe.ancestors().skip(1).any(|dir| {
        dir.file_name()
            .is_some_and(|name| name == "debug" || name == "release")
            && dir
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|name| name == "target")
    })
}

fn staging(exe: &Path) -> Result<Stage, Diagnostic> {
    const HEADLINE: &str = "could not stage the knacksack update";
    Stage::new(exe).map_err(|err| match err {
        StageError::Io(err) => failure(
            HEADLINE,
            format!("{}: {err}", exe.parent().expect("validated installed executable").display()),
            "check that you can write to the install directory and run `ks self update` again",
        ),
        StageError::Occupied(path, err) => {
            let path = path.to_string_lossy();
            let command = if cfg!(windows) {
                format!("Remove-Item -Recurse -LiteralPath '{}'", path.replace('\'', "''"))
            } else {
                format!("rm -r -- '{}'", path.replace('\'', "'\\''"))
            };
            let suffix = env::consts::EXE_SUFFIX;
            failure(
                HEADLINE,
                format!("{path}: {err}"),
                &format!("if no update is running, check the staging directory for backup binaries such as `ks{suffix}.old` and `knacksack{suffix}.old` before removing it with `{command}`"),
            )
        }
    })
}

fn install_latest(exe: &Path, release: &Release, latest: &Version) -> Result<(), Diagnostic> {
    let asset = ReleaseAsset::for_host(latest).ok_or_else(|| {
        failure(
            "no prebuilt knacksack for this platform",
            env::consts::OS,
            "run `cargo install knacksack --force` to build from source",
        )
    })?;
    let mut stage = staging(exe)?;
    let mut destinations = stage
        .destinations()
        .map_err(|err| failure("could not update the installed binaries", err, MANUAL))?;
    let archive = stage.archive_path();
    release
        .download(&asset, &archive)
        .map_err(|err| release_failure("could not verify the knacksack download", err.as_ref()))?;
    install::extract(&archive, &asset.folder, &stage)
        .map_err(|err| failure("could not extract the knacksack binaries", err, MANUAL))?;
    stage
        .swap(&mut destinations)
        .map_err(|err| failure("could not replace the installed binaries", err, SWAP_HELP))
}

fn release_failure(headline: &str, cause: &(dyn Error + 'static)) -> Diagnostic {
    let help = match cause.downcast_ref::<ureq::Error>() {
        None | Some(ureq::Error::StatusCode(_)) => RETRY,
        Some(_) => "check the OS certificate store and proxy environment variables",
    };
    failure(headline, cause, help)
}

fn failure(headline: &str, cause: impl ToString, help: &str) -> Diagnostic {
    Diagnostic::new(headline, ExitCode::Failure)
        .cause(cause.to_string())
        .help(help)
}

fn print_status(globals: &Globals, status: &Status) {
    if !globals.quiet && !globals.json {
        let (theme, colour) = Theme::stderr_with_stream_colour(globals);
        let mut stderr = AutoStream::new(io::stderr().lock(), colour);
        let _ = status.render(&mut stderr, &theme);
    }
}

struct Outcome {
    status: Status,
    fields: Map<String, Value>,
}

impl Outcome {
    fn new(action: &str, latest: Option<&Version>, status: Status) -> Self {
        let mut result = Self {
            status,
            fields: Map::new(),
        }
        .field("action", json!(action))
        .field("current_version", json!(CURRENT));
        if let Some(latest) = latest {
            result = result.field("latest_version", json!(latest.to_string()));
        }
        result
    }

    fn field(mut self, key: &str, value: Value) -> Self {
        self.fields.insert(key.into(), value);
        self
    }
}
