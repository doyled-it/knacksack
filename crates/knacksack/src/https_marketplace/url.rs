use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr};

use crate::ExitCode;
use crate::output::diagnostic::Diagnostic;

use super::digest;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct MarketplaceUrl(String);

impl MarketplaceUrl {
    pub fn parse(input: &str) -> Result<Self, UrlError> {
        if input.len() > 2048 {
            return Err(UrlError::TooLong);
        }
        check_characters(input)?;
        if input.contains('?') {
            return Err(UrlError::Query);
        }
        if input.contains('#') {
            return Err(UrlError::Fragment);
        }
        let (scheme, authority, path) = split_absolute(input)?;
        let (host, port) = parse_authority(authority)?;
        let default_port = if scheme.eq_ignore_ascii_case("https") {
            check_host(&host)?;
            443
        } else if cfg!(test)
            && scheme.eq_ignore_ascii_case("http")
            && matches!(host.as_str(), "127.0.0.1" | "[::1]")
        {
            80
        } else {
            return Err(UrlError::Scheme);
        };
        Ok(Self(format!(
            "{}://{}{}",
            scheme.to_ascii_lowercase(),
            authority_with_port(&host, port, default_port),
            path
        )))
    }

    pub fn key(&self) -> &str {
        &self.0
    }

    pub fn cache_name(&self) -> String {
        digest(self.0.as_bytes())[..16].to_owned()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UrlError {
    Scheme,
    Credentials,
    Query,
    Fragment,
    InvalidCharacter,
    TooLong,
    MissingHost,
    NonAsciiHost,
    InvalidHost,
    InvalidPort,
    InvalidIpv4,
    PrivateHost,
}

impl fmt::Display for UrlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Scheme => "use an https marketplace URL",
            Self::Credentials => "use an https URL without credentials",
            Self::Query | Self::Fragment => {
                "remove the query string and fragment; put the marketplace at a plain path"
            }
            Self::InvalidCharacter => {
                "remove whitespace, control characters and backslashes from the URL"
            }
            Self::TooLong => "use a marketplace URL of at most 2048 bytes",
            Self::MissingHost => "include a host in the marketplace URL",
            Self::NonAsciiHost => "use the punycode form of the host",
            Self::InvalidHost => {
                "use a DNS host, a dotted IPv4 address or a bracketed IPv6 address"
            }
            Self::InvalidPort => "use a port from 1 to 65535",
            Self::InvalidIpv4 => {
                "write IPv4 addresses as four decimal octets without leading zeros"
            }
            Self::PrivateHost => PRIVATE_HOST_CAUSE,
        })
    }
}

impl std::error::Error for UrlError {}

const PRIVATE_HOST_CAUSE: &str = "the URL host is a private or local destination. Names that resolve to private addresses are not detected";

impl From<UrlError> for Diagnostic {
    fn from(error: UrlError) -> Self {
        let cause = match error {
            UrlError::Scheme => "the marketplace URL must use HTTPS",
            UrlError::Credentials => "the URL authority contains user information",
            UrlError::Query => "the URL contains a query string",
            UrlError::Fragment => "the URL contains a fragment",
            UrlError::InvalidCharacter => "the URL contains a forbidden character",
            UrlError::TooLong => "the URL exceeds the 2048-byte limit",
            UrlError::MissingHost => "the URL is missing a host",
            UrlError::NonAsciiHost => "the host contains non-ASCII characters",
            UrlError::InvalidHost => "the host is malformed",
            UrlError::InvalidPort => "the port is malformed or out of range",
            UrlError::InvalidIpv4 => "the host resembles a non-canonical IPv4 address",
            UrlError::PrivateHost => PRIVATE_HOST_CAUSE,
        };
        let help = if error == UrlError::PrivateHost {
            "use a marketplace hosted at a public address".to_owned()
        } else {
            error.to_string()
        };
        Self::new("invalid HTTPS marketplace URL", ExitCode::Failure)
            .cause(cause)
            .help(help)
    }
}

pub(super) fn check_characters(value: &str) -> Result<(), UrlError> {
    if value
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        return Err(UrlError::InvalidCharacter);
    }
    Ok(())
}

pub(super) fn split_absolute(url: &str) -> Result<(&str, &str, &str), UrlError> {
    let (scheme, rest) = url.split_once("://").ok_or(UrlError::Scheme)?;
    let (authority, path) = rest.find('/').map_or((rest, "/"), |i| rest.split_at(i));
    Ok((scheme, authority, path))
}

