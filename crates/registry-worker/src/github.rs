use std::{
    borrow::Cow,
    cell::RefCell,
    collections::BTreeMap,
    fmt::{self, Write as _},
    time::Duration,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use knacksack_index::registry::Timestamp;
use registry_service::traits::{
    CompareStatus, GhRepo, GhUser, GitHub, Jwks, RepoPermissions, ServiceError, Status,
};
use serde::{Deserialize, de::DeserializeOwned};

const USER_AGENT: &str = "knacksack-registry";
const API_VERSION: &str = "2022-11-28";
const MAX_JSON_BYTES: usize = 4 * 1024 * 1024;
const MAX_TAG_PEELS: usize = 8;
const MAX_ENCODED_REF_BYTES: usize = 512;
const API_TIMEOUT: Duration = Duration::from_secs(10);
const ARCHIVE_TIMEOUT: Duration = Duration::from_secs(60);

pub struct HttpRequest {
    pub method: &'static str,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub body: Option<Vec<u8>>,
    pub timeout: Duration,
}

impl fmt::Debug for HttpRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpRequest")
            .field("method", &self.method)
            .finish_non_exhaustive()
    }
}

pub struct HttpResponse<B> {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: B,
}

impl<B> HttpResponse<B> {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    fn check_status(&self) -> Result<(), ServiceError> {
        match self.status {
            200..=299 => Ok(()),
            404 => Err(ServiceError::new(
                "github_not_found",
                Status::NotFound,
                "GitHub resource not found",
            )),
            429 => Err(rate_limited()),
            403 if self.header("retry-after").is_some()
                || self.header("x-ratelimit-remaining") == Some("0") =>
            {
                Err(rate_limited())
            }
            401 => Err(ServiceError::new(
                "github_unauthorized",
                Status::Unauthorized,
                "GitHub did not accept the credentials",
            )),
            403 => Err(ServiceError::new(
                "github_forbidden",
                Status::Forbidden,
                "GitHub refused access",
            )),
            _ => Err(unavailable()),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TransportError;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BodyError {
    Unavailable,
    LimitExceeded,
}

#[allow(async_fn_in_trait)]
pub trait HttpBody {
    /// Refuse a chunk larger than the remaining budget before copying it.
    async fn next_chunk(&mut self, remaining: usize) -> Result<Option<Vec<u8>>, BodyError>;
}

#[allow(async_fn_in_trait)]
pub trait HttpBackend {
    type Body: HttpBody;

    /// Execute one request and read its body within its timeout, with automatic redirects disabled.
    async fn request(
        &self,
        request: HttpRequest,
    ) -> Result<HttpResponse<Self::Body>, TransportError>;
}

#[derive(Debug, Eq, PartialEq)]
pub struct EndpointError(pub &'static str);

pub struct FetchGitHub<H> {
    http: H,
    api_base: String,
    jwks_url: String,
    archive_origin: String,
    api_token: Option<String>,
    oauth_app: Option<OAuthApp>,
    jwks: RefCell<Option<(Timestamp, Jwks)>>,
    now: Box<dyn Fn() -> Timestamp>,
}

fn wall_time() -> Timestamp {
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    {
        registry_service::traits::Clock::now(&crate::clock::JsClock)
    }
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    {
        let seconds = std::time::UNIX_EPOCH
            .elapsed()
            .unwrap_or_default()
            .as_secs();
        Timestamp::from_unix_seconds(seconds as i64)
            .expect("system clock is outside the supported range")
    }
}

struct OAuthApp {
    client_id: String,
    client_secret: String,
}

impl<H> fmt::Debug for FetchGitHub<H> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FetchGitHub").finish_non_exhaustive()
    }
}

impl<H> FetchGitHub<H> {
    pub fn new(
        http: H,
        api_base: &str,
        jwks_url: &str,
        archive_origin: &str,
    ) -> Result<Self, EndpointError> {
        Self::with_endpoint_scheme(http, api_base, jwks_url, archive_origin, "https://")
    }

    #[cfg(test)]
    fn new_insecure_for_test(
        http: H,
        api_base: &str,
        jwks_url: &str,
        archive_origin: &str,
    ) -> Result<Self, EndpointError> {
        Self::with_endpoint_scheme(http, api_base, jwks_url, archive_origin, "http://")
    }

