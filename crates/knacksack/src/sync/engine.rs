//! Coordinate scope inputs, locked trees, and agent adapters.

use std::{fs, path::Path};

use crate::{
    ExitCode,
    agents::{
        Adapter, AdapterError, Agent, AgentEnv, Current, Desired, Detection, Owned, PackageOutcome,
        ScopeId,
        state::{atomic_write, owner_path},
    },
    fetch::{FetchOptions, fetch_all},
    lock::{Lock, LockedPackage},
    manifest::{self, Manifest},
    output::diagnostic::Diagnostic,
    resolve::{
        composite::CompositeCatalog,
        lockgen::{self, LockError, LockInput, Mode},
        warning_diagnostic,
    },
    store::Store,
};

use super::{
    desired,
    session::{Session, Stamp},
    transport,
};

/// Inputs selected by the caller.
#[derive(Default)]
pub struct Request<'a> {
    /// Restrict this run to the named agents.
    pub agents: &'a [Agent],
    /// Replacement manifest supplied by a command that edits dependencies.
    pub manifest_edit: Option<&'a str>,
    /// Preview the plan without changing scope files or agent state.
    pub dry_run: bool,
    /// Refuse changes to the lock.
    pub locked: bool,
    /// Include the solver derivation in diagnostics.
    pub verbose: bool,
}

/// The result of planning or syncing a single agent.
pub struct AgentResult {
    /// Adapter identity.
    pub agent: Agent,
    /// Planned steps in execution order.
    pub steps: Vec<String>,
    /// Per-package outcomes.
    pub outcomes: Vec<PackageOutcome>,
}

/// Result of a scope sync. Individual agent failures leave the other results available.
pub struct Report {
    /// The resolved packages.
    pub lock: Lock,
    /// Agent results in adapter order.
    pub agents: Vec<AgentResult>,
    /// Diagnostics for individual failed operations.
    pub failed: Vec<Diagnostic>,
    /// Deduplicated warnings from resolution and the adapters.
    pub warnings: Vec<Diagnostic>,
    /// Informational notices.
    pub notes: Vec<String>,
    /// New or changed packages counted from ownership markers.
    pub installed: usize,
    /// Removed packages counted from ownership markers.
    pub removed: usize,
}

/// Inject the adapter and network-facing dependencies so the fast path can be tested in isolation.
pub struct Engine<'a> {
    /// Selected session.
    pub session: &'a Session,
    /// Agent directories and process runner.
    pub env: &'a AgentEnv,
    /// Available adapters in apply order.
    pub adapters: &'a [&'a dyn Adapter],
    /// Directory holding the normal cache and store.
    pub cache_dir: &'a Path,
    /// Explicit stamp location.
    pub stamp: &'a Path,
    /// Git and store fetch settings.
    pub fetch: &'a FetchOptions,
}

