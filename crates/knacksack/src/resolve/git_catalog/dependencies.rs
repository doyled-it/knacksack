//! Collect dependency declarations from the package and its marketplace entry.

use semver::VersionReq;
use serde_json::Value;

use super::{Discovered, GitCatalog, Listing, candidate_error, check_edge_count, diagnostic_text};
use crate::{
    git::{CacheRepo, Commit, FetchUrl, GitError},
    manifest::{self, Dependency, DependencySpec},
    marketplace::DeclaredDep,
    names::validate_package_name,
    output::diagnostic::Diagnostic,
    resolve::{
        model::{Edge, Pin, SourceRef},
        version::CommitId,
    },
    source::SourceId,
};

const MANIFEST_LIMIT: u64 = 1024 * 1024;
const PLUGIN_MANIFESTS: [&str; 2] = [".claude-plugin/plugin.json", ".codex-plugin/plugin.json"];

impl GitCatalog {
    pub(super) fn read_dependencies(
        &self,
        src: &SourceRef,
        repo: &CacheRepo,
        commit: &Commit,
    ) -> Discovered<Vec<Edge>> {
        let mut edges = self.read_file_dependencies(src, None, |file, limit| {
            self.read_manifest(src, repo, commit, file, limit)
        })?;

        self.entry_dependencies(src, &mut edges)?;
        Ok(edges)
    }

    pub(in crate::resolve) fn read_file_dependencies(
        &self,
        src: &SourceRef,
        path_parent: Option<&str>,
        mut read: impl FnMut(&str, u64) -> Discovered<Option<Vec<u8>>>,
    ) -> Discovered<Vec<Edge>> {
        let mut edges = Vec::new();
        if let Some(blob) = read("ks.toml", MANIFEST_LIMIT)? {
            let text = std::str::from_utf8(&blob)
                .map_err(|error| candidate_error(&src.id, format!("ks.toml: {error}")))?;
            let mut document = toml_edit::Document::parse(text)
                .map_err(|error| candidate_error(&src.id, format!("ks.toml: {}", error.message())))?
                .into_mut();
            document
                .as_table_mut()
                .retain(|key, _| key == "dependencies");
            if let Some(table) = document
                .get("dependencies")
                .and_then(toml_edit::Item::as_table_like)
            {
                check_edge_count(&src.id, table.len())
                    .map_err(|err| in_manifest("ks.toml", err))?;
                for (name, _) in table.iter() {
                    check_dependency_name(&src.id, name)
                        .map_err(|err| in_manifest("ks.toml", err))?;
                }
            }
            let manifest = manifest::parse(&document.to_string()).map_err(|error| {
                candidate_error(
                    &src.id,
                    format!("ks.toml: {}", diagnostic_text(&Diagnostic::from(error))),
                )
            })?;
            for (name, dependency) in manifest.dependencies {
                let spec = match dependency {
                    Dependency::Version(version) => DependencySpec {
                        version: Some(version),
                        ..DependencySpec::default()
                    },
                    Dependency::Table(spec) => *spec,
                };
                edges.push(
                    self.dependency_edge(src, &name, spec, path_parent)
                        .map_err(|err| in_manifest("ks.toml", err))?,
                );
            }
        }

        for path in PLUGIN_MANIFESTS {
            if let Some(blob) = read(path, MANIFEST_LIMIT)? {
                let json = blob.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&blob);
                if json
                    .iter()
                    .copied()
                    .find(|byte| !byte.is_ascii_whitespace())
                    != Some(b'{')
                {
                    return Err(candidate_error(
                        &src.id,
                        format!("{path}: expected a JSON object"),
                    ));
                }
                let plugin: serde_json::Map<String, Value> = serde_json::from_slice(json)
                    .map_err(|error| candidate_error(&src.id, format!("{path}: {error}")))?;
                let dependencies = match plugin.get("dependencies") {
                    None | Some(Value::Null) => continue,
                    Some(Value::Object(fields)) if fields.is_empty() => continue,
                    Some(Value::Array(dependencies)) => dependencies,
                    Some(_) => {
                        return Err(candidate_error(
                            &src.id,
                            format!("{path}: dependencies must be an array"),
                        ));
                    }
                };
                check_edge_count(&src.id, edges.len() + dependencies.len())
                    .map_err(|err| in_manifest(path, err))?;
                let declarations = dependencies.iter().enumerate().map(|(index, entry)| {
                    use serde::Deserialize;
                    let invalid = || candidate_error(&src.id, format!("{path}: dependencies[{index}] must be a name or an object with a name and optional marketplace and version strings"));
                    if !matches!(entry, Value::String(_) | Value::Object(_)) {
                        return Err(invalid());
                    }
                    DeclaredDep::deserialize(entry).map_err(|_| invalid())
                }).collect::<Discovered<Vec<_>>>()?;
                for dependency in &declarations {
                    edges.push(
                        self.declared_edge(src, dependency, None)
                            .map_err(|err| in_manifest(path, err))?,
                    );
                }
            }
        }