    fn with_endpoint_scheme(
        http: H,
        api_base: &str,
        jwks_url: &str,
        archive_origin: &str,
        scheme: &str,
    ) -> Result<Self, EndpointError> {
        let archive_origin = archive_origin.trim_end_matches('/');
        for (endpoint, scheme, origin_only, binding) in [
            (api_base, scheme, false, "GITHUB_API_BASE"),
            (jwks_url, scheme, false, "GITHUB_JWKS_URL"),
            (archive_origin, "https://", true, "GITHUB_ARCHIVE_ORIGIN"),
        ] {
            if !valid_endpoint(endpoint, scheme, origin_only) {
                return Err(EndpointError(binding));
            }
        }
        Ok(Self {
            http,
            api_base: api_base.trim_end_matches('/').into(),
            jwks_url: jwks_url.into(),
            archive_origin: archive_origin.into(),
            api_token: None,
            oauth_app: None,
            jwks: RefCell::new(None),
            now: Box::new(wall_time),
        })
    }

    pub fn with_time_source(mut self, now: impl Fn() -> Timestamp + 'static) -> Self {
        self.now = Box::new(now);
        self
    }

    pub fn jwks_age_secs(&self) -> Option<u64> {
        let cache = self.jwks.borrow();
        let (refreshed, _) = cache.as_ref()?;
        Some(
            (self.now)()
                .unix_seconds()
                .saturating_sub(refreshed.unix_seconds())
                .max(0) as u64,
        )
    }

    pub fn with_api_token(mut self, token: impl Into<String>) -> Self {
        self.api_token = Some(token.into());
        self
    }

    pub fn with_oauth_app(
        mut self,
        client_id: impl Into<String>,
        client_secret: impl Into<String>,
    ) -> Self {
        self.oauth_app = Some(OAuthApp {
            client_id: client_id.into(),
            client_secret: client_secret.into(),
        });
        self
    }
}

impl<H: HttpBackend> FetchGitHub<H> {
    pub async fn refresh_jwks(&self) -> Result<(), ServiceError> {
        let response = self
            .request("GET", self.jwks_url.clone(), None, None, API_TIMEOUT)
            .await?;
        let keys: Jwks = json(response).await?;
        if keys.keys.is_empty() {
            return Err(unavailable());
        }
        self.jwks.replace(Some(((self.now)(), keys)));
        Ok(())
    }

    async fn request(
        &self,
        method: &'static str,
        url: String,
        authorization: Option<String>,
        body: Option<Vec<u8>>,
        timeout: Duration,
    ) -> Result<HttpResponse<H::Body>, ServiceError> {
        let mut headers = BTreeMap::from([
            ("User-Agent".into(), USER_AGENT.into()),
            ("Accept".into(), "application/vnd.github+json".into()),
            ("X-GitHub-Api-Version".into(), API_VERSION.into()),
        ]);
        if let Some(authorization) = authorization {
            headers.insert("Authorization".into(), authorization);
        }
        if body.is_some() {
            headers.insert("Content-Type".into(), "application/json".into());
        }
        self.http
            .request(HttpRequest {
                method,
                url,
                headers,
                body,
                timeout,
            })
            .await
            .map_err(|_| unavailable())
    }

    async fn api_get(
        &self,
        path: &str,
        token: Option<&str>,
    ) -> Result<HttpResponse<H::Body>, ServiceError> {
        self.api_get_with_timeout(path, token, API_TIMEOUT).await
    }

    async fn api_get_with_timeout(
        &self,
        path: &str,
        token: Option<&str>,
        timeout: Duration,
    ) -> Result<HttpResponse<H::Body>, ServiceError> {
        let auth = token
            .or(self.api_token.as_deref())
            .map(|token| format!("Bearer {token}"));
        self.request(
            "GET",
            format!("{}{path}", self.api_base),
            auth,
            None,
            timeout,
        )
        .await
    }

    fn archive_location(&self, location: &str) -> bool {
        location
            .strip_prefix(&self.archive_origin)
            .is_some_and(|path| path.starts_with('/'))
            && !location
                .bytes()
                .any(|byte| byte.is_ascii_control() || matches!(byte, b' ' | b'\\'))
    }
}

#[derive(Deserialize)]
struct RepoResponse {
    id: u64,
    owner: Owner,
    default_branch: String,
    #[serde(default)]
    permissions: Permissions,
}

#[derive(Deserialize)]
struct Owner {
    id: u64,
    login: String,
}

#[derive(Default, Deserialize)]
struct Permissions {
    #[serde(default)]
    admin: bool,
    #[serde(default)]
    push: bool,
}

#[derive(Deserialize)]
struct UserResponse {
    id: u64,
    login: String,
    created_at: Timestamp,
}

#[derive(Deserialize)]
struct GitObject {
    #[serde(rename = "type")]
    kind: String,
    sha: String,
}

#[derive(Deserialize)]
struct GitObjectResponse {
    object: GitObject,
}

#[derive(Deserialize)]
struct Comparison {
    status: String,
}

#[derive(Deserialize)]
struct TokenCheck {
    app: TokenApp,
}

#[derive(Deserialize)]
struct TokenApp {
    client_id: String,
}

impl<H: HttpBackend> GitHub for FetchGitHub<H> {
    fn jwks(&self) -> Result<Cow<'_, Jwks>, ServiceError> {
        if self.jwks_age_secs().is_none_or(|age| age > 24 * 60 * 60) {
            return Err(unavailable());
        }
        self.jwks
            .borrow()
            .as_ref()
            .map(|(_, keys)| Cow::Owned(keys.clone()))
            .ok_or_else(unavailable)
    }

