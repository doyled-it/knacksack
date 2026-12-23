#[cfg(test)]
mod tests {
    use std::{cell::RefCell, collections::VecDeque, time::Duration};

    use super::*;
    use crate::registry_client::{GetRequest, PostRequest, Response, TransportError};

    struct Web {
        replies: RefCell<VecDeque<serde_json::Value>>,
    }

    impl Web {
        fn new(replies: Vec<serde_json::Value>) -> Self {
            Self {
                replies: RefCell::new(replies.into()),
            }
        }
        fn reply(&self) -> Result<Response, TransportError> {
            Ok(Response::Body {
                status: 200,
                bytes: self
                    .replies
                    .borrow_mut()
                    .pop_front()
                    .unwrap()
                    .to_string()
                    .into_bytes(),
                etag: None,
            })
        }
    }

    impl Transport for Web {
        fn get(&self, req: GetRequest<'_>) -> Result<Response, TransportError> {
            assert_eq!(
                req.url,
                "https://tokens.actions.example/oidc?api-version=1&audience=a%26b"
            );
            assert_eq!(req.authorization, Some("Bearer request-canary"));
            assert_eq!(
                req.credential_origin,
                Some("https://tokens.actions.example")
            );
            assert!(!req.follow_redirects);
            self.reply()
        }
        fn post(&self, req: PostRequest<'_>) -> Result<Response, TransportError> {
            assert!(req.url == DEVICE_URL || req.url == TOKEN_URL);
            assert_eq!(req.content_type, "application/x-www-form-urlencoded");
            assert!(
                std::str::from_utf8(req.body)
                    .unwrap()
                    .contains("client_id=fixture")
            );
            self.reply()
        }
    }

    fn config(client_id: Option<&str>) -> RegistryConfig {
        let temp = tempfile::tempdir().unwrap();
        let mut text = String::from(concat!(
            "url = 'https://registry.example.org'\noidc_audience = 'registry-test'\n",
            "root_keys = [{key_id = 'root', public = 'iojj3XQJ8ZX9UtstPLpdcspnCb8dlBIb83SIAbQPb1w='}]\n",
        ));
        if let Some(id) = client_id {
            text.push_str(&format!("oauth_client_id = '{id}'\n"));
        }
        std::fs::write(temp.path().join("registry.toml"), text).unwrap();
        RegistryConfig::load_with(
            &crate::scope::ScopeEnv {
                knacksack_config_dir: Some(temp.path().into()),
                ..Default::default()
            },
            None,
            None,
        )
        .unwrap()
    }

    struct NoNetwork;
    impl Transport for NoNetwork {
        fn get(&self, _: GetRequest<'_>) -> Result<Response, TransportError> {
            panic!("no request is allowed")
        }
        fn post(&self, _: PostRequest<'_>) -> Result<Response, TransportError> {
            panic!("no request is allowed")
        }
    }

    #[test]
    fn oidc_requires_an_audience_before_opening_a_transport() {
        let temp = tempfile::tempdir().unwrap();
        let scope = crate::scope::ScopeEnv {
            knacksack_config_dir: Some(temp.path().into()),
            ..Default::default()
        };
        let config = RegistryConfig::load_with(
            &scope,
            Some("https://staging.example.org"),
            Some("root:iojj3XQJ8ZX9UtstPLpdcspnCb8dlBIb83SIAbQPb1w="),
        )
        .unwrap();
        config.require_trusted_for_write().unwrap();
        let actions = ActionsEnv {
            // Even a test failure must stop before contacting a token endpoint.
            url: Some("https://staging.example.org/oidc".into()),
            token: Some("fixture".into()),
        };
        let error = authenticate_with(
            &config,
            &actions,
            || Ok(NoNetwork),
            |_, _| panic!("no prompt"),
            |_| panic!("no wait"),
        )
        .err()
        .unwrap();
        assert_eq!(error.headline, "no registry OIDC audience is configured");
        assert!(error.help[0].contains("KNACKSACK_REGISTRY_OIDC_AUDIENCE"));
    }

    #[test]
    fn without_an_oauth_client_there_is_no_token_to_send() {
        // Nothing in the environment can stand in for the device flow.
        let error = authenticate_with(
            &config(None),
            &ActionsEnv::default(),
            || Ok(NoNetwork),
            |_, _| panic!("no prompt"),
            |_| panic!("no wait"),
        )
        .err()
        .unwrap();
        assert!(
            error.headline.contains("OAuth client"),
            "{}",
            error.headline
        );
    }

