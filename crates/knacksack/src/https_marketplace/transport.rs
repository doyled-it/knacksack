use std::io::{self, Read};
use std::time::{Duration, Instant};

use ureq::http::{HeaderMap, StatusCode, Uri, header};
use ureq::tls::{RootCerts, TlsConfig};
use ureq::{Agent, Body};

use super::url::{
    authority_with_port, check_characters, check_host, parse_authority, split_absolute,
};
use super::{HttpsError, MAX_BYTES, MarketplaceUrl};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const GLOBAL_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_REDIRECTS: usize = 3;

pub trait Transport {
    fn get(&self, url: &MarketplaceUrl, etag: Option<&str>) -> Result<Response, HttpsError>;
}

#[derive(Debug)]
pub enum Response {
    Body {
        bytes: Vec<u8>,
        etag: Option<String>,
    },
    NotModified,
}

pub struct UreqTransport {
    agent: Agent,
    timeout: Duration,
}

impl UreqTransport {
    pub fn new() -> Self {
        Self::with_timeout(GLOBAL_TIMEOUT)
    }

    fn with_timeout(timeout: Duration) -> Self {
        let tls = TlsConfig::builder()
            .root_certs(RootCerts::PlatformVerifier)
            .build();
        let config = Agent::config_builder()
            .https_only(!cfg!(test))
            .tls_config(tls)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .timeout_global(Some(timeout));
        #[cfg(test)]
        let config = config.proxy(None);
        Self {
            agent: config.build().into(),
            timeout,
        }
    }

    #[cfg(test)]
    pub(super) fn for_test(timeout: Duration) -> Self {
        Self::with_timeout(timeout)
    }

    pub(super) fn request(
        &self,
        url: &str,
        etag: Option<&str>,
        timeout: Duration,
    ) -> Result<ureq::http::Response<Body>, ureq::Error> {
        let mut request = self
            .agent
            .get(url)
            .header(header::ACCEPT, "application/json")
            .header(header::ACCEPT_ENCODING, "identity")
            .header(
                header::USER_AGENT,
                concat!("knacksack/", env!("CARGO_PKG_VERSION")),
            );
        if let Some(etag) = etag {
            request = request.header(header::IF_NONE_MATCH, etag);
        }
        request
            .config()
            .timeout_global(Some(timeout))
            .build()
            .call()
    }

    pub(super) fn exchange(
        &self,
        url: &MarketplaceUrl,
        etag: Option<&str>,
        mut request: impl FnMut(
            &str,
            Option<&str>,
            Duration,
        ) -> Result<ureq::http::Response<Body>, ureq::Error>,
    ) -> Result<Response, HttpsError> {
        let start = Instant::now();
        let mut current = url.key().to_owned();
        let mut remaining_redirects = MAX_REDIRECTS;
        loop {
            let remaining = self.timeout.saturating_sub(start.elapsed());
            if remaining.is_zero() {
                return Err(HttpsError::request(&current, "the exchange timed out"));
            }
            // The validator belongs to the configured URL, not to a redirect target.
            let hop_etag = if remaining_redirects == MAX_REDIRECTS {
                etag
            } else {
                None
            };
            let response = request(&current, hop_etag, remaining)
                .map_err(|error| HttpsError::request(&current, request_error(&error)))?;
            if matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
                if remaining_redirects == 0 {
                    return Err(HttpsError::request(
                        &current,
                        "the server exceeded the limit of 3 redirects",
                    ));
                }
                let location = response
                    .headers()
                    .get(header::LOCATION)
                    .and_then(|value| value.to_str().ok())
                    .ok_or_else(|| {
                        HttpsError::request(&current, "the redirect did not give a valid Location")
                    })?;
                current = redirect_target(&current, location)
                    .map_err(|reason| HttpsError::request(&current, reason))?;
                remaining_redirects -= 1;
                continue;
            }
            let (parts, body) = response.into_parts();
            return match parts.status {
                StatusCode::OK => read_body(&current, &parts.headers, body),
                StatusCode::NOT_MODIFIED if hop_etag.is_some() => Ok(Response::NotModified),
                status => Err(HttpsError::request(
                    &current,
                    format!("received HTTP {}", status.as_u16()),
                )),
            };
        }
    }
}

impl Default for UreqTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl Transport for UreqTransport {
    fn get(&self, url: &MarketplaceUrl, etag: Option<&str>) -> Result<Response, HttpsError> {
        self.exchange(url, etag, |current, etag, timeout| {
            self.request(current, etag, timeout)
        })
    }
}

fn request_error(error: &ureq::Error) -> &'static str {
    match error {
        ureq::Error::Timeout(_) => "the exchange timed out",
        ureq::Error::Io(error) if timed_out(error) => "the exchange timed out",
        ureq::Error::HostNotFound => "the host could not be resolved",
        _ => "the HTTP request failed",
    }
}

fn timed_out(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
    ) || matches!(
        error
            .get_ref()
            .and_then(|error| error.downcast_ref::<ureq::Error>()),
        Some(ureq::Error::Timeout(_))
    )
}

