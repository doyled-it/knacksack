use std::{
    env,
    io::{self, Write},
};

use anstream::AutoStream;
use serde_json::{Map, json};

use crate::{
    ExitCode, Globals,
    author::{Kind, scaffold},
    output::{diagnostic::Diagnostic, json::success_document, status::Status, theme::Theme},
};

pub(super) fn run(globals: &Globals, kind: Kind, name: Option<&str>, standalone: bool) -> ExitCode {
    let result = env::current_dir()
        .map_err(|error| {
            Diagnostic::new("cannot open the current directory", ExitCode::Failure)
                .cause(error.to_string())
        })
        .and_then(|cwd| scaffold::create(&cwd, name, kind, standalone));
    let scaffold::Scaffold {
        name: package,
        files: count,
        next,
    } = match result {
        Ok(scaffold) => scaffold,
        Err(diagnostic) => return super::report(globals, &diagnostic, None),
    };
    if globals.json {
        let document = success_document(Some(Map::from_iter([
            ("name".into(), json!(package)),
            ("kind".into(), json!(kind.as_str())),
            ("files".into(), json!(count)),
            ("next".into(), json!(next)),
        ])));
        let _ = writeln!(io::stdout().lock(), "{document}");
    } else if !globals.quiet {
        let noun = if count == 1 { "file" } else { "files" };
        let status = Status::new("Created")
            .suffix(format!(" {} `{package}` in {count} {noun}", kind.as_str()))
            .next(next);
        let (theme, colour) = Theme::stderr_with_stream_colour(globals);
        let _ = status.render(&mut AutoStream::new(io::stderr().lock(), colour), &theme);
    }
    ExitCode::Success
}
