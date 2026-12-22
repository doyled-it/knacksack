use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::Path,
    thread,
    time::{Duration, Instant},
};

use super::config::{Pins, RegistryOverrides};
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

const PLACEHOLDER_PINS: Pins<'static> = Pins {
    url: "https://registry.invalid/not-configured",
    root_keys: &[],
    oidc_audience: "knacksack-registry",
    oauth_client_id: None,
};

fn with_placeholder(
    scope: &ScopeEnv,
    url: Option<&str>,
    root_keys: Option<&str>,
) -> Result<RegistryConfig, super::RegistryConfigError> {
    RegistryConfig::load_with_pins(
        scope,
        RegistryOverrides {
            url,
            root_keys,
            ..Default::default()
        },
        PLACEHOLDER_PINS,
    )
}

#[test]
fn missing_config_has_a_placeholder_and_actionable_error() {
    let temp = tempfile::tempdir().unwrap();
    let config = with_placeholder(&scope(temp.path()), None, None).unwrap();
    assert_eq!(config.url(), "https://registry.invalid/not-configured");
    let error = config.require_configured().unwrap_err();
    assert_eq!(error.headline, "no registry is configured");
    assert!(error.help[0].contains("registry.toml"));
    assert!(error.help[0].contains("root_keys"));
}

const ROOT: &str = "iojj3XQJ8ZX9UtstPLpdcspnCb8dlBIb83SIAbQPb1w=";
const PINS: Pins<'static> = Pins {
    url: "https://example.org/index",
    root_keys: &[("built-in-root", ROOT)],
    oidc_audience: "knacksack-registry",
    oauth_client_id: Some("built-in-client"),
};

fn with_pins(
    path: &Path,
    overrides: RegistryOverrides<'_>,
) -> Result<RegistryConfig, super::RegistryConfigError> {
    RegistryConfig::load_with_pins(&scope(path), overrides, PINS)
}

fn assert_pinned_values(config: &RegistryConfig) {
    assert_eq!(config.url(), PINS.url);
    assert!(config.root_key("built-in-root").is_some());
    assert_eq!(config.oidc_audience.as_deref(), Some(PINS.oidc_audience));
    assert_eq!(config.oauth_client_id.as_deref(), PINS.oauth_client_id);
}

#[test]
fn built_in_pins_configure_search_add_and_writes_without_a_file() {
    let temp = tempfile::tempdir().unwrap();
    let config = with_pins(temp.path(), Default::default()).unwrap();
    assert_pinned_values(&config);
    config.require_configured().unwrap();
    config.require_trusted_for_write().unwrap();
}

#[test]
fn cooling_only_file_keeps_all_pins() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join("registry.toml"), "cooling_days = 7").unwrap();
    let config = with_pins(temp.path(), Default::default()).unwrap();
    assert_pinned_values(&config);
    assert_eq!(config.cooling_days, 7);
}

#[test]
fn file_and_environment_url_changes_without_roots_refuse_writes_and_drop_sign_in() {
    let temp = tempfile::tempdir().unwrap();
    let url = "https://staging.example.org/index";
    let from_env = with_pins(
        temp.path(),
        RegistryOverrides {
            url: Some(url),
            ..Default::default()
        },
    )
    .unwrap();
    std::fs::write(temp.path().join("registry.toml"), format!("url = '{url}'")).unwrap();
    let from_file = with_pins(temp.path(), Default::default()).unwrap();
    for config in [from_env, from_file] {
        assert_eq!(config.url(), url);
        assert!(config.root_key("built-in-root").is_some());
        assert_eq!(config.oauth_client_id, None);
        assert!(config.oidc_audience.is_none());
        let error = config.require_trusted_for_write().unwrap_err();
        assert_eq!(
            error.headline,
            "the registry URL override has no root keys of its own"
        );
        assert!(error.causes[0].contains("built-in"));
    }
}

