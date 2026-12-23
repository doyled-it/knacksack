use std::os::unix::fs::PermissionsExt;

use super::*;

const TOKEN: &str = "fixture-token";

fn request(proxy: &Proxy, head: &str) -> String {
    let mut client = TcpStream::connect((Ipv4Addr::LOCALHOST, proxy.port())).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    client.write_all(head.as_bytes()).unwrap();
    client.shutdown(Shutdown::Write).unwrap();
    let mut response = String::new();
    client.read_to_string(&mut response).unwrap();
    response
}

fn authorization() -> String {
    format!(
        "Proxy-Authorization: Basic {}\r\n",
        STANDARD.encode(format!("ks:{TOKEN}"))
    )
}

fn proxy(dir: &Path, entries: &[String], upstream: Upstreams) -> Proxy {
    Proxy::listen(
        Allowlist::new(entries).unwrap(),
        "test\u{1b} part",
        dir,
        TOKEN.into(),
        upstream,
    )
    .unwrap()
}

#[test]
fn parses_absolute_http_and_connect() {
    let http = Request::parse(b"GET http://Example.org?q=1 HTTP/1.1\r\nHost: Example.org\r\n\r\n")
        .unwrap();
    assert_eq!(
        (http.host, http.port, http.path),
        ("Example.org", 80, "/?q=1".into())
    );
    let connect = Request::parse(b"CONNECT [::1]:443 HTTP/1.1\r\n\r\n").unwrap();
    assert_eq!(
        (connect.host, connect.port, connect.tunnel()),
        ("[::1]", 443, true)
    );
    for bad in [
        "GET / HTTP/1.1",
        "GET https://example.org/ HTTP/1.1",
        "GET http://user@example.org/ HTTP/1.1",
        "CONNECT example.org HTTP/1.1",
    ] {
        assert!(Request::parse(format!("{bad}\r\n\r\n").as_bytes()).is_none());
    }
}

#[test]
fn authenticates_before_routing_and_caps_the_head() {
    let dir = tempfile::tempdir().unwrap();
    let proxy = proxy(dir.path(), &[], Upstreams::default());
    for header in ["", "Proxy-Authorization: Basic wrong\r\n"] {
        let reply = request(
            &proxy,
            &format!("CONNECT example.org:443 HTTP/1.1\r\n{header}\r\n"),
        );
        assert!(reply.starts_with("HTTP/1.1 407 "), "{reply}");
    }
    assert!(!dir.path().join("denials.jsonl").exists());
    let mut client = TcpStream::connect((Ipv4Addr::LOCALHOST, proxy.port())).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    write!(
        client,
        "GET http://example.org/ HTTP/1.1\r\nX-Large: {}",
        "a".repeat(HEAD_LIMIT - "GET http://example.org/ HTTP/1.1\r\nX-Large: ".len())
    )
    .unwrap();
    let reply = String::from_utf8(read_head(&mut BufReader::new(client)).unwrap()).unwrap();
    assert!(reply.starts_with("HTTP/1.1 431 "), "{reply}");
}

#[test]
fn checks_resolved_addresses_and_logs_denials() {
    let dir = tempfile::tempdir().unwrap();
    let proxy = proxy(dir.path(), &["127.1:8080".into()], Upstreams::default());
    let reply = request(
        &proxy,
        &format!("GET http://127.1:8080/ HTTP/1.1\r\n{}\r\n", authorization()),
    );
    assert!(reply.starts_with("HTTP/1.1 403 "), "{reply}");
    assert!(reply.ends_with("knacksack: blocked connection to 127.1:8080. the name resolves to a local or private address."), "{reply}");
    let log = fs::read_to_string(dir.path().join("denials.jsonl")).unwrap();
    let record: serde_json::Value = serde_json::from_str(&log).unwrap();
    assert_eq!(record["host"], "127.1");
    assert_eq!(record["part"], "test\u{1b} part");
    assert_eq!(record["port"], 8080);
    assert!(record["ts"].as_u64().unwrap() > 0);
    assert_eq!(log.lines().count(), 1);
}