pub(super) fn parse_authority(authority: &str) -> Result<(String, Option<u16>), UrlError> {
    if authority.contains('@') {
        return Err(UrlError::Credentials);
    }
    if !authority.is_ascii() {
        return Err(UrlError::NonAsciiHost);
    }
    let (host, port) = if authority.starts_with('[') {
        let end = authority.find(']').ok_or(UrlError::InvalidHost)?;
        authority[1..end]
            .parse::<Ipv6Addr>()
            .map_err(|_| UrlError::InvalidHost)?;
        let suffix = &authority[end + 1..];
        let port = if suffix.is_empty() {
            ""
        } else {
            suffix.strip_prefix(':').ok_or(UrlError::InvalidHost)?
        };
        (&authority[..=end], port)
    } else {
        let (host, port) = authority.split_once(':').unwrap_or((authority, ""));
        if port.contains(':') {
            return Err(UrlError::InvalidHost);
        }
        let host = host.strip_suffix('.').unwrap_or(host);
        if host.is_empty() {
            return Err(UrlError::MissingHost);
        }
        if host.split('.').any(|label| {
            label.is_empty()
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        }) {
            return Err(UrlError::InvalidHost);
        }
        (host, port)
    };
    let port = if port.is_empty() {
        None
    } else {
        if !port.bytes().all(|b| b.is_ascii_digit()) {
            return Err(UrlError::InvalidPort);
        }
        Some(
            port.parse::<u16>()
                .ok()
                .filter(|&n| n != 0)
                .ok_or(UrlError::InvalidPort)?,
        )
    };
    Ok((host.to_ascii_lowercase(), port))
}

pub(super) fn authority_with_port(host: &str, port: Option<u16>, default: u16) -> String {
    match port.filter(|&n| n != default) {
        Some(n) => format!("{host}:{n}"),
        None => host.to_owned(),
    }
}

pub(crate) fn check_host(host: &str) -> Result<(), UrlError> {
    let host = host.to_ascii_lowercase();
    if host == "localhost" || host.ends_with(".localhost") {
        return Err(UrlError::PrivateHost);
    }
    if let Some(ip) = host.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        let ip: Ipv6Addr = ip.parse().map_err(|_| UrlError::InvalidHost)?;
        if let Some(mapped) = ip.to_ipv4_mapped() {
            return check_ipv4(mapped);
        }
        let [a, b, c, ..] = ip.segments();
        let embeds_ipv4 = |v4: Ipv4Addr| check_ipv4(v4).is_err();
        let [.., g, h] = ip.segments();
        let tail = Ipv4Addr::new((g >> 8) as u8, g as u8, (h >> 8) as u8, h as u8);
        if (a == 0 && b == 0 && c == 0 && ip.segments()[3..6] == [0, 0, 0] && embeds_ipv4(tail))
            || (a == 0x64
                && b == 0xff9b
                && ip.segments()[2..6] == [0, 0, 0, 0]
                && embeds_ipv4(tail))
            || (a == 0x2002
                && embeds_ipv4(Ipv4Addr::new(
                    (b >> 8) as u8,
                    b as u8,
                    (c >> 8) as u8,
                    c as u8,
                )))
            || (a & 0xffc0) == 0xfec0
        {
            return Err(UrlError::PrivateHost);
        }
        if ip.is_loopback()
            || ip.is_unspecified()
            || ip.is_unicast_link_local()
            || ip.is_unique_local()
            || ip.is_multicast()
        {
            return Err(UrlError::PrivateHost);
        }
    } else {
        let last = host.rsplit('.').next().unwrap_or_default();
        if last.bytes().all(|b| b.is_ascii_digit()) || last.starts_with("0x") {
            return check_ipv4(host.parse().map_err(|_| UrlError::InvalidIpv4)?);
        }
    }
    Ok(())
}

fn check_ipv4(ip: Ipv4Addr) -> Result<(), UrlError> {
    let [a, b, ..] = ip.octets();
    if ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_link_local()
        || ip.is_private()
        || ip.is_multicast()
        || ip.is_broadcast()
        || (a == 100 && (64..=127).contains(&b))
    {
        return Err(UrlError::PrivateHost);
    }
    Ok(())
}
