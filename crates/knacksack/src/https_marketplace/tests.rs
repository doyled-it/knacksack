use std::cell::RefCell;
use std::collections::VecDeque;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::*;

#[test]
fn url_canonicalizes_authority_and_preserves_path() {
    for (input, key) in [
        ("HTTPS://Example.ORG.:443/a/B", "https://example.org/a/B"),
        ("https://example.org/a/B", "https://example.org/a/B"),
        ("https://example.org:", "https://example.org/"),
        (
            "https://example.org:0444/a/%2f/../B",
            "https://example.org:444/a/%2f/../B",
        ),
        ("https://[2001:DB8::1]:443/a", "https://[2001:db8::1]/a"),
    ] {
        assert_eq!(MarketplaceUrl::parse(input).unwrap().key(), key);
    }
    let prefix = "https://example.org/";
    assert!(MarketplaceUrl::parse(&format!("{prefix}{}", "x".repeat(2048 - prefix.len()))).is_ok());
}

#[test]
fn url_reports_invalid_components() {
    use UrlError::*;
    for (input, error) in [
        ("ftp://example.org/x", Scheme),
        ("http://example.org/x", Scheme),
        ("http://127.0.0.2/x", Scheme),
        ("HtTp://127.0.0.1:80", Scheme),
        ("http://[::1]:8080/a", Scheme),
        ("example.org/x", Scheme),
        ("https://user:secret@example.org/x", Credentials),
        ("https://example.org/x?q=secret", Query),
        ("https://example.org/x#part", Fragment),
        ("https://example.org/a b", InvalidCharacter),
        ("https://example.org/a\u{7}", InvalidCharacter),
        ("https://example.org\\path", InvalidCharacter),
        ("https:///path", MissingHost),
        ("https://.", MissingHost),
        ("https://éxample.org/path", NonAsciiHost),
        ("https://example.org:0/path", InvalidPort),
        ("https://example.org:+1/path", InvalidPort),
        ("https://example.org:65536/path", InvalidPort),
        ("https://example.org:a/path", InvalidPort),
        ("https://2001:db8::1/path", InvalidHost),
        ("https://[bad]/path", InvalidHost),
        ("https://%6cocalhost/path", InvalidHost),
    ] {
        assert_eq!(MarketplaceUrl::parse(input).unwrap_err(), error, "{input}");
    }
    let long = format!("https://example.org/{}", "é".repeat(1024));
    assert_eq!(MarketplaceUrl::parse(&long).unwrap_err(), TooLong);
    let diagnostic = crate::output::diagnostic::Diagnostic::from(Credentials);
    assert_eq!(diagnostic.help, ["use an https URL without credentials"]);
    assert_eq!(diagnostic.code, crate::ExitCode::Failure);
    assert_eq!(
        Query.to_string(),
        "remove the query string and fragment; put the marketplace at a plain path"
    );
    assert!(NonAsciiHost.to_string().contains("punycode"));
}

#[test]
fn rejects_private_and_ambiguous_ip_literals() {
    for host in [
        "localhost",
        "A.LocalHost.",
        "localhost..",
        "127.0.0.1",
        "0.0.0.0",
        "169.254.1.2",
        "10.0.0.1",
        "172.16.0.1",
        "172.31.255.255",
        "192.168.0.1",
        "100.64.0.1",
        "100.127.255.255",
        "224.0.0.1",
        "255.255.255.255",
        "[::1]",
        "[::]",
        "[fe80::1]",
        "[febf::1]",
        "[fc00::1]",
        "[fd00::1]",
        "[ff02::1]",
        "[::ffff:127.0.0.1]",
        "[::ffff:a9fe:0101]",
        "[::7f00:1]",
        "[64:ff9b::7f00:1]",
        "[2002:7f00:1::]",
        "[fec0::1]",
    ] {
        assert_eq!(
            MarketplaceUrl::parse(&format!("https://{host}/")).unwrap_err(),
            if host == "localhost.." {
                UrlError::InvalidHost
            } else {
                UrlError::PrivateHost
            },
            "{host}"
        );
    }
    for host in [
        "2130706433",
        "0x7f.1",
        "127.1",
        "0177.0.0.1",
        "example.0x10",
        "example.12",
    ] {
        assert_eq!(
            MarketplaceUrl::parse(&format!("https://{host}/")).unwrap_err(),
            UrlError::InvalidIpv4
        );
    }
    for host in ["8.8.8.8", "100.128.0.1", "172.32.0.1", "[2001:4860::8888]"] {
        assert!(MarketplaceUrl::parse(&format!("https://{host}/")).is_ok());
    }
    assert!(
        UrlError::PrivateHost
            .to_string()
            .contains("resolve to private addresses")
    );
}

