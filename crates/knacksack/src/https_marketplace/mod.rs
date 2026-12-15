//! Fetches and caches raw marketplace manifests from HTTPS.

mod cache;
mod diff;
mod restrict;
pub(crate) mod transport;
pub(crate) mod url;

#[cfg(test)]
mod tests;

use std::fmt;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::ExitCode;
use crate::output::diagnostic::Diagnostic;

use cache::Entry;
pub use diff::{ChangedPlugin, PluginDiff, PluginRef, diff_plugins};
pub use restrict::restrict_to_https_sources;
pub use transport::{Response, Transport, UreqTransport};
pub use url::{MarketplaceUrl, UrlError};

const MAX_BYTES: u64 = 4 * 1024 * 1024;

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn checksum(bytes: &[u8]) -> String {
    format!("sha256:{}", digest(bytes))
}

pub struct Reader<T: Transport> {
    cache_root: PathBuf,
    transport: T,
}

pub trait HttpsMarketplaceReader {
    fn read(&self, url: &MarketplaceUrl, expected: Option<&str>) -> Result<Fetched, HttpsError>;

    /// Revalidate a cached body during an explicit update.
    fn refresh(
        &self,
        url: &MarketplaceUrl,
        _expected: Option<&str>,
    ) -> Result<Fetched, HttpsError> {
        self.read(url, None)
    }
}

impl<T: Transport> HttpsMarketplaceReader for Reader<T> {
    fn read(&self, url: &MarketplaceUrl, expected: Option<&str>) -> Result<Fetched, HttpsError> {
        Self::read(self, url, expected)
    }

    fn refresh(&self, url: &MarketplaceUrl, expected: Option<&str>) -> Result<Fetched, HttpsError> {
        self.read_with_policy(url, expected, true)
    }
}

#[derive(Debug)]
pub struct Fetched {
    pub key: String,
    pub bytes: Vec<u8>,
    pub sha256: String,
    pub origin: Origin,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Origin {
    Cache,
    Network,
}

pub struct ChangedBody {
    pub fetched: Fetched,
    pub previous: Option<Vec<u8>>,
    pub etag: Option<String>,
}

impl fmt::Debug for ChangedBody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChangedBody").finish_non_exhaustive()
    }
}

/// Prime the cache with bytes from a known snapshot for offline locked reads.
/// Returns the checksum that must match the marketplace record in the lock.
pub fn prime_cache(root: &Path, url: &MarketplaceUrl, bytes: &[u8]) -> Result<String, HttpsError> {
    if bytes.len() as u64 > MAX_BYTES {
        return Err(HttpsError::request(
            url.key(),
            "marketplace body exceeds 4 MiB",
        ));
    }
    let checksum = checksum(bytes);
    Entry::open(root, url)?.write(bytes, &checksum, None)?;
    Ok(checksum)
}

pub(crate) fn cache_changed_body(
    root: &Path,
    url: &MarketplaceUrl,
    body: ChangedBody,
) -> Result<(), HttpsError> {
    Entry::open(root, url)?.write(&body.fetched.bytes, &body.fetched.sha256, body.etag)
}

/// Seed a preview with bounded cache files. The reader verifies their contents on use.
pub(crate) fn seed_preview_cache(
    live: &Path,
    scratch: &Path,
    url: &MarketplaceUrl,
) -> Result<(), HttpsError> {
    cache::seed_preview(live, scratch, url)
}

impl<T: Transport> Reader<T> {
    pub fn new(cache_root: PathBuf, transport: T) -> Self {
        Self {
            cache_root,
            transport,
        }
    }

    pub fn read(
        &self,
        url: &MarketplaceUrl,
        expected: Option<&str>,
    ) -> Result<Fetched, HttpsError> {
        self.read_with_policy(url, expected, false)
    }