    async fn token_app_matches(&self, token: &str) -> bool {
        let Some(app) = &self.oauth_app else {
            return false;
        };
        if !valid_repo_segment(&app.client_id) {
            return false;
        }
        let body = serde_json::to_vec(&serde_json::json!({ "access_token": token }))
            .expect("a token string can be encoded as JSON");
        let basic = STANDARD.encode(format!("{}:{}", app.client_id, app.client_secret));
        let response = self
            .request(
                "POST",
                format!("{}/applications/{}/token", self.api_base, app.client_id),
                Some(format!("Basic {basic}")),
                Some(body),
                API_TIMEOUT,
            )
            .await;
        match response {
            Ok(response) if response.status == 200 => json::<TokenCheck, _>(response)
                .await
                .is_ok_and(|check| check.app.client_id == app.client_id),
            _ => false,
        }
    }

    async fn repo(&self, token: Option<&str>, full_name: &str) -> Result<GhRepo, ServiceError> {
        let path = repo_path(full_name)?;
        let response: RepoResponse = json(self.api_get(&path, token).await?).await?;
        if !valid_owner(&response.owner.login) {
            return Err(unavailable());
        }
        // The repository endpoint supplies the owner's ID and login, while the
        // account endpoint supplies its creation time.
        let owner: UserResponse = json(
            self.api_get(&format!("/users/{}", response.owner.login), token)
                .await?,
        )
        .await?;
        if owner.id != response.owner.id || !owner.login.eq_ignore_ascii_case(&response.owner.login)
        {
            return Err(unavailable());
        }
        Ok(GhRepo {
            id: response.id,
            owner_id: owner.id,
            owner_login: owner.login,
            owner_created_at: owner.created_at,
            default_branch: response.default_branch,
            permissions: RepoPermissions {
                admin: response.permissions.admin,
                push: response.permissions.push,
            },
        })
    }

    async fn user(&self, token: &str) -> Result<GhUser, ServiceError> {
        let user: UserResponse = json(self.api_get("/user", Some(token)).await?).await?;
        Ok(GhUser {
            id: user.id,
            login: user.login,
            created_at: user.created_at,
        })
    }

    async fn resolve_tag(&self, repo: &str, tag: &str) -> Result<String, ServiceError> {
        let repo = repo_path(repo)?;
        let tag = ref_segment(tag)?;
        let mut path = format!("{repo}/git/ref/tags/{tag}");
        for peels in 0..=MAX_TAG_PEELS {
            let reference: GitObjectResponse = json(self.api_get(&path, None).await?).await?;
            let GitObject { kind, sha } = reference.object;
            if !valid_sha(&sha) {
                return Err(unavailable());
            }
            match kind.as_str() {
                "commit" => return Ok(sha),
                "tag" if peels < MAX_TAG_PEELS => path = format!("{repo}/git/tags/{sha}"),
                _ => return Err(unavailable()),
            }
        }
        unreachable!("tag peeling loop always returns at its limit")
    }

    async fn compare(
        &self,
        repo: &str,
        base_branch: &str,
        head_sha: &str,
    ) -> Result<CompareStatus, ServiceError> {
        let repo = repo_path(repo)?;
        let base = ref_segment(base_branch)?;
        let head = sha_segment(head_sha)?;
        let comparison: Comparison = json(
            self.api_get(&format!("{repo}/compare/{base}...{head}"), None)
                .await?,
        )
        .await?;
        match comparison.status.as_str() {
            "identical" => Ok(CompareStatus::Identical),
            "behind" => Ok(CompareStatus::Behind),
            "ahead" => Ok(CompareStatus::Ahead),
            "diverged" => Ok(CompareStatus::Diverged),
            _ => Err(unavailable()),
        }
    }

