//! Rebuild checksum-pinned fetch requests from the manifest and lock.

use crate::{
    ExitCode,
    fetch::{FetchError, FetchRequest, Target},
    git::{FetchUrl, process::cache_read_interrupted},
    lock::LockedPackage,
    manifest::{Dependency, Manifest},
    output::diagnostic::Diagnostic,
    resolve::{
        catalog::{Catalog, CatalogError},
        git_catalog::GitCatalog,
    },
    source::SourceId,
};

/// Reuse an explicitly declared transport for a direct dependency.
pub fn request(
    package: &LockedPackage,
    manifest: &Manifest,
    catalog: Option<&GitCatalog>,
) -> Result<FetchRequest, Diagnostic> {
    let repository = package.source.repo();
    let canonical = repository
        .as_str()
        .strip_prefix("git+")
        .ok_or_else(|| failure(package, "package does not have a Git source"))?;
    let mut fetch =
        FetchUrl::parse(canonical).map_err(|error| failure(package, error.to_string()))?;
    if !package
        .via
        .as_deref()
        .is_some_and(|via| via.starts_with("registry:"))
        && let Some(Dependency::Table(spec)) = manifest.dependencies.get(&package.name)
    {
        if let Some(url) = &spec.git {
            if SourceId::parse_git(url, spec.subdir.as_deref()).as_ref() == Ok(&package.source) {
                fetch =
                    FetchUrl::parse(url).map_err(|error| failure(package, error.to_string()))?;
            }
        } else if let Some(marketplace) = &spec.marketplace
            && let Some(catalog) = catalog
        {
            let source = catalog
                .lookup(marketplace, &package.name, None)
                .map_err(|error| match error {
                    CatalogError::Diagnostic(diagnostic) if cache_read_interrupted(&diagnostic) => {
                        diagnostic
                    }
                    error => failure(package, error.to_string()),
                })?;
            if source.id == package.source
                && let Some(transport) = source.fetch
            {
                fetch = transport;
            }
        }
    }
    let commit = package
        .commit
        .as_deref()
        .and_then(|commit| commit.parse().ok())
        .ok_or_else(|| failure(package, "lock has no valid Git commit"))?;
    Ok(FetchRequest {
        name: package.name.clone(),
        identity: package.source.clone(),
        fetch,
        subdir: package.source.subdir().map(str::to_owned),
        target: Target::Commit(commit),
        expected: Some(package.checksum.clone()),
    })
}

fn failure(package: &LockedPackage, cause: impl Into<String>) -> Diagnostic {
    Diagnostic::new(
        format!("cannot materialise {:?}", package.name),
        ExitCode::Failure,
    )
    .cause(cause)
    .help("review the source in `ks.toml` and run `ks lock`")
}

/// Preserve the underlying fetch diagnostic and offer a transport override for implicit Git sources.
pub(super) fn fetch_diagnostic(
    package: &LockedPackage,
    manifest: &Manifest,
    error: FetchError,
) -> Diagnostic {
    let implicit_git = matches!(error, FetchError::Git(_))
        && !matches!(manifest.dependencies.get(&package.name),
            Some(Dependency::Table(spec)) if spec.git.is_some() || spec.marketplace.is_some());
    let mut diagnostic = Diagnostic::from(error);
    if implicit_git && !cache_read_interrupted(&diagnostic) {
        diagnostic.help.push(format!(
            "declare `{}` directly in `ks.toml` with `git = \"<url>\"`, then run `ks sync`",
            package.name
        ));
    }
    diagnostic
}
