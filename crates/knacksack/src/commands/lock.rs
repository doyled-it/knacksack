//! Resolve dependencies in the selected scope and publish the lockfile.

use std::{
    cell::OnceCell,
    collections::BTreeMap,
    fs,
    io::{self, Write},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
};

use anstream::AutoStream;
use serde_json::{Map, Value, json};

use crate::{
    ExitCode, Globals,
    agents::{AdapterError, build},
    checksum::{Domain, checksum},
    fetch::FetchOptions,
    git::{self, CacheRepo},
    lock::{Lock, LockedPackage},
    manifest::{self, ManifestScope},
    output::{
        diagnostic::Diagnostic,
        sanitize,
        status::Status,
        sync::{self, summary},
        theme::Theme,
    },
    registry::{PackageFile, PackageKey},
    registry_client::{RegistryClient, UreqTransport},
    resolve::{
        lockgen::{
            LockError, LockInput, LockOptions, LockOutput, Mode, catalog_for, resolve_and_lock_with,
        },
        recheck::{Phase, Recheck, RegistryCheck, Target, merge_warnings},
        registry::{RegistryProvider, RegistryProviderError, ShortName},
        warning_diagnostic,
    },
    scope::ScopePaths,
    store::{Store, StoreEnv, cache_dir},
    sync::notices::{ChangeKind, PackageChange, PackageChanges},
};

use super::scope::{manifest_bytes, read_lock, scope_paths};
const DIFF_LIMIT: usize = 5;

enum ResolveError {
    Input(Diagnostic),
    Resolution(LockError),
}

impl From<Diagnostic> for ResolveError {
    fn from(diagnostic: Diagnostic) -> Self {
        Self::Input(diagnostic)
    }
}

pub(super) fn run(globals: &Globals, skip_registry_check: bool, restore_cache: bool) -> ExitCode {
    crate::progress::summary_layout(globals.verbose > 0);
    crate::progress::phase("Locking dependencies", None);
    let start = Instant::now();
    let paths = match scope_paths(globals) {
        Ok(paths) => paths,
        Err(error) => return report(globals, error),
    };
    let _command_lock =
        match crate::agents::state::state_dir(&crate::agents::state::StateEnv::from_process()) {
            Ok(state) => {
                let id = match super::scope::scope_id(globals, &paths) {
                    Ok(id) => id,
                    Err(error) => return report(globals, error),
                };
                let session = crate::sync::session::Session::new(paths.clone(), id, &state);
                match session.acquire_for_lock() {
                    Ok(lock) => lock,
                    Err(error) => return report(globals, error),
                }
            }
            Err(_) => None,
        };
    let registry = ProcessRegistry::installation(None);
    let scope = if globals.global { " -g" } else { "" };
    let restore = if restore_cache {
        " --restore-cache"
    } else {
        ""
    };
    let skip = if skip_registry_check {
        " --skip-registry-check"
    } else {
        ""
    };
    let invocation = format!("ks lock{scope}{restore}{skip}");
    let recheck = RegistryCheck {
        provider: &registry,
        command: &invocation,
        skip: skip_registry_check,
    };
    if restore_cache {
        let result = restore_locked_trees(globals, &paths, &StoreEnv::from_process(), &recheck);
        crate::progress::end();
        return match result {
            Ok((restored, warnings)) => {
                sync::notices(globals, &warnings, &[]);
                if !globals.json {
                    summary::status(
                        globals,
                        None,
                        &Status::new("Restored")
                            .count(restored, "package tree")
                            .elapsed(start.elapsed()),
                        &PackageChanges::new(),
                    );
                }
                sync::data(
                    globals,
                    json!({
                        "restored": restored,
                        "warnings": warnings.iter().map(sync::diagnostic).collect::<Vec<_>>(),
                    }),
                )
            }
            Err(mut error) => {
                git::process::cache_read_retry(&mut error, &invocation);
                report(globals, error)
            }
        };
    }
    let resolved = resolve_in_scope(
        globals,
        paths,
        &StoreEnv::from_process(),
        Box::<ProcessRegistry>::default(),
        &recheck,
    );
    finish(globals, start, resolved)
}

