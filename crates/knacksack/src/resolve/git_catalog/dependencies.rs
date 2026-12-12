//! Collect dependency declarations from the package and its marketplace entry.

use semver::VersionReq;
use serde::Deserialize;

use super::{Discovered, GitCatalog, candidate_error, diagnostic_text};
use crate::{
    git::{CacheRepo, Commit, FetchUrl},
    manifest::{self, Dependency, DependencySpec},
    marketplace::{DeclaredDep, PluginEntry},
    output::diagnostic::Diagnostic,
    resolve::{
        model::{Edge, Pin, SourceRef},
        version::CommitId,
    },
    source::SourceId,
};

const MANIFEST_LIMIT: u64 = 1024 * 1024;
const PLUGIN_MANIFESTS: [&str; 2] = [".claude-plugin/plugin.json", ".codex-plugin/plugin.json"];

#[derive(Deserialize)]
struct PluginManifest {
    #[serde(default)]
    dependencies: Vec<DeclaredDep>,
}

impl GitCatalog {
    pub(super) fn read_dependencies(
        &self,
        src: &SourceRef,
        repo: &CacheRepo,
        commit: &Commit,
    ) -> Discovered<Vec<Edge>> {
        let mut edges = self.read_file_dependencies(src, None, |file, limit| {
            read_manifest(src, repo, commit, file, limit)
        })?;

        if let Some(key) = &src.via_marketplace {
            let (_, listing) = self.marketplace(key, Some(src))?;
            for entry in &listing.plugins {
                if let PluginEntry::Supported(plugin) = entry
                    && plugin.source == src.id
                {
                    for dependency in &plugin.declared_dependencies {
                        edges.push(self.declared_edge(src, dependency)?);
                    }
                }
            }
        }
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
            let manifest = manifest::parse(&document.to_string()).map_err(|error| {
                candidate_error(&src.id, diagnostic_text(&Diagnostic::from(error)))
            })?;
            for (name, dependency) in manifest.dependencies {
                let spec = match dependency {
                    Dependency::Version(version) => DependencySpec {
                        version: Some(version),
                        ..DependencySpec::default()
                    },
                    Dependency::Table(spec) => *spec,
                };
                edges.push(self.dependency_edge(src, &name, spec, path_parent)?);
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
                let plugin: PluginManifest = serde_json::from_slice(json)
                    .map_err(|error| candidate_error(&src.id, format!("{path}: {error}")))?;
                for dependency in &plugin.dependencies {
                    edges.push(self.declared_edge(src, dependency)?);
                }
            }
        }

        Ok(edges)
    }

    fn declared_edge(&self, src: &SourceRef, dependency: &DeclaredDep) -> Discovered<Edge> {
        let mut spec = DependencySpec::default();
        let name = match dependency {
            DeclaredDep::Bare(name) => name,
            DeclaredDep::Qualified {
                name,
                marketplace,
                version,
            } => {
                spec.marketplace.clone_from(marketplace);
                if let Some(version) = version {
                    spec.version = Some(version.parse().map_err(|error| {
                        candidate_error(
                            &src.id,
                            format!("dependency {name} has invalid version requirement {version:?}: {error}"),
                        )
                    })?);
                }
                name
            }
        };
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
            let id = SourceId::path(&format!("{parent}/{path}"))
                .map_err(|error| invalid(error.to_string()))?;
            Edge {
                name: name.to_owned(),
                req,
                source: SourceRef {
                    id,
                    fetch: None,
                    via_marketplace: None,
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
}

fn read_manifest(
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
    repo.read_blob(commit, &path, limit).map_err(|error| {
        let detail = diagnostic_text(&Diagnostic::from(error));
        candidate_error(&src.id, format!("{path}: {detail}"))
    })
}
