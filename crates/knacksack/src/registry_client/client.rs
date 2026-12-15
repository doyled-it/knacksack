use std::{
    cell::RefCell,
    error::Error,
    fmt,
    fs::{self, File},
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

use sha2::{Digest, Sha256};

use crate::{
    ExitCode,
    agents::state::StateEnv,
    names::validate_package_name,
    output::diagnostic::Diagnostic,
    registry::{Meta, PackageFile, PackageKey, RegistryError, ShortNameHint, Snapshot, Timestamp},
    resolve::registry::{RegistryProvider, RegistryProviderError, ShortName},
    scope::ScopeEnv,
    store::{StoreEnv, cache_dir},
};

use super::{
    GetRequest, RegistryConfig, Response, Transport, UreqTransport,
    state::{
        IdentityPin, LockedState, cache_folder, copy_for_preview, create_private_dir, state_folder,
        state_root, write_atomic,
    },
    verify,
};

const KEYS_LIMIT: usize = 64 * 1024;
const META_LIMIT: usize = 64 * 1024;
const SNAPSHOT_LIMIT: usize = 16 * 1024 * 1024;
const PACKAGE_LIMIT: usize = 2 * 1024 * 1024;
/// Each request and each state lock wait gets its own budget, so a long run
/// never starves a later registry read.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
/// A run holds the state lock across several requests, so a second process waits
/// longer than one request.
const LOCK_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_ETAG_BYTES: usize = 8192;

#[derive(Clone, Debug)]
pub struct Verified {
    pub meta: Meta,
    pub snapshot: Arc<Snapshot>,
}

pub enum ClientError {
    Unconfigured(Diagnostic),
    Unreachable(String),
    Invalid(String),
    DigestMismatch(String),
}

impl ClientError {
    pub(super) fn invalid(message: impl AsRef<str>) -> Self {
        Self::Invalid(message.as_ref().to_owned())
    }
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unconfigured(diagnostic) => f.write_str(&diagnostic.headline),
            Self::Unreachable(message) | Self::Invalid(message) | Self::DigestMismatch(message) => {
                f.write_str(message)
            }
        }
    }
}

impl fmt::Debug for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl Error for ClientError {}

impl From<ClientError> for Diagnostic {
    fn from(error: ClientError) -> Self {
        match error {
            ClientError::Unconfigured(diagnostic) => diagnostic,
            ClientError::Unreachable(message) => {
                Diagnostic::new("could not reach the registry", ExitCode::Failure)
                    .cause(message)
                    .help(crate::resolve::registry::UNREACHABLE_HELP)
            }
            error => Diagnostic::new("could not read the registry", ExitCode::Failure)
                .cause(error.to_string())
                .help(
                    "retry in a few minutes, and report it to the registry operator if it persists",
                ),
        }
    }
}

impl From<RegistryError> for ClientError {
    fn from(error: RegistryError) -> Self {
        let message = error.to_string();
        if matches!(error, RegistryError::SnapshotMismatch { .. }) {
            return Self::DigestMismatch(message);
        }
        Self::invalid(message)
    }
}

/// Reads one verified sparse index per invocation. Call refresh to select a new snapshot.
pub struct RegistryClient<T: Transport> {
    config: RegistryConfig,
    transport: T,
    state_directory: PathBuf,
    cache_directory: PathBuf,
    clock: Box<dyn Fn() -> Result<Timestamp, ClientError>>,
    verified: RefCell<Option<Verified>>,
    read_timeout: Duration,
    read_deadline: Option<Instant>,
}

impl RegistryClient<UreqTransport> {
    pub fn from_process() -> Result<Self, Diagnostic> {
        Self::from_process_with_scratch(None)
    }

    /// Preserve configured trust while isolating all writes for a preview.
    pub(crate) fn from_process_with_scratch(scratch: Option<&Path>) -> Result<Self, Diagnostic> {
        let config = RegistryConfig::load(&ScopeEnv::from_process()).map_err(Diagnostic::from)?;
        config.require_configured()?;
        let transport = UreqTransport::new(config.url())
            .map_err(|error| ClientError::invalid(error.to_string()))?;
        // Serial floors and identity pins live in the state folder, which a cache
        // clean never removes. Only transfer hints live in the cache folder.
        let live_state = state_folder(config.url(), &state_root(&StateEnv::from_process())?);
        let (state, cache) = if let Some(scratch) = scratch {
            let state = state_folder(config.url(), &scratch.join("state"));
            copy_for_preview(&live_state, &state).map_err(|error| {
                ClientError::invalid(format!(
                    "could not copy registry state for the dry run: {error}"
                ))
            })?;
            (state, cache_folder(config.url(), &scratch.join("cache")))
        } else {
            let root = cache_dir(&StoreEnv::from_process()).map_err(Diagnostic::from)?;
            (live_state, cache_folder(config.url(), &root))
        };
        Ok(Self::with_clock(
            config, transport, state, cache, system_now,
        ))
    }
}

