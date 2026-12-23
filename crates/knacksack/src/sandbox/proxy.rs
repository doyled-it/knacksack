use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufReader, Read, Write},
    net::{Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use base64::{Engine, engine::general_purpose::STANDARD};

use crate::output::sanitize;

use super::hosts::{Allowlist, valid_hostname};

mod request;
mod upstream;
use request::{Request, read_client_head, read_head};
use upstream::Upstream;
pub(super) use upstream::Upstreams;

#[cfg(test)]
mod tests;

const HEAD_LIMIT: usize = 16 * 1024;
use super::DENIAL_LOG_LIMIT as LOG_LIMIT;
const MAX_CONNECTIONS: usize = 64;
const TIMEOUT: Duration = Duration::from_secs(30);

pub(super) struct Proxy {
    port: u16,
    token: String,
    stopped: Arc<AtomicBool>,
    listener: Option<JoinHandle<()>>,
}

impl Proxy {
    pub(super) fn start(
        allowlist: Allowlist,
        part: &str,
        log_dir: &Path,
        upstream: Upstreams,
    ) -> io::Result<Self> {
        let mut random = [0; 16];
        File::open("/dev/urandom")?.read_exact(&mut random)?;
        let token = random.iter().map(|byte| format!("{byte:02x}")).collect();
        Self::listen(allowlist, part, log_dir, token, upstream)
    }

    fn listen(
        allowlist: Allowlist,
        part: &str,
        log_dir: &Path,
        token: String,
        upstream: Upstreams,
    ) -> io::Result<Self> {
        let (listener, ipv6_reservation) = bind_proxy_port()?;
        let port = listener.local_addr()?.port();
        let proxy = Arc::new(ConnectionPolicy {
            allowlist,
            part: part.to_owned(),
            log_dir: log_dir.to_owned(),
            authorization: STANDARD.encode(format!("ks:{token}")),
            upstream,
        });
        let stopped = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&stopped);
        let listener = thread::Builder::new().spawn(move || {
            let _ipv6_reservation = ipv6_reservation;
            listen(listener, &proxy, &stop);
        })?;
        Ok(Self {
            port,
            token,
            stopped,
            listener: Some(listener),
        })
    }

    pub(super) fn port(&self) -> u16 {
        self.port
    }

    pub(super) fn token(&self) -> &str {
        &self.token
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.stopped.store(true, Relaxed);
        if let Some(listener) = self.listener.take() {
            let address = SocketAddr::from((Ipv4Addr::LOCALHOST, self.port));
            // If the wake fails, do not hold up the launcher while it exits.
            if TcpStream::connect_timeout(&address, Duration::from_secs(1)).is_ok() {
                let _ = listener.join();
            }
        }
    }
}

fn bind_proxy_port() -> io::Result<(TcpListener, TcpListener)> {
    // Seatbelt's localhost rule covers both loopback families. Keep the IPv6
    // port reserved for the lifetime of the IPv4 proxy.
    for _ in 0..16 {
        let ipv4 = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = ipv4.local_addr()?.port();
        match TcpListener::bind((Ipv6Addr::LOCALHOST, port)) {
            Ok(ipv6) => return Ok((ipv4, ipv6)),
            Err(error) if error.kind() == io::ErrorKind::AddrInUse => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AddrInUse,
        "cannot reserve the proxy port on both loopback addresses",
    ))
}

