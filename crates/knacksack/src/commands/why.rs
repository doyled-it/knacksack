//! Explain a locked package's dependency chains.

use std::{
    io::{self, Write},
    path::Path,
};

use serde_json::json;

use crate::{
    ExitCode, Globals,
    lock::{Approval, LockedPackage, approval_manifest},
    output::{diagnostic::Diagnostic, powers, sanitize, sync, theme::Theme},
    store::{Store, StoreEnv, cache_dir},
    sync::graph::{Graph, SelectionError},
};

pub(super) fn run(globals: &Globals, query: &str) -> ExitCode {
    let result = super::scope::require_paths(globals, "why").and_then(|paths| {
        let (manifest, lock) = super::scope::read_graph_at(globals, &paths, "why")?;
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
            SelectionError::Unreachable(name) => Diagnostic::new(
                format!("package {name:?} is unreachable from the project dependencies"),
                ExitCode::Failure,
            )
            .cause(format!("{name:?} is in ks.lock with no chain from ks.toml"))
            .help(if globals.global {
                "run `ks lock -g`"
            } else {
                "run `ks lock`"
            }),
        })?;
        if !globals.json {
            let theme = Theme::for_stdout(globals);
            let store = cache_dir(&StoreEnv::from_process())
                .and_then(Store::open)
                .ok();
            let _ = write_explanation(
                &mut io::stdout().lock(),
                &theme,
                &chains,
                store.as_ref(),
                paths.manifest.parent().expect("scope paths have a parent"),
                globals.verbose > 0,
            );
        }
        Ok(json!({"packages": chains.iter().map(|chain| chain.iter()
            .map(|package| sync::package(package)).collect::<Vec<_>>()).collect::<Vec<_>>()}))
    });
    match result {
        Ok(fields) => sync::data(globals, fields),
        Err(error) => sync::failure(globals, &error, Default::default()),
    }
}

fn write_explanation(
    out: &mut impl Write,
    theme: &Theme,
    chains: &[Vec<&LockedPackage>],
    store: Option<&Store>,
    manifest_dir: &Path,
    verbose: bool,
) -> io::Result<()> {
    for chain in chains {
        let names: Vec<_> = chain.iter().map(|p| sanitize::text(&p.name)).collect();
        if let [name] = names.as_slice() {
            writeln!(out, "{name} (direct requirement in ks.toml)")?;
        } else {
            writeln!(out, "{}", names.join(" -> "))?;
        }
    }
    let Some(package) = chains.first().and_then(|chain| chain.last()) else {
        return Ok(());
    };

    let skipped = |approval: &Approval| {
        package
            .without
            .iter()
            .any(|exclusion| approval.excluded_by(exclusion))
    };
    let verified = super::scope::verified_package_entries(store, manifest_dir, package)
        .map(|entries| {
            let (kind, parts) =
                super::scope::local_parts(&entries, package).map_err(|error| error.to_string())?;
            let manifest = approval_manifest(&entries)?;
            Ok::<_, String>((kind, parts, manifest))
        })
        .transpose();
    let error = match verified {
        Ok(Some((kind, parts, manifest))) => {
            for part in crate::executable::approval_parts(&parts).filter(|part| {
                let id = crate::agents::PartId::from(*part);
                package.agents.is_empty() || package.agents.iter().any(|&agent| id.runs_on(agent))
            }) {
                let (_, declaration) = Approval::for_part(part, &manifest);
                let label = super::scope::local_part_label(kind, part, verbose);
                writeln!(out, "  {}", sanitize::entry(&label))?;
                if let Some(detail) = crate::agents::parts::execution_detail(part) {
                    writeln!(out, "    {detail}")?;
                }
                let table = declaration.map(crate::manifest::Powers::table);
                powers::write_review(out, theme, "    ", table.as_ref(), verbose)?;
            }
            return Ok(());
        }
        Ok(None) => None,
        Err(error) => Some(error),
    };
    if error.is_some() || package.approvals.is_empty() {
        let warning = theme.paint(Theme::warning(), super::scope::PARTS_UNREADABLE);
        writeln!(out, "  {warning}")?;
        if let Some(error) = error {
            writeln!(out, "    {}", sanitize::text(&error))?;
        }
    }
    if !package.approvals.is_empty() {
        let unavailable = theme.paint(Theme::warning(), "powers are not available");
        for approval in package
            .approvals
            .iter()
            .filter(|approval| !skipped(approval))
        {
            let label = sync::part_label(approval.kind, &approval.id, None, verbose);
            writeln!(out, "  {}", sanitize::entry(&label))?;
            writeln!(out, "    {unavailable}")?;
        }
    }
    Ok(())
}