#[test]
fn rotates_the_log_at_its_size_limit() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("denials.jsonl");
    fs::write(&log, vec![b'x'; LOG_LIMIT as usize]).unwrap();
    fs::set_permissions(&log, fs::Permissions::from_mode(0o600)).unwrap();
    record_denial(dir.path(), "part", "example.org", 443).unwrap();
    assert_eq!(
        fs::metadata(dir.path().join("denials.jsonl.1"))
            .unwrap()
            .len(),
        LOG_LIMIT
    );
    assert_eq!(
        fs::metadata(&log).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(fs::read_to_string(log).unwrap().contains("example.org"));
}

#[test]
fn forwards_http_and_strips_proxy_credentials() {
    let dir = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = listener.local_addr().unwrap();
    let origin = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let head = String::from_utf8(read_head(&mut BufReader::new(&stream)).unwrap()).unwrap();
        assert!(head.starts_with("GET /sample HTTP/1.1\r\n"));
        assert!(head.contains(&format!("Host: {address}\r\n")));
        assert!(!head.to_ascii_lowercase().contains("proxy-authorization"));
        stream
            .set_read_timeout(Some(Duration::from_millis(250)))
            .unwrap();
        // This origin discards the request if its peer closes the write side.
        assert!(matches!(
            stream.read(&mut [0]),
            Err(error) if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut)
        ));
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
            .unwrap();
    });
    let proxy = proxy(dir.path(), &[address.to_string()], Upstreams::default());
    let response = request(
        &proxy,
        &format!(
            "GET http://{address}/sample HTTP/1.1\r\nHost: other.example.org\r\n{}\r\n",
            authorization()
        ),
    );
    assert!(response.ends_with("\r\n\r\nok"), "{response}");
    origin.join().unwrap();
}

#[test]
fn tunnel_preserves_buffered_data_and_half_close() {
    let dir = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = listener.local_addr().unwrap();
    let origin = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut body = String::new();
        stream.read_to_string(&mut body).unwrap();
        stream.write_all(body.as_bytes()).unwrap();
    });
    let proxy = proxy(dir.path(), &[address.to_string()], Upstreams::default());
    let response = request(
        &proxy,
        &format!("CONNECT {address} HTTP/1.1\r\n{}\r\nhello", authorization()),
    );
    assert!(response.starts_with("HTTP/1.1 200 "), "{response}");
    assert!(response.ends_with("\r\n\r\nhello"), "{response}");
    origin.join().unwrap();
}

#[test]
fn no_proxy_and_proxy_env_precedence() {
    let upstream = Upstreams::from_vars(|key| match key {
        "https_proxy" => Some("http://localhost:8080".into()),
        "HTTPS_PROXY" => Some("http://localhost:9090".into()),
        "ALL_PROXY" => Some("http://localhost:9000".into()),
        "NO_PROXY" => Some(".example.org, localhost:8000, [::1]".into()),
        _ => None,
    });
    assert_eq!(
        upstream.select("other.org", 443, true),
        Some("http://localhost:8080")
    );
    assert_eq!(
        upstream.select("other.org", 80, false),
        Some("http://localhost:9000")
    );
    assert_eq!(upstream.select("a.example.org", 443, true), None);
    assert_eq!(upstream.select("example.org", 443, true), None);
    assert_eq!(
        upstream.select("notexample.org", 80, false),
        Some("http://localhost:9000")
    );
    assert_eq!(upstream.select("localhost", 8000, false), None);
    assert_eq!(
        upstream.select("localhost", 8001, false),
        Some("http://localhost:9000")
    );
    assert_eq!(upstream.select("[::1]", 80, false), None);
}