        Ok(edges)
    }

    pub(super) fn declared_edge(
        &self,
        src: &SourceRef,
        dependency: &DeclaredDep,
        folder_catalog: Option<&Listing>,
    ) -> Discovered<Edge> {
        let name = match dependency {
            DeclaredDep::Bare(name) | DeclaredDep::Qualified { name, .. } => name,
        };
        check_dependency_name(&src.id, name)?;
        let mut spec = DependencySpec::default();
        if let DeclaredDep::Qualified {
            marketplace,
            version,
            ..
        } = dependency
        {
            spec.marketplace.clone_from(marketplace);
            if let Some(version) = version {
                spec.version = Some(version.parse().map_err(|error| {
                    candidate_error(
                        &src.id,
                        format!(
                            "dependency {name} has invalid version requirement {version:?}: {error}"
                        ),
                    )
                })?);
            }
        }
        if spec.marketplace.is_none()
            && let Some(listing) = folder_catalog
        {
            return self.edge_from_listing(listing, name, spec.version.unwrap_or(VersionReq::STAR));
        }
        self.dependency_edge(src, name, spec, None)
    }

    fn dependency_edge(
        &self,
        src: &SourceRef,
        name: &str,
        spec: DependencySpec,
        path_parent: Option<&str>,
    ) -> Discovered<Edge> {
        let invalid =
            |message: String| candidate_error(&src.id, format!("dependency {name}: {message}"));
        if spec.registry.is_some() {
            return Err(invalid(
                "`registry` sources are only allowed in the root manifest".into(),
            ));
        }
        let req = spec.version.unwrap_or(VersionReq::STAR);
        let pin = if let Some(rev) = spec.rev {
            let commit = rev
                .parse::<Commit>()
                .map_err(|error| invalid(diagnostic_text(&Diagnostic::from(error))))?;
            Some(Pin::Rev(CommitId::from(&commit)))
        } else {
            spec.branch
                .map(Pin::Branch)
                .or_else(|| spec.tag.map(Pin::Tag))
        };
        let mut edge = if let Some(path) = spec.path {
            let parent = path_parent.ok_or_else(|| {
                invalid(
                    "path dependencies are only allowed in root manifests and path packages".into(),
                )
            })?;
            let folder_marketplace = src
                .via_marketplace
                .as_deref()
                .filter(|marketplace| marketplace.starts_with("path+"));
            let locate = if folder_marketplace.is_some() {
                SourceId::marketplace_path
            } else {
                SourceId::path
            };
            let id = locate(&format!("{}/{path}", parent.trim_end_matches('/')))
                .map_err(|error| invalid(error.to_string()))?;
            Edge {
                name: name.to_owned(),
                req,
                source: SourceRef {
                    id,
                    fetch: None,
                    via_marketplace: folder_marketplace.map(str::to_owned),
                    marketplace_fetch: None,
                    registry: None,
                },
                pin: None,
                without: Vec::new(),
                agents: Vec::new(),
            }
        } else if let Some(url) = spec.git {
            let id = SourceId::parse_git(&url, spec.subdir.as_deref())
                .map_err(|error| invalid(diagnostic_text(&Diagnostic::from(error))))?;
            let fetch = FetchUrl::parse(&url)
                .map_err(|error| invalid(diagnostic_text(&Diagnostic::from(error))))?;
            self.register_name(&id, name);
            Edge {
                name: name.to_owned(),
                req,
                source: SourceRef {
                    id,
                    fetch: Some(fetch),
                    via_marketplace: None,
                    marketplace_fetch: None,
                    registry: None,
                },
                pin: None,
                without: Vec::new(),
                agents: Vec::new(),
            }
        } else {
            let marketplace = spec
                .marketplace
                .as_deref()
                .or(src.via_marketplace.as_deref())
                .ok_or_else(|| {
                    if src.id.as_str().starts_with("path+") {
                        return super::CatalogError::Diagnostic(
                            Diagnostic::problem(format!("dependency {name} has no source"))
                                .cause(format!(
                                    "the path package {} does not specify where to find it",
                                    src.id.as_str().trim_start_matches("path+")
                                ))
                                .help(format!(
                                    "declare the marketplace that lists {name} with {}",
                                    crate::sync::edit::marketplace_add_help(
                                        [name],
                                        None,
                                        self.global_scope
                                    )
                                ))
                                .help(format!(
                                    "set `marketplace = \"<alias>\"` for {name} in the path package"
                                )),
                        );
                    }
                    candidate_error(
                        &src.id,
                        format!("dependency {name} has no source; add git or marketplace to it"),
                    )
                })?;
            self.edge_for_marketplace(marketplace, name, req, Some(src))?
        };
        if pin.is_some() {
            edge.pin = pin;
        }
        edge.without = spec.without;
        edge.agents = spec.agents;
        Ok(edge)
    }

    fn read_manifest(
        &self,
        src: &SourceRef,
        repo: &CacheRepo,
        commit: &Commit,
        file: &str,
        limit: u64,
    ) -> Discovered<Option<Vec<u8>>> {
        let path = src
            .id
            .subdir()
            .map_or_else(|| file.to_owned(), |dir| format!("{dir}/{file}"));
        match repo.read_blob(commit, &path, limit) {
            Ok(blob) => Ok(blob),
            Err(GitError::InvalidOutput("manifest path is not a regular file")) => {
                self.warn(
                    &src.id,
                    format!("ignoring {path}: manifest path is not a regular file"),
                );
                Ok(None)
            }
            Err(error @ GitError::CacheChanged { .. }) => {
                Err(super::CatalogError::Diagnostic(error.into()))
            }
            Err(error) => {
                let detail = diagnostic_text(&Diagnostic::from(error));
                Err(candidate_error(&src.id, format!("{path}: {detail}")))
            }
        }
    }
}

fn in_manifest(
    file: &str,
    mut error: crate::resolve::catalog::CatalogError,
) -> crate::resolve::catalog::CatalogError {
    if let crate::resolve::catalog::CatalogError::Candidate {
        message,
        retryable: false,
        ..
    } = &mut error
    {
        message.insert_str(0, &format!("{file}: "));
    }
    error
}

fn check_dependency_name(source: &SourceId, name: &str) -> Discovered<()> {
    if validate_package_name(name) {
        return Ok(());
    }
    let mut preview = String::new();
    let mut suffix = "";
    for ch in name.escape_debug() {
        if preview.len() + ch.len_utf8() > 64 {
            suffix = "...";
            break;
        }
        preview.push(ch);
    }
    Err(candidate_error(
        source,
        format!("invalid dependency name \"{preview}\"{suffix}"),
    ))
}
