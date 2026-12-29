use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::{Duration, Instant},
};

use semver::VersionReq;
use sha2::{Digest, Sha256};

use crate::{
    ExitCode,
    agents::{
        Agent, NativeSource,
        codex::CodexAdapter,
        tree_compare::{SourceCaches, Tree},
    },
    checksum::{Domain, checksum},
    fetch::FetchOptions,
    git::{CacheRepo, Commit, FetchUrl, GitError, RefSpec, blob_fingerprints, list_blobs},
    https_marketplace::MarketplaceUrl,
    lock::{Lock, LockedPackage},
    manifest::{self, Dependency, DependencySpec, Manifest, MarketplaceLocation},
    names::validate_package_name,
    output::diagnostic::Diagnostic,
    resolve::{
        catalog::Catalog,
        composite::CompositeCatalog,
        directory::{BUILT_IN_NAME, BUILT_IN_URL},
        lockgen::{self, LockInput, Mode},
        model::{Edge, Pin},
        version::V,
    },
    source::SourceId,
    sync::{
        desired,
        edit::{AddSpec, batch_document},
    },
};

use super::{Adoption, Candidate, NativeMatch, Package, Plan, Skipped, locked_package};

const HISTORY_BUDGET: Duration = Duration::from_secs(20);

pub(crate) type Preview<'a> = dyn Fn(&Manifest, &Path, Option<&Lock>) -> CompositeCatalog + 'a;

pub(crate) struct Planner<'a> {
    pub adoption: &'a Adoption<'a>,
    pub text: &'a str,
    pub prior: Option<&'a Lock>,
    pub cache: &'a Path,
    pub fetch: &'a FetchOptions,
    pub cache_retry: &'a str,
    pub catalog: &'a Preview<'a>,
}

#[derive(Debug)]
struct PlanProblem {
    reason: String,
    help: Option<String>,
}

impl PlanProblem {
    fn with_context(mut self, context: &str) -> Self {
        self.reason = format!("{context}: {}", self.reason);
        self
    }

    fn skip(&self, row: &Candidate) -> Skipped {
        let mut skip = Skipped::candidate(row, &self.reason);
        skip.help.clone_from(&self.help);
        skip
    }
}

impl From<String> for PlanProblem {
    fn from(reason: String) -> Self {
        Self { reason, help: None }
    }
}

impl From<&str> for PlanProblem {
    fn from(reason: &str) -> Self {
        reason.to_owned().into()
    }
}

struct Draft {
    edit: AddSpec,
    locked: LockedPackage,
    tag_confirmed: bool,
    native_match: Option<NativeMatch>,
    history_timed_out: bool,
    fetch: Option<FetchUrl>,
    source_tip: Option<Commit>,
}

struct CacheRevision {
    commit: Commit,
    tip: Commit,
    matched: Option<NativeMatch>,
    timed_out: bool,
}