#[test]
fn sends_proxy_requests_through_the_selected_upstream() {
    let dir = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let upstream = Upstreams::from_vars(|key| {
        (key == "ALL_PROXY")
            .then(|| format!("http://user:p%40ss@{}", listener.local_addr().unwrap()))
    });
    let target = "localhost:4444";
    let upstream_server = thread::spawn(move || {
        for expected in [
            format!("GET http://{target}/ HTTP/1.1\r\n"),
            format!("CONNECT {target} HTTP/1.1\r\n"),
        ] {
            let (mut stream, _) = listener.accept().unwrap();
            let head = String::from_utf8(read_head(&mut BufReader::new(&stream)).unwrap()).unwrap();
            assert!(head.starts_with(&expected), "{head}");
            assert!(
                head.contains(&format!(
                    "Proxy-Authorization: Basic {}\r\n",
                    STANDARD.encode("user:p@ss")
                )),
                "{head}"
            );
            assert!(!head.contains(&authorization()));
            if expected.starts_with("GET") {
                stream
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\n\r\nchained")
                    .unwrap();
            } else {
                stream
                    .write_all(b"HTTP/1.1 200 Connection established\r\n\r\nchained")
                    .unwrap();
            }
        }
    });
    let proxy = proxy(dir.path(), &[target.into()], upstream);
    for line in [
        format!("GET http://{target}/ HTTP/1.1"),
        format!("CONNECT {target} HTTP/1.1"),
    ] {
        let response = request(&proxy, &format!("{line}\r\n{}\r\n", authorization()));
        assert!(response.ends_with("\r\n\r\nchained"), "{response}");
    }
    let response = request(
        &proxy,
        &format!("CONNECT 127.0.0.1:4445 HTTP/1.1\r\n{}\r\n", authorization()),
    );
    assert!(response.starts_with("HTTP/1.1 403 "), "{response}");
    upstream_server.join().unwrap();
}

#[test]
fn reserves_the_same_port_on_ipv6_loopback() {
    let dir = tempfile::tempdir().unwrap();
    let proxy = proxy(dir.path(), &[], Upstreams::default());
    let address = (std::net::Ipv6Addr::LOCALHOST, proxy.port());
    assert_eq!(
        TcpListener::bind(address).unwrap_err().kind(),
        io::ErrorKind::AddrInUse,
    );
}

#[test]
fn caps_waiting_connections_and_recovers_after_the_head_deadline() {
    let dir = tempfile::tempdir().unwrap();
    let proxy = proxy(dir.path(), &[], Upstreams::default());
    let addr = (Ipv4Addr::LOCALHOST, proxy.port());
    let mut waiting: Vec<_> = (0..MAX_CONNECTIONS)
        .map(|_| {
            let mut stream = TcpStream::connect(addr).unwrap();
            stream.write_all(b"G").unwrap();
            stream
        })
        .collect();
    let reject_excess = TcpStream::connect(addr).unwrap();
    reject_excess
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let response = read_head(&mut BufReader::new(reject_excess)).unwrap();
    assert!(response.starts_with(b"HTTP/1.1 503 "));
    for _ in 0..3 {
        thread::sleep(Duration::from_secs(1));
        for stream in &mut waiting {
            stream.write_all(b"E").unwrap();
        }
    }
    thread::sleep(Duration::from_secs(3));
    let response = request(
        &proxy,
        &format!(
            "CONNECT example.org:443 HTTP/1.1\r\n{}\r\n",
            authorization()
        ),
    );
    assert!(response.starts_with("HTTP/1.1 403 "), "{response}");
}

#[test]
fn denial_log_rejects_symlinks_and_insecure_modes() {
    use std::os::unix::fs::symlink;

    for name in ["denials.jsonl", "denials.lock"] {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("untouched");
        symlink(&target, dir.path().join(name)).unwrap();
        assert!(
            record_denial(dir.path(), "part", "example.org", 80).is_err(),
            "{name}"
        );
        assert!(!target.exists(), "{name}");
    }
    for name in ["denials.jsonl", "denials.lock"] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        fs::write(&path, "original").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o666)).unwrap();
        assert!(
            record_denial(dir.path(), "part", "example.org", 80).is_err(),
            "{name}"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "original");
        if name == "denials.lock" {
            assert!(!dir.path().join("denials.jsonl").exists());
        }
    }
}

#[test]
fn invalid_configured_upstream_returns_bad_gateway() {
    let dir = tempfile::tempdir().unwrap();
    let upstream =
        Upstreams::from_vars(|name| (name == "ALL_PROXY").then(|| "socks5://localhost".into()));
    let proxy = proxy(dir.path(), &["127.0.0.1:443".into()], upstream);
    let response = request(
        &proxy,
        &format!("CONNECT 127.0.0.1:443 HTTP/1.1\r\n{}\r\n", authorization()),
    );
    assert!(response.starts_with("HTTP/1.1 502 "), "{response}");
}