#[test]
fn cache_names_are_stable_and_safe_on_windows() {
    let first = MarketplaceUrl::parse("https://example.org/a/B").unwrap();
    let same = MarketplaceUrl::parse("https://Example.ORG.:443/a/B").unwrap();
    let other = MarketplaceUrl::parse("https://example.org:8443/CON").unwrap();
    assert_eq!(first.cache_name(), "a75a7b74f10f37b8");
    assert_eq!(first.cache_name(), same.cache_name());
    let other = other.cache_name();
    assert_eq!(other.len(), 16);
    assert!(other.bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert_ne!(other, first.cache_name());
}

#[derive(Default)]
struct Fake {
    replies: RefCell<VecDeque<Reply>>,
    calls: RefCell<Vec<Option<String>>>,
}

type Reply = Box<dyn FnOnce() -> Result<Response, HttpsError>>;

impl Fake {
    fn then(&self, response: Response) {
        self.replies
            .borrow_mut()
            .push_back(Box::new(|| Ok(response)));
    }
}

impl Transport for Fake {
    fn get(&self, _: &MarketplaceUrl, etag: Option<&str>) -> Result<Response, HttpsError> {
        self.calls.borrow_mut().push(etag.map(str::to_owned));
        self.replies
            .borrow_mut()
            .pop_front()
            .expect("unexpected request")()
    }
}

fn fixture() -> (tempfile::TempDir, MarketplaceUrl, Reader<Fake>) {
    let root = tempfile::tempdir().unwrap();
    let url = MarketplaceUrl::parse("https://example.org/m.json").unwrap();
    let reader = Reader::new(root.path().to_path_buf(), Fake::default());
    (root, url, reader)
}

fn body(bytes: &[u8], etag: Option<&str>) -> Response {
    Response::Body {
        bytes: bytes.into(),
        etag: etag.map(str::to_owned),
    }
}

fn manifest(root: &Path, url: &MarketplaceUrl) -> std::path::PathBuf {
    root.join("marketplaces/v1")
        .join(url.cache_name())
        .join("manifest.json")
}

#[test]
fn matching_lock_uses_cache_without_a_second_request() {
    let (root, url, reader) = fixture();
    reader.transport.then(body(b"{}", Some("\"v1\"")));
    let first = reader.read(&url, None).unwrap();
    assert_eq!(first.origin, Origin::Network);
    assert_eq!(
        first.sha256,
        "sha256:44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a"
    );
    let second = reader.read(&url, Some(&first.sha256)).unwrap();
    assert_eq!(second.origin, Origin::Cache);
    assert_eq!(second.key, url.key());
    assert_eq!(second.bytes, b"{}");
    assert_eq!(*reader.transport.calls.borrow(), [None]);
    assert_eq!(fs::read(manifest(root.path(), &url)).unwrap(), b"{}");
}

#[test]
fn concurrent_locked_reads_share_the_verified_download() {
    use std::sync::Barrier;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Counted(AtomicUsize);
    impl Transport for Counted {
        fn get(&self, _: &MarketplaceUrl, etag: Option<&str>) -> Result<Response, HttpsError> {
            assert!(etag.is_none());
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(body(b"{}", Some("\"v1\"")))
        }
    }

    let root = tempfile::tempdir().unwrap();
    let url = MarketplaceUrl::parse("https://example.org/m.json").unwrap();
    let reader = Reader::new(root.path().to_owned(), Counted(AtomicUsize::new(0)));
    let barrier = Barrier::new(2);
    let read = || {
        barrier.wait();
        reader
            .read(
                &url,
                Some("sha256:44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a"),
            )
            .unwrap()
    };
    let (first, second) = thread::scope(|scope| {
        let first = scope.spawn(read);
        (read(), first.join().unwrap())
    });
    assert_eq!(first.bytes, b"{}");
    assert_eq!(second.bytes, b"{}");
    assert_ne!(first.origin, second.origin);
    assert_eq!(reader.transport.0.load(Ordering::Relaxed), 1);
}

#[test]
fn lock_drift_preserves_the_cached_manifest_and_etag() {
    let (root, url, reader) = fixture();
    reader.transport.then(body(b"{}", Some("\"old\"")));
    let old = reader.read(&url, None).unwrap();
    let file = manifest(root.path(), &url);
    let meta = fs::read(file.with_file_name("meta.json")).unwrap();
    reader
        .transport
        .then(body(b"{\"new\":true}", Some("\"new\"")));
    let error = reader.read(&url, Some("sha256:locked")).unwrap_err();
    assert!(error.is_locked_drift());
    let HttpsError::Changed {
        url: key,
        expected,
        actual,
        ..
    } = &error
    else {
        panic!("{error}");
    };
    assert_eq!(key, url.key());
    assert_eq!(expected, "sha256:locked");
    assert_ne!(actual, &old.sha256);
    let diagnostic = crate::output::diagnostic::Diagnostic::from(error);
    assert_eq!(
        diagnostic.headline,
        "marketplace content changed since it was locked"
    );
    assert_eq!(diagnostic.help, ["run `ks lock` to accept the new content"]);
    assert_eq!(fs::read(&file).unwrap(), b"{}");
    assert_eq!(fs::read(file.with_file_name("meta.json")).unwrap(), meta);
    assert_eq!(*reader.transport.calls.borrow(), [None, None]);
}

#[test]
fn tampering_discards_the_manifest_and_etag() {
    let (root, url, reader) = fixture();
    reader.transport.then(body(b"{}", Some("\"old\"")));
    reader.read(&url, None).unwrap();
    let file = manifest(root.path(), &url);
    fs::write(&file, b"{\"modified\":true}").unwrap();
    let inspect = file.clone();
    reader
        .transport
        .replies
        .borrow_mut()
        .push_back(Box::new(move || {
            assert!(!inspect.exists());
            Ok(body(b"{\"fresh\":true}", None))
        }));
    assert_eq!(reader.read(&url, None).unwrap().origin, Origin::Network);
    assert_eq!(*reader.transport.calls.borrow(), [None, None]);
}

#[test]
fn conditional_request_uses_cache_on_304() {
    let (root, url, reader) = fixture();
    reader.transport.then(body(b"{}", Some("\"v1\"")));
    reader.read(&url, None).unwrap();
    reader.transport.then(Response::NotModified);
    let fetched = reader.read(&url, None).unwrap();
    assert_eq!(fetched.origin, Origin::Cache);
    assert_eq!(fetched.bytes, b"{}");
    assert_eq!(
        *reader.transport.calls.borrow(),
        [None, Some("\"v1\"".into())]
    );
    assert!(manifest(root.path(), &url).exists());
}

#[test]
fn invalid_cache_after_304_retries_without_etag() {
    let (root, url, reader) = fixture();
    reader.transport.then(body(b"{}", Some("\"v1\"")));
    reader.read(&url, None).unwrap();
    let file = manifest(root.path(), &url);
    reader
        .transport
        .replies
        .borrow_mut()
        .push_back(Box::new(move || {
            fs::write(file, b"changed during request").unwrap();
            Ok(Response::NotModified)
        }));
    reader.transport.then(body(b"{\"again\":true}", None));
    let fetched = reader.read(&url, None).unwrap();
    assert_eq!(fetched.origin, Origin::Network);
    assert_eq!(fetched.bytes, b"{\"again\":true}");
    assert_eq!(
        *reader.transport.calls.borrow(),
        [None, Some("\"v1\"".into()), None]
    );
}

#[test]
fn failed_request_diagnostic_mentions_url_and_cache_file() {
    let (root, url, reader) = fixture();
    reader
        .transport
        .replies
        .borrow_mut()
        .push_back(Box::new(|| {
            Err(HttpsError::request(
                "https://example.org/m.json",
                "request failed",
            ))
        }));
    let error = reader.read(&url, None).unwrap_err();
    let diagnostic = crate::output::diagnostic::Diagnostic::from(error);
    assert_eq!(diagnostic.code, crate::ExitCode::Failure);
    let causes = diagnostic.causes.join("\n");
    assert!(causes.contains(url.key()));
    assert!(causes.contains(manifest(root.path(), &url).to_str().unwrap()));
}

fn serve<F, R>(handler: F) -> (String, JoinHandle<R>)
where
    F: FnOnce(&mut TcpStream, String) -> R + Send + 'static,
    R: Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    (
        url,
        thread::spawn(move || {
            let mut socket = accept(&listener);
            let request = read_request(&mut socket);
            handler(&mut socket, request)
        }),
    )
}

