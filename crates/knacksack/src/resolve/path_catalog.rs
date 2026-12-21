//! Read dependency declarations from local path packages.

use std::{
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
};

use super::{
    catalog::CatalogError,
    git_catalog::GitCatalog,
    model::{Candidate, Candidates, Edge, Origin, SourceRef},
    version::{CommitId, V},
};
use crate::{ExitCode, output::diagnostic::Diagnostic};

const DIRECTORY_NOT_FOUND: &str = "directory not found";

pub struct PathCatalog {
    base_dir: PathBuf,
}

impl PathCatalog {
    pub fn new(base_dir: PathBuf) -> Self {
        Self { base_dir }
    }

    pub fn candidates(&self, src: &SourceRef) -> Result<Candidates, CatalogError> {
        self.directory(src)?;
        let commit = CommitId::path_placeholder();
        Ok(Candidates {
            tagged: Vec::new(),
            default: Some(Candidate {
                v: V::Fixed(commit.clone()),
                commit,
                origin: Origin::Default,
            }),
        })
    }

    pub fn dependencies(
        &self,
        src: &SourceRef,
        git: &GitCatalog,
    ) -> Result<Vec<Edge>, CatalogError> {
        let (rel, directory) = self.directory(src)?;
        let mut edges = git.read_file_dependencies(src, Some(rel), |manifest, limit| {
            // The resolver already reads the root ks.toml. Reading it again
            // as a package manifest would turn path = "." into a self-edge.
            if rel == "." && manifest == "ks.toml" {
                return Ok(None);
            }
            read_manifest(&directory, manifest, limit, || {
                git.warn(
                    &src.id,
                    format!("ignoring {manifest}: manifest path is not a regular file"),
                );
            })
            .map_err(|error| candidate_error(src, format!("{manifest}: {error}")))
        })?;
        git.entry_dependencies(src, &mut edges)?;
        Ok(edges)
    }

    fn directory<'a>(&self, src: &'a SourceRef) -> Result<(&'a str, PathBuf), CatalogError> {
        let rel = src
            .id
            .as_str()
            .strip_prefix("path+")
            .ok_or_else(|| candidate_error(src, "expected a path source"))?;
        let directory = source_directory(&self.base_dir, &src.id, src.via_marketplace.as_deref())
            .map_err(|message| candidate_error(src, message))?;
        Ok((rel, directory))
    }
}

pub(super) fn source_directory(
    base: &Path,
    source: &crate::source::SourceId,
    via: Option<&str>,
) -> Result<PathBuf, String> {
    if let Some(folder) = via.and_then(|via| via.strip_prefix("path+")) {
        return crate::marketplace::folder::package_directory(base, folder, source);
    }
    let relative = source
        .as_str()
        .strip_prefix("path+")
        .ok_or("expected a path source")?;
    package_directory(base, relative)
}

/// Locate a local package without allowing it to escape the manifest directory.
pub(crate) fn package_directory(base: &Path, relative: &str) -> Result<PathBuf, String> {
    let base = base
        .canonicalize()
        .map_err(|error| format!("cannot open the manifest directory: {error}"))?;
    let directory = base.join(relative).canonicalize().map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            DIRECTORY_NOT_FOUND.into()
        } else {
            format!("cannot open path package directory: {error}")
        }
    })?;
    if !directory.starts_with(&base) {
        return Err("path package directory escapes the manifest directory".into());
    }
    if !directory.is_dir() {
        return Err("path package is not a directory".into());
    }
    Ok(directory)
}

pub(super) fn path_package_diagnostic(relative: &str, message: &str) -> Diagnostic {
    let diagnostic = Diagnostic::new(
        format!("cannot read path package `{relative}`"),
        ExitCode::Failure,
    );
    if message == DIRECTORY_NOT_FOUND {
        return diagnostic
            .cause(message)
            .help(format!("create the folder `{relative}`"));
    }
    if let Some((file, reason)) = message.split_once(": ")
        && (file == "ks.toml" || file.ends_with("/plugin.json"))
    {
        return diagnostic
            .cause(format!("its {file} is invalid: {reason}"))
            .help(format!("fix `{relative}/{file}`"));
    }
    diagnostic
        .cause(message)
        .help(format!("check the package directory `{relative}`"))
}

fn read_manifest(
    directory: &Path,
    manifest: &str,
    limit: u64,
    warn: impl FnOnce(),
) -> io::Result<Option<Vec<u8>>> {
    let mut path = directory.to_owned();
    let mut components = Path::new(manifest).components().peekable();
    while let Some(component) = components.next() {
        path.push(component);
        let metadata = match path.symlink_metadata() {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let expected_type = if components.peek().is_some() {
            metadata.is_dir()
        } else {
            metadata.is_file()
        };
        if !expected_type {
            warn();
            return Ok(None);
        }
    }
    let path = match path.canonicalize() {
        Ok(path) => path,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if !path.starts_with(directory) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "manifest escapes the package directory",
        ));
    }
    if !path.metadata()?.is_file() {
        warn();
        return Ok(None);
    }
    let mut bytes = Vec::new();
    File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("manifest exceeds {limit} bytes"),
        ));
    }
    Ok(Some(bytes))
}

fn candidate_error(src: &SourceRef, message: impl Into<String>) -> CatalogError {
    CatalogError::Candidate {
        retryable: false,
        source: src.id.clone(),
        message: message.into(),
    }
}

#[cfg(test)]
mod tests;