fn read_body(url: &str, headers: &HeaderMap, body: Body) -> Result<Response, HttpsError> {
    if headers
        .get_all(header::CONTENT_ENCODING)
        .iter()
        .any(|value| {
            !value
                .to_str()
                .is_ok_and(|value| value.trim().eq_ignore_ascii_case("identity"))
        })
    {
        return Err(HttpsError::request(
            url,
            "the server sent a Content-Encoding other than identity",
        ));
    }
    let too_large = || HttpsError::request(url, "the body exceeds the 4 MiB limit");
    if body.content_length().is_some_and(|size| size > MAX_BYTES)
        || headers.get_all(header::CONTENT_LENGTH).iter().any(|value| {
            value
                .to_str()
                .ok()
                .and_then(|value| value.parse::<u64>().ok())
                .is_some_and(|size| size > MAX_BYTES)
        })
    {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    body.into_reader()
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| {
            let reason = if timed_out(&error) {
                "the exchange timed out while reading the body"
            } else {
                "the response body could not be read"
            };
            HttpsError::request(url, reason)
        })?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(too_large());
    }

    let invalid = match std::str::from_utf8(&bytes) {
        Ok(text)
            if text
                .strip_prefix('\u{feff}')
                .unwrap_or(text)
                .trim_start()
                .starts_with('{') =>
        {
            None
        }
        Ok(_) => Some("the body does not start with a JSON object"),
        Err(_) => Some("the body is not valid UTF-8"),
    };
    if let Some(reason) = invalid {
        let preview = if url.contains('?') {
            // A server can reflect its query string in an error body.
            String::from("(omitted for a URL with a query)")
        } else {
            snippet(&bytes)
        };
        return Err(HttpsError::request(
            url,
            format!("{reason}. Response preview: {preview}"),
        ));
    }

    let etag = headers
        .get(header::ETAG)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    Ok(Response::Body { bytes, etag })
}

fn snippet(bytes: &[u8]) -> String {
    let mut snippet = String::new();
    for character in String::from_utf8_lossy(&bytes[..bytes.len().min(120)]).chars() {
        let safe = if character.is_control() {
            ' '
        } else {
            character
        };
        if snippet.len() + safe.len_utf8() > 120 {
            break;
        }
        snippet.push(safe);
    }
    snippet
}

pub(super) fn redirect_target(current: &str, location: &str) -> Result<String, String> {
    let (scheme, host, port, path) = resolve_redirect(current, location)?;
    if scheme.eq_ignore_ascii_case("http") {
        return Err(
            "the server attempted to redirect to HTTP. Use an HTTPS redirect target".into(),
        );
    }
    if !scheme.eq_ignore_ascii_case("https") {
        return Err("the redirect target must use HTTPS".into());
    }
    check_host(&host).map_err(|error| error.to_string())?;
    let authority = authority_with_port(&host, port, 443);
    let target = format!("https://{authority}{path}");
    target
        .parse::<Uri>()
        .map_err(|_| "the redirect target is not a valid URL")?;
    Ok(target)
}

/// Resolve a Location. The caller applies its own scheme and destination policy.
pub(crate) fn resolve_redirect(
    current: &str,
    location: &str,
) -> Result<(String, String, Option<u16>, String), String> {
    let location = location.split('#').next().unwrap_or_default();
    check_characters(location).map_err(|error| error.to_string())?;
    let (base, base_query) = split_query(current);
    let (base_scheme, base_authority, base_path) =
        split_absolute(base).map_err(|error| error.to_string())?;
    let (reference, query) = split_query(location);
    let relative = !reference.starts_with("//")
        && !reference
            .split('/')
            .next()
            .unwrap_or_default()
            .contains(':');

    let absolute;
    let merged;
    let (scheme, authority, path, query) = if relative {
        let path = if reference.is_empty() {
            base_path
        } else if reference.starts_with('/') {
            reference
        } else {
            let dir = base_path.rsplit_once('/').map_or("", |(dir, _)| dir);
            merged = format!("{dir}/{reference}");
            &merged
        };
        let query = if reference.is_empty() {
            query.or(base_query)
        } else {
            query
        };
        (base_scheme, base_authority, path, query)
    } else {
        let target = if reference.starts_with("//") {
            absolute = format!("{base_scheme}:{reference}");
            &absolute
        } else {
            reference
        };
        let (scheme, authority, path) =
            split_absolute(target).map_err(|error| error.to_string())?;
        (scheme, authority, path, query)
    };

    let (host, port) = parse_authority(authority).map_err(|error| error.to_string())?;
    let path = if reference.is_empty() {
        path.to_owned()
    } else {
        remove_dot_segments(path)
    };
    let query = query.map_or_else(String::new, |value| format!("?{value}"));
    Ok((
        scheme.to_ascii_lowercase(),
        host,
        port,
        format!("{path}{query}"),
    ))
}

fn split_query(value: &str) -> (&str, Option<&str>) {
    match value.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (value, None),
    }
}

fn remove_dot_segments(path: &str) -> String {
    let mut segments = Vec::new();
    for segment in path[1..].split('/') {
        match segment {
            "." => {}
            ".." => {
                segments.pop();
            }
            _ => segments.push(segment),
        }
    }
    if path.ends_with("/.") || path.ends_with("/..") {
        segments.push("");
    }
    format!("/{}", segments.join("/"))
}
