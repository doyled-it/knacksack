//! Coordinate scope inputs, locked trees, and agent adapters.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    time::{Duration, Instant},
};

use crate::{
    ExitCode,
    agents::{
        Adapter, AdapterError, AdapterWarning, Agent, AgentEnv, Current, Desired, Detection, Owned,
        PackageOutcome, ScopeId, Step,
        state::{ScopeLock, atomic_write, owner_path},
        version,
    },
    fetch::{FetchOptions, fetch_all},
    lock::{Lock, LockedPackage},
    manifest::{self, Manifest, ManifestScope},
    output::diagnostic::Diagnostic,
    resolve::{
        composite::CompositeCatalog,
        lockgen::{self, LockError, LockInput, LockOptions, Mode},
        recheck::{Phase, Recheck, Target, merge_warnings},
        warning_diagnostic,
    },
    sandbox::generation::{Generation, LaunchProbe, Launcher, NotProbed, SandboxMode},
    store::Store,
};

use super::{
    desired, diff,
    edit::{self, Operation},
    notices,
    session::{Session, SkipReason, Stamp},
    transport,
    trust::{self, Answer, Case, Evidence, Needed, Prompter},
};

/// Observer for a prospective update diff.
pub type DiffObserver<'a> = &'a dyn Fn(&[String]);

#[cfg(test)]
thread_local! {
    pub(super) static STOP_AFTER_MANIFEST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub use crate::sandbox::generation::SandboxProbe;

/// Inputs selected by the caller.
#[derive(Default)]
pub struct Request<'a> {
    /// Restrict this run to the named agents.
    pub agents: &'a [Agent],
    /// Dependency operation to prepare under the command lock.
    pub operation: Operation<'a>,
    /// Optionally render the prospective update diff before asking for trust.
    pub on_diff: Option<DiffObserver<'a>>,
    /// Optional install-time validation shared with the resolver.
    pub recheck: Option<&'a dyn Recheck>,
    /// Preview the plan without changing scope files or agent state.
    pub dry_run: bool,
    /// Rebuild managed installs without taking the stamp fast path.
    pub repair: bool,
    /// Refuse to fetch missing trees in repair mode.
    pub repair_offline: bool,
    /// Accept all required executable parts without a terminal prompt.
    pub trust: bool,
    /// Confirmation interface for interactive runs.
    pub prompter: Option<&'a dyn Prompter>,
    /// Refuse changes to the lock.
    pub locked: bool,
    /// Include the solver derivation in diagnostics.
    pub verbose: bool,
    /// Include raw hook IDs in structured recovery warnings.
    pub raw_hook_ids: bool,
    /// Preserve the legacy powers note in structured diff and notes arrays.
    pub legacy_json_power_note: bool,
    /// Rebuild generated copies with declared commands unwrapped.
    pub no_sandbox: bool,
    /// Override the default sandbox launch probe.
    pub sandbox_probe: Option<&'a dyn SandboxProbe>,
    #[cfg(test)]
    pub(crate) launcher_exe: Option<&'a Path>,
    #[cfg(test)]
    pub(crate) sandbox_capability: Option<crate::sandbox::capability::Capability>,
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
    pub(crate) manifest_written: bool,
    pub(crate) lock_written: bool,
    /// This invocation committed at least one Codex hook grant.
    pub hook_trust_updated: bool,
    /// Sync finished without applying changes because review of missing grants was deferred.
    pub(crate) hook_trust_pending: bool,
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
    pub(crate) sandbox: Vec<serde_json::Value>,
    /// A trust decision preventing all installation changes.
    pub blocked: Option<Diagnostic>,
    /// Prospective update changes in display order.
    pub diff: Vec<String>,
    /// Number of package entries changed by an update.
    pub updated: usize,
    /// New or changed packages counted from ownership markers.
    pub installed: BTreeSet<String>,
    /// Removed packages counted from ownership markers.
    pub removed: usize,
    pub(crate) resolution_elapsed: Duration,
    pub(crate) package_changes: notices::PackageChanges,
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

pub(crate) struct AdoptionLock<'a> {
    pub reviewed: &'a [LockedPackage],
    pub excluded: &'a BTreeSet<String>,
    pub preview: &'a Lock,
}

/// What one adapter applies, and the lock the scope had before this run.
struct ApplyInput<'a> {
    adapter: &'a dyn Adapter,
    desired: &'a Desired,
    plan: &'a crate::agents::Plan,
    previous: &'a Lock,
    verbose: bool,
}

struct SandboxSetup<'a> {
    mode: SandboxMode,
    state: &'a Path,
    launcher: Option<Launcher>,
    probe_failure: Option<Option<String>>,
    #[cfg(test)]
    executable: Option<&'a Path>,
}

impl SandboxSetup<'_> {
    fn launcher(&mut self) -> Result<Launcher, AdapterError> {
        if let Some(launcher) = &self.launcher {
            return Ok(launcher.clone());
        }
        #[cfg(test)]
        let supplied = self.executable;
        #[cfg(not(test))]
        let supplied: Option<&Path> = None;
        let executable = match supplied {
            Some(path) => path.to_owned(),
            None => std::env::current_exe().map_err(|error| AdapterError::io(self.state, error))?,
        };
        let launcher = Launcher::inspect(self.state, &executable)?;
        self.launcher = Some(launcher.clone());
        Ok(launcher)
    }

    fn refresh(&self, repair_only: bool) -> Result<(), AdapterError> {
        self.launcher.as_ref().map_or(Ok(()), |launcher| {
            if repair_only {
                launcher.repair_missing()
            } else {
                launcher.refresh()
            }
        })
    }

    fn probe(&mut self, env: &AgentEnv, supplied: Option<&dyn SandboxProbe>) -> Option<&str> {
        let failure = self.probe_failure.get_or_insert_with(|| {
            if let Some(probe) = supplied {
                return probe.failure();
            }
            let launcher = self.launcher.as_ref().expect("configured wrapper");
            LaunchProbe::staged(launcher, env).failure()
        });
        failure.as_deref()
    }

    fn fall_back(wanted: &mut Desired, owned: &Owned) {
        for package in &mut wanted.packages {
            let Some(launcher) = package.sandbox.launcher.as_mut() else {
                continue;
            };
            let mut without = package.without.clone();
            without.sort();
            without.dedup();
            if let Some(previous) =
                owned
                    .iter()
                    .flat_map(|owner| &owner.packages)
                    .find(|previous| {
                        previous.name == package.name
                            && previous.version == package.version
                            && previous.source == package.source
                            && previous.store_checksum == package.checksum
                            && previous.without == without
                            && previous.launcher.is_some()
                    })
            {
                launcher.link = previous.launcher.clone().expect("wrapped package");
                package.sandbox.retained_fingerprint = Some(previous.fingerprint.clone());
            } else {
                package.sandbox = Generation {
                    mode: SandboxMode::Off,
                    ..Generation::default()
                };
            }
        }
    }

    fn configure(
        &mut self,
        desired: &mut Desired,
        agent: Agent,
        scope: &ScopeId,
        light: Option<&Stamp>,
    ) -> Result<(), AdapterError> {
        for package in &mut desired.packages {
            package.sandbox = match self.mode {
                SandboxMode::None => Generation::default(),
                SandboxMode::Off | SandboxMode::Enforced => {
                    let tables = match light {
                        Some(_) => BTreeMap::new(),
                        None => desired::sandbox_tables(package, agent, scope.root().is_some())?,
                    };
                    let wrap = light.map_or(!tables.is_empty(), |stamp| {
                        stamp
                            .sandbox_packages
                            .get(agent.as_str())
                            .is_some_and(|names| names.contains(&package.name))
                    });
                    if wrap && self.mode == SandboxMode::Enforced {
                        Generation {
                            mode: self.mode,
                            launcher: Some(self.launcher()?),
                            tables,
                            ..Generation::default()
                        }
                    } else if wrap {
                        Generation {
                            mode: SandboxMode::Off,
                            ..Generation::default()
                        }
                    } else {
                        Generation::default()
                    }
                }
            };
        }
        Ok(())
    }

    fn current_before_wrapping_change(
        adapter: &dyn Adapter,
        env: &AgentEnv,
        scope: &ScopeId,
        desired: &Desired,
        owned: &Owned,
    ) -> bool {
        let Some(owner) = owned else {
            return false;
        };
        let mut previous = desired.clone();
        let mut changed = false;
        for package in &mut previous.packages {
            if let Some(old) = owner
                .packages
                .iter()
                .find(|old| old.changes_wrapping(package))
            {
                let mut without = package.without.clone();
                without.sort();
                without.dedup();
                if old.version != package.version || old.without != without {
                    return false;
                }
                package.sandbox.retained_fingerprint = Some(old.fingerprint.clone());
                changed = true;
            }
        }
        changed
            && adapter
                .current_installation(env, scope, &previous)
                .is_ok_and(|current| current == Current::Yes)
    }
}