impl<T: Transport> RegistryClient<T> {
    pub fn new(
        config: RegistryConfig,
        transport: T,
        state_dir: PathBuf,
        cache_dir: PathBuf,
        clock: impl Fn() -> Timestamp + 'static,
    ) -> Self {
        Self::with_clock(config, transport, state_dir, cache_dir, move || Ok(clock()))
    }

    fn with_clock(
        config: RegistryConfig,
        transport: T,
        state_directory: PathBuf,
        cache_directory: PathBuf,
        clock: impl Fn() -> Result<Timestamp, ClientError> + 'static,
    ) -> Self {
        Self {
            config,
            transport,
            state_directory,
            cache_directory,
            clock: Box::new(clock),
            verified: RefCell::new(None),
            read_timeout: REQUEST_TIMEOUT,
            read_deadline: None,
        }
    }

    /// Bound each read, including conditional requests, for installation checks.
    pub(crate) fn with_install_timeout(mut self) -> Self {
        self.read_timeout = Duration::from_secs(10);
        self
    }

    /// Limit all reads and state-lock waits to a single deadline.
    pub(crate) fn with_read_deadline(mut self, deadline: Instant) -> Self {
        self.read_deadline = Some(deadline);
        self
    }

    fn deadline(&self, timeout: Duration) -> Instant {
        let deadline = Instant::now() + timeout;
        self.read_deadline
            .map_or(deadline, |overall| deadline.min(overall))
    }

    pub(super) fn config(&self) -> &RegistryConfig {
        &self.config
    }

    pub(super) fn transport(&self) -> &T {
        &self.transport
    }

    pub fn refresh(&self) -> Result<Verified, ClientError> {
        self.verified.replace(None);
        self.config
            .require_configured()
            .map_err(ClientError::Unconfigured)?;
        let mut entry = self.lock_state()?;
        let now = entry.state.floor_now((self.clock)()?);
        let keys = self.read_verified("v1/keys.json", KEYS_LIMIT, |bytes| {
            verify::keys(bytes, &self.config, &entry.state, now)
        })?;
        let meta = self.read_verified("v1/meta.json", META_LIMIT, |bytes| {
            verify::meta(bytes, &keys, &entry.state, now)
        })?;
        let snapshot = self.read_verified("v1/snapshot.json", SNAPSHOT_LIMIT, |bytes| {
            if format!("sha256:{:x}", Sha256::digest(bytes)) != meta.snapshot_digest.to_string() {
                return Err(ClientError::DigestMismatch(
                    "registry snapshot digest does not match metadata".into(),
                ));
            }
            Ok(Snapshot::parse(verify::text(bytes)?)?)
        })?;
        let high_water = entry
            .state
            .generated_at_high_water
            .map_or(meta.generated_at, |previous| {
                previous.max(meta.generated_at)
            });
        if entry.state.keys_serial != Some(keys.serial)
            || entry.state.meta_serial != Some(meta.serial)
            || entry.state.generated_at_high_water != Some(high_water)
        {
            entry.state.keys_serial = Some(keys.serial);
            entry.state.meta_serial = Some(meta.serial);
            entry.state.generated_at_high_water = Some(high_water);
            self.save_state(&entry)?;
        }
        let verified = Verified {
            meta,
            snapshot: Arc::new(snapshot),
        };
        self.verified.replace(Some(verified.clone()));
        Ok(verified)
    }

    pub fn package_file(&self, key: &PackageKey) -> Result<Option<PackageFile>, ClientError> {
        key.to_string().parse::<PackageKey>()?;
        let verified = self.verified()?;
        let path = package_path(key);
        if !verified.snapshot.contains(&path) {
            return Ok(None);
        }
        let file = self.read_indexed(&verified.snapshot, &path, |text| {
            PackageFile::parse(key, text)
        })?;
        let (owner_id, repo_id) = file.latest_ids();
        self.pin_identity(key, owner_id, repo_id)?;
        Ok(Some(file))
    }

    /// Record an identity first seen in the verified index or a previous lock.
    pub fn pin_identity(
        &self,
        key: &PackageKey,
        owner_id: u64,
        repo_id: u64,
    ) -> Result<(), ClientError> {
        self.config
            .require_configured()
            .map_err(ClientError::Unconfigured)?;
        let mut entry = self.lock_state()?;
        let pin = IdentityPin { owner_id, repo_id };
        let key_name = key.to_string();
        match entry.state.pins.get(&key_name) {
            Some(recorded) if *recorded != pin => Err(ClientError::invalid(format!(
                "registry package {key} changed identity from owner ID {} and repository ID {} to owner ID {owner_id} and repository ID {repo_id}. Check the registry transfer policy",
                recorded.owner_id, recorded.repo_id
            ))),
            Some(_) => Ok(()),
            None => {
                entry.state.pins.insert(key_name, pin);
                self.save_state(&entry)
            }
        }
    }