fn listen(listener: TcpListener, policy: &Arc<ConnectionPolicy>, stop: &AtomicBool) {
    let active = Arc::new(AtomicUsize::new(0));
    while !stop.load(Relaxed) {
        match listener.accept() {
            Ok(_) if stop.load(Relaxed) => break,
            Ok((stream, _)) if active.load(Relaxed) < MAX_CONNECTIONS => {
                active.fetch_add(1, Relaxed);
                let slot = ConnectionSlot(Arc::clone(&active));
                let policy = Arc::clone(policy);
                let head_deadline = Instant::now() + request::CLIENT_HEAD_TIMEOUT;
                let _ = thread::Builder::new().spawn(move || {
                    let _slot = slot;
                    let _ = policy.serve(stream, head_deadline, resolve);
                });
            }
            Ok((mut stream, _)) => {
                // A caller that does not read the reply must not block accept.
                if stream.set_nonblocking(true).is_ok() {
                    let _ = stream.write_all(
                        b"HTTP/1.1 503 Service Unavailable\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
                    );
                    let _ = stream.shutdown(Shutdown::Write);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
}

struct ConnectionSlot(Arc<AtomicUsize>);

impl Drop for ConnectionSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Relaxed);
    }
}

struct ConnectionPolicy {
    allowlist: Allowlist,
    part: String,
    log_dir: PathBuf,
    authorization: String,
    upstream: Upstreams,
}

impl ConnectionPolicy {
    fn serve(
        &self,
        client: TcpStream,
        head_deadline: Instant,
        resolve_destination: impl FnOnce(&str, u16) -> io::Result<Vec<SocketAddr>>,
    ) -> io::Result<()> {
        set_timeouts(&client)?;
        let mut client = BufReader::new(client);
        let head = match read_client_head(&mut client, head_deadline) {
            Ok(head) => head,
            Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                return reply(
                    client.get_mut(),
                    "431 Request Header Fields Too Large",
                    "",
                    "",
                );
            }
            Err(error) => return Err(error),
        };
        client.get_ref().set_read_timeout(Some(TIMEOUT))?;
        let Some(request) = Request::parse(&head) else {
            return reply(client.get_mut(), "400 Bad Request", "", "");
        };
        if !request.authorized(&self.authorization) {
            return reply(
                client.get_mut(),
                "407 Proxy Authentication Required",
                "Proxy-Authenticate: Basic realm=\"knacksack\"\r\n",
                "",
            );
        }
        if !self.allowlist.allows(request.host, request.port) {
            return self.deny(client.get_mut(), &request, Denial::Undeclared);
        }
        let route = self
            .upstream
            .select(request.host, request.port, request.tunnel());
        let upstream = match route.map(Upstream::parse).transpose() {
            Ok(upstream) => upstream,
            Err(_) => return reply(client.get_mut(), "502 Bad Gateway", "", ""),
        };
        let addresses = match resolve_destination(request.host, request.port) {
            Ok(mut addresses) => {
                let original_len = addresses.len();
                addresses.retain(|address| {
                    self.allowlist
                        .allows_resolved(request.host, request.port, address.ip())
                });
                if (upstream.is_some() && addresses.len() != original_len)
                    || (upstream.is_none() && original_len != 0 && addresses.is_empty())
                {
                    return self.deny(client.get_mut(), &request, Denial::LocalAddress);
                }
                addresses
            }
            // Corporate DNS may exist only at the configured upstream.
            Err(_) if upstream.is_some() => Vec::new(),
            Err(_) => return reply(client.get_mut(), "502 Bad Gateway", "", ""),
        };
        let Ok(remote) = Self::connect(&request, upstream.as_ref(), &addresses) else {
            return reply(client.get_mut(), "502 Bad Gateway", "", "");
        };
        if request.tunnel() {
            client
                .get_mut()
                .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")?;
        }
        let body_bytes = (!request.tunnel()).then_some(request.body_bytes);
        relay(client, remote, body_bytes)
    }

    fn connect(
        request: &Request<'_>,
        upstream: Option<&Upstream<'_>>,
        addresses: &[SocketAddr],
    ) -> io::Result<BufReader<TcpStream>> {
        let mut remote = if let Some(upstream) = upstream {
            connect(resolve(upstream.host, upstream.port)?.into_iter())?
        } else {
            connect(addresses.iter().copied())?
        };
        let mut remote = if let Some(upstream) = upstream {
            // The configured upstream resolves the original authority.
            remote.write_all(
                request
                    .forward_head(true, upstream.authorization.as_deref())
                    .as_bytes(),
            )?;
            BufReader::new(remote)
        } else {
            if !request.tunnel() {
                remote.write_all(request.forward_head(false, None).as_bytes())?;
            }
            return Ok(BufReader::new(remote));
        };
        if request.tunnel() {
            let response = read_head(&mut remote)?;
            let line = response
                .split(|byte| *byte == b'\r')
                .next()
                .unwrap_or_default();
            if !matches!(
                line.split(|byte| *byte == b' ').nth(1),
                Some([b'2', b'0'..=b'9', b'0'..=b'9'])
            ) {
                return Err(io::Error::other("upstream refused the tunnel"));
            }
        }
        Ok(remote)
    }

    fn deny(
        &self,
        client: &mut TcpStream,
        request: &Request<'_>,
        denial: Denial,
    ) -> io::Result<()> {
        let _ = record_denial(&self.log_dir, &self.part, request.host, request.port);
        let host = sanitize::text(request.host);
        let port = request.port;
        let reason = match denial {
            Denial::Undeclared => {
                let part: String = sanitize::text(&self.part).chars().take(256).collect();
                format!("{part} does not declare this host in net.")
            }
            Denial::LocalAddress => "the name resolves to a local or private address.".into(),
        };
        reply(
            client,
            "403 Forbidden",
            "",
            &format!("knacksack: blocked connection to {host}:{port}. {reason}"),
        )
    }
}