fn accept(listener: &TcpListener) -> TcpStream {
    listener.set_nonblocking(true).unwrap();
    let started = Instant::now();
    loop {
        match listener.accept() {
            Ok((socket, _)) => {
                socket.set_nonblocking(false).unwrap();
                return socket;
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(
                    started.elapsed() < Duration::from_secs(5),
                    "no connection arrived"
                );
                thread::sleep(Duration::from_millis(5));
            }
            Err(error) => panic!("could not accept connection: {error}"),
        }
    }
}

fn read_request(socket: &mut TcpStream) -> String {
    socket
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    socket
        .set_write_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut reader = BufReader::new(socket);
    let mut request = String::new();
    loop {
        let start = request.len();
        if reader.read_line(&mut request).unwrap() == 0 || &request[start..] == "\r\n" {
            return request;
        }
    }
}

fn socket_get(origin: &str, etag: Option<&str>, timeout: Duration) -> Result<Response, HttpsError> {
    let client = UreqTransport::for_test(timeout);
    let url = MarketplaceUrl::parse("https://example.org/m.json").unwrap();
    client.exchange(&url, etag, |current, etag, remaining| {
        let uri: ureq::http::Uri = current.parse().unwrap();
        let path = uri.path_and_query().unwrap();
        client.request(&format!("{origin}{path}"), etag, remaining)
    })
}

