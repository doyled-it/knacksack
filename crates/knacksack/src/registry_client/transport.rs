use std::{
    error::Error,
    fmt,
    io::Read,
    time::{Duration, Instant},
};

use ureq::{
    Agent, Body,
    http::{HeaderMap, StatusCode, Uri, header},
    tls::{RootCerts, TlsConfig},
};

use crate::https_marketplace::{
    transport::resolve_redirect,
    url::{authority_with_port, check_characters, parse_authority, split_absolute},
};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_REDIRECTS: usize = 3;

pub trait Transport {
    fn get(&self, req: GetRequest<'_>) -> Result<Response, TransportError>;
    fn post(&self, req: PostRequest<'_>) -> Result<Response, TransportError>;
}

pub struct GetRequest<'a> {
    pub url: &'a str,
    pub if_none_match: Option<&'a str>,
    pub authorization: Option<&'a str>,
    pub github_token: Option<&'a str>,
    pub credential_origin: Option<&'a str>,
    pub follow_redirects: bool,
    pub max_bytes: usize,
    pub timeout: Duration,
    pub deadline: Instant,
}

impl<'a> GetRequest<'a> {
    pub fn new(url: &'a str, max_bytes: usize, deadline: Instant) -> Self {
        Self {
            url,
            if_none_match: None,
            authorization: None,
            github_token: None,
            credential_origin: None,
            follow_redirects: true,
            max_bytes,
            timeout: REQUEST_TIMEOUT,
            deadline,
        }
    }
}

pub struct PostRequest<'a> {
    pub url: &'a str,
    pub body: &'a [u8],
    pub authorization: Option<&'a str>,
    pub github_token: Option<&'a str>,
    pub credential_origin: Option<&'a str>,
    pub content_type: &'static str,
    pub max_bytes: usize,
    pub timeout: Duration,
    pub deadline: Instant,
}

impl<'a> PostRequest<'a> {
    pub fn new(url: &'a str, body: &'a [u8], max_bytes: usize, deadline: Instant) -> Self {
        Self {
            url,
            body,
            authorization: None,
            github_token: None,
            credential_origin: None,
            content_type: "application/json",
            max_bytes,
            timeout: REQUEST_TIMEOUT,
            deadline,
        }
    }
}

#[derive(Debug)]
pub enum Response {
    Body {
        status: u16,
        bytes: Vec<u8>,
        etag: Option<String>,
    },
    NotModified,
}

#[derive(Debug)]
pub struct TransportError(String);

impl TransportError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Error for TransportError {}

pub struct UreqTransport {
    agent: Agent,
    origin: Destination,
}

impl UreqTransport {
    pub fn new(registry_url: &str) -> Result<Self, TransportError> {
        let origin = parse_url(registry_url, false)?;
        let tls = TlsConfig::builder()
            .root_certs(RootCerts::PlatformVerifier)
            .build();
        let config = Agent::config_builder()
            .https_only(!cfg!(test))
            .tls_config(tls)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(10)));
        #[cfg(test)]
        let config = config.proxy(None);
        Ok(Self {
            agent: config.build().into(),
            origin,
        })
    }

    fn initial_target(&self, url: &str) -> Result<Destination, TransportError> {
        let target = parse_url(url, true)?;
        if self.origin.host != target.host
            || self.origin.scheme != target.scheme
            || self.origin.port() != target.port()
        {
            return Err(TransportError::new(
                "request must stay on the configured registry host and port",
            ));
        }
        Ok(target)
    }

    fn redirect(&self, url: &str, headers: &HeaderMap) -> Result<Destination, TransportError> {
        let location = headers
            .get(header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .ok_or_else(|| TransportError::new("missing or invalid redirect Location"))?;
        let (scheme, host, port, path) = resolve_redirect(url, location)
            .map_err(|_| TransportError::new("invalid registry redirect target"))?;
        let target = Destination::new(scheme, host, port, path)?;
        if target.host != self.origin.host {
            return Err(TransportError::new(
                "redirect must stay on the configured registry host",
            ));
        }
        if target.port() != self.origin.port() {
            return Err(TransportError::new(
                "redirect must stay on the configured registry port",
            ));
        }
        if target.scheme != self.origin.scheme {
            return Err(TransportError::new(
                "redirect must preserve the registry URL scheme",
            ));
        }
        Ok(target)
    }
}

