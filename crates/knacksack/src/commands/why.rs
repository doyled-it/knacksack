//! Explain a locked package's dependency chains.

use std::{
    io::{self, Write},
    path::Path,
};

use knacksack_index::code::read_parts;
use serde_json::json;

use crate::{
    ExitCode, Globals,
    agents::{Agent, PackageKind},
    executable::ExecPart,
    lock::{Approval, Lock, LockedPackage, approval_manifest},
    manifest::Manifest,
    marketplace::folder,
    output::{
        code::{self, CodeView, MarkdownShell, PartFindings},
        diagnostic::Diagnostic,
        powers, sanitize, sync,
        theme::Theme,
    },
    sandbox::part::{ScopeStatus, States, agent_address},
    store::{Store, StoreEnv, cache_dir},
    sync::{
        desired,
        graph::{Graph, SelectionError},
        trust::locked_part_runs_on,
    },
};

struct ReadPackage {
    kind: PackageKind,
    manifest: Manifest,
    parts: Vec<(ExecPart, PartFindings, States)>,
    markdown_shell: Vec<MarkdownShell>,
}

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
        let manifest_dir = paths.manifest.parent().expect("scope paths have a parent");
        let package = chains
            .first()
            .and_then(|chain| chain.last())
            .expect("a successful query has a chain to the package");
        let folder = folder_location(&lock, manifest_dir, package);
        let store = cache_dir(&StoreEnv::from_process())
            .and_then(Store::open)
            .ok();
        let sandbox = super::scope::sandbox_status(globals, &paths)?;
        let reading = read_package(store.as_ref(), manifest_dir, package, &sandbox);
        if matches!(reading, Ok(None)) && !package.source.as_str().starts_with("path+") {
            let scope = if globals.global { " -g" } else { "" };
            let separator = if query.starts_with('-') { " --" } else { "" };
            let query = crate::sync::edit::quote_argument(query);
            sync::notices(
                globals,
                &[Diagnostic::note("the locked package tree is unavailable")
                    .help(format!("run `ks lock{scope} --restore-cache` to fetch the locked package trees"))
                    .help(format!("when the tree is available, rerun `ks why{scope}{separator} {query}`"))],
                &[],
            );
        }
        if !globals.json {
            let theme = Theme::for_stdout(globals);
            let _ = write_explanation(
                &mut io::stdout().lock(),
                &theme,
                &chains,
                package,
                folder.as_ref(),
                &reading,
                globals.verbose > 0,
            );
        }
        let mut fields = json!({"packages": chains.iter().map(|chain| chain.iter()
            .map(|package| sync::package(package)).collect::<Vec<_>>()).collect::<Vec<_>>()});
        if let Some((declared, resolved)) = folder {
            fields["marketplace_folder"] = json!({"declared": declared, "resolved": resolved});
        }
        if globals.json && let Ok(Some(reading)) = reading {
            fields["executables"] = json!(reading.parts.iter().map(|(part, findings, sandbox)| {
                let mut fields = json!({"kind": part.kind.as_str(), "id": part.id, "path": part.definition_path, "code": CodeView::from(findings)});
                sandbox.add_json_fields(&mut fields);
                fields
            }).collect::<Vec<_>>());
            if !reading.markdown_shell.is_empty() {
                fields["markdown_shell"] = json!(reading.markdown_shell);
            }
        }
        Ok(fields)
    });
    match result {
        Ok(fields) => sync::data(globals, fields),
        Err(error) => sync::failure(globals, &error, Default::default()),
    }
}

fn read_package(
    store: Option<&Store>,
    manifest_dir: &Path,
    package: &LockedPackage,
    sandbox: &ScopeStatus,
) -> Result<Option<ReadPackage>, String> {
    let Some(entries) = super::scope::verified_package_entries(store, manifest_dir, package) else {
        return Ok(None);
    };
    let (kind, selection) =
        super::scope::local_parts(&entries, package).map_err(|error| error.to_string())?;
    let manifest = approval_manifest(&entries)?;
    let markdown_shell = code::markdown_shell(
        &entries,
        kind,
        desired::targets(package, Agent::Claude),
        &package.without,
    );
    let runs = |part: &ExecPart| {
        [Agent::Claude, Agent::Codex]
            .into_iter()
            .any(|agent| desired::targets(package, agent) && locked_part_runs_on(part, agent))
    };
    let requested: Vec<_> = selection.parts.iter().filter(|part| runs(part)).collect();
    let readings = read_parts(&entries, &selection, &requested);
    let parts = selection
        .parts
        .into_iter()
        .filter(runs)
        .zip(readings)
        .map(|(part, findings)| {
            let findings = code::part_findings(&part, findings);
            let (_, powers) = Approval::for_part(&part, &manifest);
            let table = powers.map(crate::manifest::Powers::table);
            let state = sandbox.states(package, &part, table.as_ref());
            (part, findings, state)
        })
        .collect();
    Ok(Some(ReadPackage {
        kind,
        manifest,
        parts,
        markdown_shell,
    }))
}

fn folder_location<'a>(
    lock: &'a Lock,
    base: &Path,
    package: &LockedPackage,
) -> Option<(&'a str, String)> {
    let record = folder::locked_record(lock, package)?;
    let resolved = folder::directory(base, &record.path).ok()?;
    if resolved.starts_with(base.canonicalize().ok()?) {
        return None;
    }
    let resolved = resolved.display().to_string();
    #[cfg(windows)]
    let resolved = resolved.trim_start_matches(r"\\?\").replace('\\', "/");
    Some((&record.path, resolved))
}

fn write_explanation(
    out: &mut impl Write,
    theme: &Theme,
    chains: &[Vec<&LockedPackage>],
    package: &LockedPackage,
    folder: Option<&(&str, String)>,
    reading: &Result<Option<ReadPackage>, String>,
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
    if let Some((declared, resolved)) = folder {
        writeln!(
            out,
            "  marketplace folder: {} ({})",
            sanitize::text(declared),
            sanitize::text(resolved)
        )?;
    }

    let skipped = |approval: &Approval| {
        package
            .without
            .iter()
            .any(|exclusion| approval.excluded_by(exclusion))
    };
    if let Ok(Some(reading)) = reading {
        let mut labels = Vec::new();
        for (part, _, sandbox) in &reading.parts {
            let (_, declaration) = Approval::for_part(part, &reading.manifest);
            let label = super::scope::local_part_label(reading.kind, part, verbose);
            writeln!(out, "  {}", sanitize::entry(&label))?;
            writeln!(out, "    {}", crate::agents::parts::execution_detail(part))?;
            let table = declaration.map(crate::manifest::Powers::table);
            powers::write_sandbox_review(
                out,
                theme,
                "    ",
                table.as_ref(),
                verbose,
                (sandbox, agent_address(part)),
            )?;
            labels.push(label);
        }
        let findings = labels
            .iter()
            .zip(&reading.parts)
            .map(|(label, (_, findings, _))| (label.as_str(), Some(findings)));
        code::write_prompt(out, theme, findings, verbose, "  ")?;
        return code::write_markdown_shell(
            out,
            theme,
            &reading.markdown_shell,
            verbose,
            "  ",
            None,
        );
    }
    let error = reading.as_ref().err();
    if error.is_some() || package.approvals.is_empty() {
        let warning = theme.paint(Theme::warning(), super::scope::PARTS_UNREADABLE);
        writeln!(out, "  {warning}")?;
        if let Some(error) = error {
            writeln!(out, "    {}", sanitize::text(error))?;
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
