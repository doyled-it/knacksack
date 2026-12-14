use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::Path,
    thread,
    time::{Duration, Instant},
};

use super::{
    GetRequest, PostRequest, RegistryConfig, Transport, UreqTransport, state::LockedState,
};
use crate::{registry::Timestamp, scope::ScopeEnv};

fn scope(path: &Path) -> ScopeEnv {
    ScopeEnv {
        knacksack_config_dir: Some(path.into()),
        ..ScopeEnv::default()
    }
}

#[test]
fn missing_config_has_a_placeholder_and_actionable_error() {
    let temp = tempfile::tempdir().unwrap();
    let config = RegistryConfig::load_with(&scope(temp.path()), None, None).unwrap();
    assert_eq!(config.url(), "https://registry.invalid/not-configured");
    let error = config.require_configured().unwrap_err();
    assert_eq!(error.headline, "no registry is configured");
    assert!(error.help[0].contains("registry.toml"));
    assert!(error.help[0].contains("root_keys"));
}

const ROOT: &str = "iojj3XQJ8ZX9UtstPLpdcspnCb8dlBIb83SIAbQPb1w=";

#[test]
fn config_validates_strictly_and_applies_overrides() {
    let temp = tempfile::tempdir().unwrap();
    let env = scope(temp.path());
    let file = temp.path().join("registry.toml");
    std::fs::write(
        &file,
        "url = 'https://example.org/index'\ncooling_days = 9\noidc_audience = 'registry-test'",
    )
    .unwrap();
    let config = RegistryConfig::load_with(
        &env,
        Some("https://EXAMPLE.org/index/"),
        Some(&format!("root:{ROOT}")),
    )
    .unwrap();
    assert!(config.require_configured().is_ok());
    assert_eq!(config.url(), "https://example.org/index");
    assert_eq!(config.cooling_days, 9);
    assert_eq!(config.oidc_audience, "registry-test");
    for url in [
        "http://example.org",
        "https://credential@example.org",
        "https://example.org/?query=1",
    ] {
        assert!(
            RegistryConfig::load_with(&env, Some(url), None).is_err(),
            "{url}"
        );
    }
    assert!(RegistryConfig::load_with(&env, None, Some("root:*")).is_err());
    std::fs::write(&file, "unexpected_field = true").unwrap();
    assert!(RegistryConfig::load_with(&env, None, None).is_err());
}

#[test]
fn write_commands_need_root_keys_that_belong_to_the_url() {
    let temp = tempfile::tempdir().unwrap();
    let env = scope(temp.path());
    let file = temp.path().join("registry.toml");
    std::fs::write(
        &file,
        format!(
            "url = 'https://configured.example/index'\nroot_keys = [{{ key_id = 'root', public = '{ROOT}' }}]"
        ),
    )
    .unwrap();
    let load = |url, keys: Option<&str>| RegistryConfig::load_with(&env, url, keys).unwrap();
    let keys = format!("root:{ROOT}");
    // The configured URL, or no override at all, keeps the configured roots.
    assert!(load(None, None).require_trusted_for_write().is_ok());
    assert!(
        load(Some("https://configured.example/index/"), None)
            .require_trusted_for_write()
            .is_ok()
    );
    // A different URL needs roots that arrive with it.
    let other = Some("https://other.example/index");
    let error = load(other, None).require_trusted_for_write().unwrap_err();
    assert!(error.headline.contains("override"), "{}", error.headline);
    assert!(error.help[0].contains("KNACKSACK_REGISTRY_ROOT_KEYS"));
    assert!(load(other, Some(&keys)).require_trusted_for_write().is_ok());
    // Reads keep working, because the signatures still have to verify.
    assert!(load(other, None).require_configured().is_ok());
    // An override with no roots anywhere is still the unconfigured error.
    std::fs::remove_file(&file).unwrap();
    let error = RegistryConfig::load_with(&env, other, None)
        .unwrap()
        .require_trusted_for_write()
        .unwrap_err();
    assert_eq!(error.headline, "no registry is configured");
}