#[test]
fn file_roots_replace_pins_and_environment_roots_replace_file_roots() {
    let temp = tempfile::tempdir().unwrap();
    let url = "https://staging.example.org/index";
    std::fs::write(
        temp.path().join("registry.toml"),
        format!("url = '{url}'\nroot_keys = [{{ key_id = 'file-root', public = '{ROOT}' }}]"),
    )
    .unwrap();
    let from_file = with_pins(temp.path(), Default::default()).unwrap();
    assert_eq!(from_file.url(), url);
    assert!(from_file.root_key("file-root").is_some());
    assert!(from_file.root_key("built-in-root").is_none());
    assert!(from_file.oidc_audience.is_none());
    assert_eq!(from_file.oauth_client_id, None);
    from_file.require_trusted_for_write().unwrap();

    let from_env = with_pins(
        temp.path(),
        RegistryOverrides {
            root_keys: Some(&format!("env-root:{ROOT}")),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(from_env.root_key("env-root").is_some());
    assert!(from_env.root_key("file-root").is_none());
    assert!(from_env.root_key("built-in-root").is_none());
    from_env.require_trusted_for_write().unwrap();
}

#[test]
fn file_sign_in_follows_its_url_even_when_roots_come_from_the_environment() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(
        temp.path().join("registry.toml"),
        "url = 'https://staging.example.org'\noidc_audience = 'staging'\noauth_client_id = 'staging-app'",
    )
    .unwrap();
    let config = with_pins(
        temp.path(),
        RegistryOverrides {
            root_keys: Some(&format!("env-root:{ROOT}")),
            ..Default::default()
        },
    )
    .unwrap();
    config.require_trusted_for_write().unwrap();
    assert_eq!(config.oidc_audience.as_deref(), Some("staging"));
    assert_eq!(config.oauth_client_id.as_deref(), Some("staging-app"));
}

#[test]
fn an_environment_url_with_own_roots_does_not_inherit_the_production_audience() {
    let temp = tempfile::tempdir().unwrap();
    let config = with_pins(
        temp.path(),
        RegistryOverrides {
            url: Some("https://staging.example.org"),
            root_keys: Some(&format!("env-root:{ROOT}")),
            ..Default::default()
        },
    )
    .unwrap();
    config.require_trusted_for_write().unwrap();
    assert!(config.oidc_audience.is_none());
    assert!(config.oauth_client_id.is_none());
}

#[test]
fn changed_environment_url_refuses_roots_from_a_file_with_or_without_a_url() {
    let temp = tempfile::tempdir().unwrap();
    for file_url in ["", "url = 'https://staging.example.org'\n"] {
        std::fs::write(
            temp.path().join("registry.toml"),
            format!("{file_url}root_keys = [{{ key_id = 'file-root', public = '{ROOT}' }}]\noidc_audience = 'file-audience'\noauth_client_id = 'file-app'"),
        )
        .unwrap();
        let config = with_pins(
            temp.path(),
            RegistryOverrides {
                url: Some("https://other.example.org"),
                ..Default::default()
            },
        )
        .unwrap();
        let error = config.require_trusted_for_write().unwrap_err();
        assert!(error.causes[0].contains("registry.toml"));
        assert!(config.oidc_audience.is_none());
        assert!(config.oauth_client_id.is_none());
    }
}

#[test]
fn environment_can_restore_the_pinned_url_when_the_file_has_no_roots() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(
        temp.path().join("registry.toml"),
        "url = 'https://staging.example.org'\noidc_audience = 'staging'\noauth_client_id = 'staging-app'",
    )
    .unwrap();
    let config = with_pins(
        temp.path(),
        RegistryOverrides {
            url: Some("https://EXAMPLE.org/index/"),
            ..Default::default()
        },
    )
    .unwrap();
    assert_pinned_values(&config);
    config.require_trusted_for_write().unwrap();
}

#[test]
fn empty_environment_sign_in_settings_keep_pins_and_empty_roots_report_their_source() {
    let temp = tempfile::tempdir().unwrap();
    let config = with_pins(
        temp.path(),
        RegistryOverrides {
            oidc_audience: Some(""),
            oauth_client_id: Some(""),
            ..Default::default()
        },
    )
    .unwrap();
    assert_pinned_values(&config);
    let config = with_pins(
        temp.path(),
        RegistryOverrides {
            root_keys: Some(""),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(config.root_key("built-in-root").is_none());
    for error in [
        config.require_configured().unwrap_err(),
        config.require_trusted_for_write().unwrap_err(),
    ] {
        assert!(error.causes[0].contains("KNACKSACK_REGISTRY_ROOT_KEYS"));
        assert_eq!(error.help, ["`unset KNACKSACK_REGISTRY_ROOT_KEYS`"]);
    }
}

#[test]
fn process_loader_reads_the_registry_sign_in_variables() {
    let temp = tempfile::tempdir().unwrap();
    let config = RegistryConfig::load_from_environment(&scope(temp.path()), |name| {
        Ok(match name {
            "KNACKSACK_REGISTRY_OIDC_AUDIENCE" => Some("env-audience".into()),
            "KNACKSACK_REGISTRY_OAUTH_CLIENT_ID" => Some("env-client".into()),
            _ => None,
        })
    })
    .unwrap();
    assert_eq!(config.oidc_audience.as_deref(), Some("env-audience"));
    assert_eq!(config.oauth_client_id.as_deref(), Some("env-client"));
}

#[cfg(unix)]
#[test]
fn config_refuses_a_writable_parent_even_when_the_file_is_read_only() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("registry.toml");
    std::fs::write(&file, "").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o400)).unwrap();
    for mode in [0o770, 0o707] {
        std::fs::set_permissions(temp.path(), std::fs::Permissions::from_mode(mode)).unwrap();
        let error = with_pins(temp.path(), Default::default()).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("writable configuration directory")
        );
    }
    std::fs::set_permissions(temp.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
}

