use std::{io, net::IpAddr};

use base64::{Engine, engine::general_purpose::STANDARD};

use super::request::parse_authority;

#[derive(Default)]
pub(in crate::sandbox) struct Upstreams {
    http: Option<String>,
    https: Option<String>,
    all: Option<String>,
    no_proxy: Option<String>,
}

impl Upstreams {
    pub(in crate::sandbox) fn from_vars(mut get: impl FnMut(&str) -> Option<String>) -> Self {
        let mut get_proxy = |name: &str| {
            get(&name.to_ascii_lowercase())
                .filter(|value| !value.is_empty())
                .or_else(|| get(name).filter(|value| !value.is_empty()))
        };
        Self {
            http: get_proxy("HTTP_PROXY"),
            https: get_proxy("HTTPS_PROXY"),
            all: get_proxy("ALL_PROXY"),
            no_proxy: get_proxy("NO_PROXY"),
        }
    }

    pub(super) fn select(&self, host: &str, port: u16, tunnel: bool) -> Option<&str> {
        if self.no_proxy.as_deref().is_some_and(|list| {
            list.split(',')
                .any(|entry| excludes(entry.trim(), host, port))
        }) {
            return None;
        }
        let proxy = if tunnel { &self.https } else { &self.http };
        proxy.as_deref().or(self.all.as_deref())
    }
}

fn excludes(entry: &str, host: &str, port: u16) -> bool {
    if entry == "*" {
        return true;
    }
    let entry = entry.trim_start_matches('.');
    if let (Some((network, prefix)), Some(ip)) = (entry.split_once('/'), ip_address(host)) {
        return prefix_matches(network, prefix, ip);
    }
    if let Some(ip) = ip_address(entry) {
        return ip_address(host) == Some(ip);
    }
    let Some((pattern, pattern_port)) = parse_authority(entry) else {
        return false;
    };
    if pattern_port.is_some_and(|expected| expected != port) {
        return false;
    }
    if let Some(ip) = ip_address(pattern) {
        return ip_address(host) == Some(ip);
    }
    let pattern = pattern.trim_end_matches('.').to_ascii_lowercase();
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    host == pattern
        || host
            .strip_suffix(&pattern)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

fn ip_address(text: &str) -> Option<IpAddr> {
    text.strip_prefix('[')
        .and_then(|text| text.strip_suffix(']'))
        .unwrap_or(text)
        .parse()
        .ok()
}

fn prefix_matches(network: &str, prefix: &str, address: IpAddr) -> bool {
    let Ok(prefix) = prefix.parse::<u32>() else {
        return false;
    };
    match (ip_address(network), address) {
        (Some(IpAddr::V4(network)), IpAddr::V4(address)) if prefix <= 32 => {
            (u32::from(network) ^ u32::from(address)).leading_zeros() >= prefix
        }
        (Some(IpAddr::V6(network)), IpAddr::V6(address)) if prefix <= 128 => {
            (u128::from(network) ^ u128::from(address)).leading_zeros() >= prefix
        }
        _ => false,
    }
}

pub(super) struct Upstream<'a> {
    pub(super) host: &'a str,
    pub(super) port: u16,
    pub(super) authorization: Option<String>,
}

impl<'a> Upstream<'a> {
    pub(super) fn parse(url: &'a str) -> io::Result<Self> {
        let invalid = || io::Error::new(io::ErrorKind::InvalidInput, "invalid HTTP upstream proxy");
        let url = url.trim();
        let authority = if let Some(url) = url.strip_prefix("http://") {
            url
        } else if url.contains("://") {
            return Err(invalid());
        } else {
            url
        };
        let authority = authority.strip_suffix('/').unwrap_or(authority);
        let (authority, authorization) =
            if let Some((credentials, authority)) = authority.rsplit_once('@') {
                let (name, password) = credentials.split_once(':').unwrap_or((credentials, ""));
                let mut credentials = decode_userinfo(name).ok_or_else(invalid)?;
                credentials.push(b':');
                credentials.extend(decode_userinfo(password).ok_or_else(invalid)?);
                (authority, Some(STANDARD.encode(credentials)))
            } else {
                (authority, None)
            };
        let (host, port) = parse_authority(authority).ok_or_else(invalid)?;
        Ok(Self {
            host,
            port: port.unwrap_or(80),
            authorization,
        })
    }
}

fn decode_userinfo(text: &str) -> Option<Vec<u8>> {
    let mut decoded = Vec::new();
    let mut bytes = text.bytes();
    while let Some(byte) = bytes.next() {
        decoded.push(if byte == b'%' {
            let high = char::from(bytes.next()?).to_digit(16)?;
            let low = char::from(bytes.next()?).to_digit(16)?;
            (high * 16 + low) as u8
        } else {
            byte
        });
    }
    Some(decoded)
}