impl Engine<'_> {
    /// Audit current installations or resolve and reconcile the selected scope.
    pub fn sync(
        &self,
        request: &Request<'_>,
        load: impl FnOnce() -> Result<(String, Option<String>), Diagnostic>,
        make_catalog: impl FnOnce(&Manifest, &Path, Option<&Lock>) -> CompositeCatalog,
    ) -> Result<Report, Diagnostic> {
        let _guard = if request.dry_run {
            None
        } else {
            Some(self.session.acquire().map_err(adapter_error)?)
        };
        let (original_manifest, lock_bytes) = load()?;
        let manifest_bytes = request.manifest_edit.unwrap_or(&original_manifest);
        let edited = manifest_bytes != original_manifest;
        let manifest = manifest::parse(manifest_bytes)?;
        let existing = lock_bytes.as_deref().map(Lock::parse).transpose()?;
        let mut notes = Vec::new();
        let agents = self.select(request.agents, &mut notes)?;
        let store = Store::open(self.cache_dir)?;
        let stamped_kinds =
            existing
                .as_ref()
                .zip(lock_bytes.as_deref())
                .and_then(|(lock, bytes)| {
                    Stamp::matching(self.stamp, self.session, manifest_bytes, bytes, lock)
                });
        if !request.dry_run
            && !edited
            && let (Some(lock), Some(kinds)) = (&existing, &stamped_kinds)
        {
            let packages = desired::prepare(lock, &store, desired::Mode::Light(kinds))
                .map_err(adapter_error)?;
            let mut current = true;
            for adapter in &agents {
                let desired =
                    desired::for_agent(lock, &packages, adapter.agent()).map_err(adapter_error)?;
                current &= adapter
                    .current(self.env, &self.session.scope, &desired)
                    .is_ok_and(|value| value == Current::Yes);
            }
            if current {
                return Ok(Report::new(lock.clone(), notes));
            }
        }

        let scratch = if request.dry_run {
            Some(
                tempfile::tempdir()
                    .map_err(|error| adapter_error(AdapterError::io(self.cache_dir, error)))?,
            )
        } else {
            None
        };
        let cache = scratch.as_ref().map_or(self.cache_dir, |dir| dir.path());
        let work_store = Store::open(cache)?;
        let mut factory = Some(make_catalog);
        let mut catalog = None;
        let mut warnings = Vec::new();
        let valid = stamped_kinds.is_some()
            || (manifest.marketplaces.is_empty()
                && existing.as_ref().is_some_and(|lock| {
                    lock.marketplaces.is_empty()
                        && lockgen::lock_satisfies(&manifest, lock)
                        && lockgen::paths_match(lock, self.session.manifest_dir()).unwrap_or(false)
                }));
        let (lock, changed) = if valid {
            (existing.clone().expect("valid existing lock"), false)
        } else {
            if request.locked && existing.is_none() {
                return Err(stale_lock(&self.session.scope));
            }
            let created =
                factory.take().expect("catalog factory")(&manifest, cache, existing.as_ref());
            let result = lockgen::resolve_and_lock(
                &LockInput {
                    manifest: &manifest,
                    manifest_dir: self.session.manifest_dir(),
                    existing: existing.as_ref(),
                    mode: if request.locked {
                        Mode::CheckLocked
                    } else {
                        Mode::PreferLocked
                    },
                },
                &created,
                cache,
                &work_store,
                self.fetch,
            )
            .map_err(|error| resolution_error(error, request.verbose, &self.session.scope))?;
            if request.locked && !result.unchanged {
                return Err(stale_lock(&self.session.scope));
            }
            catalog = Some(created);
            warnings.extend(result.warnings.iter().map(warning_diagnostic));
            notes.extend(result.notes);
            (result.lock, !result.unchanged)
        };

        let missing: Vec<_> = lock
            .packages
            .iter()
            .filter(|p| !store.contains(&p.checksum) && !work_store.contains(&p.checksum))
            .collect();
        let has_marketplace = missing.iter().any(|p| {
            matches!(manifest.dependencies.get(&p.name), Some(manifest::Dependency::Table(spec)) if spec.marketplace.is_some())
        });
        if catalog.is_none() && has_marketplace {
            catalog = Some(factory.take().expect("catalog factory")(
                &manifest,
                cache,
                existing.as_ref(),
            ));
        }
        self.materialise(&missing, &manifest, catalog.as_ref(), cache, &work_store)?;

        let prepared = lock
            .packages
            .iter()
            .map(|package| {
                let input_store = if request.dry_run && !store.contains(&package.checksum) {
                    &work_store
                } else {
                    &store
                };
                desired::package(package, input_store, &desired::Mode::Full)
            })
            .collect::<Result<Vec<_>, _>>()
            .map_err(adapter_error)?;
        let mut report = Report::new(lock, notes);
        report.warnings = warnings;
        let mut planned = Vec::new();
        for adapter in agents {
            let agent = adapter.agent();
            let wanted =
                desired::for_agent(&report.lock, &prepared, agent).map_err(adapter_error)?;
            let owned = match adapter.owned(self.env, &self.session.scope) {
                Ok(owned) => owned,
                Err(error) => {
                    report.failed.push(adapter_error(error));
                    continue;
                }
            };
            let selection_required = request.agents.contains(&agent);
            let has_executable = self.env.has_executable(agent.as_str());
            let cleanup_without_cli = !has_executable
                && owned.as_ref().is_some_and(|owner| {
                    owner
                        .packages
                        .iter()
                        .any(|p| !wanted.packages.iter().any(|w| w.name == p.name))
                        && wanted.packages.iter().all(|w| {
                            owner.packages.iter().any(|p| {
                                p.name == w.name
                                    && p.store_checksum == w.checksum
                                    && p.without == w.without
                            })
                        })
                });
            let detection = if cleanup_without_cli {
                Detection::classify(
                    agent,
                    match agent {
                        Agent::Claude => "2.1.347",
                        Agent::Codex => "0.170.0",
                    },
                )
            } else {
                match adapter.detect(self.env) {
                    Ok(detection) => detection,
                    Err(error) => {
                        if selection_required {
                            report.failed.push(adapter_error(error));
                        } else {
                            report
                                .notes
                                .push(format!("skipping {}: {error}", agent.as_str()));
                        }
                        continue;
                    }
                }
            };
            if !request.dry_run {
                wanted
                    .check_local_approvals(&self.env.state_dir)
                    .map_err(adapter_error)?;
            }
            match adapter.plan(&self.session.scope, &wanted, &owned, &detection) {
                Ok(plan) => planned.push((adapter, wanted, owned, plan)),
                Err(error) => report.failed.push(adapter_error(error)),
            }
        }

        if edited && !request.dry_run {
            atomic_write(&self.session.paths.manifest, manifest_bytes.as_bytes()).map_err(
                |error| adapter_error(AdapterError::io(&self.session.paths.manifest, error)),
            )?;
        }
        let bytes = if changed && !request.dry_run {
            let bytes = report.lock.write()?;
            atomic_write(&self.session.paths.lock, bytes.as_bytes()).map_err(|error| {
                adapter_error(AdapterError::io(&self.session.paths.lock, error))
            })?;
            Some(bytes)
        } else {
            lock_bytes
        };
        for (adapter, wanted, owned, plan) in planned {
            for warning in &plan.warnings {
                add_warning(&mut report, warning.diagnostic());
            }
            let mut result = AgentResult {
                agent: adapter.agent(),
                steps: plan.steps.iter().map(|step| step.describe()).collect(),
                outcomes: Vec::new(),
            };
            if !request.dry_run {
                self.apply(adapter, &wanted, owned, &plan, &mut result, &mut report);
            }
            report.agents.push(result);
        }
        if report.failed.is_empty()
            && !request.dry_run
            && let Some(bytes) = bytes
        {
            Stamp::new(
                &self.session.scope,
                manifest_bytes,
                &bytes,
                &report.lock,
                desired::kinds(&prepared),
            )
            .write(self.stamp)
            .map_err(adapter_error)?;
        }
        Ok(report)
    }

    fn select(
        &self,
        requested: &[Agent],
        notes: &mut Vec<String>,
    ) -> Result<Vec<&dyn Adapter>, Diagnostic> {
        let mut selected = Vec::new();
        let mut absent = Vec::new();
        for adapter in self.adapters {
            let agent = adapter.agent();
            if !requested.is_empty() && !requested.contains(&agent) {
                continue;
            }
            if present(self.env, &self.session.scope, agent) {
                selected.push(*adapter);
            } else if requested.contains(&agent) {
                return Err(Diagnostic::new(
                    format!("{} was not found", agent.as_str()),
                    ExitCode::Failure,
                )
                .help(format!(
                    "install {}, then run `ks sync --agent {}`",
                    agent.as_str(),
                    agent.as_str()
                )));
            } else {
                absent.push(agent.as_str());
            }
        }
        if selected.is_empty() {
            notes.push("no supported agent found".into());
        } else if !absent.is_empty() {
            notes.push(format!("agents not found: {}", absent.join(", ")));
        }
        Ok(selected)
    }

    fn materialise(
        &self,
        missing: &[&LockedPackage],
        manifest: &Manifest,
        catalog: Option<&CompositeCatalog>,
        cache: &Path,
        store: &Store,
    ) -> Result<(), Diagnostic> {
        let mut packages = Vec::new();
        let mut requests = Vec::new();
        for package in missing {
            if package.source.as_str().starts_with("path+") {
                lockgen::store_path_package(package, self.session.manifest_dir(), store)
                    .map_err(|error| error.diagnostic(false))?;
            } else {
                requests.push(transport::request(
                    package,
                    manifest,
                    catalog.map(|catalog| &catalog.git),
                )?);
                packages.push(package);
            }
        }
        for (package, result) in
            packages
                .into_iter()
                .zip(fetch_all(store, cache, requests, self.fetch, &|_| {}))
        {
            result.map_err(|error| {
                let diagnostic = Diagnostic::from(error);
                let mut failure = transport::failure(package, diagnostic.headline);
                failure.causes.extend(diagnostic.causes);
                failure
            })?;
        }
        Ok(())
    }

    fn apply(
        &self,
        adapter: &dyn Adapter,
        desired: &Desired,
        owned: Owned,
        plan: &crate::agents::Plan,
        result: &mut AgentResult,
        report: &mut Report,
    ) {
        let scope = &self.session.scope;
        let apply = || -> Result<_, AdapterError> {
            if plan.is_empty() && adapter.current(self.env, scope, desired)? == Current::Yes {
                return Ok(None);
            }
            let applied = adapter.apply(self.env, scope, desired, plan)?;
            let after = adapter.owned(self.env, scope)?;
            Ok(Some((applied, after)))
        };
        let (applied, after) = match apply() {
            Ok(Some(result)) => result,
            Ok(None) => return,
            Err(error) => {
                report.failed.push(adapter_error(error));
                return;
            }
        };
        let before = owned
            .as_ref()
            .map_or(&[][..], |owner| owner.packages.as_slice());
        let packages = after
            .as_ref()
            .map_or(&[][..], |owner| owner.packages.as_slice());
        report.installed += packages
            .iter()
            .filter(|p| {
                !before
                    .iter()
                    .any(|old| old.name == p.name && old.fingerprint == p.fingerprint)
            })
            .count();
        report.removed += before
            .iter()
            .filter(|p| !packages.iter().any(|next| next.name == p.name))
            .count();
        for warning in applied.warnings {
            add_warning(report, warning.diagnostic());
        }
        for outcome in &applied.outcomes {
            if let Err(reason) = &outcome.result {
                report.failed.push(
                    Diagnostic::new(
                        format!(
                            "{} could not sync {:?}",
                            adapter.agent().as_str(),
                            outcome.package
                        ),
                        ExitCode::Failure,
                    )
                    .cause(reason)
                    .help(retry(scope)),
                );
            }
        }
        result.outcomes = applied.outcomes;
        if owned != after || applied.needs_restart {
            match adapter.verify(self.env, scope, &after) {
                Ok(verification) => {
                    for finding in verification.findings {
                        add_warning(
                            report,
                            Diagnostic::warning(format!(
                                "{} verification finding",
                                adapter.agent().as_str()
                            ))
                            .cause(finding),
                        );
                    }
                }
                Err(error) => add_warning(
                    report,
                    Diagnostic::warning(format!("cannot verify {}", adapter.agent().as_str()))
                        .cause(error.to_string()),
                ),
            }
        }
    }
}