#[cfg(unix)]
#[test]
fn group_writable_config_directory_reports_mode_and_an_unbroken_fix() {
    use std::os::unix::fs::PermissionsExt;

    let temp = tempfile::tempdir().unwrap();
    let directory = temp.path().join("registry settings");
    std::fs::create_dir(&directory).unwrap();
    let file = directory.join("registry.toml");
    std::fs::write(&file, "").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
    std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o775)).unwrap();

    let error = crate::output::diagnostic::Diagnostic::from(
        with_pins(&directory, Default::default()).unwrap_err(),
    );
    assert_eq!(
        error.causes,
        [format!(
            "{}: refusing a group- or world-writable configuration directory (mode 0775)",
            file.display()
        )],
    );
    let help = format!("`chmod g-w '{}'`", directory.display());
    assert_eq!(error.help, [help.as_str()]);
    let mut output = Vec::new();
    error
        .render(&mut output, &crate::output::theme::Theme::plain(20))
        .unwrap();
    let output = String::from_utf8(output).unwrap();
    assert!(
        output
            .lines()
            .any(|line| line.trim() == format!("help: {help}"))
    );
}

#[test]
fn file_then_environment_sign_in_settings_take_precedence() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(
        temp.path().join("registry.toml"),
        "oidc_audience = 'file-audience'\noauth_client_id = 'file-client'",
    )
    .unwrap();
    let from_file = with_pins(temp.path(), Default::default()).unwrap();
    assert_eq!(from_file.oidc_audience.as_deref(), Some("file-audience"));
    assert_eq!(from_file.oauth_client_id.as_deref(), Some("file-client"));
    let from_env = with_pins(
        temp.path(),
        RegistryOverrides {
            oidc_audience: Some("env-audience"),
            oauth_client_id: Some("env-client"),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(from_env.oidc_audience.as_deref(), Some("env-audience"));
    assert_eq!(from_env.oauth_client_id.as_deref(), Some("env-client"));
}

#[test]
fn empty_file_root_list_is_refused_to_prevent_silently_removing_pinned_trust() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join("registry.toml"), "root_keys = []").unwrap();
    let error = with_pins(temp.path(), Default::default()).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("omit root_keys to use the built-in roots")
    );
}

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
    let config = with_placeholder(
        &env,
        Some("https://EXAMPLE.org/index/"),
        Some(&format!("root:{ROOT}")),
    )
    .unwrap();
    assert!(config.require_configured().is_ok());
    assert_eq!(config.url(), "https://example.org/index");
    assert_eq!(config.cooling_days, 9);
    assert_eq!(config.oidc_audience.as_deref(), Some("registry-test"));
    for url in [
        "http://example.org",
        "https://credential@example.org",
        "https://example.org/?query=1",
    ] {
        assert!(with_placeholder(&env, Some(url), None).is_err(), "{url}");
    }
    assert!(with_placeholder(&env, None, Some("root:*")).is_err());
    std::fs::write(&file, "unexpected_field = true").unwrap();
    assert!(with_placeholder(&env, None, None).is_err());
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
    let error = with_placeholder(&env, other, None)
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
    assert_eq!(kept.oidc_audience.as_deref(), Some("audience-a"));
    let moved =
        RegistryConfig::load_with(&env, Some("https://other.example"), Some(&keys)).unwrap();
    assert!(moved.require_trusted_for_write().is_ok());
    assert_eq!(moved.oauth_client_id, None);
    assert!(moved.oidc_audience.is_none());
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
