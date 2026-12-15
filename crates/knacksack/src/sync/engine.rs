//! Coordinate scope inputs, locked trees, and agent adapters.

use std::{collections::BTreeSet, fs, path::Path};

use crate::{
    ExitCode,
    agents::{
        Adapter, AdapterError, Agent, AgentEnv, Current, Desired, Detection, Owned, PackageOutcome,
        ScopeId,
        state::{atomic_write, owner_path},
    },
    fetch::{FetchOptions, fetch_all},
    lock::{Lock, LockedPackage, approvals_added},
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
    trust::{self, Answer, Case, Evidence, Needed, Prompter},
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
    /// Accept all required executable parts without a terminal prompt.
    pub trust: bool,
    /// Confirmation interface for interactive runs.
    pub prompter: Option<&'a dyn Prompter>,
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
    /// All selected agent installations were current on the stamped fast path.
    pub audited: bool,
    /// This invocation committed at least one Codex hook grant.
    pub hook_trust_updated: bool,
    /// Diagnostics for individual failed operations.
    pub failed: Vec<Diagnostic>,
    /// Deduplicated warnings from resolution and the adapters.
    pub warnings: Vec<Diagnostic>,
    /// Informational notices.
    pub notes: Vec<String>,
    /// Agents absent on the slow path, for display when status output is enabled.
    pub absent_agents: Vec<&'static str>,
    /// Executable parts that require confirmation on this invocation.
    pub needed: Vec<Needed>,
    /// A trust decision preventing all installation changes.
    pub blocked: Option<Diagnostic>,
    /// New or changed packages counted from ownership markers.
    pub installed: BTreeSet<String>,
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
            Some(self.session.acquire()?)
        };
        let (original_manifest, lock_bytes) = load()?;
        let manifest_bytes = request.manifest_edit.unwrap_or(&original_manifest);
        let edited = manifest_bytes != original_manifest;
        let manifest = manifest::parse(manifest_bytes)?;
        let existing = lock_bytes.as_deref().map(Lock::parse).transpose()?;
        let (agents, absent) = self.select(request.agents)?;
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
            let packages = desired::prepare(lock, &store, desired::Mode::Light(&kinds.kinds))
                .map_err(adapter_error)?;
            let mut current = true;
            for adapter in &agents {
                let mut desired =
                    desired::for_agent(lock, &packages, adapter.agent()).map_err(adapter_error)?;
                if adapter.agent() == Agent::Codex {
                    desired
                        .packages
                        .retain(|package| !kinds.codex_skipped.contains(&package.name));
                }
                current &= adapter
                    .current(self.env, &self.session.scope, &desired)
                    .is_ok_and(|value| value == Current::Yes);
            }
            if current
                && !(agents.iter().any(|adapter| adapter.agent() == Agent::Codex)
                    && self.session.grant_evidence_path().exists())
            {
                let mut report = Report::new(lock.clone(), Vec::new());
                report.audited = true;
                return Ok(report);
            }
        }

        let mut notes = Vec::new();
        if request.dry_run {
            notes.push("approvals were not checked in this dry run".into());
        }
        let scratch = if request.dry_run {
            Some(
                tempfile::TempDir::with_prefix("ks-sync-")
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
        let (lock, mut changed) = if valid {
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

        let mode = desired::Mode::Preview;
        let prepared = lock
            .packages
            .iter()
            .map(|package| {
                let input_store = if request.dry_run && !store.contains(&package.checksum) {
                    &work_store
                } else {
                    &store
                };
                desired::package(package, input_store, &mode)
            })
            .collect::<Result<Vec<_>, _>>()
            .map_err(adapter_error)?;
        let mut report = Report::new(lock, notes);
        report.absent_agents = absent;
        report.warnings = warnings;
        let mut planned = Vec::new();
        let mut local = crate::agents::local_trust::LocalTrust::open(&self.env.state_dir)
            .map_err(adapter_error)?;
        let mut evidence = Evidence::read(&self.session.grant_evidence_path(), &self.session.scope)
            .map_err(adapter_error)?;
        let codex_skipped: Vec<_> = prepared
            .iter()
            .filter(|p| crate::agents::codex::has_multiple_hook_files(&p.parts))
            .map(|p| p.name.clone())
            .collect();
        for adapter in agents {
            let agent = adapter.agent();
            let mut wanted =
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
                    wanted.packages.is_empty()
                        || owner
                            .packages
                            .iter()
                            .chain(owner.failures.iter().map(|f| &f.package))
                            .any(|package| !wanted.packages.iter().any(|w| w.name == package.name))
                });
            let detection = if cleanup_without_cli {
                Detection::unavailable(agent)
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
            if agent == Agent::Codex {
                wanted.packages.retain(|package| {
                    if !codex_skipped.contains(&package.name) {
                        return true;
                    }
                    add_warning(
                        &mut report,
                        Diagnostic::warning(format!(
                            "Codex skipped {:?} because its hooks use multiple files",
                            package.name
                        ))
                        .help("move the hooks to one file and run `ks lock`"),
                    );
                    false
                });
            }
            match adapter.plan(&self.session.scope, &wanted, &owned, &detection) {
                Ok(plan) => {
                    trust::prepare(
                        &self.session.scope,
                        &mut wanted,
                        agent,
                        &report.lock,
                        &local,
                        &evidence,
                        &mut report.needed,
                    )?;
                    planned.push((adapter, wanted, owned, plan));
                }
                Err(error) => report.failed.push(adapter_error(error)),
            }
        }

        if !report.needed.is_empty() {
            let new_approvals = report.needed.iter().any(|part| part.case == Case::New);
            if request.locked && new_approvals {
                report.blocked = Some(
                    stale_lock(&self.session.scope)
                        .cause("the installation needs new lock approvals"),
                );
                return Ok(report);
            }
            if !request.dry_run && !request.trust {
                let answer = request.prompter.map_or(Answer::Unavailable, |prompter| {
                    prompter.confirm(&report.needed)
                });
                if !matches!(answer, Answer::Accepted) {
                    report.blocked = Some(trust::blocked(answer));
                    return Ok(report);
                }
            }
            trust::add_lock_approvals(&mut report.lock, &report.needed);
            changed |= new_approvals;
        }
        let empty_lock = Lock::new(Vec::new());
        let previous = existing.as_ref().unwrap_or(&empty_lock);
        for (label, entries) in [
            ("added approval", approvals_added(previous, &report.lock)),
            ("dropped approval", approvals_added(&report.lock, previous)),
        ] {
            for entry in entries {
                report.notes.push(format!(
                    "{label} for {} {} {}",
                    entry.name,
                    entry.approval.kind.as_str(),
                    entry.approval.id
                ));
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
        if !request.dry_run {
            evidence
                .prune(&self.session.scope, &report.lock)
                .map_err(adapter_error)?;
            for (adapter, _, owned, _) in &planned {
                if adapter.hook_trust().is_some()
                    && let Some(owner) = owned
                {
                    evidence.clear_committed(owner).map_err(adapter_error)?;
                }
            }
            trust::record_local(&mut local, &report.lock, &report.needed).map_err(adapter_error)?;
            evidence.accept(&report.needed).map_err(adapter_error)?;
        }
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
                wanted
                    .check_local_approvals(&self.env.state_dir)
                    .map_err(adapter_error)?;
                if let Some(changed) =
                    self.apply(adapter, &wanted, owned, &plan, &mut result, &mut report)
                {
                    let granted = match evidence.grant(
                        adapter,
                        self.env,
                        &self.session.scope,
                        &wanted,
                        &mut local,
                        &mut report,
                    ) {
                        Ok(granted) => granted,
                        Err(error) => {
                            report.failed.push(adapter_error(error));
                            false
                        }
                    };
                    report.hook_trust_updated |= granted;
                    if changed || granted {
                        self.verify(adapter, &mut report);
                    }
                }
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
            .with_codex_skips(codex_skipped)
            .write(self.stamp)
            .map_err(adapter_error)?;
        }
        Ok(report)
    }

    fn select(
        &self,
        requested: &[Agent],
    ) -> Result<(Vec<&dyn Adapter>, Vec<&'static str>), Diagnostic> {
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
        Ok((selected, absent))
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
        let mut failures = Vec::new();
        for package in missing {
            let result = if package.source.as_str().starts_with("path+") {
                lockgen::store_path_package(package, self.session.manifest_dir(), store)
                    .map_err(|error| error.diagnostic(false))
            } else {
                transport::request(package, manifest, catalog.map(|catalog| &catalog.git)).map(
                    |request| {
                        requests.push(request);
                        packages.push(package);
                    },
                )
            };
            if let Err(error) = result {
                failures.push((package.name.as_str(), error));
            }
        }
        for (package, result) in
            packages
                .into_iter()
                .zip(fetch_all(store, cache, requests, self.fetch, &|_| {}))
        {
            if let Err(error) = result {
                failures.push((
                    &package.name,
                    transport::fetch_diagnostic(package, manifest, error),
                ));
            }
        }
        if failures.is_empty() {
            return Ok(());
        }
        failures.sort_by_key(|(name, _)| *name);
        let mut diagnostic = Diagnostic::new("could not fetch locked packages", ExitCode::Failure);
        for (name, error) in failures {
            let detail = std::iter::once(error.headline)
                .chain(error.causes)
                .collect::<Vec<_>>()
                .join(". ");
            diagnostic.causes.push(format!("{name}: {detail}"));
            for help in error.help {
                if !diagnostic.help.contains(&help) {
                    diagnostic.help.push(help);
                }
            }
        }
        Err(diagnostic)
    }

    fn apply(
        &self,
        adapter: &dyn Adapter,
        desired: &Desired,
        owned: Owned,
        plan: &crate::agents::Plan,
        result: &mut AgentResult,
        report: &mut Report,
    ) -> Option<bool> {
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
            Ok(None) => return Some(false),
            Err(error) => {
                report.failed.push(adapter_error(error));
                return None;
            }
        };
        let before = owned
            .as_ref()
            .map_or(&[][..], |owner| owner.packages.as_slice());
        let packages = after
            .as_ref()
            .map_or(&[][..], |owner| owner.packages.as_slice());
        report.installed.extend(
            packages
                .iter()
                .filter(|p| {
                    !before
                        .iter()
                        .any(|old| old.name == p.name && old.fingerprint == p.fingerprint)
                })
                .map(|p| p.name.clone()),
        );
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
        Some(owned != after || applied.needs_restart)
    }

    fn verify(&self, adapter: &dyn Adapter, report: &mut Report) {
        let scope = &self.session.scope;
        let verified = adapter
            .owned(self.env, scope)
            .and_then(|owned| adapter.verify(self.env, scope, &owned));
        match verified {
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

impl Report {
    fn new(lock: Lock, notes: Vec<String>) -> Self {
        Self {
            lock,
            agents: Vec::new(),
            audited: false,
            hook_trust_updated: false,
            failed: Vec::new(),
            warnings: Vec::new(),
            notes,
            absent_agents: Vec::new(),
            needed: Vec::new(),
            blocked: None,
            installed: BTreeSet::new(),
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
    error.into()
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