    #[test]
    fn the_token_comes_only_from_the_device_flow_for_the_configured_client() {
        let web = Web::new(vec![
            serde_json::json!({
                "device_code":"private-device-code", "user_code":"ABCD-EFGH",
                "verification_uri":"https://github.com/login/device", "expires_in":120, "interval":5
            }),
            serde_json::json!({"access_token":"device-canary"}),
        ]);
        let proof = authenticate_with(
            &config(Some("fixture")),
            &ActionsEnv::default(),
            || Ok(web),
            |_, _| {},
            |_| {},
        )
        .unwrap();
        assert!(matches!(proof, Proof::Device { ref token, .. } if token == "device-canary"));
    }

    #[test]
    fn only_the_actions_variables_are_read_from_the_environment() {
        // Guard against reading `gh auth`, GITHUB_TOKEN or any other ambient token.
        let source = include_str!("auth.rs");
        let needles = [concat!("var_", "os(\""), concat!("env::", "var(\"")];
        let mut names = Vec::new();
        for needle in needles {
            for part in source.split(needle).skip(1) {
                names.push(part.split('"').next().unwrap().to_owned());
            }
        }
        names.sort();
        assert_eq!(
            names,
            [
                "ACTIONS_ID_TOKEN_REQUEST_TOKEN",
                "ACTIONS_ID_TOKEN_REQUEST_URL"
            ]
        );
    }

    #[test]
    fn requests_an_encoded_oidc_audience_at_the_actions_origin() {
        let web = Web::new(vec![serde_json::json!({"value":"minted-canary"})]);
        let proof = oidc(
            &web,
            "https://tokens.actions.example/oidc?api-version=1",
            "request-canary",
            "a&b",
        )
        .unwrap();
        assert_eq!(
            proof.redact("request-canary minted-canary"),
            "[redacted] [redacted]"
        );
    }

    #[test]
    fn device_polling_honors_pending_slow_down_expiry_and_denial() {
        let prompt = serde_json::json!({
            "device_code":"private-device-code", "user_code":"ABCD-EFGH",
            "verification_uri":"https://github.com/login/device", "expires_in":120, "interval":5
        });
        let web = Web::new(vec![
            prompt.clone(),
            serde_json::json!({"error":"authorization_pending"}),
            serde_json::json!({"error":"slow_down","interval":12}),
            serde_json::json!({"access_token":"device-canary"}),
        ]);
        let mut intervals = Vec::new();
        let proof = device(
            &web,
            "fixture",
            |code, uri| {
                assert_eq!(code, "ABCD-EFGH");
                assert_eq!(uri, "https://github.com/login/device");
            },
            |interval| intervals.push(interval),
        )
        .unwrap();
        assert_eq!(intervals, [5, 5, 12].map(Duration::from_secs));
        assert_eq!(
            proof.redact("device-canary private-device-code"),
            "[redacted] [redacted]"
        );
        for (name, expected) in [
            ("expired_token", "expired"),
            ("token_expired", "expired"),
            ("access_denied", "denied"),
        ] {
            let web = Web::new(vec![
                prompt.clone(),
                serde_json::json!({"error": name, "error_description": "device-canary"}),
            ]);
            let diagnostic = device(&web, "fixture", |_, _| {}, |_| {}).err().unwrap();
            assert!(diagnostic.headline.contains(expected));
            assert!(!format!("{diagnostic:?}").contains("device-canary"));
        }
    }
}
use std::{
    env,
    ffi::OsString,
    fmt::Write,
    thread,
    time::{Duration, Instant},
};

use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::{ExitCode, output::diagnostic::Diagnostic};

use super::{
    GetRequest, PostRequest, RegistryConfig, Response, Transport, UreqTransport,
    transport::parse_url,
};

const GITHUB_ORIGIN: &str = "https://github.com";
const DEVICE_URL: &str = "https://github.com/login/device/code";
const VERIFY_URL: &str = "https://github.com/login/device";
const TOKEN_URL: &str = "https://github.com/login/oauth/access_token";
const AUTH_LIMIT: usize = 64 * 1024;

pub(super) enum Proof {
    Oidc {
        token: String,
        request_token: String,
    },
    Device {
        token: String,
        device_code: String,
    },
}

impl Proof {
    pub(super) fn oidc(token: String, request_token: String) -> Self {
        Self::Oidc {
            token,
            request_token,
        }
    }