impl Transport for UreqTransport {
    fn get(&self, req: GetRequest<'_>) -> Result<Response, TransportError> {
        let mut target = self.initial_target(req.url)?;
        target.check_credentials(req.authorization, req.github_token, req.credential_origin)?;
        let deadline = request_deadline(req.timeout, req.deadline);
        for hop in 0..=MAX_REDIRECTS {
            let url = target.url();
            let mut request = self
                .agent
                .get(&url)
                .header(header::ACCEPT, "application/json")
                .header(header::ACCEPT_ENCODING, "identity")
                .header(
                    header::USER_AGENT,
                    concat!("knacksack/", env!("CARGO_PKG_VERSION")),
                );
            if hop == 0 {
                if let Some(etag) = req.if_none_match {
                    request = request.header(header::IF_NONE_MATCH, etag);
                }
                if let Some(value) = req.authorization {
                    request = request.header(header::AUTHORIZATION, value);
                }
                if let Some(value) = req.github_token {
                    request = request.header("X-GitHub-Token", value);
                }
            }
            let response = request
                .config()
                .timeout_global(Some(remaining(deadline)?))
                .build()
                .call()
                .map_err(request_error)?;
            check_encoding(response.headers())?;
            if matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
                if !req.follow_redirects {
                    return Err(TransportError::new(
                        "this request does not follow redirects",
                    ));
                }
                if hop == MAX_REDIRECTS {
                    return Err(TransportError::new(
                        "the registry exceeded the limit of 3 redirects",
                    ));
                }
                target = self.redirect(&url, response.headers())?;
                continue;
            }
            if response.status() == StatusCode::NOT_MODIFIED {
                return if hop == 0 && req.if_none_match.is_some() {
                    Ok(Response::NotModified)
                } else {
                    Err(TransportError::new(
                        "received HTTP 304 without a conditional request",
                    ))
                };
            }
            return read_response(response, req.max_bytes);
        }
        unreachable!("the redirect loop returns at its limit");
    }

    fn post(&self, req: PostRequest<'_>) -> Result<Response, TransportError> {
        let target = self.initial_target(req.url)?;
        target.check_credentials(req.authorization, req.github_token, req.credential_origin)?;
        let deadline = request_deadline(req.timeout, req.deadline);
        let mut request = self
            .agent
            .post(target.url())
            .header(header::ACCEPT, "application/json")
            .header(header::CONTENT_TYPE, req.content_type)
            .header(header::ACCEPT_ENCODING, "identity")
            .header(
                header::USER_AGENT,
                concat!("knacksack/", env!("CARGO_PKG_VERSION")),
            );
        if let Some(value) = req.authorization {
            request = request.header(header::AUTHORIZATION, value);
        }
        if let Some(value) = req.github_token {
            request = request.header("X-GitHub-Token", value);
        }
        let response = request
            .config()
            .timeout_global(Some(remaining(deadline)?))
            .build()
            .send(req.body)
            .map_err(request_error)?;
        if response.status().is_redirection() {
            return Err(TransportError::new(
                "registry POST does not follow redirects",
            ));
        }
        check_encoding(response.headers())?;
        read_response(response, req.max_bytes)
    }
}

pub(super) struct Destination {
    pub scheme: String,
    pub host: String,
    port: Option<u16>,
    pub path: String,
}