fn restore_locked_trees(
    globals: &Globals,
    paths: &ScopePaths,
    store_env: &StoreEnv,
    recheck: &dyn Recheck,
) -> Result<(usize, Vec<Diagnostic>), Diagnostic> {
    let (manifest, lock) = super::scope::read_graph_at(globals, paths, "lock")?;
    let cache = cache_dir(store_env)?;
    let store = Store::open(&cache)?;
    let missing: Vec<_> = lock
        .packages
        .iter()
        .filter(|package| {
            !package.source.as_str().starts_with("path+") && !store.contains(&package.checksum)
        })
        .collect();
    if missing.is_empty() {
        return Ok((0, Vec::new()));
    }
    let warnings = recheck.check(
        Phase::LockedFetch,
        &missing
            .iter()
            .map(|package| Target::from(*package))
            .collect::<Vec<_>>(),
    )?;
    let manifest_dir = paths.manifest.parent().expect("scope paths have a parent");
    let fetch = FetchOptions::default();
    let catalog = catalog_for(
        &manifest,
        &cache,
        fetch.git.clone(),
        manifest_dir,
        Box::<ProcessRegistry>::default(),
        Some(&lock),
    )
    .with_global_scope(globals.global);
    crate::progress::phase("Restoring locked package trees", Some(missing.len()));
    crate::sync::transport::materialise(
        &missing,
        &manifest,
        Some(&catalog.git),
        manifest_dir,
        &cache,
        &store,
        &fetch,
    )?;
    Ok((missing.len(), warnings))
}

fn finish(
    globals: &Globals,
    start: Instant,
    resolved: Result<(LockOutput, Option<Lock>, ScopePaths), ResolveError>,
) -> ExitCode {
    crate::progress::end();
    let (output, existing, paths) = match resolved {
        Ok(resolved) => resolved,
        Err(ResolveError::Input(diagnostic)) => return report(globals, diagnostic),
        Err(ResolveError::Resolution(LockError::MarketplaceDrift(changes))) => {
            let mut diagnostic = stale_lock_diagnostic(globals);
            diagnostic.causes.extend(
                changes
                    .iter()
                    .flat_map(|change| change.lines())
                    .take(DIFF_LIMIT),
            );
            let fields = Map::from_iter([("marketplace_changes".to_owned(), json!(changes))]);
            return super::report_with_fields(globals, &diagnostic, None, fields);
        }
        Err(ResolveError::Resolution(error)) => {
            return report(globals, error.diagnostic(globals.verbose > 0));
        }
    };
    let resolved_elapsed = start.elapsed();
    let warnings = if globals.json {
        render_notices(globals, &output)
    } else {
        Vec::new()
    };
    if let Err(diagnostic) = publish(globals, &output, existing.as_ref(), &paths.lock) {
        if !globals.json {
            render_notices(globals, &output);
        }
        return report(globals, diagnostic);
    }
    if globals.json {
        return sync::data(globals, success_fields(&output, warnings));
    }
    let count = output.lock.packages.len();
    let resolved = Status::resolution(count, resolved_elapsed);
    if output.unchanged {
        summary::status(globals, None, &resolved, &PackageChanges::new());
    } else {
        let status = Status::new("Locked")
            .count(count, "package")
            .elapsed(start.elapsed());
        summary::status(
            globals,
            Some(&resolved),
            &status,
            &lock_changes(existing.as_ref(), &output.lock),
        );
    }
    render_notices(globals, &output);
    ExitCode::Success
}