    pub(super) fn redact(&self, value: &str) -> String {
        let (token, extra) = match self {
            Self::Oidc {
                token,
                request_token,
            } => (token, request_token),
            Self::Device { token, device_code } => (token, device_code),
        };
        value
            .replace(token, "[redacted]")
            .replace(extra, "[redacted]")
    }
}

/// The only ambient credentials a write command may use: the GitHub Actions
/// OIDC request variables. Nothing else in the environment, and nothing from
/// `gh auth`, is ever read.
#[derive(Default)]
pub(super) struct ActionsEnv {
    url: Option<OsString>,
    token: Option<OsString>,
}

impl ActionsEnv {
    fn from_process() -> Self {
        Self {
            url: env::var_os("ACTIONS_ID_TOKEN_REQUEST_URL"),
            token: env::var_os("ACTIONS_ID_TOKEN_REQUEST_TOKEN"),
        }
    }
}

#[cfg(test)]
thread_local! {
    /// Lets the transcript harness stand in for GitHub's device endpoints.
    pub(super) static GITHUB: std::cell::RefCell<Option<std::rc::Rc<dyn Transport>>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
struct Shared(std::rc::Rc<dyn Transport>);

#[cfg(test)]
impl Transport for Shared {
    fn get(&self, req: GetRequest<'_>) -> Result<Response, super::TransportError> {
        self.0.get(req)
    }

    fn post(&self, req: PostRequest<'_>) -> Result<Response, super::TransportError> {
        self.0.post(req)
    }
}

pub(super) fn authenticate(
    config: &RegistryConfig,
    notify: impl FnMut(&str, &str),
) -> Result<Proof, Diagnostic> {
    #[cfg(test)]
    if let Some(fake) = GITHUB.with(|slot| slot.borrow().clone()) {
        return authenticate_with(
            config,
            &ActionsEnv::from_process(),
            || Ok(Shared(fake)),
            notify,
            |_| {},
        );
    }
    authenticate_with(
        config,
        &ActionsEnv::from_process(),
        || UreqTransport::new(GITHUB_ORIGIN).map_err(|_| failure("invalid GitHub origin")),
        notify,
        thread::sleep,
    )
}

fn authenticate_with<G: Transport>(
    config: &RegistryConfig,
    actions_env: &ActionsEnv,
    github: impl FnOnce() -> Result<G, Diagnostic>,
    notify: impl FnMut(&str, &str),
    sleep: impl FnMut(Duration),
) -> Result<Proof, Diagnostic> {
    let registry = parse_url(config.url(), false).map_err(|_| failure("invalid registry URL"))?;
    match (&actions_env.url, &actions_env.token) {
        (Some(url), Some(token)) => {
            let audience = config
                .oidc_audience
                .as_deref()
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| {
                    failure("no registry OIDC audience is configured").help(format!(
                        "set {} or set oidc_audience in registry.toml for this URL",
                        super::config::OIDC_AUDIENCE_ENV
                    ))
                })?;
            let url = url
                .to_str()
                .ok_or_else(|| failure("invalid Actions OIDC request URL"))?;
            let token = token
                .to_str()
                .ok_or_else(|| failure("invalid Actions OIDC request token"))?;
            let actions =
                parse_url(url, true).map_err(|_| failure("invalid Actions OIDC request URL"))?;
            if actions.host == registry.host {
                return Err(failure(
                    "the Actions OIDC origin must differ from the registry host",
                ));
            }
            let transport = UreqTransport::new(&actions.origin())
                .map_err(|_| failure("invalid Actions OIDC origin"))?;
            oidc(&transport, url, token, audience)
        }
        (None, None) => {
            let id = config.oauth_client_id.as_deref().filter(|id| !id.is_empty()).ok_or_else(|| {
                failure("no registry OAuth client is configured")
                    .help("set oauth_client_id in registry.toml, or run from a GitHub Actions release workflow")
            })?;
            device(&github()?, id, notify, sleep)
        }
        _ => Err(failure("incomplete Actions OIDC environment")
            .help("grant the workflow id-token: write and run the command inside GitHub Actions")),
    }
}