impl Planner<'_> {
    pub fn prepare(&self, output: &mut Plan) -> Result<(), Diagnostic> {
        let manifest = manifest::parse(self.text)?;
        let conflicts = alias_conflicts(&manifest, &output.preview_rows);
        let mut eligible = Vec::new();
        for row in &output.preview_rows {
            let name = &row.native.name;
            let alias = &row.native.marketplace;
            let reason = if !validate_package_name(name)
                || !validate_package_name(alias)
                || row.native.key != format!("{name}@{alias}")
            {
                Some("the native plugin key is invalid")
            } else if conflicts.contains(alias) {
                Some("the marketplace alias points to different sources")
            } else if pinned_target_excludes(&manifest, name, row.agent) {
                Some("the existing pinned dependency does not target this agent")
            } else {
                match &row.source {
                    NativeSource::Local { .. } => {
                        Some("the marketplace is a local directory or file")
                    }
                    NativeSource::Unknown { why } => Some(why.as_str()),
                    _ => None,
                }
            };
            if let Some(reason) = reason {
                let mut skip = Skipped::candidate(row, reason);
                if output.implicit_selection
                    && (reason == "the marketplace is a local directory or file"
                        || matches!(&row.source, NativeSource::Unknown { why } if why == reason))
                {
                    skip.problem = false;
                }
                if reason == "the marketplace is no longer registered" {
                    skip.help = Some(format!(
                        "`{} plugin marketplace add <marketplace-source>`",
                        row.agent.as_str()
                    ));
                }
                output.skipped.push(skip);
            } else {
                eligible.push(row.clone());
            }
        }

        let mut names = BTreeMap::new();
        let mut conflicting_names = BTreeSet::new();
        let probes = crate::progress::batch("Probing plugins", eligible.len());
        if self.prior.is_none() {
            self.warm_git_sources(&eligible);
        }
        let drafts: Vec<_> = eligible
            .into_iter()
            .inspect(|row| probes.step(&row.native.name))
            .filter_map(|row| match self.probe(&manifest, &row) {
                Ok(draft) => {
                    let source = draft.locked.source.clone();
                    if names
                        .insert(row.native.name.clone(), source.clone())
                        .is_some_and(|prior| prior != source)
                    {
                        conflicting_names.insert(row.native.name.clone());
                    }
                    Some((row, draft))
                }
                Err(problem) => {
                    let mut skip = problem.skip(&row);
                    if skip.help.is_none() && super::marketplace_unreachable(&problem.reason) {
                        let global = if self.adoption.session.scope.root().is_none() {
                            " -g"
                        } else {
                            ""
                        };
                        skip.help = Some(format!(
                            "Once the marketplace is reachable, retry with `ks adopt{global} {}`.",
                            row.native.key
                        ));
                    }
                    output.skipped.push(skip);
                    None
                }
            })
            .collect();
        drop(probes);
        let mut by_source = BTreeMap::<_, Vec<_>>::new();
        for (row, draft) in drafts {
            if conflicting_names.contains(&row.native.name) {
                output.skipped.push(Skipped::candidate(
                    &row,
                    "the agents use different sources for this plugin name",
                ));
            } else if let Err(problem) = self.check_declared_source(
                &manifest,
                &row.native.name,
                &draft.locked.source,
                Some(&row),
            ) {
                output.skipped.push(problem.skip(&row));
            } else {
                by_source
                    .entry(draft.locked.source.clone())
                    .or_default()
                    .push((row, draft));
            }
        }
        crate::progress::phase("Planning adoptions", Some(by_source.len()));
        for drafts in by_source.into_values() {
            crate::progress::step(&drafts[0].0.native.name);
            match self.package(&manifest, &drafts) {
                Ok(package) => output.packages.push(package),
                Err(problem) => output
                    .skipped
                    .extend(drafts.into_iter().map(|(row, _)| problem.skip(&row))),
            }
        }
        output
            .packages
            .sort_unstable_by(|left, right| left.locked.name.cmp(&right.locked.name));

        // Resolve with the scope's exclusions before checking adapter support.
        // Removing native rows can change the proposed roots or their targets.
        loop {
            let lock = if output.packages.iter().all(|package| package.ready) {
                None
            } else {
                let joint = self.resolve_batch(&manifest, output)?;
                for package in &mut output.packages {
                    if let Some(resolved) = locked_package(&joint, &package.locked.name) {
                        package.locked = resolved.clone();
                    }
                }
                Some(joint)
            };
            if !self.exclude_unsupported(&manifest, output) {
                output.lock = lock;
                break;
            }
        }
        for package in &mut output.packages {
            if !package.already_declared
                && let Some(edit) = &mut package.edit
            {
                edit.dependency.rev = None;
                edit.dependency.version = None;
            }
        }
        Ok(())
    }

    fn resolve_batch(&self, manifest: &Manifest, output: &mut Plan) -> Result<Lock, Diagnostic> {
        let batch: Vec<_> = output
            .packages
            .iter()
            .filter_map(|package| resolution_edit(manifest, package))
            .collect();
        let joint = self.resolve(self.text, &batch, self.prior);
        match joint {
            Ok(lock) if identities_match(&lock, &output.packages) => Ok(lock),
            _ => {
                let baseline = self.resolve(self.text, &[], self.prior)?;
                let mut accepted = Vec::new();
                let mut edits = Vec::new();
                let mut lock = baseline;
                for package in std::mem::take(&mut output.packages) {
                    let edit = resolution_edit(manifest, &package);
                    let had_edit = edit.is_some();
                    edits.extend(edit);
                    accepted.push(package);
                    match self.resolve(self.text, &edits, self.prior) {
                        Ok(resolved) if identities_match(&resolved, &accepted) => lock = resolved,
                        result => {
                            let rejected = accepted.pop().expect("just added");
                            if had_edit {
                                edits.pop();
                            }
                            let problem = match result {
                                Ok(_) => "its package source changes when combined with the other adoptions".into(),
                                Err(error) => self.planning_problem(error)
                                    .with_context("it cannot resolve with the other adoptions"),
                            };
                            output
                                .skipped
                                .extend(rejected.rows.into_iter().map(|row| problem.skip(&row)));
                        }
                    }
                }
                output.packages = accepted;
                Ok(lock)
            }
        }
    }

    fn exclude_unsupported(&self, manifest: &Manifest, output: &mut Plan) -> bool {
        let skipped_before = output.skipped.len();
        output.packages.retain_mut(|package| {
            if !package.rows.iter().any(|row| row.agent == Agent::Codex) {
                return true;
            }
            let Ok(prepared) = desired::package(
                &package.locked,
                self.adoption.store,
                &desired::Mode::Preview,
            ) else {
                return true;
            };
            let Some(reason) = desired::skip_reason(Agent::Codex, &prepared) else {
                return true;
            };
            let has_other_copy = package.rows.iter().any(|row| row.agent != Agent::Codex);
            package.rows.retain(|row| {
                if row.agent != Agent::Codex {
                    return true;
                }
                output.skipped.push(Skipped::unsupported(
                    row,
                    reason,
                    output.implicit_selection,
                    has_other_copy,
                ));
                false
            });
            if !has_other_copy {
                return false;
            }
            if let Some(edit) = &mut package.edit {
                set_targets(manifest, edit, &[Agent::Claude]);
                if edit.marketplace.is_none()
                    && matches!(manifest.dependencies.get(&edit.name),
                        Some(Dependency::Table(spec)) if **spec == edit.dependency)
                {
                    package.edit = None;
                }
            }
            package.unconfirmed_tags.remove(Agent::Codex.as_str());
            true
        });
        output.skipped.len() != skipped_before
    }

    fn warm_git_sources(&self, eligible: &[Candidate]) {
        let mut marketplaces: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for row in eligible {
            if matches!(row.source, NativeSource::Git { .. })
                && let Ok(edit) = proposal(row)
            {
                marketplaces
                    .entry(row.native.marketplace.as_str())
                    .or_default()
                    .push((row, edit));
            }
        }
        self.fetch
            .git
            .warm_remote_refs(marketplaces.values().filter_map(|rows| {
                match rows[0].1.marketplace.as_ref().map(|(_, location)| location) {
                    Some(MarketplaceLocation::Git(url)) => FetchUrl::parse(url).ok(),
                    None => FetchUrl::parse(BUILT_IN_URL).ok(),
                    Some(MarketplaceLocation::Url(_) | MarketplaceLocation::Path(_)) => None,
                }
            }));

        let mut upstream = Vec::new();
        for (alias, rows) in marketplaces {
            let Ok(text) = batch_document("[dependencies]\n", std::slice::from_ref(&rows[0].1))
            else {
                continue;
            };
            let Ok(manifest) = manifest::parse(&text.to_string()) else {
                continue;
            };
            let catalog = (self.catalog)(&manifest, self.cache, None);
            upstream.extend(rows.iter().filter_map(|(row, edit)| {
                if row.agent != Agent::Codex
                    && edit.dependency.rev.is_none()
                    && edit.dependency.version.is_none()
                {
                    return None;
                }
                let source = catalog.git.lookup(alias, &row.native.name, None).ok()?;
                if stated_source(row).is_some_and(|stated| stated != source.id) {
                    return None;
                }
                source.fetch
            }));
        }
        self.fetch.git.warm_remote_refs(upstream);
    }

    fn probe(&self, manifest: &Manifest, row: &Candidate) -> Result<Draft, PlanProblem> {
        let name = &row.native.name;
        let mut edit = proposal(row)?;
        let existing = match manifest.dependencies.get(name) {
            Some(Dependency::Table(spec)) => Some(spec.as_ref()),
            _ => None,
        };
        let prior = self.prior.and_then(|lock| locked_package(lock, name));
        let prior = existing
            .zip(prior)
            .filter(|(spec, locked)| {
                pin_matches(spec, locked) && self.adoption.owned_matches(row, locked)
            })
            .map(|(_, locked)| locked);

        // When native inventory names the checkout and subdirectory, the existing
        // declaration and marker can prove identity without consulting the remote.
        if let (Some(spec), Some(locked)) = (existing, prior)
            && spec.marketplace.as_deref() == Some(&row.native.marketplace)
            && stated_source(row).is_some_and(|source| source == locked.source)
        {
            return Ok(Draft {
                edit,
                locked: locked.clone(),
                tag_confirmed: true,
                native_match: None,
                history_timed_out: false,
                fetch: None,
                source_tip: None,
            });
        }
        let input_text = batch_document("[dependencies]\n", std::slice::from_ref(&edit))
            .map_err(reason)?
            .to_string();
        let input_manifest = manifest::parse(&input_text).map_err(|error| error.to_string())?;
        let catalog = (self.catalog)(&input_manifest, self.cache, self.prior);
        let input = self.input(&input_manifest, self.prior);
        let edge =
            lockgen::inspect_root(&input, &catalog, name, &input_manifest.dependencies[name])
                .map_err(|error| self.planning_problem(error.diagnostic(false)))?;
        if stated_source(row).is_some_and(|source| source != edge.source.id) {
            return Err("the marketplace now maps the native plugin to a different source".into());
        }
        let mut native_match = None;
        let mut history_timed_out = false;
        let mut source_tip = None;
        let revised;
        let input = if row.agent == Agent::Codex {
            let CacheRevision {
                commit,
                tip,
                matched,
                timed_out,
            } = self.cache_revision(row, &edge)?;
            edit.dependency.rev = Some(commit.to_string());
            edit.dependency.version = None;
            native_match = matched;
            history_timed_out = timed_out;
            source_tip = Some(tip);
            let text = batch_document("[dependencies]\n", std::slice::from_ref(&edit))
                .map_err(reason)?
                .to_string();
            revised = manifest::parse(&text).map_err(|error| error.to_string())?;
            self.input(&revised, self.prior)
        } else {
            input
        };
        let matching = prior.filter(|locked| locked.source == edge.source.id).or_else(|| {
            self.prior.into_iter().flat_map(|lock| &lock.packages).find(|locked| {
                locked.source == edge.source.id && self.adoption.owned_matches(row, locked)
                    && matches!(manifest.dependencies.get(&locked.name), Some(Dependency::Table(spec))
                        if pin_matches(spec, locked))
            })
        });
        if let Some(locked) = matching {
            return Ok(Draft {
                edit,
                locked: locked.clone(),
                tag_confirmed: true,
                native_match,
                history_timed_out,
                fetch: edge.source.fetch,
                source_tip,
            });
        }
        if edit.dependency.rev.is_none() && edit.dependency.version.is_none() {
            return Err("the native plugin has no usable version or commit".into());
        }
        let tag_confirmed = edit.dependency.version.as_ref().is_none_or(|req| {
            catalog.git.candidates(&edge.source).is_ok_and(|candidates| {
                candidates.tagged.iter().any(|candidate| matches!(&candidate.v, V::Tagged(version) if req.matches(version)))
            })
        });
        let resolved = self.resolve_input(&input, &catalog).map_err(|error| {
            let problem = self.planning_problem(error);
            if tag_confirmed {
                problem
            } else {
                problem.with_context("the native version tag could not be confirmed")
            }
        })?;
        let locked = locked_package(&resolved, name)
            .ok_or_else(|| "the resolver did not keep the plugin name".to_owned())?;
        Ok(Draft {
            edit,
            locked: locked.clone(),
            tag_confirmed,
            native_match,
            history_timed_out,
            fetch: edge.source.fetch,
            source_tip,
        })
    }

    fn cache_revision(&self, row: &Candidate, edge: &Edge) -> Result<CacheRevision, String> {
        let fetch = edge
            .source
            .fetch
            .as_ref()
            .ok_or("the package has no Git source")?;
        let deadline = Instant::now() + HISTORY_BUDGET;
        let repo = CacheRepo::new(
            self.cache,
            &edge.source.id.repo(),
            self.fetch.git.clone().with_deadline(deadline),
        );
        let reference = match &edge.pin {
            Some(Pin::Rev(commit)) => RefSpec::Rev(commit.as_str().into()),
            Some(Pin::Branch(branch)) => RefSpec::Branch(branch.clone()),
            Some(Pin::Tag(tag)) => RefSpec::Tag(tag.clone()),
            None => RefSpec::DefaultBranch,
        };
        let head = repo
            .head_of(fetch, reference)
            .map_err(|error| error.to_string())?;
        let Some(mut installed) = CodexAdapter::native_cache(self.adoption.env, &row.native)
            .and_then(|path| Tree::read(&path).ok())
        else {
            return Ok(CacheRevision {
                commit: head.clone(),
                tip: head,
                matched: None,
                timed_out: Instant::now() >= deadline,
            });
        };
        installed
            .entries
            .sort_unstable_by(|a, b| a.path.cmp(&b.path));
        let fingerprints = installed
            .entries
            .iter()
            .map(|entry| <[u8; 32]>::from(Sha256::digest(&entry.bytes)))
            .collect::<Vec<_>>();
        let subdir = edge.source.id.subdir();
        let matches = |commit: &Commit| {
            let mut blobs = list_blobs(&repo, commit, subdir, &self.fetch.limits).ok()?;
            blobs.sort_unstable_by(|a, b| a.path.cmp(&b.path));
            let source_caches =
                SourceCaches::from_paths(blobs.iter().map(|blob| blob.path.as_str()));
            let filter = installed.filter(Some(&source_caches), false);
            let filtered = || {
                installed
                    .entries
                    .iter()
                    .zip(&fingerprints)
                    .filter(|(entry, _)| filter.retains(entry))
            };
            if filter.unexpected_children
                || !filtered()
                    .map(|(entry, _)| (entry.path.as_str(), entry.kind, entry.bytes.len()))
                    .eq(blobs
                        .iter()
                        .map(|blob| (blob.path.as_str(), blob.kind, blob.size)))
                || !filtered()
                    .map(|(_, fingerprint)| *fingerprint)
                    .eq(blob_fingerprints(&repo, blobs).ok()?)
            {
                return None;
            }
            let entries = filtered()
                .map(|(entry, _)| entry.clone())
                .collect::<Vec<_>>();
            Some((
                commit.clone(),
                NativeMatch {
                    revision: commit.to_string(),
                    checksum: checksum(Domain::Tree, &entries).ok()?,
                    source_caches,
                },
            ))
        };
        let matched = if repo.ensure_shallow_commit(fetch, &head).is_err() {
            None
        } else {
            matches(&head).or_else(|| {
                repo.package_history(fetch, &head, subdir)
                    .ok()
                    .into_iter()
                    .flatten()
                    .take_while(|_| Instant::now() < deadline)
                    .find_map(|commit| matches(&commit))
            })
        };
        let timed_out = Instant::now() >= deadline;
        let matched = matched.filter(|_| !timed_out);
        let (commit, matched) = matched.map_or_else(
            || (head.clone(), None),
            |(commit, matched)| (commit, Some(matched)),
        );
        Ok(CacheRevision {
            matched,
            commit,
            tip: head,
            timed_out,
        })
    }

    fn check_declared_source(
        &self,
        manifest: &Manifest,
        name: &str,
        source: &SourceId,
        row: Option<&Candidate>,
    ) -> Result<(), PlanProblem> {
        let Some(dependency) = manifest.dependencies.get(name) else {
            return Ok(());
        };
        if let Some(row) = row
            && matches!(dependency, Dependency::Table(spec)
                if spec.marketplace.as_deref() == Some(&row.native.marketplace))
        {
            // The alias collision check established that both declarations use
            // the same marketplace and the probe resolved its entry for this name.
            return Ok(());
        }
        let catalog = (self.catalog)(manifest, self.cache, self.prior);
        let input = self.input(manifest, self.prior);
        let edge = lockgen::inspect_root(&input, &catalog, name, dependency).map_err(|error| {
            self.planning_problem(error.diagnostic(false))
                .with_context("cannot verify the declared dependency source")
        })?;
        if &edge.source.id != source {
            return Err("ks.toml already declares a different source for this plugin name".into());
        }
        Ok(())
    }

    fn package(
        &self,
        manifest: &Manifest,
        drafts: &[(Candidate, Draft)],
    ) -> Result<Package, PlanProblem> {
        let (first, draft) = drafts
            .iter()
            .find(|(row, _)| manifest.dependencies.contains_key(&row.native.name))
            .unwrap_or(&drafts[0]);
        let source = &draft.locked.source;
        let managed_name = self
            .prior
            .into_iter()
            .flat_map(|lock| &lock.packages)
            .find(|locked| {
                &locked.source == source && manifest.dependencies.contains_key(&locked.name)
            })
            .map(|locked| locked.name.as_str());
        let name = managed_name.unwrap_or(first.native.name.as_str());
        if name != first.native.name {
            self.check_declared_source(manifest, name, source, None)?;
        }
        let existing = manifest.dependencies.get(name);
        let prior = self.prior.and_then(|lock| locked_package(lock, name));
        let shorthand = matches!(existing, Some(Dependency::Version(_)));
        let prior_spec = match existing {
            Some(Dependency::Table(spec)) => Some(spec.as_ref()),
            _ => None,
        };
        let selected = if existing.is_none() || prior_spec.is_some_and(can_retain_revision) {
            self.newest_draft(drafts, draft)?
        } else {
            Some(draft)
        };
        let comparison_timed_out = selected.is_none();
        let mut edit = draft.edit.clone();
        edit.name = name.into();
        let mut locked = match selected {
            Some(selected) => selected.locked.clone(),
            None => self.lock_tip(drafts, draft)?,
        };
        locked.name = name.into();
        if let Some(spec) = prior_spec {
            edit.dependency = spec.clone();
        } else if existing.is_none() {
            if let Some(selected) = selected {
                edit.dependency
                    .rev
                    .clone_from(&selected.edit.dependency.rev);
                edit.dependency
                    .version
                    .clone_from(&selected.edit.dependency.version);
            } else {
                edit.dependency.rev.clone_from(&locked.commit);
                edit.dependency.version = None;
            }
        }
        let agents = [Agent::Claude, Agent::Codex];
        let native_targets: Vec<_> = agents
            .into_iter()
            .filter(|agent| drafts.iter().any(|(row, _)| row.agent == *agent))
            .collect();
        set_targets(manifest, &mut edit, &native_targets);
        if edit.dependency.marketplace.as_deref() != Some(&first.native.marketplace)
            || manifest
                .marketplaces
                .contains_key(&first.native.marketplace)
        {
            edit.marketplace = None;
        }
        let edited =
            !shorthand && (prior_spec != Some(&edit.dependency) || edit.marketplace.is_some());
        let ready = !comparison_timed_out
            && !edited
            && prior.is_some_and(|prior| {
                prior.source == locked.source
                    && if let Some(Dependency::Version(req)) = existing {
                        prior
                            .version
                            .as_ref()
                            .is_some_and(|version| req.matches(version))
                    } else {
                        pin_matches(&edit.dependency, prior)
                    }
                    && drafts
                        .iter()
                        .all(|(row, _)| self.adoption.owned_matches(row, prior))
            });
        Ok(Package {
            already_declared: existing.is_some(),
            edit: edited.then_some(edit),
            locked: if ready {
                prior.expect("ready has existing lock").clone()
            } else {
                locked
            },
            rows: drafts
                .iter()
                .map(|(row, draft)| Candidate {
                    native_match: draft.native_match.clone(),
                    history_timed_out: draft.history_timed_out,
                    ..row.clone()
                })
                .collect(),
            unconfirmed_tags: drafts
                .iter()
                .filter(|(_, draft)| !draft.tag_confirmed)
                .map(|(row, _)| row.agent.as_str())
                .collect(),
            comparison_timed_out,
            ready,
        })
    }

    fn newest_draft<'a>(
        &self,
        drafts: &'a [(Candidate, Draft)],
        first: &'a Draft,
    ) -> Result<Option<&'a Draft>, String> {
        let commits: BTreeSet<_> = drafts
            .iter()
            .filter_map(|(_, draft)| draft.locked.commit.as_deref())
            .collect();
        if commits.len() < 2 {
            return Ok(Some(first));
        }
        let fetch = drafts
            .iter()
            .find_map(|(_, draft)| draft.fetch.as_ref())
            .ok_or("the package has no Git source")?;
        let commits = commits
            .into_iter()
            .map(str::parse)
            .collect::<Result<Vec<Commit>, _>>()
            .map_err(|error| error.to_string())?;
        let repo = CacheRepo::new(
            self.cache,
            &first.locked.source.repo(),
            self.fetch.git.clone(),
        );
        crate::progress::note("Comparing native revisions");
        let newest = match repo.newest_commit(fetch, &commits, Instant::now() + HISTORY_BUDGET) {
            Ok(newest) => newest,
            Err(GitError::Timeout { .. } | GitError::LockTimeout { .. }) => return Ok(None),
            Err(error) => return Err(error.to_string()),
        };
        drafts
            .iter()
            .map(|(_, draft)| draft)
            .find(|draft| draft.locked.commit.as_deref() == Some(newest.as_str()))
            .map(Some)
            .ok_or_else(|| "could not compare the native revisions".into())
    }

    fn lock_tip(
        &self,
        drafts: &[(Candidate, Draft)],
        first: &Draft,
    ) -> Result<LockedPackage, PlanProblem> {
        crate::progress::note("Locking the source tip");
        let tip = if let Some(tip) = drafts
            .iter()
            .find_map(|(_, draft)| draft.source_tip.as_ref())
        {
            tip.clone()
        } else {
            let fetch = drafts
                .iter()
                .find_map(|(_, draft)| draft.fetch.as_ref())
                .ok_or("the package has no Git source")?;
            let git = self
                .fetch
                .git
                .clone()
                .with_deadline(Instant::now() + HISTORY_BUDGET);
            CacheRepo::new(self.cache, &first.locked.source.repo(), git)
                .head_of(fetch, RefSpec::DefaultBranch)
                .map_err(|error| error.to_string())?
        };
        let mut edit = first.edit.clone();
        edit.dependency.rev = Some(tip.to_string());
        edit.dependency.version = None;
        self.resolve("[dependencies]\n", std::slice::from_ref(&edit), self.prior)
            .map_err(|error| self.planning_problem(error))?
            .packages
            .into_iter()
            .find(|package| package.name == edit.name && package.source == first.locked.source)
            .ok_or_else(|| {
                "the resolver did not keep the plugin source when locking its tip".into()
            })
    }

    fn input<'a>(&'a self, manifest: &'a Manifest, prior: Option<&'a Lock>) -> LockInput<'a> {
        LockInput {
            manifest,
            existing: prior,
            mode: Mode::PreferLocked,
            manifest_dir: self.adoption.session.manifest_dir(),
        }
    }

    fn resolve(
        &self,
        text: &str,
        edits: &[AddSpec],
        prior: Option<&Lock>,
    ) -> Result<Lock, Diagnostic> {
        let edited = batch_document(text, edits)?.to_string();
        let manifest = manifest::parse(&edited)?;
        let catalog = (self.catalog)(&manifest, self.cache, prior);
        self.resolve_input(&self.input(&manifest, prior), &catalog)
    }

    fn resolve_input(
        &self,
        input: &LockInput<'_>,
        catalog: &CompositeCatalog,
    ) -> Result<Lock, Diagnostic> {
        lockgen::resolve_and_lock(input, catalog, self.cache, self.adoption.store, self.fetch)
            .map(|output| output.lock)
            .map_err(|error| error.diagnostic(false))
    }

    fn planning_problem(&self, mut error: Diagnostic) -> PlanProblem {
        let help = crate::git::process::cache_read_retry(&mut error, self.cache_retry);
        PlanProblem {
            reason: reason(error),
            help,
        }
    }
}