fn lock_changes(previous: Option<&Lock>, lock: &Lock) -> PackageChanges {
    let mut old: BTreeMap<_, _> = previous
        .into_iter()
        .flat_map(|lock| &lock.packages)
        .map(|package| (package.name.as_str(), package))
        .collect();
    let mut changes = PackageChanges::new();
    for package in &lock.packages {
        let kind = match old.remove(package.name.as_str()) {
            Some(previous) if previous == package => continue,
            Some(_) => ChangeKind::Updated,
            None => ChangeKind::Added,
        };
        changes.insert(
            PackageChange {
                name: package.name.clone(),
                kind,
                version: package.version.clone(),
            },
            Vec::new(),
        );
    }
    for package in old.into_values() {
        changes.insert(
            PackageChange {
                name: package.name.clone(),
                kind: ChangeKind::Removed,
                version: package.version.clone(),
            },
            Vec::new(),
        );
    }
    changes
}

fn success_fields(output: &LockOutput, warnings: Vec<Value>) -> Value {
    let changed = !output.unchanged;
    let mut fields = json!({
        "changed": changed,
        "written": changed,
        "packages": package_fields(&output.lock),
        "warnings": warnings,
        "notes": output.notes,
    });
    if !output.short_names.is_empty() {
        fields["short_names"] = json!(
            output
                .short_names
                .iter()
                .map(|resolution| json!({
                    "name": resolution.name,
                    "package": resolution.package.to_string(),
                    "first_published": resolution.first_published.to_string(),
                    "marketplaces_checked": resolution.marketplaces_checked,
                }))
                .collect::<Vec<_>>()
        );
    }
    if !output.marketplaces.is_empty() {
        fields["marketplaces"] = Value::Array(
            output
                .marketplaces
                .iter()
                .map(|read| {
                    json!({
                        "url": read.url,
                        "checksum": read.checksum,
                        "plugins": read.plugins,
                    })
                })
                .collect(),
        );
    }
    if !output.marketplace_changes.is_empty() {
        fields["marketplace_changes"] = json!(output.marketplace_changes);
    }
    fields
}

fn resolve_in_scope(
    globals: &Globals,
    paths: ScopePaths,
    store_env: &StoreEnv,
    registry: Box<dyn RegistryProvider>,
    recheck: &dyn Recheck,
) -> Result<(LockOutput, Option<Lock>, ScopePaths), ResolveError> {
    let manifest =
        manifest::parse(&manifest_bytes(&paths.manifest, "lock")?).map_err(Diagnostic::from)?;
    manifest.check_marketplace_scope(globals.global)?;
    let existing = read_lock(&paths.lock)?;
    let manifest_dir = paths.manifest.parent().expect("scope paths have a parent");
    let cache = cache_dir(store_env).map_err(Diagnostic::from)?;
    let store = Store::open(&cache).map_err(Diagnostic::from)?;
    let fetch = FetchOptions::default();
    let catalog = catalog_for(
        &manifest,
        &cache,
        fetch.git.clone(),
        manifest_dir,
        registry,
        existing.as_ref(),
    )
    .with_global_scope(globals.global);
    let mut output = resolve_and_lock_with(
        &LockInput {
            manifest: &manifest,
            manifest_dir,
            existing: existing.as_ref(),
            mode: if globals.locked {
                Mode::CheckLocked
            } else {
                Mode::PreferLocked
            },
        },
        &catalog,
        &cache,
        &store,
        &fetch,
        &LockOptions {
            recheck,
            ..Default::default()
        },
    )
    .map_err(ResolveError::Resolution)?;
    for package in &output.lock.packages {
        if store.contains(&package.checksum) {
            crate::sync::desired::package(package, &store, &crate::sync::desired::Mode::Preview)
                .map_err(Diagnostic::from)?;
        } else {
            let invalid_package =
                |error| Diagnostic::from(AdapterError::invalid_package(&package.name, error));
            // Path dependencies are read directly when they have no stored tree.
            if let Some(entries) =
                super::scope::verified_package_entries(None, manifest_dir, package)
            {
                build::validate_root_skill_entry(&entries).map_err(invalid_package)?;
                super::scope::local_parts(&entries, package).map_err(|error| {
                    Diagnostic::from(AdapterError::invalid_package(&package.name, error))
                })?;
            } else if let Some(entries) = verified_cached_git_entries(package, &cache, &fetch.git) {
                build::validate_root_skill_entry(&entries).map_err(invalid_package)?;
            }
        }
    }
    if !globals.locked && !output.unchanged {
        let targets = output
            .lock
            .packages
            .iter()
            .map(Target::from)
            .collect::<Vec<_>>();
        merge_warnings(
            &mut output.recheck_warnings,
            recheck.check(Phase::BeforeApply, &targets)?,
        );
    }
    Ok((output, existing, paths))
}

