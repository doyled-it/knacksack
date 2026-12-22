use std::{
    borrow::Cow,
    fmt::Write as _,
    io::{self, BufRead, BufReader},
    net::{Ipv6Addr, SocketAddr, TcpStream},
    time::{Duration, Instant},
};

use super::{HEAD_LIMIT, valid_hostname};

pub(super) struct Request<'a> {
    method: &'a str,
    pub(super) host: &'a str,
    pub(super) port: u16,
    pub(super) path: Cow<'a, str>,
    authority: &'a str,
    headers: Vec<(&'a str, &'a str)>,
    pub(super) body_bytes: u64,
}

impl<'a> Request<'a> {
    pub(super) fn parse(bytes: &'a [u8]) -> Option<Self> {
        let head = std::str::from_utf8(bytes).ok()?.strip_suffix("\r\n\r\n")?;
        let mut lines = head.split("\r\n");
        let mut first = lines.next()?.split(' ');
        let method = first.next()?;
        let target = first.next()?;
        if !token(method)
            || !target
                .bytes()
                .all(|byte| byte.is_ascii_graphic() && !matches!(byte, b'#' | b'\\'))
            || !matches!(first.next(), Some("HTTP/1.0" | "HTTP/1.1"))
            || first.next().is_some()
        {
            return None;
        }

        let (authority, path) = if method == "CONNECT" {
            (target, Cow::Borrowed(""))
        } else {
            let url = target.strip_prefix("http://")?;
            let (authority, suffix) = url.split_at(url.find(['/', '?']).unwrap_or(url.len()));
            let path = match suffix.as_bytes().first() {
                None => Cow::Borrowed("/"),
                Some(b'?') => Cow::Owned(format!("/{suffix}")),
                _ => Cow::Borrowed(suffix),
            };
            (authority, path)
        };
        let (host, port) = parse_authority(authority)?;
        let port = match method {
            "CONNECT" => port?,
            _ => port.unwrap_or(80),
        };

        let mut headers = Vec::new();
        let mut length = None;
        for line in lines {
            let (name, value) = line.split_once(':')?;
            if !token(name)
                || !value
                    .bytes()
                    .all(|byte| byte == b'\t' || (b' '..=b'~').contains(&byte))
            {
                return None;
            }
            let value = value.trim_matches([' ', '\t']);
            if name.eq_ignore_ascii_case("Transfer-Encoding") {
                return None;
            }
            if name.eq_ignore_ascii_case("Content-Length") {
                if length.is_some()
                    || !value.bytes().all(|byte| byte.is_ascii_digit())
                    || method == "CONNECT"
                {
                    return None;
                }
                length = Some(value.parse().ok()?);
            }
            headers.push((name, value));
        }
        Some(Self {
            method,
            host,
            port,
            path,
            authority,
            headers,
            body_bytes: length.unwrap_or(0),
        })
    }

    pub(super) fn tunnel(&self) -> bool {
        self.method == "CONNECT"
    }

    pub(super) fn authorized(&self, expected: &str) -> bool {
        let mut values = self
            .headers
            .iter()
            .filter(|(name, _)| name.eq_ignore_ascii_case("Proxy-Authorization"));
        let Some((_, value)) = values.next() else {
            return false;
        };
        let Some((scheme, credential)) = value.split_once(' ') else {
            return false;
        };
        if values.next().is_some()
            || !scheme.eq_ignore_ascii_case("Basic")
            || credential.len() != expected.len()
        {
            return false;
        }
        credential
            .bytes()
            .zip(expected.bytes())
            .fold(0, |diff, (left, right)| diff | (left ^ right))
            == 0
    }

    pub(super) fn forward_head(
        &self,
        upstream_target: Option<SocketAddr>,
        authorization: Option<&str>,
    ) -> String {
        let target = match upstream_target {
            Some(address) if self.tunnel() => address.to_string().into(),
            Some(address) => format!("http://{address}{}", self.path).into(),
            None => Cow::Borrowed(self.path.as_ref()),
        };
        let authority = if self.tunnel() {
            target.as_ref()
        } else {
            self.authority
        };
        let mut head = format!("{} {target} HTTP/1.1\r\nHost: {authority}\r\n", self.method);
        if !self.tunnel() {
            head.push_str("Connection: close\r\n");
            for (name, value) in &self.headers {
                if name.eq_ignore_ascii_case("Content-Length") || !self.hop_by_hop(name) {
                    write!(head, "{name}: {value}\r\n").unwrap();
                }
            }
        }
        if let Some(value) = authorization {
            write!(head, "Proxy-Authorization: Basic {value}\r\n").unwrap();
        }
        head.push_str("\r\n");
        head
    }

    fn hop_by_hop(&self, name: &str) -> bool {
        [
            "Host",
            "Connection",
            "Keep-Alive",
            "Proxy-Authorization",
            "Proxy-Authenticate",
            "Proxy-Connection",
            "TE",
            "Trailer",
            "Upgrade",
        ]
        .iter()
        .any(|header| header.eq_ignore_ascii_case(name))
            || self.headers.iter().any(|(header, value)| {
                header.eq_ignore_ascii_case("Connection")
                    && value
                        .split(',')
                        .any(|option| option.trim().eq_ignore_ascii_case(name))
            })
    }
}

pub(super) fn parse_authority(authority: &str) -> Option<(&str, Option<u16>)> {
    let (host, tail) = if let Some(ip) = authority.strip_prefix('[') {
        let end = ip.find(']')?;
        ip[..end].parse::<Ipv6Addr>().ok()?;
        authority.split_at(end + 2)
    } else {
        let (host, tail) = authority.split_at(authority.find(':').unwrap_or(authority.len()));
        if !valid_hostname(host.strip_suffix('.').unwrap_or(host)) {
            return None;
        }
        (host, tail)
    };
    if tail.is_empty() {
        return Some((host, None));
    }
    let digits = tail.strip_prefix(':')?;
    if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let port: u16 = digits.parse().ok()?;
    (port != 0).then_some((host, Some(port)))
}

fn token(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^`_|~".contains(&byte))
}

pub(super) const CLIENT_HEAD_TIMEOUT: Duration = Duration::from_secs(5);

pub(super) fn read_client_head(
    reader: &mut BufReader<TcpStream>,
    deadline: Instant,
) -> io::Result<Vec<u8>> {
    read_head_with(reader, |reader| {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        reader.get_ref().set_read_timeout(Some(remaining))
    })
}

pub(super) fn read_head(reader: &mut impl BufRead) -> io::Result<Vec<u8>> {
    read_head_with(reader, |_| Ok(()))
}

fn read_head_with<R: BufRead>(
    reader: &mut R,
    mut before_read: impl FnMut(&R) -> io::Result<()>,
) -> io::Result<Vec<u8>> {
    let mut head = Vec::new();
    while head.len() < HEAD_LIMIT {
        before_read(reader)?;
        let buffer = reader.fill_buf()?;
        if buffer.is_empty() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let limit = buffer.len().min(HEAD_LIMIT - head.len());
        for (index, byte) in buffer[..limit].iter().enumerate() {
            head.push(*byte);
            if head.ends_with(b"\r\n\r\n") {
                reader.consume(index + 1);
                return Ok(head);
            }
        }
        reader.consume(limit);
    }
    Err(io::ErrorKind::InvalidData.into())
}