    async fn tarball(
        &self,
        repo: &str,
        sha: &str,
        max_bytes: usize,
    ) -> Result<Vec<u8>, ServiceError> {
        let repo = repo_path(repo)?;
        let sha = sha_segment(sha)?;
        let mut response = self
            .api_get_with_timeout(&format!("{repo}/tarball/{sha}"), None, ARCHIVE_TIMEOUT)
            .await?;
        if matches!(response.status, 301 | 302 | 303 | 307 | 308) {
            let location = response
                .header("location")
                .filter(|location| self.archive_location(location))
                .ok_or_else(unavailable)?
                .to_owned();
            response = self
                .request("GET", location, None, None, ARCHIVE_TIMEOUT)
                .await?;
        }
        response.check_status()?;
        collect(response.body, max_bytes)
            .await
            .map_err(|error| match error {
                BodyError::LimitExceeded => ServiceError::new(
                    "tarball_size",
                    Status::Unprocessable,
                    "archive exceeds byte limit",
                ),
                BodyError::Unavailable => unavailable(),
            })
    }
}

async fn json<T: DeserializeOwned, B: HttpBody>(
    response: HttpResponse<B>,
) -> Result<T, ServiceError> {
    response.check_status()?;
    let bytes = collect(response.body, MAX_JSON_BYTES)
        .await
        .map_err(|_| unavailable())?;
    serde_json::from_slice(&bytes).map_err(|_| unavailable())
}

async fn collect(mut body: impl HttpBody, limit: usize) -> Result<Vec<u8>, BodyError> {
    let mut bytes = Vec::new();
    while let Some(chunk) = body.next_chunk(limit - bytes.len()).await? {
        if chunk.len() > limit - bytes.len() {
            return Err(BodyError::LimitExceeded);
        }
        bytes.extend(chunk);
    }
    Ok(bytes)
}

pub(crate) fn valid_endpoint(endpoint: &str, scheme: &str, origin_only: bool) -> bool {
    let Some(rest) = endpoint.strip_prefix(scheme) else {
        return false;
    };
    if rest
        .bytes()
        .any(|byte| byte.is_ascii_control() || matches!(byte, b' ' | b'\\' | b'?' | b'#'))
    {
        return false;
    }
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    if origin_only && !path.is_empty() {
        return false;
    }
    let (host, port) = match authority.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (authority, None),
    };
    host.split('.').all(|label| {
        !label.is_empty()
            && label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    }) && port.is_none_or(|port| {
        !port.is_empty()
            && port.bytes().all(|byte| byte.is_ascii_digit())
            && port.parse::<u16>().is_ok()
    })
}

fn valid_owner(owner: &str) -> bool {
    owner.len() <= 39
        && owner
            .split('-')
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_alphanumeric()))
}

fn valid_repo_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment.len() <= 100
        && segment != "."
        && !segment.contains("..")
        && segment
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn repo_path(repo: &str) -> Result<String, ServiceError> {
    let (owner, name) = repo.split_once('/').ok_or_else(invalid_path)?;
    if !valid_owner(owner) || !valid_repo_segment(name) {
        return Err(invalid_path());
    }
    Ok(format!("/repos/{owner}/{name}"))
}

fn ref_segment(reference: &str) -> Result<String, ServiceError> {
    if reference.len() > MAX_ENCODED_REF_BYTES
        || reference == "@"
        || reference.starts_with('-')
        || reference.ends_with('.')
        || reference.contains("..")
        || reference.contains("@{")
        || reference.bytes().any(|byte| {
            byte.is_ascii_control()
                || matches!(byte, b' ' | b'~' | b'^' | b':' | b'?' | b'*' | b'[' | b'\\')
        })
        || reference.split('/').any(|component| {
            component.is_empty() || component.starts_with('.') || component.ends_with(".lock")
        })
    {
        return Err(invalid_path());
    }
    let mut encoded = String::new();
    for byte in reference.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'/') {
            encoded.push(char::from(byte));
        } else {
            write!(encoded, "%{byte:02X}").expect("writing to a string");
        }
        if encoded.len() > MAX_ENCODED_REF_BYTES {
            return Err(invalid_path());
        }
    }
    Ok(encoded)
}

