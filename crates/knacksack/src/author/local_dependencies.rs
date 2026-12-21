use std::{collections::BTreeMap, path::Path};

use serde_json::Value;

use super::{build, claude, codex, generated::read_document};
use crate::{
    manifest::{Dependency, Manifest, MarketplaceLocation, absolute_marketplace_path},
    output::{diagnostic::Diagnostic, sanitize},
};

pub(crate) const HELP: &str = "use a Git source or remove the local dependency before release";

pub(crate) fn check_publish(package: &Path) -> Result<(), Diagnostic> {
    let manifest = build::load_manifest(package, &package.join("ks.toml"))?;
    let mut causes = manifest_causes(package, &manifest, &BTreeMap::new(), true);
    causes.extend(generated_causes(package, &manifest, &BTreeMap::new()));
    if causes.is_empty() {
        return Ok(());
    }
    let mut diagnostic =
        Diagnostic::problem("registry publishing requires Git dependency sources").help(HELP);
    diagnostic.causes = causes;
    Err(diagnostic)
}

pub(crate) fn check_release(package: &Path, git_root: &Path) -> Result<(), Diagnostic> {
    let manifest = build::load_manifest(package, &package.join("ks.toml"))?;
    let package = crate::scope::canonical_path(package);
    let git_root = crate::scope::canonical_path(git_root);
    let mut causes = Vec::new();
    let mut inherited = BTreeMap::new();
    if let Some((ancestor, parent)) = parent_marketplace(&package, Some(&git_root))? {
        causes.extend(manifest_causes(ancestor, &parent, &inherited, false));
        causes.extend(generated_causes(ancestor, &parent, &inherited));
        inherited = parent.marketplaces;
    }
    causes.extend(manifest_causes(&package, &manifest, &inherited, false));
    causes.extend(generated_causes(&package, &manifest, &inherited));
    if causes.is_empty() {
        return Ok(());
    }
    causes.sort_unstable();
    causes.dedup();
    let mut diagnostic =
        Diagnostic::problem("release refused because it uses local dependencies").help(HELP);
    diagnostic.causes = causes;
    Err(diagnostic)
}

pub(super) fn parent_marketplace<'a>(
    package: &'a Path,
    git_root: Option<&Path>,
) -> Result<Option<(&'a Path, Manifest)>, Diagnostic> {
    for ancestor in package.ancestors().skip(1) {
        if git_root.is_some_and(|root| !ancestor.starts_with(root)) {
            break;
        }
        let path = ancestor.join("ks.toml");
        if path.is_file() {
            let parent = build::load_manifest(ancestor, &path)?;
            if parent.marketplace.is_some() {
                return Ok(Some((ancestor, parent)));
            }
        }
        if git_root.is_none() && ancestor.join(".git").exists() {
            break;
        }
    }
    Ok(None)
}

pub(crate) fn manifest_causes(
    root: &Path,
    manifest: &Manifest,
    inherited: &BTreeMap<String, MarketplaceLocation>,
    registry: bool,
) -> Vec<String> {
    let base = crate::scope::canonical_path(root);
    manifest
        .dependencies
        .iter()
        .filter_map(|(name, entry)| {
            let Dependency::Table(spec) = entry else {
                return None;
            };
            if let Some(alias) = &spec.marketplace
                && let Some(MarketplaceLocation::Path(path)) = manifest
                    .marketplaces
                    .get(alias)
                    .or_else(|| inherited.get(alias))
            {
                return Some(format!(
                    "dependency `{name}` uses the local marketplace `{alias}` (`{}`)",
                    sanitize::text(path)
                ));
            }
            let path = spec.path.as_deref()?;
            if registry {
                return Some(format!(
                    "dependency `{name}` uses the local path `{}`",
                    sanitize::text(path)
                ));
            }
            let resolved = crate::scope::canonical_path(&base.join(path));
            (!resolved.starts_with(&base)).then(|| {
                format!(
                    "dependency `{name}` uses a path outside the package (`{}`)",
                    sanitize::text(path)
                )
            })
        })
        .collect()
}

pub(crate) fn generated_causes(
    root: &Path,
    manifest: &Manifest,
    inherited: &BTreeMap<String, MarketplaceLocation>,
) -> Vec<String> {
    let mut causes = Vec::new();
    for file in [
        claude::PLUGIN_FILE,
        codex::PLUGIN_FILE,
        claude::MARKETPLACE_FILE,
        codex::MARKETPLACE_FILE,
    ] {
        let Ok(Some(document)) = read_document(&root.join(file)) else {
            continue;
        };
        let lists = document
            .get("plugins")
            .and_then(Value::as_array)
            .into_iter()
            .flatten();
        for entry in dependencies(document.get("dependencies"))
            .chain(lists.flat_map(|plugin| dependencies(plugin.get("dependencies"))))
        {
            let text_path = |value: &str| {
                absolute_marketplace_path(value)
                    || ["path+", "file://", "./", "../", r"..\", r".\"]
                        .iter()
                        .any(|prefix| value.starts_with(prefix))
                    || value.contains('\\')
            };
            let path = entry.get("path").and_then(Value::as_str).or_else(|| {
                entry
                    .get("source")
                    .or(Some(entry))
                    .and_then(Value::as_str)
                    .filter(|text| text_path(text))
            });
            let alias = entry.get("marketplace").and_then(Value::as_str);
            let folder = alias.and_then(|alias| {
                manifest
                    .marketplaces
                    .get(alias)
                    .or_else(|| inherited.get(alias))
            });
            let name = entry
                .get("name")
                .and_then(Value::as_str)
                .map(sanitize::text);
            let label = name.as_deref().map_or_else(
                || format!("a dependency in `{file}`"),
                |name| format!("dependency `{name}` in `{file}`"),
            );
            if let Some(path) = path {
                causes.push(format!(
                    "{label} contains a local path (`{}`)",
                    sanitize::text(path)
                ));
            } else if let (Some(alias), Some(MarketplaceLocation::Path(path))) = (alias, folder) {
                causes.push(format!(
                    "{label} uses the local marketplace `{}` (`{}`)",
                    sanitize::text(alias),
                    sanitize::text(path)
                ));
            }
        }
    }
    causes
}

fn dependencies(value: Option<&Value>) -> impl Iterator<Item = &Value> {
    value.and_then(Value::as_array).into_iter().flatten()
}
