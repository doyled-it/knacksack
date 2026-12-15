//! Explain a locked package's dependency chains.

use serde_json::json;

use crate::{
    ExitCode, Globals,
    output::{diagnostic::Diagnostic, sync},
    sync::graph::{Graph, SelectionError},
};

pub(super) fn run(globals: &Globals, query: &str) -> ExitCode {
    let result = super::scope::read_graph(globals).and_then(|(manifest, lock)| {
        let graph = Graph::new(&manifest, &lock);
        let chains = graph.why(query).map_err(|error| match error {
            SelectionError::Ambiguous(sources) => Diagnostic::new(
                format!("package name {query:?} is ambiguous"),
                ExitCode::Failure,
            )
            .cause(sources.join(", "))
            .help("run `ks why <source>` with one of the full sources"),
            SelectionError::Missing(names) => Diagnostic::new(
                format!("package {query:?} is missing from ks.lock"),
                ExitCode::Failure,
            )
            .cause(if names.is_empty() {
                "the lock contains no packages".into()
            } else {
                format!("nearest names: {}", names.join(", "))
            })
            .help("run `ks list` to see locked packages"),
        })?;
        if !globals.json {
            sync::lines(chains.iter().map(|chain| {
                let names: Vec<_> = chain.iter().map(|p| p.name.as_str()).collect();
                format!(
                    "{} ({} is required in ks.toml)",
                    names.join(" -> "),
                    names[0]
                )
            }));
        }
        Ok(json!({"packages": chains.iter().map(|chain| chain.iter()
            .map(|package| sync::package(package)).collect::<Vec<_>>()).collect::<Vec<_>>()}))
    });
    match result {
        Ok(fields) => sync::data(globals, fields),
        Err(error) => sync::failure(globals, &error, Default::default()),
    }
}