fn valid_sha(sha: &str) -> bool {
    sha.len() == 40
        && sha
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn sha_segment(sha: &str) -> Result<&str, ServiceError> {
    valid_sha(sha).then_some(sha).ok_or_else(invalid_path)
}

fn invalid_path() -> ServiceError {
    ServiceError::new(
        "github_invalid_path",
        Status::BadRequest,
        "Invalid GitHub repository or ref",
    )
}

fn rate_limited() -> ServiceError {
    ServiceError::new(
        "github_rate_limited",
        Status::RateLimited,
        "GitHub rate limit exceeded",
    )
}

fn unavailable() -> ServiceError {
    ServiceError::new(
        "github_unavailable",
        Status::Unavailable,
        "GitHub request failed",
    )
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub use wasm::{WorkerBody, WorkerHttp, bounded_request_body};

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
mod wasm {
    use super::*;
    use worker::{
        AbortSignal, Fetch, Headers, Method, Request, RequestInit, RequestRedirect, ResponseBody,
        js_sys::{Reflect, Uint8Array},
        wasm_bindgen::{JsCast, JsValue},
        wasm_bindgen_futures::{JsFuture, spawn_local},
        web_sys::ReadableStreamDefaultReader,
    };

    #[derive(Clone, Copy, Debug, Default)]
    pub struct WorkerHttp;

    pub struct WorkerBody {
        reader: Option<ReadableStreamDefaultReader>,
        deadline: Option<AbortSignal>,
    }

    impl HttpBackend for WorkerHttp {
        type Body = WorkerBody;

        async fn request(
            &self,
            request: HttpRequest,
        ) -> Result<HttpResponse<WorkerBody>, TransportError> {
            let milliseconds =
                u32::try_from(request.timeout.as_millis()).map_err(|_| TransportError)?;
            let deadline =
                AbortSignal::from(worker::web_sys::AbortSignal::timeout_with_u32(milliseconds));
            let headers = Headers::new();
            for (name, value) in request.headers {
                headers.set(&name, &value).map_err(|_| TransportError)?;
            }
            let mut init = RequestInit::new();
            init.with_method(match request.method {
                "GET" => Method::Get,
                "POST" => Method::Post,
                _ => return Err(TransportError),
            })
            .with_headers(headers)
            .with_redirect(RequestRedirect::Manual);
            if let Some(body) = request.body {
                init.with_body(Some(Uint8Array::from(body.as_slice()).into()));
            }
            let request =
                Request::new_with_init(&request.url, &init).map_err(|_| TransportError)?;
            let response = Fetch::Request(request)
                .send_with_signal(&deadline)
                .await
                .map_err(|_| TransportError)?;
            let reader = match response.body() {
                ResponseBody::Empty => None,
                ResponseBody::Stream(stream) => {
                    Some(stream.get_reader().dyn_into().map_err(|_| TransportError)?)
                }
                ResponseBody::Body(_) => return Err(TransportError),
            };
            Ok(HttpResponse {
                status: response.status_code(),
                headers: response.headers().entries().collect(),
                body: WorkerBody {
                    reader,
                    deadline: Some(deadline),
                },
            })
        }
    }

    pub async fn bounded_request_body(
        request: &Request,
        limit: usize,
    ) -> Result<Vec<u8>, BodyError> {
        let reader = request
            .inner()
            .body()
            .map(|stream| {
                stream
                    .get_reader()
                    .dyn_into()
                    .map_err(|_| BodyError::Unavailable)
            })
            .transpose()?;
        collect(
            WorkerBody {
                reader,
                deadline: None,
            },
            limit,
        )
        .await
    }

    impl HttpBody for WorkerBody {
        async fn next_chunk(&mut self, remaining: usize) -> Result<Option<Vec<u8>>, BodyError> {
            let Some(reader) = &self.reader else {
                return Ok(None);
            };
            if self.deadline.as_ref().is_some_and(AbortSignal::aborted) {
                return Err(BodyError::Unavailable);
            }
            let result = JsFuture::from(reader.read())
                .await
                .map_err(|_| BodyError::Unavailable)?;
            if self.deadline.as_ref().is_some_and(AbortSignal::aborted) {
                return Err(BodyError::Unavailable);
            }
            let field = |key| {
                Reflect::get(&result, &JsValue::from_str(key)).map_err(|_| BodyError::Unavailable)
            };
            if field("done")?.as_bool() == Some(true) {
                reader.release_lock();
                self.reader = None;
                return Ok(None);
            }
            let bytes: Uint8Array = field("value")?
                .dyn_into()
                .map_err(|_| BodyError::Unavailable)?;
            if bytes.length() as usize > remaining {
                return Err(BodyError::LimitExceeded);
            }
            Ok(Some(bytes.to_vec()))
        }
    }

    impl Drop for WorkerBody {
        fn drop(&mut self) {
            if let Some(reader) = self.reader.take() {
                let cancelled = reader.cancel();
                spawn_local(async move {
                    let _ = JsFuture::from(cancelled).await;
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_test_constructor_accepts_insecure_fixture_endpoints() {
        assert!(
            FetchGitHub::new_insecure_for_test(
                (),
                "http://example.org/api",
                "http://example.org/jwks",
                "https://example.org",
            )
            .is_ok()
        );
    }
}