fn verified_cached_git_entries(
    package: &LockedPackage,
    cache: &Path,
    git: &git::Git,
) -> Option<Vec<crate::checksum::Entry>> {
    let commit = package.commit.as_deref()?.parse().ok()?;
    let repo = CacheRepo::new(cache, &package.source.repo(), git.clone());
    if !repo.path().join("HEAD").is_file() {
        return None;
    }
    let entries = git::read_entries(
        &repo,
        &commit,
        package.source.subdir(),
        &git::Limits::default(),
    )
    .ok()?;
    (checksum(Domain::Tree, &entries).ok()? == package.checksum).then_some(entries)
}

// Load the registry settings only when the resolver actually needs the registry.
#[derive(Default)]
pub(super) struct ProcessRegistry {
    client: OnceCell<Result<RegistryClient<UreqTransport>, Diagnostic>>,
    scratch: Option<std::path::PathBuf>,
    install_timeout: bool,
    read_deadline: Option<std::time::Instant>,
}

impl ProcessRegistry {
    pub(super) fn preview(scratch: &Path) -> Self {
        Self {
            scratch: Some(scratch.to_owned()),
            ..Self::default()
        }
    }

    pub(super) fn installation(scratch: Option<&Path>) -> Self {
        Self {
            scratch: scratch.map(Path::to_owned),
            install_timeout: true,
            ..Self::default()
        }
    }

    pub(super) fn doctor(scratch: &Path, deadline: std::time::Instant) -> Self {
        Self {
            read_deadline: Some(deadline),
            ..Self::preview(scratch)
        }
    }

    fn client(&self) -> Result<&RegistryClient<UreqTransport>, Diagnostic> {
        self.client
            .get_or_init(|| {
                RegistryClient::from_process_with_scratch(self.scratch.as_deref()).map(|client| {
                    if let Some(deadline) = self.read_deadline {
                        client.with_read_deadline(deadline)
                    } else if self.install_timeout {
                        client.with_install_timeout()
                    } else {
                        client
                    }
                })
            })
            .as_ref()
            .map_err(Clone::clone)
    }
}

impl RegistryProvider for ProcessRegistry {
    fn refresh(&self) -> Result<(), RegistryProviderError> {
        RegistryProvider::refresh(
            self.client()
                .map_err(RegistryProviderError::Configuration)?,
        )
    }

    fn package(&self, key: &PackageKey) -> Result<Option<PackageFile>, RegistryProviderError> {
        self.client()
            .map_err(|diagnostic| {
                RegistryProviderError::Configuration(
                    diagnostic.cause(format!("cannot look up {key}")),
                )
            })?
            .package(key)
    }

    fn short_name(&self, name: &str) -> Result<Option<ShortName>, RegistryProviderError> {
        self.client()
            .map_err(|diagnostic| {
                let mut diagnostic = diagnostic.cause(format!("`{name}` has no source"));
                // The explicit source is the fix most users need, so it comes first.
                diagnostic.help.insert(
                    0,
                    "add `git =` or `marketplace =` to use an explicit source".into(),
                );
                RegistryProviderError::Configuration(diagnostic)
            })?
            .short_name(name)
    }
}