    pub fn snapshot_package_keys(&self) -> Result<Vec<PackageKey>, ClientError> {
        let verified = self.verified()?;
        verified
            .snapshot
            .paths()
            .filter_map(|path| {
                path.strip_prefix("v1/p/").map(|key| {
                    key.strip_suffix(".jsonl")
                        .ok_or_else(|| {
                            ClientError::invalid(format!("invalid registry package path {path:?}"))
                        })?
                        .parse()
                        .map_err(ClientError::from)
                })
            })
            .collect()
    }

    pub fn short_name_hint(&self, short: &str) -> Result<Option<ShortNameHint>, ClientError> {
        if !validate_package_name(short) {
            return Err(ClientError::invalid(format!(
                "invalid registry short name {short:?}"
            )));
        }
        let verified = self.verified()?;
        let path = format!("v1/s/{short}.json");
        if !verified.snapshot.contains(&path) {
            return Ok(None);
        }
        let hint = self.read_indexed(&verified.snapshot, &path, ShortNameHint::parse)?;
        if hint.short != short {
            return Err(ClientError::invalid(format!(
                "registry hint {path:?} names a different short name"
            )));
        }
        for key in &hint.candidates {
            if !verified.snapshot.contains(&package_path(key)) {
                return Err(ClientError::invalid(format!(
                    "registry hint for {short} names {key}, which is missing from its snapshot"
                )));
            }
        }
        Ok(Some(hint))
    }

    pub fn effective_now(&self) -> Result<Timestamp, ClientError> {
        Ok(self.verified()?.meta.generated_at)
    }

    pub fn cooling_days(&self) -> Result<u32, ClientError> {
        Ok(self
            .verified()?
            .meta
            .cooling_days
            .max(self.config.cooling_days))
    }

    fn verified(&self) -> Result<Verified, ClientError> {
        let existing = self.verified.borrow().clone();
        existing.map_or_else(|| self.refresh(), Ok)
    }

    fn lock_state(&self) -> Result<LockedState, ClientError> {
        LockedState::open(&self.state_directory, self.deadline(LOCK_TIMEOUT)).map_err(|error| {
            ClientError::invalid(format!(
                "could not read registry state at {}: {error}",
                self.state_directory.display()
            ))
        })
    }

    fn save_state(&self, entry: &LockedState) -> Result<(), ClientError> {
        entry.save().map_err(|error| {
            ClientError::invalid(format!(
                "could not save registry state at {}: {error}",
                self.state_directory.display()
            ))
        })
    }

    fn read_indexed<R>(
        &self,
        snapshot: &Snapshot,
        path: &str,
        parse: impl Fn(&str) -> Result<R, RegistryError>,
    ) -> Result<R, ClientError> {
        self.read_verified(path, PACKAGE_LIMIT, |bytes| {
            snapshot.check_file(path, bytes)?;
            Ok(parse(verify::text(bytes)?)?)
        })
        .map_err(|error| match error {
            // Name the file, because the parser only knows the line.
            ClientError::Invalid(message) => ClientError::invalid(format!("{path}: {message}")),
            other => other,
        })
    }

    fn read_verified<R>(
        &self,
        path: &str,
        limit: usize,
        verify: impl Fn(&[u8]) -> Result<R, ClientError>,
    ) -> Result<R, ClientError> {
        let cache = self
            .cache_directory
            .join(format!("http-{:x}", Sha256::digest(path)));
        let cached = read_cached(&cache, limit);
        let url = format!("{}/{path}", self.config.url());
        let mut req = GetRequest::new(&url, limit, self.deadline(self.read_timeout));
        req.timeout = req.timeout.min(self.read_timeout);
        req.if_none_match = cached.as_ref().map(|(etag, _)| etag.as_str());
        let first = self.get(req, path)?;
        match first {
            Response::NotModified => {
                if let Some((_, bytes)) = cached
                    && let Ok(verified) = verify(&bytes)
                {
                    return Ok(verified);
                }
            }
            Response::Body { bytes, etag, .. } => match verify(&bytes) {
                Ok(value) => {
                    save_cached(&cache, etag.as_deref(), &bytes);
                    return Ok(value);
                }
                Err(ClientError::DigestMismatch(_)) => {}
                Err(error) => return Err(error),
            },
        }
        let mut unconditional = GetRequest::new(&url, limit, self.deadline(self.read_timeout));
        unconditional.timeout = unconditional.timeout.min(self.read_timeout);
        match self.get(unconditional, path)? {
            Response::Body { bytes, etag, .. } => {
                let value = verify(&bytes)?;
                save_cached(&cache, etag.as_deref(), &bytes);
                Ok(value)
            }
            Response::NotModified => Err(ClientError::invalid(format!(
                "registry returned HTTP 304 for unconditional read of {path}"
            ))),
        }
    }