fn socket_error(reply: &str) -> String {
    let reply = reply.to_owned();
    let (url, server) = serve(move |socket, _| socket.write_all(reply.as_bytes()).unwrap());
    let error = socket_get(&url, None, Duration::from_secs(5)).unwrap_err();
    server.join().unwrap();
    error.to_string()
}

#[test]
fn content_length_above_cap_is_rejected_before_body() {
    assert!(socket_error("HTTP/1.1 200 OK\r\nContent-Length: 4194305\r\n\r\n").contains("4 MiB"));
}

#[test]
fn body_above_cap_without_content_length_is_rejected() {
    let (url, server) = serve(|socket, _| {
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{")
            .unwrap();
        let _ = socket.write_all(&vec![b' '; 4 * 1024 * 1024]);
    });
    let error = socket_get(&url, None, Duration::from_secs(5)).unwrap_err();
    server.join().unwrap();
    assert!(error.to_string().contains("4 MiB"), "{error}");
}

#[test]
fn slow_drip_body_hits_global_timeout() {
    let (url, server) = serve(|socket, _| {
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 20\r\n\r\n{")
            .unwrap();
        for _ in 0..19 {
            thread::sleep(Duration::from_millis(120));
            if socket.write_all(b" ").is_err() {
                break;
            }
        }
    });
    let error = socket_get(&url, None, Duration::from_secs(1)).unwrap_err();
    server.join().unwrap();
    assert!(error.to_string().contains("timed out"), "{error}");
}

#[test]
fn rejects_redirect_to_http_and_omits_query() {
    let error = socket_error(
        "HTTP/1.1 302 Found\r\nLocation: http://example.org/next?secret=hidden\r\nContent-Length: 0\r\n\r\n",
    );
    assert!(error.contains("redirect to HTTP"), "{error}");
    assert!(!error.contains("secret"));
}

#[test]
fn rejects_redirect_to_private_https_literal() {
    let error = socket_error(
        "HTTP/1.1 302 Found\r\nLocation: https://127.0.0.1/x\r\nContent-Length: 0\r\n\r\n",
    );
    assert!(error.contains("private"), "{error}");
}

#[test]
fn rejects_redirect_credentials_without_logging_them() {
    let error = socket_error(
        "HTTP/1.1 302 Found\r\nLocation: https://alice:secret@example.org/x\r\nContent-Length: 0\r\n\r\n",
    );
    assert!(error.contains("without credentials"), "{error}");
    assert!(!error.contains("alice"));
    assert!(!error.contains("secret"));
}

#[test]
fn redirect_loop_stops_after_three_hops() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let target = format!("http://{}", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        for hop in 0..4 {
            let mut socket = accept(&listener);
            let request = read_request(&mut socket);
            let expected = if hop == 0 {
                "GET /loop HTTP/"
            } else {
                "GET /loop?secret=hidden HTTP/"
            };
            assert!(request.starts_with(expected), "{request}");
            socket.write_all(b"HTTP/1.1 302 Found\r\nLocation: /loop?secret=hidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
        }
    });
    let client = UreqTransport::for_test(Duration::from_secs(5));
    let url = MarketplaceUrl::parse("https://example.org/loop").unwrap();
    let error = client
        .exchange(&url, None, |current, etag, timeout| {
            let uri: ureq::http::Uri = current.parse().unwrap();
            let path = uri.path_and_query().unwrap();
            client.request(&format!("{target}{path}"), etag, timeout)
        })
        .unwrap_err();
    server.join().unwrap();
    assert!(error.to_string().contains("3 redirects"), "{error}");
    assert!(!error.to_string().contains("secret"));
}

#[test]
fn resolves_relative_and_query_redirects() {
    use super::transport::redirect_target;
    for (location, key) in [
        (
            "../other?secret=1#fragment",
            "https://example.org/other?secret=1",
        ),
        ("?secret=2", "https://example.org/dir/file?secret=2"),
        ("#fragment", "https://example.org/dir/file?prior=1"),
        ("//Example.NET:443/next", "https://example.net/next"),
        ("/a//c/./", "https://example.org/a//c/"),
        (
            "child/http://word",
            "https://example.org/dir/child/http://word",
        ),
    ] {
        assert_eq!(
            redirect_target("https://example.org/dir/file?prior=1", location).unwrap(),
            key
        );
    }
}

#[test]
fn redirect_hops_share_one_deadline() {
    // Each hop sleeps 60 percent of the deadline: the first must finish inside it and the
    // second must cross it, each with a margin of 800 ms for a loaded runner.
    let client = UreqTransport::for_test(Duration::from_millis(2000));
    let url = MarketplaceUrl::parse("https://example.org/m.json").unwrap();
    let started = Instant::now();
    let mut calls = 0;
    let error = client
        .exchange(&url, None, |_, _, timeout| {
            calls += 1;
            assert!(timeout <= Duration::from_millis(2000));
            thread::sleep(Duration::from_millis(1200));
            Ok(ureq::http::Response::builder()
                .status(302)
                .header("location", "/next")
                .body(ureq::Body::builder().data(""))
                .unwrap())
        })
        .unwrap_err();
    assert_eq!(calls, 2);
    assert!(started.elapsed() < Duration::from_secs(6));
    assert!(error.to_string().contains("timed out"), "{error}");
}

#[test]
fn reports_http_status_and_refuses_unsolicited_304() {
    for status in ["404 Not Found", "304 Not Modified"] {
        assert!(
            socket_error(&format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\n\r\n"))
                .contains(&status[..3])
        );
    }
}

#[test]
fn refuses_encoded_body() {
    for encoding in ["gzip", "deflate", "br"] {
        let error = socket_error(&format!(
            "HTTP/1.1 200 OK\r\nContent-Encoding: {encoding}\r\nContent-Length: 2\r\n\r\n{{}}"
        ));
        assert!(error.contains("Content-Encoding"), "{error}");
    }
}

#[test]
fn sends_identity_and_etag_without_credentials() {
    let (url, server) = serve(|socket, request| {
        socket
            .write_all(b"HTTP/1.1 304 Not Modified\r\n\r\n")
            .unwrap();
        request.to_ascii_lowercase()
    });
    let response = socket_get(&url, Some("\"v1\""), Duration::from_secs(5)).unwrap();
    let request = server.join().unwrap();
    assert!(matches!(response, Response::NotModified));
    assert!(
        request.contains("\r\naccept-encoding: identity\r\n"),
        "{request}"
    );
    assert!(
        request.contains("\r\naccept: application/json\r\n"),
        "{request}"
    );
    assert!(request.contains("\r\nuser-agent: knacksack/"));
    assert!(request.contains("\r\nif-none-match: \"v1\"\r\n"));
    assert!(!request.contains("\r\nauthorization:"));
    assert!(!request.contains("\r\ncookie:"));
}

#[test]
fn rejects_bad_bodies_with_a_short_sanitized_preview() {
    let prefix = format!("bad\t\u{1b}{}", "界".repeat(80));
    let (url, server) = serve(move |socket, _| {
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{prefix}",
            prefix.len() + 1
        )
        .unwrap();
        socket.write_all(&[0xff]).unwrap();
    });
    let error = socket_get(&url, None, Duration::from_secs(5)).unwrap_err();
    server.join().unwrap();
    let rendered = error.to_string();
    assert!(rendered.contains("UTF-8"));
    let snippet = rendered.split_once("preview: ").unwrap().1;
    assert!(snippet.len() <= 120, "{snippet}");
    assert!(snippet.starts_with("bad  "));
    assert!(!snippet.chars().any(char::is_control));
    assert!(socket_error("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n[]").contains("JSON object"));
}

#[test]
fn accepts_bom_and_keeps_original_bytes() {
    let (url, server) = serve(|socket, _| {
        socket
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\nETag: \"v2\"\r\n\r\n\xef\xbb\xbf \r\n{}",
            )
            .unwrap();
    });
    let response = socket_get(&url, None, Duration::from_secs(5)).unwrap();
    server.join().unwrap();
    let Response::Body { bytes, etag } = response else {
        panic!("expected a body");
    };
    assert_eq!(bytes, b"\xef\xbb\xbf \r\n{}");
    assert_eq!(etag.as_deref(), Some("\"v2\""));
}