#[test]
fn an_overridden_url_does_not_inherit_the_configured_oauth_client_or_audience() {
    let temp = tempfile::tempdir().unwrap();
    let env = scope(temp.path());
    std::fs::write(
        temp.path().join("registry.toml"),
        format!(
            "url = 'https://configured.example'\noauth_client_id = 'client-a'\noidc_audience = 'audience-a'\nroot_keys = [{{ key_id = 'root', public = '{ROOT}' }}]"
        ),
    )
    .unwrap();
    let keys = format!("root:{ROOT}");
    let kept = RegistryConfig::load_with(&env, Some("https://configured.example/"), None).unwrap();
    assert_eq!(kept.oauth_client_id.as_deref(), Some("client-a"));
    assert_eq!(kept.oidc_audience, "audience-a");
    let moved =
        RegistryConfig::load_with(&env, Some("https://other.example"), Some(&keys)).unwrap();
    assert!(moved.require_trusted_for_write().is_ok());
    assert_eq!(moved.oauth_client_id, None);
    assert_eq!(moved.oidc_audience, "knacksack-registry");
    // A configured URL that does not parse never counts as the same registry.
    std::fs::write(temp.path().join("registry.toml"), "url = ''\n").unwrap();
    let error = RegistryConfig::load_with(&env, Some("https://other.example"), None);
    assert!(error.is_err() || error.unwrap().require_trusted_for_write().is_err());
}

#[cfg(unix)]
#[test]
fn config_denies_group_and_world_write_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("registry.toml");
    std::fs::write(&file, "").unwrap();
    for mode in [0o620, 0o602] {
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap();
        assert!(RegistryConfig::load_with(&scope(temp.path()), None, None).is_err());
    }
}

#[test]
fn state_round_trips_and_floors_a_backdated_local_clock() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("registry").join("f32b1b2c3a4c5d6e");
    let earlier: Timestamp = "2026-01-01T00:00:00Z".parse().unwrap();
    let later: Timestamp = "2026-01-02T00:00:00Z".parse().unwrap();
    {
        let mut entry = LockedState::open(&path, Instant::now() + Duration::from_secs(1)).unwrap();
        assert_eq!(entry.state.floor_now(earlier), earlier);
        entry.state.keys_serial = Some(6);
        entry.state.meta_serial = Some(7);
        entry.state.generated_at_high_water = Some(later);
        entry.save().unwrap();
    }
    let entry = LockedState::open(&path, Instant::now() + Duration::from_secs(1)).unwrap();
    assert_eq!(entry.state.floor_now(earlier), later);
    assert_eq!(entry.state.meta_serial, Some(7));
    assert_eq!(entry.state.keys_serial, Some(6));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(
            path.join("state.json")
                .metadata()
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
}

/// Every request gets its own generous deadline, so a slow runner cannot turn a
/// refusal under test into a timeout.
fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(10)
}

fn server(handler: impl FnOnce(TcpListener) + Send + 'static) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    (url, thread::spawn(move || handler(listener)))
}

fn reply(listener: &TcpListener, response: &str) -> String {
    let (mut stream, _) = listener.accept().unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut reader = BufReader::new(&stream);
    let mut head = String::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
            break;
        }
        head.push_str(&line);
    }
    let head = head.to_ascii_lowercase();
    // Read the whole request before answering. Closing a socket that still holds unread
    // body bytes makes Windows reset the connection, and the client would see a
    // transport error instead of the response under test.
    let length = head
        .lines()
        .find_map(|line| line.strip_prefix("content-length:"))
        .and_then(|value| value.trim().parse::<usize>().ok())
        .unwrap_or(0);
    std::io::Read::read_exact(&mut reader, &mut vec![0; length]).unwrap();
    write!(stream, "{response}").unwrap();
    head
}

