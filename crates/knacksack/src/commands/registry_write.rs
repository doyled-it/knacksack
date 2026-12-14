use std::io::{self, Write};

use semver::Version;
use serde_json::json;

use crate::{
    ExitCode, Globals,
    output::{diagnostic::Diagnostic, status::Status},
    registry_client::publish::{self, Action},
};

pub(super) fn publish(globals: &Globals, tag: Option<&str>, dry_run: bool) -> ExitCode {
    let result = (|| {
        let request = publish::prepare(tag)?;
        if dry_run {
            let field = |name: &str| request[name].as_str().unwrap_or_default();
            let status = Status::new("Would publish").summary(format!(
                "{} {} at commit {}",
                field("repo"),
                field("tag"),
                field("commit").get(..7).unwrap_or_default()
            ));
            if !globals.json {
                let _ = writeln!(io::stdout().lock(), "{request}");
            }
            return Ok(super::success(
                globals,
                &status,
                json!({
                    "action": "dry_run", "request": request,
                }),
            ));
        }
        let outcome = publish::send(Action::Publish, &request, prompt)?;
        Ok(super::success(globals, &outcome.status, outcome.fields))
    })();
    report(globals, result)
}

pub(super) fn owner_action(
    globals: &Globals,
    package: &str,
    version: &Version,
    reason: Option<&str>,
    action: Action,
) -> ExitCode {
    let result = (|| {
        let request = publish::owner_request(package, version, reason)?;
        let outcome = publish::send(action, &request, prompt)?;
        Ok(super::success(globals, &outcome.status, outcome.fields))
    })();
    report(globals, result)
}

fn prompt(code: &str, uri: &str) {
    let _ = writeln!(
        io::stderr().lock(),
        "Enter code {code} at {uri} to authorize this registry command."
    );
}

fn report(globals: &Globals, result: Result<ExitCode, Diagnostic>) -> ExitCode {
    result.unwrap_or_else(|error| super::report_sanitized(globals, &error))
}