fn can_retain_revision(spec: &DependencySpec) -> bool {
    (spec.marketplace.is_some() || spec.git.is_some()) && !has_explicit_pin(spec)
}

fn set_targets(manifest: &Manifest, edit: &mut AddSpec, native_targets: &[Agent]) {
    let existing = manifest.dependencies.get(&edit.name);
    let prior_spec = match existing {
        Some(Dependency::Table(spec)) => Some(spec.as_ref()),
        _ => None,
    };
    if let Some(spec) = prior_spec {
        edit.dependency.agents.clone_from(&spec.agents);
    }
    let declared_targets = prior_spec
        .filter(|spec| !spec.agents.is_empty())
        .map(|spec| spec.agents.as_slice())
        .or(manifest.agents.as_deref())
        .unwrap_or_default();
    if existing.is_none()
        || prior_spec.is_some_and(|spec| !has_explicit_pin(spec))
            && !declared_targets.is_empty()
            && !native_targets
                .iter()
                .all(|agent| declared_targets.contains(agent))
    {
        let targets: Vec<_> = [Agent::Claude, Agent::Codex]
            .into_iter()
            .filter(|agent| {
                native_targets.contains(agent)
                    || existing.is_some() && declared_targets.contains(agent)
            })
            .collect();
        edit.dependency.agents = if targets.len() == 2
            && manifest
                .agents
                .as_ref()
                .is_none_or(|agents| agents.len() == 2)
        {
            Vec::new()
        } else {
            targets
        };
    }
}