#[test]
fn plugin_diff_is_sorted_and_serializable() {
    let pairs = |items: &[(&str, &str)]| {
        items
            .iter()
            .map(|(name, source)| (name.to_string(), source.to_string()))
            .collect::<Vec<_>>()
    };
    let old = pairs(&[
        ("z", "z-old"),
        ("keep", "same"),
        ("m", "m-old"),
        ("d", "d-old"),
    ]);
    let new = pairs(&[
        ("z", "z-new"),
        ("b", "b-new"),
        ("a", "a-new"),
        ("keep", "same"),
    ]);
    let diff = diff_plugins(&old, &new);
    assert!(!diff.is_empty());
    assert!(diff_plugins(&old, &old).is_empty());
    assert_eq!(
        serde_json::to_value(diff).unwrap(),
        serde_json::json!({
            "added": [{"name":"a","source":"a-new"}, {"name":"b","source":"b-new"}],
            "removed": [{"name":"d","source":"d-old"}, {"name":"m","source":"m-old"}],
            "changed": [{"name":"z","from":"z-old","to":"z-new"}]
        })
    );
}

#[test]
fn source_restriction_checks_the_real_fetch_transport() {
    use crate::git::FetchUrl;
    use crate::marketplace::{Marketplace, MarketplacePlugin, Pin, PluginEntry};
    use crate::source::SourceId;

    let plugin = |name: &str, url: &str| {
        let repo = SourceId::parse_git_transport(url).unwrap();
        PluginEntry::Supported(MarketplacePlugin {
            name: name.into(),
            version: None,
            source: repo.clone(),
            repo,
            subdir: None,
            fetch: FetchUrl::parse(url).unwrap(),
            is_local: false,
            pin: Pin::None,
            ref_hint: None,
            declared_dependencies: Vec::new(),
        })
    };
    let mut market = Marketplace {
        name: "market".into(),
        plugin_root: None,
        renames: Default::default(),
        plugins: vec![
            plugin("web", "https://git.example.org/team/repo"),
            plugin("mapped", "git@github.com:team/repo"),
            plugin("ssh", "ssh://git@git.example.org/team/repo"),
            plugin("scp", "git@git.example.org:team/repo"),
            plugin("loop", "https://127.0.0.1/team/repo"),
            plugin("lan", "https://10.0.0.5:8443/team/repo"),
        ],
    };
    restrict_to_https_sources(&mut market);
    for (entry, expected) in market.plugins[4..].iter().zip(["loop", "lan"]) {
        let PluginEntry::Unsupported { name, kind, reason } = entry else {
            panic!("expected an unsupported plugin");
        };
        assert_eq!(name, expected);
        assert_eq!(kind, "private-git-host");
        assert!(reason.headline.contains("private address"));
    }
    assert!(matches!(market.plugins[0], PluginEntry::Supported(_)));
    for (entry, expected) in market.plugins[1..4].iter().zip(["mapped", "ssh", "scp"]) {
        let PluginEntry::Unsupported { name, kind, reason } = entry else {
            panic!("expected an unsupported plugin");
        };
        assert_eq!(name, expected);
        assert_eq!(kind, "non-https-git");
        assert_eq!(
            reason.headline,
            format!("marketplace plugin {expected:?} uses a Git transport other than https")
        );
        assert!(reason.causes[0].contains("must not drive ssh keys"));
        assert!(reason.help[0].contains("ask the marketplace owner"));
    }
}

