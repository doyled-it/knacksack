use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

#[derive(Debug, Eq, PartialEq)]
enum Host {
    Exact(String),
    Subdomains(String),
    Address(IpAddr),
    Any,
}

/// A declared proxy destination with a host matcher and optional port.
#[derive(Debug, Eq, PartialEq)]
pub struct HostRule {
    host: Host,
    port: Option<u16>,
    /// Whether the host matcher covers a family of destinations.
    pub broad: bool,
}

impl HostRule {
    /// Parse a destination as a host, wildcard, or IP literal, with an optional port.
    pub fn parse(input: &str) -> Result<Self, String> {
        Self::parse_rule(input).ok_or_else(|| format!("invalid network entry {input:?}"))
    }

    /// Match a requested host and port before DNS resolution.
    pub fn allows(&self, host: &str, port: u16) -> bool {
        if !self.port.map_or(matches!(port, 80 | 443), |p| port == p) {
            return false;
        }
        let host = without_trailing_dot(host);
        if let Some(ip) = address(host) {
            return self.host == Host::Address(ip);
        }
        if !valid_hostname(host) {
            return false;
        }
        match &self.host {
            Host::Exact(expected) => host.eq_ignore_ascii_case(expected),
            Host::Subdomains(suffix) => host
                .to_ascii_lowercase()
                .strip_suffix(suffix)
                .is_some_and(|prefix| prefix.ends_with('.')),
            Host::Address(_) => false,
            Host::Any => true,
        }
    }

    fn parse_rule(input: &str) -> Option<Self> {
        let (host, port) = split_host_port(input)?;
        let host = without_trailing_dot(host);
        let host = if host == "*" {
            Host::Any
        } else if let Some(ip) = address(host) {
            Host::Address(ip)
        } else if let Some(suffix) = host.strip_prefix("*.") {
            if !valid_hostname(suffix) || address(suffix).is_some() {
                return None;
            }
            Host::Subdomains(suffix.to_ascii_lowercase())
        } else if valid_hostname(host) {
            Host::Exact(host.to_ascii_lowercase())
        } else {
            return None;
        };
        let broad = matches!(host, Host::Any | Host::Subdomains(_));
        Some(Self { host, port, broad })
    }

    fn allows_address(&self, host: &str, port: u16, ip: IpAddr) -> bool {
        self.allows(host, port)
            && match &self.host {
                Host::Address(literal) => *literal == ip,
                Host::Exact(literal) if literal == "localhost" => ip.to_canonical().is_loopback(),
                _ => !is_internal_address(ip),
            }
    }
}

/// Parsed destination rules for a policy.
#[derive(Debug)]
pub struct Allowlist(Vec<HostRule>);

impl Allowlist {
    /// Parse all entries, returning the first invalid entry as an error.
    pub fn new(entries: &[String]) -> Result<Self, String> {
        entries
            .iter()
            .map(|entry| HostRule::parse(entry))
            .collect::<Result<_, _>>()
            .map(Self)
    }

    /// Whether any rule permits the requested authority.
    pub fn allows(&self, host: &str, port: u16) -> bool {
        self.0.iter().any(|rule| rule.allows(host, port))
    }

    /// Whether a matching rule also permits the exact address to be dialed.
    pub fn allows_resolved(&self, host: &str, port: u16, ip: IpAddr) -> bool {
        self.0
            .iter()
            .any(|rule| rule.allows_address(host, port, ip))
    }
}

/// Whether the address requires an explicit literal destination rule.
pub fn is_internal_address(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => {
            ip.is_loopback()
                || ip.is_private()
                || ip.is_link_local()
                || ip.is_multicast()
                || matches!(
                    ip.octets(),
                    [0 | 240..=255, ..]
                        | [100, 64..=127, _, _]
                        | [192, 0, 0, _]
                        | [198, 18..=19, _, _]
                )
        }
        IpAddr::V6(ip) => match ip.segments() {
            // NAT64 and 6to4 may reach the IPv4 destination embedded in the address.
            [0x64, 0xff9b, 0, 0, 0, 0, high, low] | [0x2002, high, low, ..] => {
                let [a, b] = high.to_be_bytes();
                let [c, d] = low.to_be_bytes();
                is_internal_address(Ipv4Addr::new(a, b, c, d).into())
            }
            // The local-use NAT64 prefix (RFC 8215) can embed any address, and IPv4-compatible
            // addresses (including :: and ::1) and site-local addresses are internal.
            [0x64, 0xff9b, 1, ..] | [0, 0, 0, 0, 0, 0, ..] | [0xfec0..=0xfeff, ..] => true,
            _ => ip.is_unique_local() || ip.is_unicast_link_local() || ip.is_multicast(),
        },
    }
}

fn split_host_port(input: &str) -> Option<(&str, Option<u16>)> {
    if input.starts_with('[') {
        let end = input.find(']')? + 1;
        let (host, tail) = input.split_at(end);
        return if tail.is_empty() {
            Some((host, None))
        } else {
            Some((host, Some(parse_port(tail.strip_prefix(':')?)?)))
        };
    }
    if address(without_trailing_dot(input)).is_some() {
        return Some((input, None));
    }
    match input.split_once(':') {
        Some((host, port)) => Some((host, Some(parse_port(port)?))),
        None => Some((input, None)),
    }
}

fn parse_port(port: &str) -> Option<u16> {
    if !port.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let port: u16 = port.parse().ok()?;
    (port != 0).then_some(port)
}

fn address(host: &str) -> Option<IpAddr> {
    if let Some(ip) = host.strip_prefix('[').and_then(|ip| ip.strip_suffix(']')) {
        ip.parse::<Ipv6Addr>().ok().map(IpAddr::V6)
    } else {
        host.parse().ok()
    }
}

fn without_trailing_dot(host: &str) -> &str {
    host.strip_suffix('.').unwrap_or(host)
}

pub(super) fn valid_hostname(host: &str) -> bool {
    host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}