#[test]
fn get_caps_chunked_bodies_and_rejects_nonidentity_encoding() {
    for (response, reason) in [
        (
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\n12345\r\n0\r\n\r\n",
            "limit",
        ),
        (
            "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: 1\r\n\r\na",
            "Content-Encoding",
        ),
    ] {
        let (base, worker) = server(move |listener| {
            let head = reply(&listener, response);
            assert!(head.contains("accept-encoding: identity"));
        });
        let transport = UreqTransport::new(&base).unwrap();
        let url = format!("{base}/v1/meta.json");
        let error = transport
            .get(GetRequest::new(&url, 4, deadline()))
            .unwrap_err();
        assert!(error.to_string().contains(reason), "{error}");
        worker.join().unwrap();
    }
}

#[test]
fn redirects_drop_get_credentials_and_post_redirects_are_refused() {
    let (base, worker) = server(|listener| {
        let redirect = "HTTP/1.1 302 Found\r\nLocation: /next\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        let head = reply(&listener, redirect);
        assert!(head.contains("authorization: bearer private"));
        assert!(head.contains("x-github-token: private"));
        assert!(head.contains("if-none-match: \"private\""));
        let head = reply(
            &listener,
            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
        );
        assert!(head.starts_with("get /next "));
        for name in ["authorization:", "x-github-token:", "if-none-match:"] {
            assert!(!head.contains(name), "{head}");
        }
        let head = reply(&listener, redirect);
        assert!(head.starts_with("post /v1/publish "));
    });
    let transport = UreqTransport::new(&base).unwrap();
    let url = format!("{base}/v1/publish");
    let mut get = GetRequest::new(&url, 8, deadline());
    get.authorization = Some("Bearer private");
    get.github_token = Some("private");
    get.credential_origin = Some(&base);
    get.if_none_match = Some("\"private\"");
    transport.get(get).unwrap();
    let error = transport
        .post(PostRequest::new(&url, b"{}", 8, deadline()))
        .unwrap_err();
    assert!(error.to_string().contains("redirect"), "{error}");
    worker.join().unwrap();
}

#[test]
fn redirect_to_a_different_host_and_direct_cross_host_requests_fail() {
    let (base, worker) = server(|listener| {
        reply(
            &listener,
            "HTTP/1.1 302 Found\r\nLocation: https://wrong.example/x\r\nContent-Length: 0\r\n\r\n",
        );
    });
    let transport = UreqTransport::new(&base).unwrap();
    let url = format!("{base}/v1/meta.json");
    for target in [url.as_str(), "https://wrong.example/x"] {
        let error = transport
            .get(GetRequest::new(target, 8, deadline()))
            .unwrap_err();
        assert!(error.to_string().contains("host"), "{error}");
    }
    worker.join().unwrap();
}
#[test]
fn redirect_to_a_different_port_on_the_same_host_fails() {
    let (base, worker) = server(|listener| {
        let address = listener.local_addr().unwrap();
        let other = if address.port() == 65000 {
            64999
        } else {
            65000
        };
        reply(
            &listener,
            &format!(
                "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{other}/x\r\nContent-Length: 0\r\n\r\n"
            ),
        );
    });
    let transport = UreqTransport::new(&base).unwrap();
    let url = format!("{base}/v1/meta.json");
    let error = transport
        .get(GetRequest::new(&url, 8, deadline()))
        .unwrap_err();
    assert!(error.to_string().contains("port"), "{error}");
    worker.join().unwrap();
}

#[test]
fn requests_refuse_credentials_scoped_to_another_origin() {
    let origin = "http://127.0.0.1:1";
    let transport = UreqTransport::new(origin).unwrap();
    let mut get = GetRequest::new(origin, 8, deadline());
    get.authorization = Some("Bearer private");
    get.credential_origin = Some("https://wrong.example");
    let error = transport.get(get).unwrap_err();
    assert!(error.to_string().contains("restricted"), "{error}");
    let mut post = PostRequest::new(origin, b"{}", 8, deadline());
    post.github_token = Some("private");
    post.credential_origin = Some("https://wrong.example");
    let error = transport.post(post).unwrap_err();
    assert!(error.to_string().contains("restricted"), "{error}");
}