fn oidc(
    transport: &impl Transport,
    url: &str,
    request_token: &str,
    audience: &str,
) -> Result<Proof, Diagnostic> {
    #[derive(Deserialize)]
    struct Token {
        value: String,
    }

    let origin = parse_url(url, true)
        .map_err(|_| failure("invalid Actions OIDC request URL"))?
        .origin();
    check_token(request_token)?;
    let separator = if url.contains('?') { '&' } else { '?' };
    let url = format!("{url}{separator}audience={}", encode(audience));
    let bearer = format!("Bearer {request_token}");
    let mut request = GetRequest::new(&url, AUTH_LIMIT, Instant::now() + Duration::from_secs(30));
    request.authorization = Some(&bearer);
    request.credential_origin = Some(&origin);
    request.follow_redirects = false;
    let token: Token = read(
        transport.get(request).ok(),
        "could not obtain an Actions OIDC token",
    )?;
    check_token(&token.value)?;
    Ok(Proof::oidc(token.value, request_token.to_owned()))
}

#[derive(Deserialize)]
struct DeviceCode {
    device_code: String,
    user_code: String,
    verification_uri: String,
    expires_in: u64,
    interval: Option<u64>,
}

#[derive(Deserialize)]
struct DeviceToken {
    access_token: Option<String>,
    error: Option<String>,
    interval: Option<u64>,
}

fn device(
    transport: &impl Transport,
    client_id: &str,
    mut notify: impl FnMut(&str, &str),
    mut pause: impl FnMut(Duration),
) -> Result<Proof, Diagnostic> {
    let deadline = Instant::now() + Duration::from_secs(30);
    let client_id = format!("client_id={}", encode(client_id));
    let code: DeviceCode = post_form(transport, DEVICE_URL, &client_id, deadline)?;
    check_token(&code.device_code)?;
    if code.verification_uri != VERIFY_URL || !valid_user_code(&code.user_code) {
        return Err(failure(
            "GitHub returned an invalid device activation prompt",
        ));
    }
    let deadline = Instant::now() + Duration::from_secs(code.expires_in.min(3600));
    let body = format!(
        "{client_id}&device_code={}&grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code",
        encode(&code.device_code)
    );
    let mut interval = code.interval.unwrap_or(5).max(1);
    notify(&code.user_code, VERIFY_URL);
    loop {
        let wait = Duration::from_secs(interval);
        if deadline.saturating_duration_since(Instant::now()) <= wait {
            return Err(device_expired());
        }
        pause(wait);
        if Instant::now() >= deadline {
            return Err(device_expired());
        }
        let reply: DeviceToken = post_form(transport, TOKEN_URL, &body, deadline)?;
        match reply.error.as_deref() {
            Some("authorization_pending") => {}
            Some("slow_down") => {
                interval = interval.saturating_add(5).max(reply.interval.unwrap_or(0))
            }
            Some("expired_token" | "token_expired") => return Err(device_expired()),
            Some("access_denied") => return Err(failure("GitHub device authorization was denied")),
            Some(_) => return Err(failure("GitHub refused device authorization")),
            None => {
                let token = reply
                    .access_token
                    .ok_or_else(|| failure("GitHub did not return a device access token"))?;
                check_token(&token)?;
                return Ok(Proof::Device {
                    token,
                    device_code: code.device_code,
                });
            }
        }
    }
}

fn post_form<T: DeserializeOwned>(
    transport: &impl Transport,
    url: &str,
    body: &str,
    deadline: Instant,
) -> Result<T, Diagnostic> {
    let mut request = PostRequest::new(url, body.as_bytes(), AUTH_LIMIT, deadline);
    request.content_type = "application/x-www-form-urlencoded";
    read(
        transport.post(request).ok(),
        "could not complete GitHub device authorization",
    )
}

fn read<T: DeserializeOwned>(response: Option<Response>, message: &str) -> Result<T, Diagnostic> {
    if let Some(Response::Body {
        status: 200, bytes, ..
    }) = response
        && bytes.len() <= AUTH_LIMIT
        && let Ok(value) = serde_json::from_slice(&bytes)
    {
        return Ok(value);
    }
    Err(failure(message))
}

fn valid_user_code(code: &str) -> bool {
    let bytes = code.as_bytes();
    bytes.len() == 9
        && bytes[4] == b'-'
        && bytes[..4]
            .iter()
            .chain(&bytes[5..])
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
}

fn check_token(token: &str) -> Result<(), Diagnostic> {
    if token.is_empty() || !token.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(failure(
            "the authentication provider returned an invalid token",
        ));
    }
    Ok(())
}

fn device_expired() -> Diagnostic {
    failure("GitHub device authorization expired")
        .help("rerun the registry command to request a new code")
}

fn encode(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

fn failure(headline: &str) -> Diagnostic {
    Diagnostic::new(headline, ExitCode::Failure)
}