impl Engine<'_> {
    fn legacy_sandbox_report(
        &self,
        lock: &Lock,
        store: &Store,
        stamp: &Stamp,
        adapters: &[&dyn Adapter],
        capability: crate::sandbox::capability::Capability,
    ) -> Vec<serde_json::Value> {
        use crate::{
            agents::{PartId, build},
            executable::{EntryFiles, approval_parts, executable_parts},
            lock::{Approval, approval_manifest},
            sandbox::part::{Launch, state},
        };

        let scope = &self.session.scope;
        let inspector =
            crate::sandbox::part::ScopeStatus::read(&self.env.state_dir, scope, Some(stamp));
        let mut rows = Vec::new();
        for adapter in adapters {
            let agent = adapter.agent();
            for package in lock.packages.iter().filter(|package| {
                desired::targets(package, agent) && !stamp.is_skipped(agent, &package.name)
            }) {
                let Some(entries) = store.verified_entries(&package.checksum).ok().or_else(|| {
                    lockgen::verified_path_entries(self.session.manifest_dir(), package)
                }) else {
                    continue;
                };
                let (Ok(parts), Ok(manifest)) = (
                    executable_parts(&entries, &EntryFiles::new(&entries)),
                    approval_manifest(&entries),
                ) else {
                    continue;
                };
                let Some(kind) = stamp
                    .kinds
                    .get(package.source.as_str())
                    .and_then(|revisions| revisions.get(&package.checksum.to_string()))
                else {
                    continue;
                };
                for part in approval_parts(&parts).filter(|part| {
                    inspector.runs(package, part, agent)
                        && build::part_survives_wrapping(*kind, part.source)
                        && !package
                            .without
                            .iter()
                            .any(|selector| PartId::from(*part).excluded_by(selector))
                }) {
                    let (_, powers) = Approval::for_part(part, &manifest);
                    let table = powers.map(crate::manifest::Powers::table);
                    let sandbox = state(
                        capability,
                        inspector.run(package, agent),
                        Launch::for_part(part, agent),
                        table.as_ref(),
                    );
                    rows.push(serde_json::json!({
                        "package": package.name, "agent": agent.as_str(),
                        "kind": part.kind.as_str(), "id": part.id, "sandbox": sandbox,
                    }));
                }
            }
        }
        rows
    }

    /// Audit current installations or resolve and reconcile the selected scope.
    pub fn sync(
        &self,
        request: &Request<'_>,
        load: impl FnOnce() -> Result<(String, Option<String>), Diagnostic>,
        make_catalog: impl FnOnce(&Manifest, &Path, Option<&Lock>) -> CompositeCatalog,
    ) -> Result<Report, Diagnostic> {
        let guard = if request.dry_run {
            Ok(None)
        } else {
            self.session.acquire().map(Some)
        };
        let guard = if matches!(request.operation, Operation::Sync) {
            guard
        } else {
            Ok(guard?)
        };
        self.sync_inner(request, guard, None, load, make_catalog)
    }

    /// Reconcile an adoption using its reviewed lock while the caller holds the command lock.
    pub(crate) fn sync_guarded(
        &self,
        request: &Request<'_>,
        guard: &ScopeLock,
        adoption: AdoptionLock<'_>,
        load: impl FnOnce() -> Result<(String, Option<String>), Diagnostic>,
        make_catalog: impl FnOnce(&Manifest, &Path, Option<&Lock>) -> CompositeCatalog,
    ) -> Result<Report, Diagnostic> {
        self.sync_inner(request, Ok(Some(guard)), Some(adoption), load, make_catalog)
    }

    fn sync_inner(
        &self,
        request: &Request<'_>,
        guard: Result<Option<impl Sized>, Diagnostic>,
        adoption: Option<AdoptionLock<'_>>,
        load: impl FnOnce() -> Result<(String, Option<String>), Diagnostic>,
        make_catalog: impl FnOnce(&Manifest, &Path, Option<&Lock>) -> CompositeCatalog,
    ) -> Result<Report, Diagnostic> {
        let reviewed = adoption
            .as_ref()
            .map_or(&[][..], |adoption| adoption.reviewed);
        let preview = adoption.as_ref().map(|adoption| adoption.preview);
        let (original_manifest, lock_bytes) = load()?;
        let existing = lock_bytes.as_deref().map(Lock::parse).transpose()?;
        let is_remove = matches!(request.operation, Operation::Remove(_));
        let is_update = matches!(request.operation, Operation::Update(_));
        let recheck = request.recheck.unwrap_or(&());
        if is_update && existing.is_none() {
            return Err(
                Diagnostic::new("no ks.lock found", ExitCode::Failure).help("run `ks lock` first")
            );
        }
        let mut edit = match &request.operation {
            Operation::Add(add) => Some(edit::add(
                &original_manifest,
                add,
                self.session.manifest_dir(),
                self.session.scope.root().is_none(),
            )?),
            Operation::AddMany(specs) => Some(edit::PreparedEdit {
                document: edit::batch_document(&original_manifest, specs)?,
                notes: Vec::new(),
            }),
            Operation::Remove(names) => Some(edit::remove(
                &original_manifest,
                names,
                existing.as_ref().ok_or_else(no_lock)?,
            )?),
            _ => None,
        };
        let mut manifest_bytes = edit
            .as_ref()
            .map(|edit| edit.document.to_string())
            .unwrap_or_else(|| original_manifest.clone());
        let mut edited = manifest_bytes != original_manifest;
        let manifest = manifest::parse(&manifest_bytes)?;
        manifest.check_marketplace_scope(self.session.scope.root().is_none())?;
        crate::progress::phase("Checking agents", None);
        let (agents, absent) = self.select(request.agents)?;
        let store = Store::open(self.cache_dir)?;
        let capability = crate::sandbox::capability::Capability::detect();
        #[cfg(test)]
        let capability = request.sandbox_capability.unwrap_or(capability);
        let mut sandbox = SandboxSetup {
            mode: SandboxMode::select(request.no_sandbox, &NotProbed),
            state: &self.env.state_dir,
            launcher: None,
            probe_failure: None,
            #[cfg(test)]
            executable: request.launcher_exe,
        };
        let stamped = existing
            .as_ref()
            .zip(lock_bytes.as_deref())
            .and_then(|(lock, bytes)| {
                Stamp::matching(self.stamp, self.session, &original_manifest, bytes, lock)
            });
        if !request.dry_run
            && !request.repair
            && preview.is_none()
            && !edited
            && matches!(request.operation, Operation::Sync)
            && let (Some(lock), Some(stamp)) = (&existing, &stamped)
            && stamp.sandbox_mode == sandbox.mode
        {
            let packages = desired::prepare(lock, &store, desired::Mode::Light(&stamp.kinds))
                .map_err(adapter_error)?;
            let mut current = true;
            for adapter in &agents {
                let mut desired =
                    desired::for_agent(lock, &packages, adapter.agent(), &stamp.skipped)
                        .map_err(adapter_error)?;
                sandbox
                    .configure(
                        &mut desired,
                        adapter.agent(),
                        &self.session.scope,
                        Some(stamp),
                    )
                    .map_err(adapter_error)?;
                current &= adapter
                    .current(self.env, &self.session.scope, &desired)
                    .is_ok_and(|value| value == Current::Yes);
            }
            if current
                && !(agents.iter().any(|adapter| adapter.agent() == Agent::Codex)
                    && self.session.grant_evidence_path().exists())
                && !(request.trust && self.has_revoked_grants(&agents)?)
            {
                sandbox.refresh(false).map_err(adapter_error)?;
                let mut report = Report::new(lock.clone(), Vec::new());
                report.audited = true;
                report.sandbox = if let Some(inputs) = &stamp.sandbox_inputs
                    && agents
                        .iter()
                        .all(|adapter| stamp.sandbox_agents.contains(adapter.agent().as_str()))
                {
                    inputs
                        .iter()
                        .filter(|input| {
                            input.launch != crate::sandbox::part::Launch::NotRun
                                && agents
                                    .iter()
                                    .any(|adapter| adapter.agent().as_str() == input.agent)
                        })
                        .map(|input| input.render(capability))
                        .collect()
                } else if request.raw_hook_ids {
                    self.legacy_sandbox_report(lock, &store, stamp, &agents, capability)
                } else {
                    Vec::new()
                };
                return Ok(report);
            }
        }

        // A pure audit can succeed with read-only state. All other paths
        // retain the command guard before fetching or changing the scope.
        let _guard = guard?;
        let mut notes = edit
            .as_mut()
            .map_or_else(Vec::new, |edit| std::mem::take(&mut edit.notes));
        let mut marketplace_diff = Vec::new();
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
        if request.dry_run && is_update {
            for url in manifest.marketplaces.values().filter_map(|location| {
                if let manifest::MarketplaceLocation::Url(url) = location {
                    Some(url)
                } else {
                    None
                }
            }) {
                let url = crate::https_marketplace::MarketplaceUrl::parse(url)?;
                crate::https_marketplace::seed_preview_cache(self.cache_dir, cache, &url)?;
            }
        }
        let pruned = if is_remove {
            let prior = existing.as_ref().expect("remove checked the existing lock");
            let pruned = lockgen::prune(&manifest, prior);
            if request.locked && prior.would_change(&pruned) {
                return Err(stale_lock(&self.session.scope));
            }
            Some(pruned)
        } else {
            None
        };
        let base = if request.locked {
            pruned.as_ref().or(existing.as_ref())
        } else {
            preview.or(pruned.as_ref()).or(existing.as_ref())
        };
        let valid = !is_update
            && (((preview.is_none() || preview == existing.as_ref())
                && !edited
                && stamped.is_some())
                || (manifest.marketplaces.is_empty()
                    && base.is_some_and(|lock| {
                        lock.marketplaces.is_empty()
                            && lock.path_marketplaces.is_empty()
                            && lockgen::lock_satisfies(&manifest, lock)
                            && lockgen::paths_match(lock, self.session.manifest_dir())
                                .unwrap_or(false)
                    })));
        let installed =
            self.current_registry_packages(existing.as_ref(), &agents, stamped.as_ref());
        let resolution_check = ResolutionCheck {
            inner: recheck,
            installed,
            checked: RefCell::new(BTreeSet::new()),
        };
        let resolution_start = Instant::now();
        let lock = if request.repair {
            existing.clone().ok_or_else(no_lock)?
        } else if valid {
            base.cloned().expect("valid existing lock")
        } else {
            if request.locked && existing.is_none() {
                return Err(stale_lock(&self.session.scope));
            }
            let created = factory.take().expect("catalog factory")(&manifest, cache, base);
            let mode = match &request.operation {
                Operation::Update(upgrade) => Mode::Upgrade(upgrade.clone()),
                _ if request.locked => Mode::CheckLocked,
                _ => Mode::PreferLocked,
            };
            let result = lockgen::resolve_and_lock_with(
                &LockInput {
                    manifest: &manifest,
                    manifest_dir: self.session.manifest_dir(),
                    existing: base,
                    mode,
                },
                &created,
                cache,
                &work_store,
                self.fetch,
                &LockOptions {
                    refresh_marketplaces: is_update,
                    replace_locked_malware: is_update,
                    marketplace_add_help: matches!(request.operation, Operation::Add(_)),
                    recheck: &resolution_check,
                },
            )
            .map_err(|error| resolution_error(error, request.verbose, &self.session.scope))?;
            if request.locked && !result.unchanged {
                return Err(stale_lock(&self.session.scope));
            }
            if is_update {
                marketplace_diff.extend(
                    result
                        .marketplace_changes
                        .iter()
                        .flat_map(|change| change.lines()),
                );
            }
            catalog = Some(created);
            warnings.extend(result.warnings.iter().map(warning_diagnostic));
            merge_warnings(&mut warnings, result.recheck_warnings);
            notes.extend(
                result
                    .notes
                    .into_iter()
                    .filter(|note| !marketplace_diff.contains(note)),
            );
            result.lock
        };
        let resolution_elapsed = resolution_start.elapsed();
        if let Some(adoption) = adoption
            && let Some(package) = lock
                .packages
                .iter()
                .find(|package| adoption.excluded.contains(&package.name))
        {
            return Err(Diagnostic::new(
                format!(
                    "the selected adoptions require {}, which was left out",
                    package.name
                ),
                ExitCode::Failure,
            ));
        }

        let mut changed = existing
            .as_ref()
            .is_none_or(|prior| prior.would_change(&lock));
        if let Operation::Remove(names) = &request.operation {
            for name in *names {
                if lock.packages.iter().any(|package| package.name == *name) {
                    let parents = edit::requirers(&lock, name);
                    notes.push(format!(
                        "{name} stays installed because it is required by {}",
                        parents.join(", ")
                    ));
                }
            }
        }

        if let Operation::Add(add) = &request.operation {
            let doc = &mut edit.as_mut().expect("prepared add edit").document;
            edit::finish_add(doc, add.specs, &lock)?;
            manifest_bytes = doc.to_string();
            edited = manifest_bytes != original_manifest;
            if !self.session.paths.manifest.exists() {
                notes.push(format!("created {}", self.session.paths.manifest.display()));
            }
        }

        let missing: Vec<_> = lock
            .packages
            .iter()
            .filter(|p| !store.contains(&p.checksum) && !work_store.contains(&p.checksum))
            .collect();
        if request.repair && request.repair_offline && !missing.is_empty() {
            let global = if self.session.scope.root().is_none() {
                " -g"
            } else {
                ""
            };
            return Err(Diagnostic::new(
                "cannot repair offline because package trees are missing from the store",
                ExitCode::Failure,
            )
            .cause(
                missing
                    .iter()
                    .map(|package| package.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
            )
            .help(format!("run `ks doctor{global} --fix` to allow downloads")));
        }
        let has_marketplace = missing.iter().any(|p| {
            matches!(manifest.dependencies.get(&p.name), Some(manifest::Dependency::Table(spec)) if spec.marketplace.is_some())
        });
        let missing_checks: Vec<_> = missing
            .iter()
            .filter(|package| {
                let target = Target::from(**package);
                !resolution_check.installed.iter().any(|installed| {
                    same_tree(installed, &target)
                        && installed.agents == package.agents
                        && installed.without == package.without
                })
            })
            .map(|package| Target::from(*package))
            .collect();
        if !missing_checks.is_empty() {
            merge_warnings(
                &mut warnings,
                recheck.check(Phase::LockedFetch, &missing_checks)?,
            );
        }
        let fetch_result = {
            if catalog.is_none() && has_marketplace {
                catalog = Some(factory.take().expect("catalog factory")(
                    &manifest,
                    cache,
                    existing.as_ref(),
                ));
            }
            self.materialise(&missing, &manifest, catalog.as_ref(), cache, &work_store)
        };
        if let Err(error) = fetch_result {
            if is_remove && !request.dry_run {
                self.write_scope(&manifest_bytes, edited, &lock, changed, reviewed)?;
                return Err(error
                    .cause("the removal was saved, but the missing trees may need network access")
                    .help(retry(&self.session.scope)));
            }
            return Err(error);
        }

        let mut materialising: BTreeSet<String> = missing_checks
            .into_iter()
            .map(|target| target.name)
            .collect();
        let mut checked = resolution_check.checked.into_inner();
        checked.extend(materialising.iter().cloned());
        for package in &lock.packages {
            if existing.as_ref().is_none_or(|prior| {
                !prior
                    .packages
                    .iter()
                    .any(|before| same_tree(before, &Target::from(package)))
            }) {
                materialising.insert(package.name.clone());
            }
        }

        let mut local = crate::agents::local_trust::LocalTrust::open(&self.env.state_dir)
            .map_err(adapter_error)?;
        let mut evidence =
            Evidence::read(&self.session.grant_evidence_path(), &self.session.scope)?;
        let empty_lock = Lock::new(Vec::new());
        let previous = existing.as_ref().unwrap_or(&empty_lock);
        let mut trees = diff::Trees::new(&store, &work_store);
        let mut lock = lock;
        let mut accepted: Option<Vec<Needed>> = None;
        let (mut report, planned, prepared, skipped, targets, sandbox_inputs) = loop {
            crate::progress::phase("Preparing packages", Some(lock.packages.len()));
            let mode = desired::Mode::Preview;
            let prepared = lock
                .packages
                .iter()
                .map(|package| {
                    crate::progress::step(&package.name);
                    let input_store = if request.dry_run && !store.contains(&package.checksum) {
                        &work_store
                    } else {
                        &store
                    };
                    desired::package(package, input_store, &mode)
                })
                .collect::<Result<Vec<_>, _>>()
                .map_err(adapter_error)?;
            let mut report = Report::new(lock.clone(), notes.clone());
            report.resolution_elapsed = resolution_elapsed;
            report.absent_agents = absent.clone();
            report.warnings.clone_from(&warnings);
            let mut planned = Vec::new();
            let mut sandbox_status = Vec::new();
            sandbox.launcher = None;
            let mut trees_to_verify = BTreeSet::new();
            let mut installing = BTreeSet::new();
            let mut installations_current = true;
            let skipped = desired::skips(&report.lock, &prepared);
            for &adapter in &agents {
                let agent = adapter.agent();
                let mut wanted = desired::for_agent(&report.lock, &prepared, agent, &skipped)
                    .map_err(adapter_error)?;
                wanted.repair = request.repair;
                sandbox
                    .configure(&mut wanted, agent, &self.session.scope, None)
                    .map_err(adapter_error)?;
                let owned = match adapter.owned(self.env, &self.session.scope) {
                    Ok(owned) => owned,
                    Err(error) => {
                        report.failed.push(adapter_error(error));
                        continue;
                    }
                };
                if request.repair {
                    let managed: BTreeSet<_> = owned
                        .iter()
                        .flat_map(|owner| &owner.packages)
                        .map(|package| package.name.as_str())
                        .collect();
                    let locked: BTreeSet<_> = wanted
                        .packages
                        .iter()
                        .map(|package| package.name.as_str())
                        .collect();
                    if managed.is_empty() || managed != locked {
                        report.failed.push(Diagnostic::new(
                            format!("cannot repair {} because its managed packages differ from the lock", agent.display_name()),
                            ExitCode::Failure,
                        ).help(retry(&self.session.scope)));
                        continue;
                    }
                }
                let selection_required = request.agents.contains(&agent);
                let has_executable = self.env.has_executable(agent.as_str());
                let cleanup_without_cli = !has_executable
                    && owned.as_ref().is_some_and(|owner| {
                        wanted.packages.is_empty()
                            || owner
                                .packages
                                .iter()
                                .chain(owner.failures.iter().map(|f| &f.package))
                                .any(|package| {
                                    !wanted.packages.iter().any(|w| w.name == package.name)
                                })
                    });
                let detection = if cleanup_without_cli || (is_update && request.dry_run) {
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
                if let Some(excluded) = skipped.get(agent.as_str()) {
                    for (name, reason) in excluded {
                        let package = prepared
                            .iter()
                            .find(|package| &package.name == name)
                            .expect("skips come from prepared packages");
                        match reason {
                            SkipReason::HookFiles => add_warning(
                                &mut report,
                                notices::hooks_in_multiple_files(package, request.verbose),
                            ),
                            SkipReason::AgentsOnly => {
                                let note = AdapterWarning::AgentsIgnored {
                                    package: name.clone(),
                                    names: package.parts.agents.clone(),
                                }
                                .diagnostic_with_details(request.verbose);
                                report.notes.push(format!(
                                    "{}. {name} is not installed for Codex",
                                    note.headline
                                ));
                                report.notes.extend(
                                    note.causes.into_iter().map(|name| format!("  {name}")),
                                );
                            }
                        }
                    }
                }
                match adapter.plan(&self.session.scope, &wanted, &owned, &detection) {
                    Ok(mut plan) => {
                        let mut current = (plan.is_empty() && !request.dry_run).then(|| {
                            adapter.current_installation(self.env, &self.session.scope, &wanted)
                        });
                        if !request.dry_run
                            && wanted
                                .packages
                                .iter()
                                .any(|package| package.sandbox.launcher.is_some())
                            && (wanted.repair
                                || !plan.is_empty()
                                || matches!(current, Some(Ok(Current::No(_)))))
                            && sandbox.probe(self.env, request.sandbox_probe).is_some()
                        {
                            SandboxSetup::fall_back(&mut wanted, &owned);
                            plan = match adapter.plan(
                                &self.session.scope,
                                &wanted,
                                &owned,
                                &detection,
                            ) {
                                Ok(plan) => plan,
                                Err(error) => {
                                    report.failed.push(adapter_error(error));
                                    continue;
                                }
                            };
                            current = plan.is_empty().then(|| {
                                adapter.current_installation(self.env, &self.session.scope, &wanted)
                            });
                        }
                        let repairing = matches!(current, Some(Ok(Current::No(_))));
                        installations_current &= matches!(current, Some(Ok(Current::Yes)))
                            || (!request.dry_run
                                && !request.repair
                                && SandboxSetup::current_before_wrapping_change(
                                    adapter,
                                    self.env,
                                    &self.session.scope,
                                    &wanted,
                                    &owned,
                                ));
                        if repairing || !plan.is_empty() {
                            // Building a generation can reuse trees of packages that
                            // do not need another registry check.
                            trees_to_verify.extend(
                                wanted
                                    .packages
                                    .iter()
                                    .map(|package| package.checksum.clone()),
                            );
                        }
                        for package in &wanted.packages {
                            let key = self
                                .session
                                .scope
                                .plugin_key(&package.name)
                                .map_err(adapter_error)?;
                            if wanted.repair || repairing
                                || !owned_matches(&owned, report.lock.packages.iter().find(|locked| locked.name == package.name).expect("desired package came from lock"))
                                || plan.steps.iter().any(|step| matches!(step,
                                    Step::InstallPlugin { plugin } | Step::EnablePlugin { plugin } if plugin == &key))
                            {
                                installing.insert(package.name.clone());
                                materialising.insert(package.name.clone());
                            }
                        }
                        let mut missing_grants = trust::reviewable_missing_grants(
                            adapter,
                            self.env,
                            &self.session.scope,
                            &owned,
                            request.trust,
                        )?;
                        if let (Some(hooks), Some(owner)) = (adapter.hook_trust(), &owned) {
                            missing_grants.extend(
                                hooks
                                    .wrapping_grants(self.env, &self.session.scope, owner, &wanted)
                                    .map_err(adapter_error)?,
                            );
                        }
                        trees_to_verify.extend(
                            missing_grants
                                .iter()
                                .filter(|(_, checksum)| {
                                    wanted
                                        .packages
                                        .iter()
                                        .any(|package| &package.checksum == checksum)
                                })
                                .map(|(_, checksum)| checksum.clone()),
                        );
                        sandbox_status.extend(trust::prepare(
                            &self.session.scope,
                            &mut wanted,
                            agent,
                            trust::ReviewState {
                                lock: &report.lock,
                                owned: &owned,
                                missing_grants: &missing_grants,
                            },
                            &local,
                            &evidence,
                            &mut report.needed,
                        )?);
                        planned.push((adapter, wanted, owned, plan));
                    }
                    Err(error) => report.failed.push(adapter_error(error)),
                }
            }
            if let Some(Some(reason)) = &sandbox.probe_failure {
                for status in &mut sandbox_status {
                    status.mark_probe_failed();
                }
                for part in &mut report.needed {
                    part.mark_sandbox_probe_failed();
                }
                report.warnings.push(
                    Diagnostic::warning("sandboxing is off for new or changed commands in this run")
                        .cause(crate::output::sanitize::text(reason).into_owned())
                        .help(format!(
                            "{} from an environment that can start the sandbox. Existing wrapped commands may fail to start in this environment",
                            retry(&self.session.scope)
                        )),
                );
            }

            report.sandbox = sandbox_status
                .iter()
                .map(|status| status.render(capability))
                .collect();
            let targets: Vec<_> = report
                .lock
                .packages
                .iter()
                .filter(|package| materialising.contains(&package.name))
                .map(Target::from)
                .collect();
            let unchecked: Vec<_> = targets
                .iter()
                .filter(|target| !checked.contains(&target.name))
                .cloned()
                .collect();
            if !unchecked.is_empty() && request.recheck.is_some() {
                let found = recheck.check(Phase::LockedFetch, &unchecked)?;
                merge_warnings(&mut warnings, found.clone());
                merge_warnings(&mut report.warnings, found);
                checked.extend(unchecked.into_iter().map(|target| target.name));
            }
            trees_to_verify.extend(targets.iter().filter_map(|target| target.checksum.clone()));
            for checksum in trees_to_verify {
                let tree_store = if store.contains(&checksum) {
                    &store
                } else {
                    &work_store
                };
                tree_store.verify(&checksum)?;
            }

            let new_approvals = report.needed.iter().any(|part| part.case == Case::New);
            let unavailable_hooks = if new_approvals {
                let packages_for = |agent| {
                    planned
                        .iter()
                        .find(|(adapter, _, _, _)| adapter.agent() == agent)
                        .map_or(&[][..], |(_, desired, _, _)| desired.packages.as_slice())
                };
                notices::unavailable_codex_hooks(
                    packages_for(Agent::Codex),
                    packages_for(Agent::Claude),
                )?
            } else {
                Default::default()
            };
            trust::describe_folders(
                &mut report.needed,
                &report.lock,
                self.session.manifest_dir(),
            )?;
            trust::describe_history(&mut report.needed, previous, &report.lock, &mut trees);
            let mut prospective = report.lock.clone();
            trust::add_lock_approvals(&mut prospective, &report.needed);
            if is_update {
                report.diff = diff::packages(previous, &prospective);
                report.updated = report.diff.len();
                report.diff.extend(marketplace_diff.iter().cloned());
                report.diff.extend(diff::approvals_for_agents(
                    previous,
                    &prospective,
                    request.verbose,
                    Some(&mut trees),
                    &[],
                    &unavailable_hooks,
                    request.legacy_json_power_note,
                ));
                if report.diff.is_empty() {
                    report.diff.push("No package changes".into());
                }
                if accepted.is_none()
                    && let Some(observe) = request.on_diff
                {
                    observe(&report.diff);
                }
            }
            if !report.needed.is_empty() {
                if !request.raw_hook_ids
                    && (request.dry_run
                        || (!request.trust
                            && request.prompter.is_some_and(Prompter::shows_review)
                            && accepted.is_none()
                            && !(request.locked && new_approvals)))
                {
                    trust::describe_code_findings(&mut report.needed, &prepared);
                }
                if request.locked && new_approvals {
                    report.blocked = Some(
                        stale_lock(&self.session.scope)
                            .cause("the installation needs new lock approvals"),
                    );
                    return Ok(report);
                }
                if let Some(accepted) = &accepted {
                    // Trimming hooks can make a plugin eligible for another adapter.
                    if let Some((part, agent)) = report
                        .needed
                        .iter()
                        .find_map(|part| part.unreviewed_agent(accepted).map(|agent| (part, agent)))
                    {
                        return Err(Diagnostic::new("the exclusions exposed an executable part that was not reviewed", ExitCode::Failure)
                            .cause(format!("an executable part in {:?} was not reviewed for {agent}", part.package))
                            .help("edit `without` in ks.toml and rerun the command to review the remaining parts")
                            .help("the skip changed which agents the package installs for. Run the command again to review those agents"));
                    }
                } else if !request.dry_run && !request.trust {
                    let direct = manifest::parse(&manifest_bytes)?;
                    let adopting =
                        !reviewed.is_empty() || matches!(request.operation, Operation::AddMany(_));
                    if !adopting
                        && matches!(request.operation, Operation::Sync | Operation::Add(_))
                        && let Some(stamp) = Stamp::read(self.stamp, &self.session.scope)
                    {
                        let unowned = planned
                            .iter()
                            .flat_map(|(_, wanted, owned, _)| {
                                wanted.packages.iter().filter_map(|package| {
                                    (!package.approvals.is_empty()
                                        && trust::needs_installation_review(
                                            owned,
                                            &package.name,
                                            &package.source,
                                        ))
                                    .then_some(package.name.as_str())
                                })
                            })
                            .collect();
                        trust::describe_lock_review(&mut report.needed, previous, &stamp, &unowned);
                    }
                    let compact = trust::compact_packages(&report.needed);
                    let skippable: Vec<_> = if adopting || request.locked {
                        Vec::new()
                    } else {
                        report
                            .needed
                            .iter()
                            .filter(|part| direct.dependencies.contains_key(&part.package))
                            .filter(|part| !compact.contains(part.package.as_str()))
                            .map(Needed::key)
                            .filter(|key| manifest::valid_without(&key.selector))
                            .collect::<BTreeSet<_>>()
                            .into_iter()
                            .collect()
                    };
                    trust::describe_skip_scope(
                        &mut report.needed,
                        &skippable,
                        &prepared,
                        &report.lock,
                    );
                    let answer = request.prompter.map_or(Answer::Unavailable, |prompter| {
                        crate::progress::wait_for_answer(|| {
                            prompter.confirm(&report.needed, &skippable)
                        })
                    });
                    match answer {
                        Answer::Accepted => {}
                        Answer::Declined | Answer::Unavailable
                            if matches!(request.operation, Operation::Sync)
                                && !request.repair
                                && !edited
                                && !changed
                                && installations_current
                                && report.failed.is_empty()
                                && trust::recovery_only(&report.needed) =>
                        {
                            report.hook_trust_pending = true;
                            report.warnings.extend(trust::recovery_warnings(
                                &report.needed,
                                self.session.scope.root().is_none(),
                                request.verbose || request.raw_hook_ids,
                                request.no_sandbox,
                            ));
                            return Ok(report);
                        }
                        Answer::Declined | Answer::Skip(_) if adopting => {
                            let scope = if self.session.scope.root().is_none() {
                                " -g"
                            } else {
                                ""
                            };
                            let diagnostic = Diagnostic::new(
                                    "adoption requires approval for all executable parts",
                                    ExitCode::Failure,
                                )
                                .cause("adoption keeps the native plugin's hooks, MCP servers and other parts that run code");
                            let mut adopted = direct.clone();
                            adopted.dependencies.retain(|name, _| {
                                reviewed.iter().any(|package| package.name == *name)
                                    || matches!(&request.operation, Operation::AddMany(specs)
                                        if specs.iter().any(|spec| spec.name == *name))
                            });
                            let related = lockgen::prune(&adopted, &prospective);
                            let help = if report.needed.iter().any(|part| {
                                direct.dependencies.contains_key(&part.package)
                                    && !related
                                        .packages
                                        .iter()
                                        .any(|package| package.name == part.package)
                            }) {
                                format!(
                                    "run `ks sync{scope}` first to review or skip the unrelated parts"
                                )
                            } else if trust::recovery_only(&report.needed) {
                                format!("run `ks sync{scope}` to review the hook, then adopt again")
                            } else {
                                format!(
                                    "run `ks adopt{scope}` to review the parts or `ks adopt{scope} --trust` to approve them"
                                )
                            };
                            report.blocked = Some(diagnostic.help(help));
                            return Ok(report);
                        }
                        Answer::Skip(keys)
                            if !keys.is_empty()
                                && keys.iter().all(|key| skippable.contains(key)) =>
                        {
                            report.needed.retain(|part| !keys.contains(&part.key()));
                            manifest_bytes = trust::apply_skips(
                                &manifest_bytes,
                                &direct,
                                &mut lock,
                                &prepared,
                                keys,
                            )?;
                            edited = true;
                            changed = true;
                            accepted = Some(report.needed);
                            continue;
                        }
                        answer => {
                            let answer = if matches!(answer, Answer::Skip(_)) {
                                Answer::Declined
                            } else {
                                answer
                            };
                            let global = self.session.scope.root().is_none();
                            report.blocked = Some(trust::blocked(
                                answer,
                                &request.operation,
                                &report.needed,
                                &direct,
                                global,
                            ));
                            return Ok(report);
                        }
                    }
                }
            }
            if !is_update {
                report.notes.extend(diff::approvals_for_agents(
                    previous,
                    &prospective,
                    request.verbose,
                    Some(&mut trees),
                    if request.trust || request.dry_run {
                        &[]
                    } else {
                        &report.needed
                    },
                    &unavailable_hooks,
                    request.legacy_json_power_note,
                ));
            }
            report.lock = prospective;
            changed |= new_approvals;
            report.warnings.extend(notices::ignored_marketplace_files(
                &self.fetch.git,
                self.session.manifest_dir(),
                &report.lock,
                &installing,
                request.verbose,
            ));
            break (report, planned, prepared, skipped, targets, sandbox_status);
        };
        let bytes = if request.dry_run {
            lock_bytes
        } else {
            merge_warnings(
                &mut report.warnings,
                recheck.check(Phase::BeforeApply, &targets)?,
            );
            if !matches!(sandbox.probe_failure, Some(Some(_))) {
                sandbox.refresh(request.repair).map_err(adapter_error)?;
            }
            let written =
                self.write_scope(&manifest_bytes, edited, &report.lock, changed, reviewed)?;
            report.manifest_written = edited;
            report.lock_written = written.is_some();
            written.or(lock_bytes)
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
        let mut versions = Vec::new();
        if !request.dry_run && !planned.is_empty() {
            crate::progress::phase("Applying", Some(planned.len()));
        }
        let mut sandbox_packages = stamped
            .as_ref()
            .filter(|stamp| stamp.sandbox_mode == sandbox.mode)
            .map(|stamp| stamp.sandbox_packages.clone())
            .unwrap_or_default();
        if report.lock != *previous {
            sandbox_packages.clear();
        }
        for (adapter, wanted, owned, plan) in planned {
            sandbox_packages.insert(
                adapter.agent().as_str().to_owned(),
                wanted
                    .packages
                    .iter()
                    .filter(|package| package.sandbox.mode != SandboxMode::None)
                    .map(|package| package.name.clone())
                    .collect(),
            );
            if !request.dry_run {
                crate::progress::step(adapter.agent().as_str());
            }
            for warning in plan.warnings.iter() {
                if matches!(warning, AdapterWarning::UntestedAgentVersion { .. }) {
                    versions.push(warning.clone());
                } else {
                    add_warning(
                        &mut report,
                        warning.diagnostic_with_details(request.verbose),
                    );
                }
            }
            let mut result = AgentResult {
                agent: adapter.agent(),
                steps: plan.steps.iter().map(|step| step.describe()).collect(),
                outcomes: Vec::new(),
            };
            if !request.dry_run {
                wanted
                    .check_local_approvals(&self.env.state_dir, adapter.agent())
                    .map_err(adapter_error)?;
                let input = ApplyInput {
                    adapter,
                    desired: &wanted,
                    plan: &plan,
                    previous,
                    verbose: request.verbose,
                };
                if let Some(changed) =
                    self.apply(input, owned, &mut result, &mut report, &mut trees)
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
                    if !request.repair && (changed || granted) {
                        self.verify(adapter, &mut report, request.verbose);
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
                &manifest_bytes,
                &bytes,
                &report.lock,
                desired::kinds(&prepared),
            )
            .with_skips(skipped)
            .with_sandbox(
                sandbox.mode,
                sandbox_packages,
                sandbox_inputs,
                agents
                    .iter()
                    .map(|adapter| adapter.agent().as_str().into())
                    .collect(),
            )
            .write(self.stamp)
            .map_err(adapter_error)?;
        }
        if !request.repair {
            for warning in versions {
                if let AdapterWarning::UntestedAgentVersion {
                    agent,
                    version: raw,
                } = &warning
                    && version::report_warning(&self.env.state_dir, *agent, raw, !request.dry_run)
                {
                    add_warning(&mut report, warning.diagnostic());
                }
            }
        }
        Ok(report)
    }

    fn has_revoked_grants(&self, agents: &[&dyn Adapter]) -> Result<bool, Diagnostic> {
        for &adapter in agents
            .iter()
            .filter(|adapter| adapter.hook_trust().is_some())
        {
            let owned = adapter.owned(self.env, &self.session.scope)?;
            if owned
                .as_ref()
                .is_some_and(|owner| !owner.revoked.is_empty() || !owner.user_trusted.is_empty())
                && !trust::reviewable_missing_grants(
                    adapter,
                    self.env,
                    &self.session.scope,
                    &owned,
                    true,
                )?
                .is_empty()
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn current_registry_packages(
        &self,
        lock: Option<&Lock>,
        agents: &[&dyn Adapter],
        stamp: Option<&Stamp>,
    ) -> Vec<LockedPackage> {
        let Some(lock) = lock else {
            return Vec::new();
        };
        if !lock.packages.iter().any(|package| {
            package
                .via
                .as_deref()
                .is_some_and(|via| via.starts_with("registry:"))
        }) {
            return Vec::new();
        }
        let installed: Vec<_> = agents
            .iter()
            .map(|adapter| {
                (
                    adapter.agent(),
                    adapter.owned(self.env, &self.session.scope).ok().flatten(),
                )
            })
            .collect();
        lock.packages
            .iter()
            .filter(|package| {
                if !package
                    .via
                    .as_deref()
                    .is_some_and(|via| via.starts_with("registry:"))
                {
                    return false;
                }
                let mut targets = installed
                    .iter()
                    .filter(|(agent, _)| desired::targets(package, *agent))
                    .peekable();
                targets.peek().is_some()
                    && targets.all(|(agent, owner)| {
                        stamp.is_some_and(|stamp| stamp.is_skipped(*agent, &package.name))
                            || owned_matches(owner, package)
                    })
            })
            .cloned()
            .collect()
    }

    fn write_scope(
        &self,
        manifest: &str,
        edited: bool,
        lock: &Lock,
        changed: bool,
        reviewed: &[LockedPackage],
    ) -> Result<Option<String>, Diagnostic> {
        for reviewed in reviewed {
            if !lock.packages.iter().any(|selected| {
                selected.name == reviewed.name
                    && selected.source == reviewed.source
                    && selected.commit == reviewed.commit
                    && selected.version == reviewed.version
                    && selected.checksum == reviewed.checksum
                    && selected.without == reviewed.without
                    && selected.agents == reviewed.agents
            }) {
                return Err(Diagnostic::new(
                    format!(
                        "the selected installation of {} changed since the adoption preview",
                        reviewed.name
                    ),
                    ExitCode::Failure,
                )
                .help(if self.session.scope.root().is_none() {
                    "`ks adopt -g --dry-run`"
                } else {
                    "`ks adopt --dry-run`"
                }));
            }
        }
        let lock_bytes = changed.then(|| lock.write()).transpose()?;
        if edited {
            fs::create_dir_all(self.session.manifest_dir()).map_err(|error| {
                adapter_error(AdapterError::io(self.session.manifest_dir(), error))
            })?;
            atomic_write(&self.session.paths.manifest, manifest.as_bytes()).map_err(|error| {
                adapter_error(AdapterError::io(&self.session.paths.manifest, error))
            })?;
            #[cfg(test)]
            if STOP_AFTER_MANIFEST.replace(false) {
                return Err(Diagnostic::new(
                    "stopped after publishing the manifest",
                    ExitCode::Failure,
                ));
            }
        }
        if let Some(bytes) = &lock_bytes {
            atomic_write(&self.session.paths.lock, bytes.as_bytes()).map_err(|error| {
                adapter_error(AdapterError::io(&self.session.paths.lock, error))
            })?;
        }
        Ok(lock_bytes)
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
        input: ApplyInput<'_>,
        owned: Owned,
        result: &mut AgentResult,
        report: &mut Report,
        trees: &mut diff::Trees<'_>,
    ) -> Option<bool> {
        let ApplyInput {
            adapter,
            desired,
            plan,
            previous,
            verbose,
        } = input;
        let scope = &self.session.scope;
        let apply = || -> Result<_, AdapterError> {
            if (!desired.repair || desired.packages.is_empty())
                && plan.is_empty()
                && adapter.current_installation(self.env, scope, desired)? == Current::Yes
            {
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
        let changed_here: BTreeSet<String> = packages
            .iter()
            .filter(|p| {
                !before.iter().any(|old| {
                    old.name == p.name && old.source == p.source && old.fingerprint == p.fingerprint
                })
            })
            .map(|p| p.name.clone())
            .collect();
        report.installed.extend(changed_here.iter().cloned());
        for package in packages
            .iter()
            .filter(|package| changed_here.contains(&package.name))
        {
            let kind = if before.iter().any(|old| old.name == package.name) {
                notices::ChangeKind::Updated
            } else {
                notices::ChangeKind::Added
            };
            report
                .package_changes
                .entry(notices::PackageChange {
                    name: package.name.clone(),
                    kind,
                    version: package.version.clone(),
                })
                .or_default()
                .push(adapter.agent());
        }
        let removed_packages = before
            .iter()
            .filter(|p| !packages.iter().any(|next| next.name == p.name));
        let mut removed = 0;
        for package in removed_packages {
            removed += 1;
            report
                .package_changes
                .entry(notices::PackageChange {
                    name: package.name.clone(),
                    kind: notices::ChangeKind::Removed,
                    version: package.version.clone(),
                })
                .or_default()
                .push(adapter.agent());
        }
        report.removed += removed;
        let mut restart = applied.needs_restart;
        for warning in applied.warnings {
            if matches!(
                warning,
                AdapterWarning::NeedsRestart | AdapterWarning::NeedsRestartAfterExecutableChange(_)
            ) {
                restart = true;
            } else {
                add_warning(report, warning.diagnostic_with_details(verbose));
            }
        }
        if restart && removed > 0 {
            add_warning(report, notices::restart_after_removal(adapter.agent()));
        }
        if restart && (removed == 0 || !changed_here.is_empty()) {
            let retained = before
                .iter()
                .filter(|old| packages.iter().any(|next| next.name == old.name));
            add_warning(
                report,
                notices::restart(
                    adapter.agent(),
                    notices::executable_replaced(
                        previous,
                        &report.lock,
                        retained,
                        |package, approval| {
                            trees.previous_part_runs(&package.checksum, approval, adapter.agent())
                        },
                    ),
                ),
            );
        }
        for warning in notices::codex_project_mcp(
            adapter.agent(),
            scope.root().is_some(),
            desired,
            &changed_here,
            &report.lock,
        ) {
            add_warning(report, warning);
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

    fn verify(&self, adapter: &dyn Adapter, report: &mut Report, verbose: bool) {
        crate::progress::note("Verifying");
        let scope = &self.session.scope;
        let verified = adapter
            .owned(self.env, scope)
            .and_then(|owned| adapter.verify(self.env, scope, &owned));
        match verified {
            Ok(verification) => {
                for warning in verification.warnings {
                    add_warning(report, warning.diagnostic_with_details(verbose));
                }
                for finding in verification.findings {
                    add_warning(
                        report,
                        Diagnostic::warning(format!(
                            "{} does not match what ks installed",
                            adapter.agent().display_name()
                        ))
                        .cause(finding),
                    );
                }
            }
            Err(error) => add_warning(
                report,
                Diagnostic::warning(format!("cannot check {}", adapter.agent().display_name()))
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
            manifest_written: false,
            lock_written: false,
            hook_trust_updated: false,
            hook_trust_pending: false,
            failed: Vec::new(),
            warnings: Vec::new(),
            notes,
            absent_agents: Vec::new(),
            needed: Vec::new(),
            sandbox: Vec::new(),
            blocked: None,
            diff: Vec::new(),
            updated: 0,
            installed: BTreeSet::new(),
            removed: 0,
            resolution_elapsed: Duration::ZERO,
            package_changes: notices::PackageChanges::new(),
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

struct ResolutionCheck<'a> {
    inner: &'a dyn Recheck,
    installed: Vec<LockedPackage>,
    checked: RefCell<BTreeSet<String>>,
}

impl Recheck for ResolutionCheck<'_> {
    fn check(&self, phase: Phase, targets: &[Target]) -> Result<Vec<Diagnostic>, Diagnostic> {
        let needed: Vec<_> = targets
            .iter()
            .filter(|target| {
                !self
                    .installed
                    .iter()
                    .any(|package| same_tree(package, target))
            })
            .cloned()
            .collect();
        self.checked
            .borrow_mut()
            .extend(needed.iter().map(|target| target.name.clone()));
        self.inner.check(phase, &needed)
    }
}

fn same_tree(package: &LockedPackage, target: &Target) -> bool {
    package.name == target.name
        && package.source == target.source
        && package.version == target.version
        && package.commit == target.commit
        && Some(&package.checksum) == target.checksum.as_ref()
        && package.via == target.via
}

fn owned_matches(owned: &Owned, package: &LockedPackage) -> bool {
    owned.as_ref().is_some_and(|owner| {
        owner.pending.is_none()
            && owner.uses_current_generator()
            && !owner
                .failures
                .iter()
                .any(|failure| failure.package.name == package.name)
            && owner.packages.iter().any(|installed| {
                installed.name == package.name
                    && installed.version == package.version
                    && installed.source == package.source
                    && installed.store_checksum == package.checksum
                    && installed.without == package.without
            })
    })
}

fn add_warning(report: &mut Report, warning: Diagnostic) {
    if !report.warnings.contains(&warning) {
        report.warnings.push(warning);
    }
}

fn adapter_error(error: AdapterError) -> Diagnostic {
    error.into()
}

fn no_lock() -> Diagnostic {
    Diagnostic::new("no ks.lock found", ExitCode::Failure).help("run `ks lock`")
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::{
        agents::{claude::ClaudeAdapter, codex::CodexAdapter, env::FakeRunner},
        checksum::{Domain, checksum},
        scope::ScopePaths,
        source::SourceId,
    };

    #[test]
    fn a_recorded_skip_satisfies_only_the_skipped_agent_for_registry_checks() {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path();
        let runner = Arc::new(FakeRunner::with_handler(|_| {
            panic!("unexpected agent process")
        }));
        let env = AgentEnv::new(root.join("home"), root.join("state"), runner);
        let session = Session::new(
            ScopePaths {
                manifest: root.join("ks.toml"),
                lock: root.join("ks.lock"),
            },
            ScopeId::global(),
            &env.state_dir,
        );
        let engine = Engine {
            session: &session,
            env: &env,
            adapters: &[&CodexAdapter, &ClaudeAdapter],
            cache_dir: root,
            stamp: &session.stamp_path(),
            fetch: &FetchOptions::default(),
        };
        let package = LockedPackage {
            name: "hooky".into(),
            version: Some("1.0.0".parse().unwrap()),
            source: SourceId::parse_git("https://github.com/team/hooky", None).unwrap(),
            via: Some("registry:team/hooky".into()),
            commit: Some("a".repeat(40)),
            checksum: checksum(Domain::Tree, &[]).unwrap(),
            dependencies: Vec::new(),
            without: Vec::new(),
            agents: vec![Agent::Claude, Agent::Codex],
            approvals: Vec::new(),
            agent_trust: Default::default(),
        };
        let lock = Lock::new(vec![package.clone()]);
        let check = |agents: &[&dyn Adapter], stamp: Option<&Stamp>| {
            engine.current_registry_packages(Some(&lock), agents, stamp)
        };
        assert!(check(&[&CodexAdapter], None).is_empty());
        for reason in [SkipReason::HookFiles, SkipReason::AgentsOnly] {
            let stamp = Stamp::new(&session.scope, "", "", &lock, Default::default())
                .with_skips([("codex".into(), [("hooky".into(), reason)].into())].into());
            assert_eq!(
                check(&[&CodexAdapter], Some(&stamp)).as_slice(),
                std::slice::from_ref(&package),
            );
            assert!(check(engine.adapters, Some(&stamp)).is_empty());
        }
    }
}
