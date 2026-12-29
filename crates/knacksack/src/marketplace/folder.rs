//! Read a marketplace from its working tree.

use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Component, Path, PathBuf},
};

use sha2::{Digest, Sha256};

use super::{MANIFESTS, MAX_BYTES};
use crate::{
    ExitCode,
    lock::{Lock, LockedPackage, LockedPathMarketplace},
    manifest::absolute_marketplace_path,
    output::diagnostic::Diagnostic,
    source::SourceId,
};

pub(crate) struct FolderManifest {
    pub record: LockedPathMarketplace,
    pub file: &'static str,
    pub bytes: Vec<u8>,
}

pub(crate) fn directory(base: &Path, declared: &str) -> Result<PathBuf, Diagnostic> {
    read_directory(base, declared).map_err(Diagnostic::from)
}

pub(crate) struct DirectoryError {
    pub(crate) missing: bool,
    diagnostic: Diagnostic,
}

impl From<DirectoryError> for Diagnostic {
    fn from(error: DirectoryError) -> Self {
        error.diagnostic
    }
}

fn read_directory(base: &Path, declared: &str) -> Result<PathBuf, DirectoryError> {
    let error = |missing, cause: String| DirectoryError {
        missing,
        diagnostic: Diagnostic::new("cannot read the marketplace folder", ExitCode::Failure)
            .cause(cause)
            .help("check it out there or remove the marketplace from ks.toml"),
    };
    let path = Path::new(declared);
    let manifest = base.join("ks.toml");
    let location = || format!("{declared}, declared in {}", manifest.display());
    if absolute_marketplace_path(declared) && !path.is_absolute() {
        return Err(error(
            false,
            format!(
                "the marketplace folder path {} is not absolute on this system",
                location()
            ),
        ));
    }
    let directory = base.join(path).canonicalize().map_err(|reason| {
        let missing = reason.kind() == io::ErrorKind::NotFound;
        error(
            missing,
            if missing {
                format!(
                    "the marketplace folder {declared} does not exist, declared in {}",
                    manifest.display()
                )
            } else {
                format!(
                    "cannot open the marketplace folder {}: {reason}",
                    location()
                )
            },
        )
    })?;
    if !directory.is_dir() {
        return Err(error(
            false,
            format!("the marketplace folder {} must be a directory", location()),
        ));
    }
    Ok(directory)
}

pub(crate) fn locked_record<'a>(
    lock: &'a Lock,
    package: &LockedPackage,
) -> Option<&'a LockedPathMarketplace> {
    let via = package.via.as_deref()?;
    lock.path_marketplaces.iter().find(|record| {
        SourceId::marketplace_path(&record.path).is_ok_and(|identity| identity.as_str() == via)
    })
}

pub(crate) fn check_locked_directories(base: &Path, lock: &Lock) -> Result<(), DirectoryError> {
    for record in &lock.path_marketplaces {
        read_directory(base, &record.path)?;
    }
    Ok(())
}

pub(crate) fn read(base: &Path, declared: &str) -> Result<FolderManifest, Diagnostic> {
    let directory = directory(base, declared)?;
    let error = |cause| {
        Diagnostic::new(
            "cannot read the folder marketplace manifest",
            ExitCode::Failure,
        )
        .cause(cause)
        .help("check the marketplace folder and its catalog")
    };
    for file in MANIFESTS {
        let bytes = (|| {
            let path = checked_path(&directory, file, false)?;
            let mut bytes = Vec::new();
            File::open(path)?
                .take(MAX_BYTES + 1)
                .read_to_end(&mut bytes)?;
            if bytes.len() as u64 > MAX_BYTES {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "the manifest exceeds the 4 MiB size limit",
                ));
            }
            Ok(bytes)
        })();
        match bytes {
            Ok(bytes) => {
                let checksum = format!("sha256:{:x}", Sha256::digest(&bytes))
                    .parse()
                    .expect("SHA-256 digest has canonical format");
                return Ok(FolderManifest {
                    record: LockedPathMarketplace {
                        path: declared.into(),
                        checksum,
                    },
                    file,
                    bytes,
                });
            }
            Err(reason) if reason.kind() == io::ErrorKind::NotFound => {}
            Err(reason) => return Err(error(format!("{declared}/{file}: {reason}"))),
        }
    }
    Err(error(format!(
        "the folder {declared} contains neither {} nor {}",
        MANIFESTS[0], MANIFESTS[1]
    )))
}

pub(crate) fn plugin_subdir<'a>(folder: &SourceId, source: &'a SourceId) -> Option<&'a str> {
    let folder = folder.as_str().strip_prefix("path+")?;
    let path = source.as_str().strip_prefix("path+")?;
    if path == folder {
        return Some(".");
    }
    let subdir = if folder == "." {
        path
    } else if folder.ends_with('/') {
        path.strip_prefix(folder)?
    } else {
        path.strip_prefix(folder)?.strip_prefix('/')?
    };
    // Disallow a second root or parent prefix even when a crafted lock shares
    // the folder's string prefix.
    (!subdir.contains(':')
        && !subdir.chars().any(super::invalid_path_character)
        && SourceId::path(subdir)
            .ok()?
            .as_str()
            .strip_prefix("path+")?
            == subdir)
        .then_some(subdir)
}

pub(crate) fn package_directory(
    base: &Path,
    folder: &str,
    source: &SourceId,
) -> Result<PathBuf, String> {
    let identity = SourceId::marketplace_path(folder).map_err(|error| error.to_string())?;
    let relative = plugin_subdir(&identity, source)
        .ok_or_else(|| "path package escapes the marketplace folder".to_owned())?;
    let directory = directory(base, folder).map_err(|error| error.causes.join(". "))?;
    checked_path(&directory, relative, true).map_err(|error| error.to_string())
}

fn checked_path(root: &Path, subdir: &str, directory: bool) -> io::Result<PathBuf> {
    let invalid = |message| io::Error::new(io::ErrorKind::InvalidData, message);
    if subdir == "." && directory {
        return Ok(root.to_owned());
    }
    let mut path = root.to_owned();
    let mut components = Path::new(subdir).components().peekable();
    while let Some(component) = components.next() {
        let Component::Normal(name) = component else {
            return Err(invalid("path escapes the marketplace folder"));
        };
        path.push(name);
        let kind = fs::symlink_metadata(&path)?.file_type();
        if kind.is_symlink() {
            return Err(invalid(
                "symlinks are not allowed inside a folder marketplace",
            ));
        }
        if if directory || components.peek().is_some() {
            !kind.is_dir()
        } else {
            !kind.is_file()
        } {
            return Err(invalid("marketplace path has the wrong file type"));
        }
    }
    let path = path.canonicalize()?;
    if !path.starts_with(root) {
        return Err(invalid("path escapes the marketplace folder"));
    }
    Ok(path)
}
