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
        git.read_file_dependencies(src, Some(rel), |manifest, limit| {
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
        })
    }

    fn directory<'a>(&self, src: &'a SourceRef) -> Result<(&'a str, PathBuf), CatalogError> {
        let rel = src
            .id
            .as_str()
            .strip_prefix("path+")
            .ok_or_else(|| candidate_error(src, "expected a path source"))?;
        let base = self.base_dir.canonicalize().map_err(|error| {
            candidate_error(src, format!("cannot open the manifest directory: {error}"))
        })?;
        let directory = base.join(rel).canonicalize().map_err(|error| {
            candidate_error(src, format!("cannot open path package directory: {error}"))
        })?;
        if !directory.starts_with(&base) {
            return Err(candidate_error(
                src,
                "path package directory escapes the manifest directory",
            ));
        }
        if !directory.is_dir() {
            return Err(candidate_error(src, "path package is not a directory"));
        }
        Ok((rel, directory))
    }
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