impl Destination {
    fn new(
        scheme: String,
        host: String,
        port: Option<u16>,
        path: String,
    ) -> Result<Self, TransportError> {
        if !(scheme == "https"
            || cfg!(test) && scheme == "http" && matches!(host.as_str(), "127.0.0.1" | "[::1]"))
        {
            return Err(TransportError::new("the registry URL must use HTTPS"));
        }
        let destination = Self {
            scheme,
            host,
            port,
            path,
        };
        destination
            .url()
            .parse::<Uri>()
            .map_err(|_| TransportError::new("invalid registry URL"))?;
        Ok(destination)
    }

    fn default_port(&self) -> u16 {
        if self.scheme == "https" { 443 } else { 80 }
    }

    fn port(&self) -> u16 {
        self.port.unwrap_or_else(|| self.default_port())
    }

    pub fn authority(&self) -> String {
        authority_with_port(&self.host, self.port, self.default_port())
    }

    pub fn origin(&self) -> String {
        format!("{}://{}", self.scheme, self.authority())
    }

    fn check_credentials(
        &self,
        authorization: Option<&str>,
        github_token: Option<&str>,
        allowed: Option<&str>,
    ) -> Result<(), TransportError> {
        if (authorization.is_some() || github_token.is_some())
            && allowed != Some(self.origin().as_str())
        {
            return Err(TransportError::new(
                "credentials are restricted to their configured origin",
            ));
        }
        Ok(())
    }

    fn url(&self) -> String {
        format!("{}://{}{}", self.scheme, self.authority(), self.path)
    }
}

pub(super) fn parse_url(url: &str, allow_query: bool) -> Result<Destination, TransportError> {
    let invalid = || TransportError::new("invalid registry URL");
    check_characters(url).map_err(|_| invalid())?;
    if url.contains('#') || (!allow_query && url.contains('?')) {
        return Err(invalid());
    }
    let (scheme, authority, path) = split_absolute(url).map_err(|_| invalid())?;
    let (host, port) = parse_authority(authority).map_err(|_| invalid())?;
    Destination::new(scheme.to_ascii_lowercase(), host, port, path.to_owned())
}

fn request_deadline(timeout: Duration, overall: Instant) -> Instant {
    Instant::now()
        .checked_add(timeout)
        .map_or(overall, |deadline| deadline.min(overall))
}

fn remaining(deadline: Instant) -> Result<Duration, TransportError> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(TransportError::new("the registry request timed out"));
    }
    Ok(remaining)
}

fn request_error(error: ureq::Error) -> TransportError {
    // Transport errors may include request URLs or header values.
    TransportError::new(match error {
        ureq::Error::Timeout(_) => "the registry request timed out",
        ureq::Error::HostNotFound => "the registry host could not be resolved",
        _ => "the registry HTTP request failed",
    })
}

fn check_encoding(headers: &HeaderMap) -> Result<(), TransportError> {
    if headers
        .get_all(header::CONTENT_ENCODING)
        .iter()
        .any(|encoding| {
            !encoding
                .to_str()
                .is_ok_and(|value| value.trim().eq_ignore_ascii_case("identity"))
        })
    {
        return Err(TransportError::new(
            "the registry sent a Content-Encoding other than identity",
        ));
    }
    Ok(())
}

fn read_response(
    response: ureq::http::Response<Body>,
    max_bytes: usize,
) -> Result<Response, TransportError> {
    let (parts, body) = response.into_parts();
    let limit = max_bytes as u64;
    let too_large = || {
        TransportError::new(format!(
            "the registry response exceeds the {limit}-byte limit"
        ))
    };
    if body.content_length().is_some_and(|length| length > limit) {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    body.into_reader()
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| TransportError::new("could not read the registry response body"))?;
    if bytes.len() > max_bytes {
        return Err(too_large());
    }
    let etag = parts
        .headers
        .get(header::ETAG)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    Ok(Response::Body {
        status: parts.status.as_u16(),
        bytes,
        etag,
    })
}