fn proxy_with_resolution(
    entries: &[String],
    upstream: Upstreams,
    log_dir: &Path,
    resolve: impl FnOnce(&str, u16) -> io::Result<Vec<SocketAddr>> + Send + 'static,
) -> (TcpStream, JoinHandle<()>) {
    let policy = ConnectionPolicy {
        allowlist: Allowlist::new(entries).unwrap(),
        part: "fixture".into(),
        log_dir: log_dir.to_owned(),
        authorization: STANDARD.encode(format!("ks:{TOKEN}")),
        upstream,
    };
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let proxy = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        policy
            .serve(
                stream,
                Instant::now() + request::CLIENT_HEAD_TIMEOUT,
                resolve,
            )
            .unwrap();
    });
    (client, proxy)
}

#[test]
fn upstream_resolves_a_name_when_local_dns_is_unavailable() {
    let dir = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let upstream = Upstreams::from_vars(|key| {
        (key == "ALL_PROXY").then(|| format!("http://{}", listener.local_addr().unwrap()))
    });
    let (mut client, proxy) = proxy_with_resolution(
        &["example.org".into()],
        upstream,
        dir.path(),
        |host, port| {
            assert_eq!((host, port), ("example.org", 443));
            Err(io::Error::other("fixture DNS unavailable"))
        },
    );
    let upstream = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let head = read_head(&mut BufReader::new(&stream)).unwrap();
        assert!(head.starts_with(b"CONNECT example.org:443 HTTP/1.1\r\n"));
        stream
            .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
            .unwrap();
    });
    write!(
        client,
        "CONNECT example.org:443 HTTP/1.1\r\n{}\r\n",
        authorization()
    )
    .unwrap();
    let head = read_head(&mut BufReader::new(client)).unwrap();
    assert!(head.starts_with(b"HTTP/1.1 502 "), "{head:?}");
    upstream.join().unwrap();
    proxy.join().unwrap();
}

#[test]
fn upstream_refuses_a_name_with_any_private_resolution() {
    let dir = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let upstream = Upstreams::from_vars(|key| {
        (key == "ALL_PROXY").then(|| format!("http://{}", listener.local_addr().unwrap()))
    });
    let (mut client, proxy) =
        proxy_with_resolution(&["example.org".into()], upstream, dir.path(), |_, _| {
            Ok([
                "192.0.2.1:443".parse().unwrap(),
                "127.0.0.1:443".parse().unwrap(),
            ]
            .into())
        });
    write!(
        client,
        "CONNECT example.org:443 HTTP/1.1\r\n{}\r\n",
        authorization()
    )
    .unwrap();
    let mut response = String::new();
    client.read_to_string(&mut response).unwrap();
    assert!(response.starts_with("HTTP/1.1 403 "), "{response}");
    assert!(response.contains("resolves to a local or private address"));
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    proxy.join().unwrap();
}

#[test]
fn direct_route_uses_the_address_from_the_single_lookup() {
    let dir = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let addr = listener.local_addr().unwrap();
    let (mut client, proxy) = proxy_with_resolution(
        &[format!("localhost:{}", addr.port())],
        Upstreams::default(),
        dir.path(),
        move |host, port| {
            assert_eq!((host, port), ("localhost", addr.port()));
            Ok(vec![addr])
        },
    );
    let origin = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let head = read_head(&mut BufReader::new(&stream)).unwrap();
        assert!(head.starts_with(b"GET / HTTP/1.1\r\n"));
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
            .unwrap();
    });
    write!(
        client,
        "GET http://localhost:{}/ HTTP/1.1\r\n{}\r\n",
        addr.port(),
        authorization()
    )
    .unwrap();
    let head = read_head(&mut BufReader::new(client)).unwrap();
    assert!(head.starts_with(b"HTTP/1.1 200 "), "{head:?}");
    origin.join().unwrap();
    proxy.join().unwrap();
}

#[test]
fn concurrent_first_denials_are_all_recorded() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let start = std::sync::Barrier::new(16);
    thread::scope(|scope| {
        for _ in 0..16 {
            let start = &start;
            scope.spawn(move || {
                start.wait();
                record_denial(path, "fixture", "example.org", 80).unwrap();
            });
        }
    });
    assert_eq!(
        fs::read_to_string(path.join("denials.jsonl"))
            .unwrap()
            .lines()
            .count(),
        16
    );
}
