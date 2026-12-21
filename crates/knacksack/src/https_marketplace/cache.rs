use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use super::{Fetched, HttpsError, MAX_BYTES, MarketplaceUrl, Origin, checksum};
use crate::fs_lock::FileLock;

#[derive(Deserialize, Serialize)]
struct Meta {
    url: String,
    sha256: String,
    etag: Option<String>,
}

pub(super) struct Cached {
    meta: Meta,
    bytes: Vec<u8>,
}

impl Cached {
    pub fn sha256(&self) -> &str {
        &self.meta.sha256
    }

    pub fn etag(&self) -> Option<&str> {
        self.meta.etag.as_deref()
    }

    pub fn into_fetched(self, origin: Origin) -> Fetched {
        Fetched {
            key: self.meta.url,
            bytes: self.bytes,
            sha256: self.meta.sha256,
            origin,
        }
    }
}

pub(super) struct Entry<'a> {
    directory: PathBuf,
    url: &'a MarketplaceUrl,
    _lock: FileLock,
}

impl<'a> Entry<'a> {
    pub fn open(root: &Path, url: &'a MarketplaceUrl) -> Result<Self, HttpsError> {
        let directory = root.join("marketplaces/v1").join(url.cache_name());
        fs::create_dir_all(&directory).map_err(|error| cache_error(&directory, error))?;
        let lock_path = directory.join(".lock");
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&lock_path)
            .map_err(|error| cache_error(&lock_path, error))?;
        lock.lock()
            .map_err(|error| cache_error(&lock_path, error))?;
        Ok(Self {
            directory,
            url,
            _lock: FileLock::from_locked(lock),
        })
    }

    pub fn manifest_path(&self) -> PathBuf {
        self.directory.join("manifest.json")
    }

    pub fn read(&self) -> Option<Cached> {
        let manifest = self.manifest_path();
        let cached = self.load(&manifest);
        if cached.is_none() {
            let _ = fs::remove_file(manifest);
        }
        cached
    }

    fn load(&self, manifest: &Path) -> Option<Cached> {
        let bytes = read_bounded(manifest, MAX_BYTES).ok()?;
        let actual = checksum(&bytes);
        let meta_bytes = read_bounded(&self.directory.join("meta.json"), MAX_BYTES).ok()?;
        let meta: Meta = serde_json::from_slice(&meta_bytes).ok()?;
        (meta.url == self.url.key() && meta.sha256 == actual).then_some(Cached { meta, bytes })
    }

    pub fn write(
        &self,
        bytes: &[u8],
        sha256: &str,
        etag: Option<String>,
    ) -> Result<(), HttpsError> {
        let meta_path = self.directory.join("meta.json");
        let meta = Meta {
            url: self.url.key().to_owned(),
            sha256: sha256.to_owned(),
            etag,
        };
        let meta =
            serde_json::to_vec(&meta).map_err(|error| cache_error(&meta_path, error.into()))?;
        let path = self.manifest_path();
        if let Some(previous) = self.load(&path)
            && previous.sha256() != sha256
        {
            let previous_path = self.directory.join("previous-manifest.json");
            write_atomic(&self.directory, &previous_path, &previous.bytes)
                .map_err(|error| cache_error(&previous_path, error))?;
        }
        write_atomic(&self.directory, &path, bytes).map_err(|error| cache_error(&path, error))?;
        write_atomic(&self.directory, &meta_path, &meta)
            .map_err(|error| cache_error(&meta_path, error))
    }

    pub fn previous(&self, expected: &str) -> Option<Vec<u8>> {
        let bytes = read_bounded(&self.directory.join("previous-manifest.json"), MAX_BYTES).ok()?;
        (checksum(&bytes) == expected).then_some(bytes)
    }
}

fn cache_error(path: &Path, error: io::Error) -> HttpsError {
    HttpsError::Cache {
        path: path.to_owned(),
        error,
    }
}

pub(super) fn seed_preview(
    live: &Path,
    scratch: &Path,
    url: &MarketplaceUrl,
) -> Result<(), HttpsError> {
    let source = live.join("marketplaces/v1").join(url.cache_name());
    if !source.is_dir() {
        return Ok(());
    }
    let target = Entry::open(scratch, url)?;
    for name in ["manifest.json", "meta.json", "previous-manifest.json"] {
        if let Ok(bytes) = read_bounded(&source.join(name), MAX_BYTES) {
            let path = target.directory.join(name);
            write_atomic(&target.directory, &path, &bytes)
                .map_err(|error| cache_error(&path, error))?;
        }
    }
    Ok(())
}

fn read_bounded(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "expected a regular cache file",
        ));
    }
    let mut bytes = Vec::new();
    File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "cache file exceeds its size limit",
        ));
    }
    Ok(bytes)
}

fn write_atomic(directory: &Path, path: &Path, bytes: &[u8]) -> io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);

    let (temporary, mut file) = loop {
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let temporary = directory.join(format!(".marketplace-{}-{number}.tmp", std::process::id()));
        match File::create_new(&temporary) {
            Ok(file) => break (temporary, file),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    };
    let result = file.write_all(bytes);
    drop(file);
    let result = result.and_then(|()| replace(&temporary, path));
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

fn replace(temporary: &Path, path: &Path) -> io::Result<()> {
    let result = fs::rename(temporary, path);
    #[cfg(windows)]
    if result.is_err() && path.is_file() {
        fs::remove_file(path)?;
        return fs::rename(temporary, path);
    }
    result
}