fn has_explicit_pin(spec: &DependencySpec) -> bool {
    spec.version.is_some() || spec.rev.is_some() || spec.branch.is_some() || spec.tag.is_some()
}

fn pinned_target_excludes(manifest: &Manifest, name: &str, agent: Agent) -> bool {
    match manifest.dependencies.get(name) {
        Some(Dependency::Table(spec)) if has_explicit_pin(spec) => {
            let targets = if spec.agents.is_empty() {
                manifest.agents.as_deref().unwrap_or_default()
            } else {
                &spec.agents
            };
            !targets.is_empty() && !targets.contains(&agent)
        }
        _ => false,
    }
}

fn resolution_edit(manifest: &Manifest, package: &Package) -> Option<AddSpec> {
    let mut edit = package.edit.clone();
    if !package.ready
        && let Some(commit) = &package.locked.commit
        && let Some(Dependency::Table(spec)) = manifest.dependencies.get(&package.locked.name)
        && can_retain_revision(spec)
    {
        edit.get_or_insert_with(|| AddSpec {
            name: package.locked.name.clone(),
            marketplace: None,
            dependency: (**spec).clone(),
        })
        .dependency
        .rev = Some(commit.clone());
    }
    edit
}

fn proposal(row: &Candidate) -> Result<AddSpec, String> {
    let native = &row.native;
    let location =
        location(&row.source).ok_or_else(|| "the marketplace is unavailable".to_owned())?;
    let rev = native
        .commit
        .as_ref()
        .filter(|commit| commit.parse::<crate::git::Commit>().is_ok())
        .cloned();
    let version = if rev.is_none() {
        exact_version(native.version.as_deref())
    } else {
        None
    };
    Ok(AddSpec {
        name: native.name.clone(),
        marketplace: (native.marketplace != BUILT_IN_NAME
            || identity(&location) != identity(&MarketplaceLocation::Git(BUILT_IN_URL.into())))
        .then(|| (native.marketplace.clone(), location)),
        dependency: DependencySpec {
            marketplace: Some(native.marketplace.clone()),
            version,
            rev,
            agents: vec![row.agent],
            ..DependencySpec::default()
        },
    })
}

