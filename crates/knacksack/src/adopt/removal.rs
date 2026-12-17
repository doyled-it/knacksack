use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::Path,
    time::Duration,
};

use serde::Serialize;

use crate::{
    agents::{
        AdapterError, AdapterWarning, Agent, NativeScope,
        claude::ClaudeAdapter,
        codex::CodexAdapter,
        state::{ScopeLock, atomic_write},
    },
    checksum::{Domain, Entry, EntryKind, checksum, entries_from_dir},
    lock::{Lock, LockedPackage},
    output::diagnostic::Diagnostic,
    sync::{
        edit::quote_argument,
        session::{SkipReason, Skips},
    },
};

use super::{
    Adoption, Candidate, Package, Plan, Removed, ResultSet, Skipped, locked_package, plan::failure,
};

pub(crate) enum Confirmation<'a> {
    SharedSettings(&'a str),
    Modified(&'a str),
}

pub(crate) fn remove(
    adoption: &Adoption<'_>,
    plan: &Plan,
    lock: &Lock,
    skips: &Skips,
    project_removal: bool,
    confirm: impl Fn(Confirmation<'_>) -> bool,
    report: &mut ResultSet,
) {
    let mut markets = BTreeMap::<_, BTreeSet<_>>::new();
    let journal = adoption.env.state_dir.join("adopt-journal.jsonl");
    let mut journal_written = false;
    let total = plan.packages.iter().map(|package| package.rows.len()).sum();
    crate::progress::phase("Removing native copies", Some(total));
    for package in &plan.packages {
        let locked = locked_package(lock, &package.locked.name).filter(|locked| {
            locked.source == package.locked.source && locked.checksum == package.locked.checksum
        });
        for row in &package.rows {
            crate::progress::step(&row.native.name);
            let key = &row.native.key;
            let Some(locked) = locked else {
                report.skipped.push(Skipped::candidate(
                    row,
                    "the resolved installation differs from the preview",
                ));
                continue;
            };
            if skips
                .get(row.agent.as_str())
                .and_then(|packages| packages.get(&locked.name))
                == Some(&SkipReason::AgentsOnly)
            {
                let reason = format!(
                    "{} cannot load this plugin's agent definitions. The native copy was kept.",
                    row.agent.display_name()
                );
                let mut skip = Skipped::candidate(row, reason);
                skip.problem = !plan.implicit_selection;
                if skip.problem {
                    skip.help = Some(format!(
                        "Run `{} plugin list --json` to see the native copy.",
                        row.agent.as_str()
                    ));
                }
                report.skipped.push(skip);
                continue;
            }
            crate::progress::note("Verifying managed copy");
            match gate(adoption, row, locked) {
                Ok(Some(note)) => report.notes.push(note),
                Ok(None) => {}
                Err(mut error) => {
                    let global = if adoption.session.scope.root().is_none() {
                        " -g"
                    } else {
                        ""
                    };
                    let help = if !error.help.is_empty() {
                        std::mem::take(&mut error.help).join(" ")
                    } else if row.agent == Agent::Codex {
                        "Run `codex plugin list --json` to inspect the managed copy.".into()
                    } else {
                        format!(
                            "Verify or repair the managed copy with `ks doctor{global} --fix`, then run `ks adopt{global} {key}`."
                        )
                    };
                    report
                        .skipped
                        .push(Skipped::candidate(row, super::plan::reason(error)).help(help));
                    continue;
                }
            }
            report.adopted.insert(locked.name.clone());
            if row.native.scope == NativeScope::Project
                && !project_removal
                && !confirm(Confirmation::SharedSettings(key))
            {
                let mut deferred = Skipped::candidate(
                    row,
                    format!("{key} remains installed in Claude Code project scope"),
                )
                .help(format!(
                    "To remove it later, run `ks adopt --remove-project-scope {key}`."
                ));
                deferred.problem = false;
                report.skipped.push(deferred);
                continue;
            }
            match edit_state(adoption, row, locked) {
                EditState::Modified if !confirm(Confirmation::Modified(key)) => {
                    report.skipped.push(
                        Skipped::candidate(
                            row,
                            "the native copy has local edits and removal was not confirmed",
                        )
                        .help(retry(adoption)),
                    );
                    continue;
                }
                EditState::Unknown(reason) => report.notes.push(row.note(&edit_notice(reason))),
                _ => {}
            }
            let adapter = adoption.adapter(row.agent);
            if let Err(error) = append_journal(&journal, row, None) {
                report.skipped.push(
                    Skipped::candidate(row, super::plan::reason(error)).help(retry(adoption)),
                );
                continue;
            }
            journal_written = true;
            let mut expected = row.native.clone();
            expected.marketplace_source = Some(row.source.clone());
            crate::progress::note("Removing native copy");
            let result = adapter.remove_native(adoption.env, &expected);
            if let Err(error) = result {
                let marked = append_journal(&journal, row, Some("removal_failed"));
                let help = if matches!(error, AdapterError::Conflict { .. }) {
                    retry(adoption)
                } else {
                    removal_command(row)
                };
                let help = match marked {
                    Ok(()) => {
                        format!("{help}. The reinstall journal marks this attempt as failed.")
                    }
                    Err(error) => {
                        report
                            .warnings
                            .push(Diagnostic::warning(super::plan::reason(error)));
                        format!(
                            "{help}. The reinstall journal records the attempt, and its failure marker could not be written."
                        )
                    }
                };
                report
                    .skipped
                    .push(Skipped::candidate(row, error.to_string()).help(help));
            } else {
                report.removed.push(Removed {
                    agent: row.agent.as_str(),
                    plugin: key.clone(),
                    scope: row.native.scope.as_str().into(),
                });
                markets
                    .entry(row.agent.as_str())
                    .or_default()
                    .insert(row.native.marketplace.as_str());
            }
        }
    }
    if journal_written {
        report
            .notes
            .push(format!("Reinstall journal: {}", journal.display()));
    }
    unused_marketplaces(adoption, &markets, report);
    for agent in [Agent::Claude, Agent::Codex]
        .into_iter()
        .filter(|agent| markets.contains_key(agent.as_str()))
    {
        let load = format!("restart {} to load the changes", agent.display_name());
        report.warnings.retain(|warning| warning.headline != load);
        report
            .warnings
            .push(crate::sync::notices::restart_after_removal(agent));
    }
}

fn unused_marketplaces(
    adoption: &Adoption<'_>,
    markets_by_agent: &BTreeMap<&str, BTreeSet<&str>>,
    report: &mut ResultSet,
) {
    for adapter in adoption.adapters {
        let agent = adapter.agent();
        let Some(markets) = markets_by_agent.get(agent.as_str()) else {
            continue;
        };
        let registered = adapter.registered_marketplaces(adoption.env);
        let check = registered.and_then(|registered| {
            let registered = registered.iter().map(String::as_str).collect();
            let relevant: Vec<_> = markets.intersection(&registered).copied().collect();
            if relevant.is_empty() {
                return Ok(());
            }
            let inventory = adapter.list_native(adoption.env)?;
            if inventory.warnings.is_empty() {
                for name in relevant.into_iter().filter(|name| !inventory.plugins.iter().any(|plugin| plugin.marketplace == *name)) {
                    report.notes.push(format!(
                        "Unused marketplace {name} in {}. To remove it, run `{} plugin marketplace remove {name}`.",
                        agent.display_name(), agent.as_str()
                    ));
                }
            } else {
                report.warnings.extend(inventory.warnings);
            }
            Ok(())
        });
        if let Err(error) = check {
            report.warnings.push(
                Diagnostic::warning(format!(
                    "could not check for unused marketplaces in {}",
                    agent.display_name()
                ))
                .cause(error.to_string()),
            );
        }
    }
}

fn gate(
    adoption: &Adoption<'_>,
    row: &Candidate,
    locked: &LockedPackage,
) -> Result<Option<String>, Diagnostic> {
    let adapter = adoption.adapter(row.agent);
    let scope = &adoption.session.scope;
    let owner = adapter
        .owned(adoption.env, scope)?
        .filter(|owner| owner.pending.is_none())
        .ok_or_else(|| failure("the managed installation is missing or pending"))?;
    let installed = owner
        .packages
        .iter()
        .find(|package| {
            package.name == locked.name
                && package.source == locked.source
                && package.store_checksum == locked.checksum
        })
        .ok_or_else(|| failure("the matching managed plugin was not installed"))?;
    if row.agent == Agent::Claude {
        ClaudeAdapter::adoption_gate(adoption.env, scope, &owner, installed).map_err(|error| {
            let validator = matches!(
                error,
                AdapterError::PluginValidation { .. } | AdapterError::Command { .. }
            );
            let mut diagnostic = Diagnostic::from(error);
            if !validator {
                diagnostic.help.clear();
            }
            diagnostic
        })
    } else {
        let key = installed.plugin_key.clone();
        let verification = adapter.verify(adoption.env, scope, &Some(owner))?;
        if let Some(issue) = verification
            .issues
            .into_iter()
            .find(|issue| issue.plugin.as_ref().is_none_or(|plugin| *plugin == key))
        {
            let (detail, help) = issue.into_detail();
            let mut diagnostic = failure(detail);
            diagnostic.help = help;
            return Err(diagnostic);
        }
        if let Some(warning) = verification.warnings.iter().find(|warning| {
            matches!(warning, AdapterWarning::HookCommandUnsupported { package, .. } if package == &locked.name)
        }) {
            return Err(failure(warning.diagnostic().headline));
        }
        Ok(None)
    }
}

enum EditState {
    Clean,
    Modified,
    Unknown(&'static str),
}

pub(super) fn preview_edits(
    adoption: &Adoption<'_>,
    packages: &[Package],
) -> BTreeMap<(&'static str, String, NativeScope), String> {
    packages
        .iter()
        .flat_map(|package| {
            package.rows.iter().filter_map(|row| {
                let note = match edit_state(adoption, row, &package.locked) {
                    EditState::Unknown(reason) => edit_notice(reason),
                    EditState::Modified => {
                        "local edits require separate removal confirmation.".into()
                    }
                    EditState::Clean => return None,
                };
                Some((row.note_key(), note))
            })
        })
        .collect()
}

fn edit_notice(reason: &str) -> String {
    format!(
        "local edits could not be checked because {reason}. The journal cannot restore edits to the native cache."
    )
}

fn edit_state(adoption: &Adoption<'_>, row: &Candidate, locked: &LockedPackage) -> EditState {
    if row.agent == Agent::Codex {
        let Some((_, expected)) = &row.native_match else {
            return EditState::Unknown("the native cache could not be matched to source files");
        };
        return match CodexAdapter::native_cache(adoption.env, &row.native)
            .and_then(|path| entries_from_dir(&path).ok())
            .and_then(|entries| checksum(Domain::Tree, &entries).ok())
        {
            Some(found) if &found == expected => EditState::Clean,
            Some(_) => EditState::Modified,
            None => EditState::Unknown("the native install folder could not be read"),
        };
    }
    let native = &row.native;
    let version = native
        .version
        .as_deref()
        .and_then(|version| version.parse().ok());
    if version.is_none() || version != locked.version {
        return EditState::Unknown("the native and selected versions could not be matched");
    }
    let Some(install_path) = native
        .install_path
        .as_deref()
        .and_then(|path| path.canonicalize().ok())
    else {
        return EditState::Unknown("the native install folder is unavailable");
    };
    let Some(installed) = contents(&install_path) else {
        return EditState::Unknown("the native install folder could not be read");
    };
    let comparison = native
        .read_from_folder
        .as_deref()
        .and_then(|path| comparison_contents(path, &install_path))
        .or_else(|| {
            (row.agent == Agent::Claude)
                .then(|| ClaudeAdapter::native_snapshot(adoption.env, native))
                .flatten()
                .as_deref()
                .and_then(|path| comparison_contents(path, &install_path))
        })
        .or_else(|| {
            // A verified store tree is a snapshot of the resolved marketplace package.
            adoption.store.verify(&locked.checksum).ok()?;
            contents(&adoption.store.tree_path(&locked.checksum))
        });
    match comparison {
        Some(comparison) if comparison == installed => EditState::Clean,
        Some(_) => EditState::Modified,
        None => EditState::Unknown("no comparison files were available"),
    }
}

fn contents(path: &Path) -> Option<Vec<Entry>> {
    if !path.is_absolute() || !path.is_dir() {
        return None;
    }
    let mut entries = entries_from_dir(path).ok()?;
    for entry in &mut entries {
        if entry.kind == EntryKind::Executable {
            entry.kind = EntryKind::File;
        }
    }
    entries.sort_unstable_by(|left, right| left.path.cmp(&right.path));
    Some(entries)
}

fn comparison_contents(path: &Path, installed: &Path) -> Option<Vec<Entry>> {
    let comparison = path.canonicalize().ok()?;
    if comparison == installed {
        return None;
    }
    contents(&comparison)
}

#[derive(Serialize)]
struct Journal<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    event: Option<&'static str>,
    agent: &'static str,
    key: &'a str,
    scope: &'static str,
    project: Option<&'a Path>,
    version: Option<String>,
    reinstall: String,
}

fn append_journal(
    path: &Path,
    row: &Candidate,
    event: Option<&'static str>,
) -> Result<(), Diagnostic> {
    let dir = path.parent().expect("journal has state directory");
    let _lock = ScopeLock::acquire(&dir.join("adopt-journal-lock"), Duration::from_secs(10))?;
    let io_error = |error: io::Error| {
        failure("could not save the adoption journal").cause(format!("{}: {error}", path.display()))
    };
    let mut bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(io_error(error)),
    };
    if !bytes.is_empty() && !bytes.ends_with(b"\n") {
        return Err(failure("the adoption journal has an incomplete entry"));
    }
    let native = &row.native;
    let command = match row.agent {
        Agent::Claude => format!(
            "claude plugin install {} --scope {}",
            native.key,
            native.scope.as_str()
        ),
        Agent::Codex => format!("codex plugin add {}", native.key),
    };
    let project = native.project.as_deref();
    let command = project_command(project, command);
    serde_json::to_writer(
        &mut bytes,
        &Journal {
            event,
            agent: row.agent.as_str(),
            key: &native.key,
            scope: native.scope.as_str(),
            project,
            version: native
                .version
                .as_deref()
                .and_then(|version| version.parse::<semver::Version>().ok())
                .map(|version| version.to_string()),
            reinstall: command,
        },
    )
    .map_err(|error| failure("could not encode the adoption journal").cause(error.to_string()))?;
    bytes.push(b'\n');
    atomic_write(path, &bytes).map_err(io_error)?;
    Ok(())
}

fn removal_command(row: &Candidate) -> String {
    let key = &row.native.key;
    let command = match row.agent {
        Agent::Claude => format!(
            "claude plugin uninstall {key} --scope {} --keep-data",
            row.native.scope.as_str()
        ),
        Agent::Codex => format!("codex plugin remove {key}"),
    };
    format!(
        "`{}`",
        project_command(row.native.project.as_deref(), command)
    )
}

fn project_command(project: Option<&Path>, command: String) -> String {
    project.map_or(command.clone(), |path| {
        format!(
            "cd {} && {command}",
            quote_argument(&path.to_string_lossy())
        )
    })
}

fn retry(adoption: &Adoption<'_>) -> String {
    if adoption.session.scope.root().is_none() {
        "`ks adopt -g`"
    } else {
        "`ks adopt`"
    }
    .into()
}