    fn get(&self, req: GetRequest<'_>, path: &str) -> Result<Response, ClientError> {
        if Instant::now() >= req.deadline {
            return Err(ClientError::Unreachable(
                "the registry client timed out".into(),
            ));
        }
        let limit = req.max_bytes;
        let response = self.transport.get(req).map_err(|error| {
            ClientError::Unreachable(format!("could not fetch registry file {path}: {error}"))
        })?;
        if let Response::Body { status, bytes, .. } = &response {
            if matches!(*status, 408 | 429) || (500..600).contains(status) {
                return Err(ClientError::Unreachable(format!(
                    "registry file {path} returned HTTP {status}"
                )));
            }
            if *status != 200 {
                return Err(ClientError::invalid(format!(
                    "registry file {path} returned HTTP {status}"
                )));
            }
            if bytes.len() > limit {
                return Err(ClientError::invalid(format!(
                    "registry file {path} exceeds the {limit}-byte limit"
                )));
            }
        }
        Ok(response)
    }
}

impl<T: Transport> RegistryProvider for RegistryClient<T> {
    fn refresh(&self) -> Result<(), RegistryProviderError> {
        RegistryClient::refresh(self)
            .map(|_| ())
            .map_err(|error| match error {
                ClientError::Unreachable(message) => RegistryProviderError::Unreachable(message),
                error => RegistryProviderError::Unavailable(error.to_string()),
            })
    }

    fn package(&self, key: &PackageKey) -> Result<Option<PackageFile>, RegistryProviderError> {
        self.package_file(key).map_err(|error| match error {
            ClientError::Unconfigured(_) => RegistryProviderError::NoRegistry(key.clone()),
            ClientError::Unreachable(message) => RegistryProviderError::Unreachable(message),
            error => RegistryProviderError::Unavailable(error.to_string()),
        })
    }

    fn short_name(&self, name: &str) -> Result<Option<ShortName>, RegistryProviderError> {
        let read = || -> Result<ShortName, ClientError> {
            let candidates = self
                .short_name_hint(name)?
                .map_or_else(Vec::new, |hint| hint.candidates);
            Ok(ShortName {
                candidates,
                effective_now: self.effective_now()?,
                cooling_days: self.cooling_days()?,
            })
        };
        read().map(Some).map_err(|error| match error {
            ClientError::Unreachable(message) => RegistryProviderError::Unreachable(message),
            error => RegistryProviderError::Unavailable(error.to_string()),
        })
    }
}

fn package_path(key: &PackageKey) -> String {
    format!("v1/p/{key}.jsonl")
}

fn valid_etag(etag: &str) -> bool {
    let opaque = etag.strip_prefix("W/").unwrap_or(etag);
    etag.len() <= MAX_ETAG_BYTES
        && opaque
            .strip_prefix('"')
            .and_then(|value| value.strip_suffix('"'))
            .is_some_and(|value| value.bytes().all(|byte| matches!(byte, b'!' | b'#'..=b'~')))
}

fn read_cached(path: &Path, limit: usize) -> Option<(String, Vec<u8>)> {
    if !fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let mut reader = BufReader::new(File::open(path).ok()?);
    let mut line = String::new();
    (&mut reader)
        .take((MAX_ETAG_BYTES + 1) as u64)
        .read_line(&mut line)
        .ok()?;
    let etag = line.strip_suffix('\n').filter(|etag| valid_etag(etag))?;
    let mut bytes = Vec::new();
    reader
        .take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= limit).then(|| (etag.to_owned(), bytes))
}

fn save_cached(path: &Path, etag: Option<&str>, bytes: &[u8]) {
    if let Some(etag) = etag.filter(|value| valid_etag(value)) {
        let mut entry = Vec::with_capacity(etag.len() + 1 + bytes.len());
        entry.extend_from_slice(etag.as_bytes());
        entry.push(b'\n');
        entry.extend_from_slice(bytes);
        // The cache is a transfer hint, so a failed write only costs a download.
        if path
            .parent()
            .is_some_and(|parent| create_private_dir(parent).is_ok())
        {
            let _ = write_atomic(path, &entry);
        }
    } else {
        let _ = fs::remove_file(path);
    }
}

fn system_now() -> Result<Timestamp, ClientError> {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_secs()).ok())
        .and_then(Timestamp::from_unix_seconds)
        .ok_or_else(|| {
            ClientError::invalid("system time is outside the supported registry clock range")
        })
}
