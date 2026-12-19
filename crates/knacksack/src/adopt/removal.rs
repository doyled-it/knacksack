use std::{
    cell::OnceCell,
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
        tree_compare::{SourceCaches, Tree},
    },
    checksum::{Domain, Entry, EntryKind, checksum, entries_from_dir},
    lock::{Lock, LockedPackage},
    output::diagnostic::Diagnostic,
    sync::edit::quote_argument,
};

use super::{
    Adoption, Candidate, Package, Removed, ResultSet, Skipped, locked_package, plan::failure,
};

pub(crate) enum Confirmation<'a> {
    SharedSettings(&'a str),
    Modified(&'a str),
}

pub(crate) fn remove(
    adoption: &Adoption<'_>,
    packages: &[Package],
    lock: &Lock,
    project_removal: bool,
    confirm: impl Fn(Confirmation<'_>) -> bool,
    report: &mut ResultSet,
) {
    let mut markets = BTreeMap::<_, BTreeSet<_>>::new();
    let journal = adoption.env.state_dir.join("adopt-journal.jsonl");
    let mut journal_written = false;
    let total = packages.iter().map(|package| package.rows.len()).sum();
    crate::progress::phase("Removing native copies", Some(total));
    for package in packages {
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
            crate::progress::note("Verifying managed copy");
            match gate(adoption, row, locked) {
                Ok(Gate::Ready(Some(note))) => report.notes.push(note),
                Ok(Gate::Ready(None)) => {}
                Ok(Gate::UntrustedHook(detail)) => {
                    let scope = if adoption.session.scope.root().is_none() {
                        " -g"
                    } else {
                        ""
                    };
                    let mut skip = Skipped::candidate(row, detail);
                    skip.hook_blocker = Some(format!(
                        "{} was not adopted: its Codex hook is not trusted yet. Run `ks sync{scope}`, then adopt again.",
                        row.native.name
                    ));
                    report.skipped.push(skip);
                    continue;
                }
                Err(mut error) => {
                    let global = if adoption.session.scope.root().is_none() {
                        " -g"
                    } else {
                        ""
                    };
                    let help = if !error.help.is_empty() {
                        std::mem::take(&mut error.help).join(" ")
                    } else if row.agent == Agent::Codex {
                        format!(
                            "Run `codex plugin list --json --marketplace={}` to inspect the managed copy.",
                            adoption.session.scope.marketplace_name()
                        )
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

enum Gate {
    Ready(Option<String>),
    UntrustedHook(String),
}

fn gate(
    adoption: &Adoption<'_>,
    row: &Candidate,
    locked: &LockedPackage,
) -> Result<Gate, Diagnostic> {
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
        ClaudeAdapter::adoption_gate(adoption.env, scope, &owner, installed)
            .map(Gate::Ready)
            .map_err(|error| {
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
        let owned = Some(owner);
        let verification = adapter.verify(adoption.env, scope, &owned)?;
        if let Some(issue) = verification
            .issues
            .into_iter()
            .find(|issue| issue.plugin.as_ref().is_none_or(|plugin| *plugin == key))
        {
            if let Some(hook) = issue.untrusted_hook_key()
                && let Some(trust) = adapter.hook_trust()
                && trust
                    .missing_grants(
                        adoption.env,
                        scope,
                        owned.as_ref().expect("owned plugin"),
                        false,
                    )
                    .is_ok_and(|missing| missing.iter().any(|(key, _)| key == hook))
            {
                return Ok(Gate::UntrustedHook(issue.detail));
            }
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
        Ok(Gate::Ready(None))
    }
}

enum EditState {
    Clean,
    Modified,
    Unknown(&'static str),
}

pub(crate) enum PreviewEdit {
    Modified,
    Unchecked(&'static str),
}

impl PreviewEdit {
    pub(crate) fn removal_notice(&self) -> Option<String> {
        match self {
            Self::Unchecked(reason) => Some(edit_notice(reason)),
            Self::Modified => None,
        }
    }
}

pub(super) fn preview_edits(
    adoption: &Adoption<'_>,
    packages: &[Package],
) -> BTreeMap<(&'static str, String, NativeScope), PreviewEdit> {
    packages
        .iter()
        .flat_map(|package| {
            package.rows.iter().filter_map(|row| {
                let note = match edit_state(adoption, row, &package.locked) {
                    EditState::Unknown(reason) => PreviewEdit::Unchecked(reason),
                    EditState::Modified => PreviewEdit::Modified,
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
        let Some(expected) = &row.native_match else {
            return EditState::Unknown("the native cache could not be matched to source files");
        };
        let Some(mut installed) = CodexAdapter::native_cache(adoption.env, &row.native)
            .and_then(|path| Tree::read(&path).ok())
        else {
            return EditState::Unknown("the native install folder could not be read");
        };
        let filter = installed.filter(Some(&expected.source_caches), false);
        if filter.unexpected_children {
            return EditState::Modified;
        }
        installed.entries.retain(|entry| filter.retains(entry));
        return match checksum(Domain::Tree, &installed.entries).ok() {
            Some(found) if found == expected.checksum => EditState::Clean,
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
    let Ok(mut installed) = Tree::read(&install_path) else {
        return EditState::Unknown("the native install folder could not be read");
    };
    let verified = OnceCell::new();
    let store_entries = || {
        verified
            .get_or_init(|| adoption.store.verified_entries(&locked.checksum).ok())
            .as_deref()
    };
    let Some(comparison) = native
        .read_from_folder
        .as_deref()
        .and_then(|path| comparison_contents(path, &install_path))
        .or_else(|| {
            ClaudeAdapter::native_snapshot(adoption.env, native)
                .as_deref()
                .and_then(|path| comparison_contents(path, &install_path))
        })
        .or_else(|| {
            // A verified store tree is a snapshot of the resolved marketplace package.
            let mut entries = store_entries()?.to_vec();
            normalize_contents(&mut entries);
            Some(entries)
        })
    else {
        return EditState::Unknown("no comparison files were available");
    };
    let source = if installed.has_cache() {
        store_entries().map(|entries| {
            let mut source = SourceCaches::from_entries(entries);
            source.extend(SourceCaches::from_entries(&comparison));
            source
        })
    } else {
        None
    };
    let filter = installed.filter(source.as_ref(), true);
    normalize_contents(&mut installed.entries);
    if !filter.unexpected_children
        && installed
            .entries
            .iter()
            .filter(|entry| filter.retains(entry))
            .eq(&comparison)
    {
        EditState::Clean
    } else {
        EditState::Modified
    }
}

fn contents(path: &Path) -> Option<Vec<Entry>> {
    if !path.is_absolute() || !path.is_dir() {
        return None;
    }
    let mut entries = entries_from_dir(path).ok()?;
    normalize_contents(&mut entries);
    Some(entries)
}

fn normalize_contents(entries: &mut [Entry]) {
    for entry in &mut *entries {
        if entry.kind == EntryKind::Executable {
            entry.kind = EntryKind::File;
        }
    }
    entries.sort_unstable_by(|left, right| left.path.cmp(&right.path));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        agents::{
            Adapter, AgentEnv, Desired, Detection, NativeSource, ScopeId,
            env::{CommandOutput, FakeRunner},
            fixture_plugin,
        },
        scope::ScopePaths,
        source::SourceId,
        store::{Limits, NamePolicy, Store},
        sync::{desired, session::Session},
    };
    use std::sync::Arc;

    struct Fixture {
        _scratch: tempfile::TempDir,
        env: AgentEnv,
        runner: Arc<FakeRunner>,
        session: Session,
        store: Store,
        locked: LockedPackage,
        row: Candidate,
    }

    impl Fixture {
        fn new() -> Self {
            let scratch = tempfile::tempdir().unwrap();
            let root = scratch.path().canonicalize().unwrap();
            let runner = Arc::new(FakeRunner::new());
            let env = AgentEnv::new(root.join("home"), root.join("state"), runner.clone());
            fs::create_dir(&env.home).unwrap();
            let session = Session::new(
                ScopePaths {
                    manifest: root.join("ks.toml"),
                    lock: root.join("ks.lock"),
                },
                ScopeId::global(),
                &env.state_dir,
            );
            let installed = root.join("installed");
            fs::create_dir_all(installed.join(".claude-plugin")).unwrap();
            fs::write(
                installed.join(".claude-plugin/plugin.json"),
                r#"{"name":"demo","version":"1.4.0"}"#,
            )
            .unwrap();
            fs::write(installed.join("README.md"), "original").unwrap();
            let entries = entries_from_dir(&installed).unwrap();
            let checksum = checksum(Domain::Tree, &entries).unwrap();
            let store = Store::open(root.join("cache")).unwrap();
            store
                .add_tree(&entries, &checksum, NamePolicy::Host, Limits::default())
                .unwrap();
            fs::create_dir(installed.join(".in_use")).unwrap();
            fs::write(installed.join(".in_use/20735"), "session marker").unwrap();
            let mut native = fixture_plugin("demo");
            native.version = Some("1.4.0".into());
            native.install_path = Some(installed);
            let url = "https://example.org/team/market";
            let locked = LockedPackage {
                name: native.name.clone(),
                version: Some("1.4.0".parse().unwrap()),
                source: SourceId::parse_git(url, None).unwrap(),
                via: None,
                commit: Some("a".repeat(40)),
                checksum,
                dependencies: Vec::new(),
                without: Vec::new(),
                agents: vec![Agent::Claude],
                approvals: Vec::new(),
                agent_trust: BTreeMap::new(),
            };
            Self {
                _scratch: scratch,
                env,
                runner,
                session,
                store,
                locked,
                row: Candidate {
                    agent: Agent::Claude,
                    native,
                    source: NativeSource::Git {
                        url: url.into(),
                        ref_: None,
                        subdir: None,
                    },
                    native_match: None,
                    history_timed_out: false,
                },
            }
        }

        fn adoption(&self) -> Adoption<'_> {
            Adoption {
                env: &self.env,
                session: &self.session,
                adapters: &[&ClaudeAdapter],
                store: &self.store,
            }
        }

        fn reply(&self, args: &[&str], stdout: &str) {
            self.runner.push(
                Agent::Claude.as_str(),
                args,
                Ok(CommandOutput {
                    status: 0,
                    stdout: stdout.into(),
                    stderr: String::new(),
                }),
            );
        }
    }

    #[test]
    fn disabled_native_copy_needs_individual_review_even_without_code() {
        let f = Fixture::new();
        let mut row = f.row.clone();
        row.native.enabled = false;
        let package = crate::adopt::Package {
            locked: f.locked.clone(),
            rows: vec![row],
            already_declared: false,
            edit: None,
            unconfirmed_tags: Default::default(),
            comparison_timed_out: false,
            ready: false,
        };
        assert_eq!(
            crate::adopt::code::compare(&f.adoption(), &package).unwrap(),
            Some(crate::adopt::CodeChange::DisabledNative)
        );
    }

    #[test]
    fn codex_native_hooks_need_individual_review_even_when_the_copy_matches() {
        let f = Fixture::new();
        let mut row = f.row.clone();
        row.agent = Agent::Codex;
        let native_dir = CodexAdapter::native_cache(&f.env, &row.native).unwrap();
        fs::create_dir_all(native_dir.join(".codex-plugin")).unwrap();
        fs::write(
            native_dir.join(".codex-plugin/plugin.json"),
            r#"{"name":"demo"}"#,
        )
        .unwrap();
        fs::create_dir(native_dir.join("hooks")).unwrap();
        fs::write(
            native_dir.join("hooks/hooks.json"),
            r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo ready"}]}]}}"#,
        )
        .unwrap();
        let entries = entries_from_dir(&native_dir).unwrap();
        let mut locked = f.locked.clone();
        locked.agents = vec![Agent::Codex];
        locked.checksum = checksum(Domain::Tree, &entries).unwrap();
        f.store
            .add_tree(
                &entries,
                &locked.checksum,
                NamePolicy::Host,
                Limits::default(),
            )
            .unwrap();
        row.native_match = Some(crate::adopt::NativeMatch {
            revision: locked.commit.clone().unwrap(),
            checksum: locked.checksum.clone(),
            source_caches: Default::default(),
        });
        let package = crate::adopt::Package {
            locked,
            rows: vec![row],
            already_declared: false,
            edit: None,
            unconfirmed_tags: Default::default(),
            comparison_timed_out: false,
            ready: false,
        };
        assert_eq!(
            crate::adopt::code::compare(&f.adoption(), &package).unwrap(),
            Some(crate::adopt::CodeChange::UnknownNativeHookTrust)
        );
    }

    #[test]
    fn native_local_edits_ignore_only_the_root_marker() {
        let f = Fixture::new();
        let installed = f.row.native.install_path.as_deref().unwrap();
        let readme = installed.join("README.md");
        let state = || edit_state(&f.adoption(), &f.row, &f.locked);

        assert!(matches!(state(), EditState::Clean), "marker directory");

        fs::write(&readme, "edited").unwrap();
        assert!(matches!(state(), EditState::Modified), "changed file");
        fs::remove_file(&readme).unwrap();
        assert!(matches!(state(), EditState::Modified), "removed file");
        fs::write(&readme, "original").unwrap();

        for name in [".other", ".in_use2", ".in_use.bak"] {
            let other = installed.join(name);
            fs::write(&other, "extra").unwrap();
            assert!(matches!(state(), EditState::Modified), "added {name}");
            fs::remove_file(other).unwrap();
        }

        let sub = installed.join("sub");
        fs::create_dir_all(sub.join(".in_use")).unwrap();
        fs::write(sub.join(".in_use/x"), "nested").unwrap();
        assert!(matches!(state(), EditState::Modified), "nested marker");
        fs::remove_dir_all(sub).unwrap();

        let marker = installed.join(".in_use");
        fs::remove_file(marker.join("20735")).unwrap();
        assert!(
            matches!(state(), EditState::Clean),
            "empty marker directory"
        );
        fs::remove_dir(&marker).unwrap();
        fs::write(&marker, "session marker").unwrap();
        assert!(matches!(state(), EditState::Clean), "marker file");

        #[cfg(unix)]
        {
            fs::remove_file(&marker).unwrap();
            std::os::unix::fs::symlink("README.md", marker).unwrap();
            assert!(matches!(state(), EditState::Modified), "marker symlink");
        }
    }

    #[test]
    fn native_local_edits_ignore_unshipped_bytecode_but_keep_real_edits() {
        let f = Fixture::new();
        let installed = f.row.native.install_path.as_deref().unwrap();
        let cache = installed.join("scripts/__pycache__");
        fs::create_dir_all(&cache).unwrap();
        fs::write(cache.join("sample.pyc"), "runtime").unwrap();
        let state = || edit_state(&f.adoption(), &f.row, &f.locked);

        assert!(matches!(state(), EditState::Clean));
        fs::write(installed.join("README.md"), "edited").unwrap();
        assert!(matches!(state(), EditState::Modified));
        fs::write(installed.join("README.md"), "original").unwrap();
        fs::create_dir(cache.join("empty")).unwrap();
        assert!(matches!(state(), EditState::Modified));
    }

    #[test]
    fn native_bytecode_stays_modified_when_the_store_tree_is_missing() {
        let mut f = Fixture::new();
        let installed = f.row.native.install_path.as_ref().unwrap();
        let snapshot = installed.with_file_name("snapshot");
        fs::create_dir_all(snapshot.join(".claude-plugin")).unwrap();
        for name in ["README.md", ".claude-plugin/plugin.json"] {
            fs::copy(installed.join(name), snapshot.join(name)).unwrap();
        }
        f.row.native.read_from_folder = Some(snapshot);
        let cache = installed.join("__pycache__");
        fs::create_dir(&cache).unwrap();
        fs::write(cache.join("sample.pyc"), "runtime").unwrap();
        assert!(matches!(
            edit_state(&f.adoption(), &f.row, &f.locked),
            EditState::Clean
        ));
        fs::remove_dir_all(f.store.tree_path(&f.locked.checksum)).unwrap();
        assert!(matches!(
            edit_state(&f.adoption(), &f.row, &f.locked),
            EditState::Modified
        ));
    }

    #[test]
    fn codex_native_edit_check_ignores_bytecode_and_reports_real_edits() {
        let mut f = Fixture::new();
        f.row.agent = Agent::Codex;
        let cache = CodexAdapter::native_cache(&f.env, &f.row.native).unwrap();
        let source = f.store.tree_path(&f.locked.checksum);
        fs::create_dir_all(cache.join(".claude-plugin")).unwrap();
        for name in ["README.md", ".claude-plugin/plugin.json"] {
            fs::copy(source.join(name), cache.join(name)).unwrap();
        }
        f.row.native_match = Some(crate::adopt::NativeMatch {
            revision: "a".repeat(40),
            checksum: f.locked.checksum.clone(),
            source_caches: Default::default(),
        });
        fs::create_dir(cache.join("__pycache__")).unwrap();
        fs::write(cache.join("__pycache__/sample.pyc"), "runtime").unwrap();
        assert!(matches!(
            edit_state(&f.adoption(), &f.row, &f.locked),
            EditState::Clean
        ));
        fs::write(cache.join("README.md"), "edited").unwrap();
        assert!(matches!(
            edit_state(&f.adoption(), &f.row, &f.locked),
            EditState::Modified
        ));
    }

    #[test]
    fn adoption_removes_native_copy_with_marker_without_edit_confirmation() {
        let f = Fixture::new();
        let adoption = f.adoption();
        let lock = Lock::new(vec![f.locked.clone()]);
        let desired =
            Desired::new(desired::prepare(&lock, &f.store, desired::Mode::Full).unwrap()).unwrap();
        let scope = &f.session.scope;
        let detection = Detection::classify(Agent::Claude, "2.1.347");
        let plan = ClaudeAdapter
            .plan(scope, &desired, &None, &detection)
            .unwrap();
        ClaudeAdapter.apply(&f.env, scope, &desired, &plan).unwrap();
        let owner = ClaudeAdapter.owned(&f.env, scope).unwrap().unwrap();
        let generated = crate::agents::state::marketplace_dir(
            &f.env.state_dir,
            Agent::Claude,
            scope,
            owner.generation,
        )
        .join("plugins/demo");
        f.reply(
            &["plugin", "validate", generated.to_str().unwrap(), "--json"],
            "{}",
        );
        let list = ["plugin", "list", "--json"];
        f.reply(
            &list,
            &serde_json::json!([{
                "id": "demo@native",
                "scope": "user",
                "version": "1.4.0",
                "enabled": true,
                "installPath": f.row.native.install_path,
            }])
            .to_string(),
        );
        f.reply(&list, "[]");
        let marketplace = ["plugin", "marketplace", "list", "--json"];
        for _ in 0..2 {
            f.reply(
                &marketplace,
                r#"[{"name":"native","source":"git","url":"https://example.org/team/market"}]"#,
            );
        }
        let uninstall = [
            "plugin",
            "uninstall",
            "demo@native",
            "--scope",
            "user",
            "--keep-data",
            "--json",
        ];
        f.reply(&uninstall, "{}");

        let package = Package {
            already_declared: true,
            edit: None,
            locked: f.locked.clone(),
            rows: vec![f.row.clone()],
            unconfirmed_tags: BTreeSet::new(),
            comparison_timed_out: false,
            ready: true,
        };
        let mut report = ResultSet::default();
        remove(
            &adoption,
            &[package],
            &lock,
            false,
            |confirmation| match confirmation {
                Confirmation::Modified(key) => {
                    panic!("unexpected local edits confirmation for {key}")
                }
                Confirmation::SharedSettings(key) => {
                    panic!("unexpected shared settings confirmation for {key}")
                }
            },
            &mut report,
        );
        assert!(
            report.skipped.is_empty(),
            "{:?}",
            report
                .skipped
                .iter()
                .map(|row| &row.reason)
                .collect::<Vec<_>>()
        );
        assert_eq!(report.removed.len(), 1);
        assert_eq!(report.removed[0].plugin, "demo@native");
        assert!(f.runner.calls().iter().any(|call| call.args == uninstall));
    }
}