fn exact_version(version: Option<&str>) -> Option<VersionReq> {
    let version: semver::Version = version?.parse().ok()?;
    format!("={version}").parse().ok()
}

fn stated_source(row: &Candidate) -> Option<SourceId> {
    if let NativeSource::Git {
        url,
        subdir: Some(subdir),
        ..
    } = &row.source
    {
        SourceId::parse_git(url, Some(subdir)).ok()
    } else {
        None
    }
}

fn pin_matches(spec: &DependencySpec, locked: &crate::lock::LockedPackage) -> bool {
    spec.rev.as_ref().is_none_or(|rev| {
        locked
            .commit
            .as_ref()
            .is_some_and(|commit| commit.eq_ignore_ascii_case(rev))
    }) && spec.version.as_ref().is_none_or(|req| {
        locked
            .version
            .as_ref()
            .is_some_and(|version| req.matches(version))
    })
}

fn location(source: &NativeSource) -> Option<MarketplaceLocation> {
    match source {
        NativeSource::Git { url, .. } => Some(MarketplaceLocation::Git(url.clone())),
        NativeSource::Https { url } => Some(MarketplaceLocation::Url(url.clone())),
        _ => None,
    }
}

fn identity(location: &MarketplaceLocation) -> Option<String> {
    match location {
        MarketplaceLocation::Git(url) => {
            SourceId::parse_git(url, None).ok().map(|id| id.to_string())
        }
        MarketplaceLocation::Url(url) => {
            MarketplaceUrl::parse(url).ok().map(|url| url.key().into())
        }
        MarketplaceLocation::Path(path) => Some(format!("path+{path}")),
    }
}

