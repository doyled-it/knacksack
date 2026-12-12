use serde_json::json;

use crate::{
    ExitCode, Globals,
    author::{package, version},
    cli::VersionChange,
    output::status::Status,
};

pub(super) fn run(
    globals: &Globals,
    change: VersionChange,
    plugin: Option<&str>,
    dry_run: bool,
) -> ExitCode {
    let result = (|| {
        let selected = package::select(plugin)?;
        let current = &selected.package.version;
        let next = version::next(current, change)?;
        let files = version::update(&selected, &next, dry_run)?;
        let verb = if dry_run { "Would bump" } else { "Bumped" };
        let noun = if files.len() == 1 { "file" } else { "files" };
        let mut status = Status::new(verb).suffix(format!(
            " {} {current} to {next} in {} {noun}",
            selected.package.name,
            files.len()
        ));
        if !dry_run {
            status = status.next("commit the change, then run ks release");
        }
        let fields = json!({
            "package": selected.package.name,
            "previous_version": current.to_string(),
            "version": next.to_string(),
            "files": files,
            "dry_run": dry_run
        });
        Ok((status, fields))
    })();
    match result {
        Ok((status, fields)) => super::success(globals, &status, fields),
        Err(diagnostic) => super::report(globals, &diagnostic, None),
    }
}
