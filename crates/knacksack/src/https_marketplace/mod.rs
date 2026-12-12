//! Fetches and caches raw marketplace manifests from HTTPS.

mod cache;
mod diff;
mod restrict;
pub(crate) mod transport;
pub(crate) mod url;

#[cfg(test)]
mod tests;

use std::fmt;
use std::path::PathBuf;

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
        let entry = Entry::open(&self.cache_root, url)?;
        let cached = match entry.read() {
            Some(cached) if Some(cached.sha256()) == expected => {
                return Ok(cached.into_fetched(Origin::Cache));
            }
            cached => cached,
        };

        let conditional = match (expected, &cached) {
            (None, Some(cached)) => cached.etag(),
            _ => None,
        };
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
                return Ok(after.into_fetched(Origin::Cache));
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
        let sha256 = checksum(&bytes);
        if let Some(expected) = expected
            && expected != sha256
        {
            return Err(HttpsError::Changed {
                url: url.key().to_owned(),
                expected: expected.to_owned(),
                actual: sha256,
            });
        }
        entry.write(&bytes, &sha256, etag)?;
        Ok(Fetched {
            key: url.key().to_owned(),
            bytes,
            sha256,
            origin: Origin::Network,
        })
    }
}

#[derive(Debug)]
pub enum HttpsError {
    Changed {
        url: String,
        expected: String,
        actual: String,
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
                "run `ks update <marketplace>` to accept the new content",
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