fn alias_conflicts(manifest: &Manifest, rows: &[Candidate]) -> BTreeSet<String> {
    let mut identities = BTreeMap::from([(
        BUILT_IN_NAME,
        identity(&MarketplaceLocation::Git(BUILT_IN_URL.into())),
    )]);
    let mut conflicts = BTreeSet::new();
    for (alias, location) in manifest
        .marketplaces
        .iter()
        .map(|(alias, location)| (alias.as_str(), location.clone()))
        .chain(
            rows.iter()
                .filter_map(|row| Some((row.native.marketplace.as_str(), location(&row.source)?))),
        )
    {
        let next = identity(&location);
        if let Some(prior) = identities.insert(alias, next.clone())
            && prior != next
        {
            conflicts.insert(alias.to_owned());
        }
    }
    conflicts
}

fn identities_match(lock: &Lock, packages: &[Package]) -> bool {
    packages.iter().all(|package| {
        locked_package(lock, &package.locked.name)
            .is_some_and(|locked| locked.source == package.locked.source)
    })
}

pub(super) fn reason(error: Diagnostic) -> String {
    std::iter::once(error.headline)
        .chain(error.causes)
        .collect::<Vec<_>>()
        .join(": ")
}

pub(super) fn failure(message: impl Into<String>) -> Diagnostic {
    Diagnostic::new(message, ExitCode::Failure)
}