enum Denial {
    Undeclared,
    LocalAddress,
}

fn resolve(host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
    let host = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(host);
    Ok((host, port).to_socket_addrs()?.collect())
}

fn connect(addresses: impl Iterator<Item = SocketAddr>) -> io::Result<TcpStream> {
    let deadline = Instant::now() + TIMEOUT;
    for address in addresses {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        if let Ok(stream) = TcpStream::connect_timeout(&address, remaining) {
            set_timeouts(&stream)?;
            return Ok(stream);
        }
    }
    Err(io::Error::other("destination unavailable"))
}

fn set_timeouts(stream: &TcpStream) -> io::Result<()> {
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))
}

fn reply(stream: &mut TcpStream, status: &str, headers: &str, body: &str) -> io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\n{headers}\r\n{body}",
        body.len()
    )
}

fn relay(
    mut client: BufReader<TcpStream>,
    mut remote: BufReader<TcpStream>,
    body: Option<u64>,
) -> io::Result<()> {
    let mut to_remote = remote.get_ref().try_clone()?;
    let mut to_client = client.get_ref().try_clone()?;
    thread::scope(|scope| {
        thread::Builder::new().spawn_scoped(scope, move || match body {
            Some(len) => {
                let _ = io::copy(&mut client.take(len), &mut to_remote);
            }
            None => {
                let _ = io::copy(&mut client, &mut to_remote);
                let _ = to_remote.shutdown(Shutdown::Write);
            }
        })?;
        let _ = io::copy(&mut remote, &mut to_client);
        let _ = to_client.shutdown(if body.is_some() {
            Shutdown::Both
        } else {
            Shutdown::Write
        });
        Ok(())
    })
}

fn record_denial(dir: &Path, part: &str, host: &str, port: u16) -> io::Result<()> {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let mut line =
        serde_json::json!({"ts": timestamp, "part": part, "host": host, "port": port}).to_string();
    line.push('\n');
    if line.len() as u64 > LOG_LIMIT {
        return Ok(());
    }

    let lock = open_denial_file(&dir.join("denials.lock"))?;
    lock.lock()?;
    let path = dir.join("denials.jsonl");
    let mut log = open_denial_file(&path)?;
    if log.metadata()?.len() + line.len() as u64 > LOG_LIMIT {
        fs::rename(&path, dir.join("denials.jsonl.1"))?;
        log = open_denial_file(&path)?;
    }
    // One append under a lock shared by every supervisor using this state directory.
    if log.write(line.as_bytes())? != line.len() {
        return Err(io::ErrorKind::WriteZero.into());
    }
    Ok(())
}

fn open_denial_file(path: &Path) -> io::Result<File> {
    let invalid = || io::Error::other("denial log files must be regular files with mode 0600");
    let mut options = OpenOptions::new();
    options.append(true).mode(0o600);
    let (file, existing) = match options.clone().create_new(true).open(path) {
        Ok(file) => (file, None),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            let metadata = fs::symlink_metadata(path)?;
            if !metadata.is_file() || metadata.mode() & 0o7777 != 0o600 {
                return Err(invalid());
            }
            (options.open(path)?, Some(metadata))
        }
        Err(error) => return Err(error),
    };
    let opened = file.metadata()?;
    let current = fs::symlink_metadata(path)?;
    if !opened.is_file()
        || !current.is_file()
        || (current.dev(), current.ino()) != (opened.dev(), opened.ino())
        || opened.mode() & 0o7777 != 0o600
        || existing.is_some_and(|prior| (prior.dev(), prior.ino()) != (opened.dev(), opened.ino()))
    {
        return Err(invalid());
    }
    Ok(file)
}
