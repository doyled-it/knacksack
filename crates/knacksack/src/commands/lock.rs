//! Resolve dependencies in the selected scope and publish the lockfile.

use std::{
    collections::BTreeMap,
    env, fs,
    io::{self, Write},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
};

use anstream::AutoStream;
use serde_json::{Map, Value, json};

use crate::{
    ExitCode, Globals,
    fetch::FetchOptions,
    lock::Lock,
    manifest,
    output::{
        diagnostic::{Diagnostic, terminal_text},
        status::Status,
        theme::Theme,
    },
    resolve::{
        lockgen::{LockError, LockInput, LockOutput, Mode, catalog_for, resolve_and_lock},
        registry::NoRegistry,
        warning_diagnostic,
    },
    scope::{Scope, ScopeEnv, ScopeError, ScopePaths, paths_for},
    store::{Store, StoreEnv, cache_dir},
};

const CREATE_MANIFEST: &str = "create a ks.toml with a [dependencies] table";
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

pub(super) fn run(globals: &Globals) -> ExitCode {
    let start = Instant::now();
    let (output, existing, paths) = match resolve(globals) {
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
    let warnings = render_notices(globals, &output);
    if let Err(diagnostic) = publish(globals, &output, existing.as_ref(), &paths.lock) {
        return report(globals, diagnostic);
    }
    let changed = !output.unchanged;
    let status = Status::new(if changed { "Locked" } else { "Resolved" })
        .count(output.lock.packages.len(), "package")
        .elapsed(start.elapsed());
    let fields = if globals.json {
        let mut fields = json!({
            "changed": changed,
            "written": changed,
            "packages": package_fields(&output.lock),
            "warnings": warnings,
            "notes": output.notes,
        });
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
    } else {
        Value::Null
    };
    super::success(globals, &status, fields)
}

fn resolve(globals: &Globals) -> Result<(LockOutput, Option<Lock>, ScopePaths), ResolveError> {
    let paths = scope_paths(globals)?;
    let manifest = match fs::read_to_string(&paths.manifest) {
        Ok(text) => manifest::parse(&text).map_err(Diagnostic::from)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(
                missing_manifest(format!("no manifest at `{}`", paths.manifest.display())).into(),
            );
        }
        Err(error) => return Err(read_error(&paths.manifest, error).into()),
    };
    let existing = match fs::read_to_string(&paths.lock) {
        Ok(text) => Some(Lock::parse(&text).map_err(Diagnostic::from)?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(read_error(&paths.lock, error).into()),
    };
    let manifest_dir = paths.manifest.parent().expect("scope paths have a parent");
    let cache = cache_dir(&StoreEnv::from_process()).map_err(Diagnostic::from)?;
    let store = Store::open(&cache).map_err(Diagnostic::from)?;
    let fetch = FetchOptions::default();
    let catalog = catalog_for(
        &manifest,
        &cache,
        fetch.git.clone(),
        manifest_dir,
        Box::new(NoRegistry),
        existing.as_ref(),
    );
    let output = resolve_and_lock(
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
    )
    .map_err(ResolveError::Resolution)?;
    Ok((output, existing, paths))
}

fn scope_paths(globals: &Globals) -> Result<ScopePaths, Diagnostic> {
    let env = ScopeEnv::from_process();
    if globals.global {
        return Ok(paths_for(Scope::Global, Path::new("."), &env)?);
    }
    let cwd = env::current_dir().map_err(|error| {
        Diagnostic::new("cannot open the current directory", ExitCode::Failure)
            .cause(error.to_string())
            .help("run `ks lock` from the project directory")
    })?;
    match paths_for(Scope::Project, &cwd, &env) {
        Ok(paths) => Ok(paths),
        Err(ScopeError::NoProject) => {
            // A malformed dependencies value can prevent discovery of this manifest.
            let path = cwd.join("ks.toml");
            if path.is_file() {
                let text = fs::read_to_string(&path).map_err(|error| read_error(&path, error))?;
                manifest::parse(&text)?;
            }
            Err(missing_manifest(
                "no project manifest was found before the repository or home boundary",
            ))
        }
        // Keep the nearest broken manifest so the parser can report its diagnostic.
        Err(ScopeError::BrokenManifest { path, .. }) => Ok(ScopePaths {
            lock: path.with_file_name("ks.lock"),
            manifest: path,
        }),
        Err(error) => Err(error.into()),
    }
}

fn missing_manifest(cause: impl Into<String>) -> Diagnostic {
    Diagnostic::new("no ks.toml found", ExitCode::Failure)
        .cause(cause)
        .help(CREATE_MANIFEST)
}

fn read_error(path: &Path, error: io::Error) -> Diagnostic {
    let name = path.file_name().expect("scope file has a name");
    Diagnostic::new(
        format!("cannot read {}", name.to_string_lossy()),
        ExitCode::Failure,
    )
    .cause(format!("`{}`: {error}", path.display()))
    .help("check that the file is readable")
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
    let (theme, colour) = Theme::stderr_with_stream_colour(globals);
    let mut stderr = AutoStream::new(io::stderr().lock(), colour);
    let mut warnings = Vec::new();
    for warning in &output.warnings {
        let diagnostic = warning_diagnostic(warning);
        let _ = diagnostic.render(&mut stderr, &theme);
        if globals.json {
            warnings.push(json!({
                "headline": diagnostic.headline,
                "causes": diagnostic.causes,
                "help": diagnostic.help,
            }));
        }
    }
    for note in &output.notes {
        let _ = writeln!(stderr, "note: {}", terminal_text(note));
    }
    warnings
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
    super::report(globals, &diagnostic, None)
}