#[cfg(test)]
mod shorthand_tests {
    use super::*;
    use crate::{
        agents::{AgentEnv, NativePlugin, NativeScope, ScopeId, env::FakeRunner},
        scope::ScopePaths,
        store::Store,
        sync::session::Session,
    };
    use std::sync::Arc;

    #[test]
    fn preserves_shorthand_dependency_after_matching_its_registry_locked_source() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let env = AgentEnv::new(
            root.join("home"),
            root.join("state"),
            Arc::new(FakeRunner::new()),
        );
        let session = Session::new(
            ScopePaths {
                manifest: root.join("ks.toml"),
                lock: root.join("ks.lock"),
            },
            ScopeId::global(),
            &env.state_dir,
        );
        let store = Store::open(root.join("cache")).unwrap();
        let adoption = Adoption {
            env: &env,
            session: &session,
            adapters: &[&crate::agents::claude::ClaudeAdapter],
            store: &store,
        };
        let text = "[dependencies]\ndemo = \"^1\" # keep this range\n";
        let manifest = manifest::parse(text).unwrap();
        let lock = Lock::parse(&format!(
            "version = 1\n[[package]]\nname = 'demo'\nversion = '1.4.0'\nsource = 'git+https://github.com/team/demo?subdir=demo'\nvia = 'registry:team/demo'\ncommit = '{}'\nchecksum = 'sha256:{}'\n",
            "a".repeat(40), "0".repeat(64)
        )).unwrap();
        let row = Candidate {
            agent: Agent::Claude,
            native_match: None,
            history_timed_out: false,
            source: NativeSource::Git {
                url: "https://github.com/team/demo".into(),
                ref_: None,
                subdir: Some("demo".into()),
            },
            native: NativePlugin {
                key: "demo@native".into(),
                name: "demo".into(),
                marketplace: "native".into(),
                scope: NativeScope::User,
                project: None,
                version: Some("1.4.0".into()),
                enabled: true,
                install_path: None,
                read_from_folder: None,
                commit: Some("b".repeat(40)),
                subdir: Some("demo".into()),
                marketplace_source: None,
            },
        };
        let planner = Planner {
            adoption: &adoption,
            text,
            prior: Some(&lock),
            cache: root,
            fetch: &FetchOptions::default(),
            cache_retry: "ks adopt demo",
            catalog: &|manifest, cache, prior| {
                lockgen::catalog_for(
                    manifest,
                    cache,
                    Default::default(),
                    root,
                    Box::new(crate::resolve::registry::NoRegistry),
                    prior,
                )
            },
        };
        planner
            .check_declared_source(&manifest, "demo", &lock.packages[0].source, Some(&row))
            .unwrap();
        let draft = Draft {
            edit: proposal(&row).unwrap(),
            locked: lock.packages[0].clone(),
            tag_confirmed: true,
            native_match: None,
            history_timed_out: false,
            fetch: None,
            source_tip: None,
        };
        let package = planner.package(&manifest, &[(row, draft)]).unwrap();
        assert!(package.edit.is_none(), "the shorthand must remain verbatim");
        assert!(package.locked.agents.is_empty());
    }
}