impl Report {
    fn new(lock: Lock, notes: Vec<String>) -> Self {
        Self {
            lock,
            agents: Vec::new(),
            failed: Vec::new(),
            warnings: Vec::new(),
            notes,
            installed: 0,
            removed: 0,
        }
    }
}

/// Probe filesystem presence without running an agent.
pub fn present(env: &AgentEnv, scope: &ScopeId, agent: Agent) -> bool {
    let config = match agent {
        Agent::Claude => env.claude_dir(),
        Agent::Codex => env.codex_dir(),
    };
    env.has_executable(agent.as_str())
        || config.is_dir()
        || fs::symlink_metadata(owner_path(&env.state_dir, agent, scope)).is_ok()
}

fn add_warning(report: &mut Report, warning: Diagnostic) {
    if !report.warnings.contains(&warning) {
        report.warnings.push(warning);
    }
}

fn adapter_error(error: AdapterError) -> Diagnostic {
    let approval = matches!(
        error,
        AdapterError::Unapproved { .. } | AdapterError::LocalApprovalRequired { .. }
    );
    let mut diagnostic = Diagnostic::from(error);
    if approval {
        diagnostic.help = vec!["run `ks sync` in a terminal, or pass `--trust`".into()];
    }
    diagnostic
}

fn resolution_error(error: LockError, verbose: bool, scope: &ScopeId) -> Diagnostic {
    match error {
        LockError::MarketplaceDrift(changes) => {
            let mut error = stale_lock(scope);
            error
                .causes
                .extend(changes.iter().flat_map(|change| change.lines()).take(5));
            error
        }
        error => error.diagnostic(verbose),
    }
}

fn stale_lock(scope: &ScopeId) -> Diagnostic {
    Diagnostic::new("ks.lock is out of date", ExitCode::LockedWouldChange).help(retry(scope))
}

fn retry(scope: &ScopeId) -> &'static str {
    if scope.root().is_none() {
        "run `ks sync -g`"
    } else {
        "run `ks sync`"
    }
}