#[test]
fn refresh_revalidates_a_matching_lock_and_keeps_the_previous_body_for_the_diff() {
    let (root, url, reader) = fixture();
    let before = br#"{"name":"tools","plugins":[]}"#;
    let after = br#"{"name":"tools","plugins":[{"name":"demo","source":"./demo"}]}"#;
    reader.transport.then(body(before, Some("\"v1\"")));
    let initial = reader.read(&url, None).unwrap();

    reader.transport.then(Response::NotModified);
    let refreshed = reader.refresh(&url, Some(&initial.sha256)).unwrap();
    assert_eq!(refreshed.origin, Origin::Cache);
    assert_eq!(refreshed.sha256, initial.sha256);

    reader.transport.then(body(after, Some("\"v2\"")));
    let Err(HttpsError::Changed { body, .. }) = reader.refresh(&url, Some(&initial.sha256)) else {
        panic!("refresh must report lock drift");
    };
    assert_eq!(body.previous.as_deref(), Some(before.as_slice()));
    assert_eq!(body.fetched.bytes, after);
    assert_eq!(fs::read(manifest(root.path(), &url)).unwrap(), before);
    assert_eq!(
        *reader.transport.calls.borrow(),
        [None, Some("\"v1\"".into()), Some("\"v1\"".into())]
    );
}