fn publish(
    globals: &Globals,
    output: &LockOutput,
    existing: Option<&Lock>,
    path: &Path,
) -> Result<(), Diagnostic> {
    if output.unchanged {
        return Ok(());
    }
    if globals.locked {
        return Err(stale_lock(globals, existing, &output.lock));
    }
    let bytes = output.lock.write()?;
    atomic_write(path, bytes.as_bytes()).map_err(|error| {
        Diagnostic::new("cannot write ks.lock", ExitCode::Failure)
            .cause(format!("`{}`: {error}", path.display()))
            .help("check directory permissions and free space, then retry")
    })
}

fn stale_lock_diagnostic(globals: &Globals) -> Diagnostic {
    let help = if globals.global {
        "run `ks lock -g`"
    } else {
        "run `ks lock`"
    };
    Diagnostic::new("ks.lock is out of date", ExitCode::LockedWouldChange).help(help)
}

fn stale_lock(globals: &Globals, existing: Option<&Lock>, new: &Lock) -> Diagnostic {
    let mut diagnostic = stale_lock_diagnostic(globals);
    let mut marketplaces = BTreeMap::new();
    for entry in existing.into_iter().flat_map(|lock| &lock.marketplaces) {
        marketplaces.insert(&entry.url, (Some(&entry.checksum), None));
    }
    for entry in &new.marketplaces {
        marketplaces.entry(&entry.url).or_default().1 = Some(&entry.checksum);
    }
    let marketplace_differences =
        marketplaces
            .into_iter()
            .filter_map(|(url, (old, new))| match (old, new) {
                (None, Some(_)) => Some(format!("added marketplace {url}")),
                (Some(_), None) => Some(format!("removed marketplace {url}")),
                (Some(old), Some(new)) if old != new => {
                    Some(format!("changed marketplace checksum for {url}"))
                }
                _ => None,
            });
    let mut packages = BTreeMap::new();
    for package in existing.into_iter().flat_map(|lock| &lock.packages) {
        packages.insert((&package.name, &package.source), (Some(package), None));
    }
    for package in &new.packages {
        packages
            .entry((&package.name, &package.source))
            .or_default()
            .1 = Some(package);
    }
    let differences = packages.into_iter().filter_map(|((name, _), (old, new))| {
        let change = match (old, new) {
            (None, Some(_)) => format!("added `{name}`"),
            (Some(_), None) => format!("removed `{name}`"),
            (Some(old), Some(new)) if old.version != new.version => {
                let previous = old
                    .version
                    .as_ref()
                    .map_or_else(|| "none".into(), ToString::to_string);
                let current = new
                    .version
                    .as_ref()
                    .map_or_else(|| "none".into(), ToString::to_string);
                format!("changed version for `{name}` from {previous} to {current}")
            }
            (Some(old), Some(new)) if old.commit != new.commit => {
                format!("changed commit for `{name}`")
            }
            (Some(old), Some(new)) if old.checksum != new.checksum => {
                format!("changed checksum for `{name}`")
            }
            (Some(old), Some(new)) if old != new => format!("changed metadata for `{name}`"),
            _ => return None,
        };
        Some(change)
    });
    diagnostic
        .causes
        .extend(marketplace_differences.chain(differences).take(DIFF_LIMIT));
    if diagnostic.causes.is_empty() {
        diagnostic.causes.push(if existing.is_none() {
            "ks.lock does not exist".into()
        } else {
            "lockfile metadata changed".into()
        });
    }
    diagnostic
}

fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    static NEXT_FILE: AtomicU64 = AtomicU64::new(0);

    let parent = path.parent().expect("scope paths have a parent");
    let (mut file, temporary) = loop {
        let sequence = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
        let temporary = parent.join(format!(".ks-lock-{}-{sequence}.tmp", std::process::id()));
        match fs::File::create_new(&temporary) {
            Ok(file) => break (file, temporary),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    };
    let result = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let result = result.and_then(|()| fs::rename(&temporary, path));
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn package_fields(lock: &Lock) -> Vec<Value> {
    let mut packages: Vec<_> = lock.packages.iter().collect();
    packages.sort_unstable_by_key(|package| (package.name.as_str(), package.source.as_str()));
    packages
        .into_iter()
        .map(|package| {
            json!({
                "name": package.name,
                "version": package.version.as_ref().map(ToString::to_string),
                "source": package.source.as_str(),
                "commit": package.commit,
                "checksum": package.checksum.to_string(),
            })
        })
        .collect()
}

fn render_notices(globals: &Globals, output: &LockOutput) -> Vec<Value> {
    let mut diagnostics = output.warnings.iter().map(warning_diagnostic).collect();
    merge_warnings(&mut diagnostics, output.recheck_warnings.iter().cloned());
    if !globals.json {
        summary::notices(globals, &diagnostics, &output.notes);
        return Vec::new();
    }
    let (theme, colour) = Theme::stderr_with_stream_colour(globals);
    let mut stderr = AutoStream::new(io::stderr().lock(), colour);
    let warnings = diagnostics
        .into_iter()
        .map(|diagnostic| {
            let _ = diagnostic.render(&mut stderr, &theme);
            json!({
                "headline": diagnostic.headline,
                "causes": diagnostic.causes,
                "help": diagnostic.help,
            })
        })
        .collect();
    write_notes(&mut stderr, &output.notes);
    warnings
}

fn write_notes(out: &mut impl Write, notes: &[String]) {
    for note in notes {
        let _ = writeln!(out, "note: {}", sanitize::text(note));
    }
}

fn report(globals: &Globals, mut diagnostic: Diagnostic) -> ExitCode {
    if diagnostic.causes.is_empty() {
        diagnostic
            .causes
            .push("dependency resolution could not complete".into());
    }
    if diagnostic.help.is_empty() {
        diagnostic
            .help
            .push("check the dependency declarations and retry".into());
    }
    super::report_sanitized(globals, &diagnostic)
}

#[cfg(all(test, unix))]
mod skill_links;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolve::lockgen::ShortNameResolution;

    #[test]
    fn lock_reports_a_delisting_once_when_resolution_and_recheck_report_it() {
        let warning = crate::resolve::solve::Warning::Delisted {
            key: "team/alpha".parse().unwrap(),
        };
        let output = LockOutput {
            lock: Lock::new(Vec::new()),
            warnings: vec![warning.clone()],
            recheck_warnings: vec![warning_diagnostic(&warning)],
            notes: Vec::new(),
            short_names: Vec::new(),
            marketplaces: Vec::new(),
            marketplace_changes: Vec::new(),
            unchanged: false,
        };
        let globals = Globals {
            quiet: true,
            verbose: 0,
            json: true,
            locked: false,
            global: false,
            no_sandbox: false,
            color: crate::output::colour::ColorChoice::Never,
        };
        assert_eq!(render_notices(&globals, &output).len(), 1);
    }

    #[test]
    fn lock_rechecks_before_publish_and_reports_warnings() {
        use std::cell::RefCell;
        struct Check(RefCell<Vec<Phase>>, bool);
        impl Recheck for Check {
            fn check(
                &self,
                phase: Phase,
                targets: &[Target],
            ) -> Result<Vec<Diagnostic>, Diagnostic> {
                self.0.borrow_mut().push(phase);
                if phase == Phase::BeforeApply {
                    assert_eq!(targets[0].name, "demo");
                    if self.1 {
                        return Err(Diagnostic::new(
                            "fixture blocks lock publication",
                            ExitCode::Failure,
                        ));
                    }
                }
                Ok(vec![Diagnostic::warning(format!("fixture at {phase:?}"))])
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("pkg")).unwrap();
        fs::write(root.join("pkg/SKILL.md"), "fixture").unwrap();
        let paths = ScopePaths {
            manifest: root.join("ks.toml"),
            lock: root.join("ks.lock"),
        };
        fs::write(&paths.manifest, "[dependencies]\ndemo = { path = 'pkg' }").unwrap();
        let globals = Globals {
            quiet: true,
            verbose: 0,
            json: true,
            locked: false,
            global: false,
            no_sandbox: false,
            color: crate::output::colour::ColorChoice::Never,
        };
        let store = StoreEnv {
            knacksack_cache_dir: Some(root.join("cache")),
            ..Default::default()
        };
        let resolve = |check: &Check| {
            resolve_in_scope(
                &globals,
                paths.clone(),
                &store,
                Box::new(crate::resolve::registry::NoRegistry),
                check,
            )
        };
        let blocked = Check(RefCell::new(Vec::new()), true);
        assert!(
            matches!(resolve(&blocked), Err(ResolveError::Input(error)) if error.headline == "fixture blocks lock publication")
        );
        assert!(!paths.lock.exists());
        let accepted = Check(RefCell::new(Vec::new()), false);
        let Ok((output, prior, paths)) = resolve(&accepted) else {
            panic!("expected a checked lock");
        };
        assert_eq!(
            *accepted.0.borrow(),
            [Phase::ResolvedFetch, Phase::BeforeApply]
        );
        let json = success_fields(&output, render_notices(&globals, &output));
        assert!(
            json["warnings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|warning| warning["headline"] == "fixture at BeforeApply")
        );
        publish(&globals, &output, prior.as_ref(), &paths.lock).unwrap();
    }

    #[test]
    fn json_includes_the_short_name_choice_when_resolution_made_one() {
        let fields = success_fields(
            &LockOutput {
                lock: Lock::new(Vec::new()),
                warnings: Vec::new(),
                recheck_warnings: Vec::new(),
                notes: Vec::new(),
                short_names: vec![ShortNameResolution {
                    name: "alpha".into(),
                    package: "team/alpha".parse().unwrap(),
                    first_published: "2024-02-29T00:00:00Z".parse().unwrap(),
                    marketplaces_checked: 2,
                }],
                marketplaces: Vec::new(),
                marketplace_changes: Vec::new(),
                unchanged: false,
            },
            Vec::new(),
        );
        assert_eq!(
            fields["short_names"],
            json!([{
                "name": "alpha",
                "package": "team/alpha",
                "first_published": "2024-02-29T00:00:00Z",
                "marketplaces_checked": 2,
            }])
        );
    }

    #[test]
    fn locked_command_refuses_malware_from_a_verified_registry_when_resolving() {
        use crate::{
            lock::LockedPackage,
            registry::{PackageFile, PackageKey},
            registry_client::client_tests::signed_provider,
        };
        let temp = tempfile::tempdir().unwrap();
        let manifest = temp.path().join("ks.toml");
        let lock = temp.path().join("ks.lock");
        let key: PackageKey = "team/alpha".parse().unwrap();
        let text = include_str!("../../tests/fixtures/registry/good.jsonl");
        let file = PackageFile::parse(&key, text).unwrap();
        let version = "1.1.0".parse().unwrap();
        let record = &file.version(&version).unwrap().record;
        let bytes = Lock::new(vec![LockedPackage {
            name: "alpha".into(),
            version: Some(version),
            source: record.source.clone(),
            via: Some("registry:team/alpha".into()),
            commit: Some(record.commit.clone()),
            checksum: record.checksum.clone(),
            dependencies: Vec::new(),
            without: Vec::new(),
            agents: Vec::new(),
            approvals: Vec::new(),
            agent_trust: BTreeMap::new(),
        }])
        .write()
        .unwrap();
        fs::write(&lock, &bytes).unwrap();
        fs::write(
            &manifest,
            "[dependencies]\nalpha = { registry = 'team/alpha', agents = ['claude'] }",
        )
        .unwrap();
        let globals = Globals {
            quiet: true,
            verbose: 0,
            json: false,
            locked: true,
            global: false,
            no_sandbox: false,
            color: crate::output::colour::ColorChoice::Never,
        };
        let provider = signed_provider(
            &temp.path().join("registry"),
            vec![("v1/p/team/alpha.jsonl".into(), text.as_bytes().to_vec())],
        );
        let resolved = resolve_in_scope(
            &globals,
            ScopePaths {
                manifest,
                lock: lock.clone(),
            },
            &StoreEnv {
                knacksack_cache_dir: Some(temp.path().join("cache")),
                ..StoreEnv::default()
            },
            provider,
            &(),
        );
        let Err(ResolveError::Resolution(error)) = resolved else {
            panic!("malware yank must block the locked package");
        };
        let diagnostic = error.diagnostic(false);
        assert!(
            diagnostic.headline.contains("malware"),
            "{}",
            diagnostic.headline
        );
        let resolved = Err(ResolveError::Input(diagnostic));
        assert_eq!(
            finish(&globals, Instant::now(), resolved),
            ExitCode::Failure
        );
        assert_eq!(fs::read_to_string(lock).unwrap(), bytes);
    }

    #[test]
    fn restore_cache_checks_the_signed_registry_before_fetching() {
        use crate::registry_client::client_tests::signed_provider;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let key: PackageKey = "team/alpha".parse().unwrap();
        let text = include_str!("../../tests/fixtures/registry/good.jsonl");
        let package = PackageFile::parse(&key, text).unwrap();
        let version = "1.1.0".parse().unwrap();
        let record = &package.version(&version).unwrap().record;
        let lock = Lock::new(vec![LockedPackage {
            name: "alpha".into(),
            version: Some(version),
            source: record.source.clone(),
            via: Some("registry:team/alpha".into()),
            commit: Some(record.commit.clone()),
            checksum: record.checksum.clone(),
            dependencies: Vec::new(),
            without: Vec::new(),
            agents: Vec::new(),
            approvals: Vec::new(),
            agent_trust: BTreeMap::new(),
        }])
        .write()
        .unwrap();
        let paths = ScopePaths {
            manifest: root.join("ks.toml"),
            lock: root.join("ks.lock"),
        };
        fs::write(
            &paths.manifest,
            "[dependencies]\nalpha = { registry = 'team/alpha' }\n",
        )
        .unwrap();
        fs::write(&paths.lock, &lock).unwrap();
        let cache = root.join("cache");
        let env = StoreEnv {
            knacksack_cache_dir: Some(cache.clone()),
            ..StoreEnv::default()
        };
        let globals = Globals {
            quiet: true,
            verbose: 0,
            json: false,
            locked: false,
            global: false,
            no_sandbox: false,
            color: crate::output::colour::ColorChoice::Never,
        };
        let provider = signed_provider(
            &root.join("registry"),
            vec![("v1/p/team/alpha.jsonl".into(), text.as_bytes().to_vec())],
        );
        let check = RegistryCheck {
            provider: &*provider,
            command: "ks lock --restore-cache",
            skip: false,
        };
        let failure = restore_locked_trees(&globals, &paths, &env, &check).unwrap_err();
        assert!(failure.headline.contains("malware"), "{failure:?}");
        assert!(!cache.join("git").exists());
        assert!(!Store::open(cache).unwrap().contains(&record.checksum));
        assert_eq!(fs::read_to_string(&paths.lock).unwrap(), lock);
    }

    #[test]
    fn registry_note_and_short_name_diagnostic_strip_terminal_controls() {
        let mut rendered = Vec::new();
        write_notes(&mut rendered, &["team/\x1balpha\tchoice".to_owned()]);
        assert_eq!(rendered, b"note: team/alpha choice\n");

        let error = Diagnostic::new("cannot resolve registry short name", ExitCode::Failure)
            .cause("registry candidate team/\x1balpha");
        assert_eq!(
            sanitize::diagnostic(&error).causes,
            ["registry candidate team/alpha"]
        );
        assert!(
            crate::output::json::error_document(&error)["error"]["cause"][0]
                .as_str()
                .unwrap()
                .contains('\x1b')
        );
    }
}