    fn read_with_policy(
        &self,
        url: &MarketplaceUrl,
        expected: Option<&str>,
        refresh: bool,
    ) -> Result<Fetched, HttpsError> {
        let entry = Entry::open(&self.cache_root, url)?;
        let cached = match entry.read() {
            Some(cached) if !refresh && Some(cached.sha256()) == expected => {
                return Ok(cached.into_fetched(Origin::Cache));
            }
            cached => cached,
        };

        let conditional = (refresh || expected.is_none())
            .then(|| cached.as_ref().and_then(|cached| cached.etag()))
            .flatten();
        let get = |etag| {
            self.transport
                .get(url, etag)
                .map_err(|error| HttpsError::Network {
                    url: url.key().to_owned(),
                    cache: entry.manifest_path(),
                    error: Box::new(error),
                })
        };
        let mut response = get(conditional)?;
        if matches!(response, Response::NotModified) && conditional.is_some() {
            // Confirm the bytes still match what the conditional request validated.
            if let (Some(before), Some(after)) = (&cached, entry.read())
                && before.sha256() == after.sha256()
                && before.etag() == after.etag()
            {
                let etag = after.etag().map(str::to_owned);
                return compare_expected(
                    url,
                    &entry,
                    expected,
                    after.into_fetched(Origin::Cache),
                    None,
                    etag,
                );
            }
            response = get(None)?;
        }

        let Response::Body { bytes, etag } = response else {
            return Err(HttpsError::Network {
                url: url.key().to_owned(),
                cache: entry.manifest_path(),
                error: Box::new(HttpsError::request(
                    url.key(),
                    "received HTTP 304 without sending an etag",
                )),
            });
        };
        let fetched = Fetched {
            key: url.key().to_owned(),
            sha256: checksum(&bytes),
            bytes,
            origin: Origin::Network,
        };
        let previous = cached
            .filter(|cached| Some(cached.sha256()) == expected)
            .map(|cached| cached.into_fetched(Origin::Cache).bytes);
        let fetched = compare_expected(url, &entry, expected, fetched, previous, etag.clone())?;
        entry.write(&fetched.bytes, &fetched.sha256, etag)?;
        Ok(fetched)
    }
}

fn compare_expected(
    url: &MarketplaceUrl,
    entry: &Entry<'_>,
    expected: Option<&str>,
    fetched: Fetched,
    previous: Option<Vec<u8>>,
    etag: Option<String>,
) -> Result<Fetched, HttpsError> {
    if let Some(expected) = expected
        && expected != fetched.sha256
    {
        return Err(HttpsError::Changed {
            url: url.key().to_owned(),
            expected: expected.to_owned(),
            actual: fetched.sha256.clone(),
            body: Box::new(ChangedBody {
                fetched,
                previous: previous.or_else(|| entry.previous(expected)),
                etag,
            }),
        });
    }
    Ok(fetched)
}

#[derive(Debug)]
pub enum HttpsError {
    Changed {
        url: String,
        expected: String,
        actual: String,
        body: Box<ChangedBody>,
    },
    Request {
        url: String,
        reason: String,
    },
    Network {
        url: String,
        cache: PathBuf,
        error: Box<HttpsError>,
    },
    Cache {
        path: PathBuf,
        error: std::io::Error,
    },
}

impl HttpsError {
    pub fn is_locked_drift(&self) -> bool {
        matches!(self, Self::Changed { .. })
    }

    pub fn request(url: &str, reason: impl Into<String>) -> Self {
        Self::Request {
            url: url.split('?').next().unwrap_or_default().to_owned(),
            reason: reason.into(),
        }
    }
}

impl fmt::Display for HttpsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Changed {
                url,
                expected,
                actual,
                ..
            } => {
                write!(f, "{url} was locked to {expected} but now has {actual}")
            }
            Self::Request { url, reason } => write!(f, "{url}: {reason}"),
            Self::Network { cache, error, .. } => {
                write!(f, "{error} (cache file {})", cache.display())
            }
            Self::Cache { path, error } => write!(f, "{}: {error}", path.display()),
        }
    }
}

impl std::error::Error for HttpsError {}

impl From<HttpsError> for Diagnostic {
    fn from(error: HttpsError) -> Self {
        let (headline, help) = match &error {
            HttpsError::Changed { .. } => (
                "marketplace content changed since it was locked",
                "run `ks lock` to accept the new content",
            ),
            HttpsError::Request { .. } | HttpsError::Network { .. } => (
                "could not fetch the HTTPS marketplace",
                "check the marketplace URL and network connection, then retry",
            ),
            HttpsError::Cache { .. } => (
                "could not write the HTTPS marketplace cache",
                "check that the cache directory is writable, then retry",
            ),
        };
        let diagnostic = Self::new(headline, ExitCode::Failure).cause(error.to_string());
        let diagnostic = match error {
            HttpsError::Network { url, .. } => diagnostic.cause(format!("marketplace URL {url}")),
            _ => diagnostic,
        };
        diagnostic.help(help)
    }
}
