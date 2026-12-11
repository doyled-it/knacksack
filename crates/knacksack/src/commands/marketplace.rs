use std::{
    env,
    io::{self, Write},
    path::Path,
};

use anstream::AutoStream;
use serde_json::{Map, Value, json};

use crate::{
    ExitCode, Globals,
    author::{GeneratedFile, Generation, build},
    output::{diagnostic::Diagnostic, json::success_document, status::Status, theme::Theme},
};

pub(super) fn run(globals: &Globals, check: bool) -> ExitCode {
    let result = env::current_dir()
        .map_err(|error| {
            Diagnostic::new("cannot open the current directory", ExitCode::Failure)
                .cause(error.to_string())
        })
        .and_then(|root| {
            let files = build::prepare(&root)?;
            Ok(publish(globals, check, &root, &files))
        });
    result.unwrap_or_else(|diagnostic| super::report(globals, &diagnostic, None))
}

fn publish(globals: &Globals, check: bool, root: &Path, files: &[GeneratedFile]) -> ExitCode {
    let changed = files
        .iter()
        .filter(|file| file.generation() == Generation::Written);
    if check && changed.clone().next().is_some() {
        let mut diagnostic =
            Diagnostic::new("marketplace generated files are stale", ExitCode::Failure)
                .help("run ks marketplace build");
        let mut stale = Vec::new();
        for file in changed {
            let path = relative_path(root, file.path());
            diagnostic = diagnostic.cause(path.clone());
            stale.push(json!({"path": path, "status": "stale"}));
        }
        return super::report_with_fields(
            globals,
            &diagnostic,
            None,
            Map::from_iter([("files".into(), json!(stale))]),
        );
    }

    let mut written = 0;
    let mut results = Vec::new();
    for file in files {
        let path = relative_path(root, file.path());
        let generation = if check {
            Ok(Generation::Unchanged)
        } else {
            file.write()
        };
        let status = match generation {
            Ok(Generation::Written) => {
                written += 1;
                "written"
            }
            Ok(Generation::Unchanged) => "unchanged",
            Err(error) => {
                return super::report(
                    globals,
                    &Diagnostic::new("cannot write marketplace file", ExitCode::Failure)
                        .cause(format!("`{path}`: {error}")),
                    None,
                );
            }
        };
        if globals.json {
            results.push(json!({"path": path, "status": status}));
        }
    }
    if globals.json {
        let document = success_document(Some(Map::from_iter([(
            "files".into(),
            Value::Array(results),
        )])));
        let _ = writeln!(io::stdout().lock(), "{document}");
    } else if !globals.quiet {
        let status = Status::new("Wrote")
            .count(written, "file")
            .suffix(format!(", {} unchanged", files.len() - written));
        let (theme, colour) = Theme::stderr_with_stream_colour(globals);
        let _ = status.render(&mut AutoStream::new(io::stderr().lock(), colour), &theme);
    }
    ExitCode::Success
}

fn relative_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .iter()
        .map(|part| part.to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}
