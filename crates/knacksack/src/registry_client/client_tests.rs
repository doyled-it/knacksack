use std::{
    cell::RefCell,
    collections::BTreeMap,
    path::Path,
    rc::Rc,
    time::{Duration, Instant},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{Value, json};

use super::{
    GetRequest, PostRequest, RegistryClient, RegistryConfig, Response, Transport, TransportError,
};
use crate::{
    registry::{KeysFile, Meta, PackageKey, Snapshot, Timestamp},
    resolve::registry::{RegistryProvider, RegistryProviderError},
    scope::ScopeEnv,
};

const BASE: &str = "https://registry.example/index";
const GENERATED: &str = "2026-12-11T12:00:00Z";
const LOCAL: &str = "2026-12-12T12:00:00Z";
const KEYS: &str = "v1/keys.json";
const META: &str = "v1/meta.json";
const SNAPSHOT: &str = "v1/snapshot.json";
const PACKAGE: &str = "v1/p/team/example.jsonl";
const HINT: &str = "v1/s/example.json";
const ETAG: &str = "\"test\"";

#[derive(Default)]
struct Server {
    files: BTreeMap<String, Vec<u8>>,
    calls: Vec<(String, Option<String>)>,
    deadlines: Vec<Instant>,
    conditional: bool,
    failure: Option<u16>,
}

#[derive(Clone, Default)]
struct Memory(Rc<RefCell<Server>>);

impl Transport for Memory {
    fn get(&self, req: GetRequest<'_>) -> Result<Response, TransportError> {
        let path = req
            .url
            .strip_prefix(BASE)
            .unwrap()
            .strip_prefix('/')
            .unwrap();
        let mut server = self.0.borrow_mut();
        server
            .calls
            .push((path.into(), req.if_none_match.map(str::to_owned)));
        server.deadlines.push(req.deadline);
        if let Some(status) = server.failure {
            return Ok(Response::Body {
                status,
                bytes: Vec::new(),
                etag: None,
            });
        }
        if server.conditional && req.if_none_match == Some(ETAG) {
            return Ok(Response::NotModified);
        }
        let bytes = server.files.get(path);
        Ok(Response::Body {
            status: if bytes.is_some() { 200 } else { 404 },
            bytes: bytes.cloned().unwrap_or_default(),
            etag: Some(ETAG.into()),
        })
    }

    fn post(&self, _req: PostRequest<'_>) -> Result<Response, TransportError> {
        panic!("index reads use GET")
    }
}

fn signer(seed: u8) -> SigningKey {
    SigningKey::from_bytes(&[seed; 32])
}

pub(super) fn public(seed: u8) -> String {
    STANDARD.encode(signer(seed).verifying_key().as_bytes())
}

fn sign_document(value: &mut Value, signer: SigningKey, signed: fn(&str) -> String) -> Vec<u8> {
    let message = signed(&value.to_string());
    value["signature"]["value"] =
        json!(STANDARD.encode(signer.sign(message.as_bytes()).to_bytes()));
    value.to_string().into_bytes()
}

struct Fixture {
    keys_serial: u64,
    meta_serial: u64,
    keys_expires_at: &'static str,
    expires_at: &'static str,
    key_valid_from: &'static str,
    online_id: &'static str,
    min_client: &'static str,
    sparse: Vec<(String, Vec<u8>)>,
}

impl Default for Fixture {
    fn default() -> Self {
        let package = concat!(
            r#"{"v":1,"type":"identity","owner":"team","name":"example","owner_id":11,"repo_id":22,"created_at":"2026-10-01T00:00:00Z"}"#,
            "\n",
        );
        let hint = r#"{"v":1,"short":"example","candidates":[{"owner":"team","name":"example"}]}"#;
        Self {
            keys_serial: 3,
            meta_serial: 5,
            keys_expires_at: "2027-01-01T00:00:00Z",
            expires_at: "2026-12-13T12:00:00Z",
            key_valid_from: "2026-01-01T00:00:00Z",
            online_id: "online",
            min_client: "0.1.0",
            sparse: vec![
                (PACKAGE.into(), package.as_bytes().into()),
                (HINT.into(), hint.as_bytes().into()),
            ],
        }
    }
}

impl Fixture {
    fn serve(&self, memory: &Memory) {
        let (snapshot, digest) = Snapshot::build(&self.sparse).unwrap();
        let keys = sign_document(
            &mut json!({
                "v": 1, "serial": self.keys_serial, "expires_at": self.keys_expires_at,
                "keys": [{
                    "key_id": "online", "public": public(2),
                    "not_before": self.key_valid_from, "not_after": self.keys_expires_at
                }],
                "signature": {"key_id": "root", "value": ""}
            }),
            signer(1),
            |text| KeysFile::parse(text).unwrap().signed_message(),
        );
        let meta = sign_document(
            &mut json!({
                "index_version": 1, "serial": self.meta_serial,
                "generated_at": GENERATED, "expires_at": self.expires_at,
                "cooling_days": 7, "min_client": self.min_client, "snapshot_digest": digest.to_string(),
                "signature": {"key_id": self.online_id, "value": ""}
            }),
            signer(2),
            |text| Meta::parse(text).unwrap().signed_message(),
        );
        let mut server = memory.0.borrow_mut();
        server.files = self.sparse.iter().cloned().collect();
        server.files.extend([
            (KEYS.into(), keys),
            (META.into(), meta),
            (SNAPSHOT.into(), snapshot.into_bytes()),
        ]);
    }
}

fn key() -> PackageKey {
    "team/example".parse().unwrap()
}

fn create(memory: &Memory, path: &Path, root: u8) -> RegistryClient<Memory> {
    create_with_cache(memory, path, &path.with_extension("cache"), root)
}

fn create_with_cache(
    memory: &Memory,
    path: &Path,
    cache: &Path,
    root: u8,
) -> RegistryClient<Memory> {
    let scope = ScopeEnv {
        knacksack_config_dir: Some(path.parent().unwrap().into()),
        ..ScopeEnv::default()
    };
    let config =
        RegistryConfig::load_with(&scope, Some(BASE), Some(&format!("root:{}", public(root))))
            .unwrap();
    RegistryClient::new(
        config,
        memory.clone(),
        path.to_owned(),
        cache.to_owned(),
        || LOCAL.parse::<Timestamp>().unwrap(),
    )
}

pub(crate) fn signed_provider(
    path: &Path,
    sparse: Vec<(String, Vec<u8>)>,
) -> Box<dyn RegistryProvider> {
    Box::new(signed_client(path, sparse))
}

pub(crate) fn signed_client(
    path: &Path,
    sparse: Vec<(String, Vec<u8>)>,
) -> RegistryClient<impl Transport + use<>> {
    let memory = Memory::default();
    Fixture {
        sparse,
        ..Fixture::default()
    }
    .serve(&memory);
    create(&memory, path, 1)
}

fn assert_rejected(client: &RegistryClient<Memory>, reason: &str) {
    let error = client.refresh().unwrap_err().to_string();
    assert!(error.contains(reason), "{error}");
}

#[test]
fn serves_verified_packages_and_hints_using_signed_time_for_cooling() {
    let temp = tempfile::tempdir().unwrap();
    let memory = Memory::default();
    Fixture::default().serve(&memory);
    let client = create(&memory, &temp.path().join("state"), 1);
    assert_eq!(client.refresh().unwrap().meta.serial, 5);
    assert_eq!(client.effective_now().unwrap().to_string(), GENERATED);
    assert_eq!(client.snapshot_package_keys().unwrap(), [key()]);
    assert_eq!(
        client
            .short_name_hint("example")
            .unwrap()
            .unwrap()
            .candidates,
        [key()]
    );
    assert_eq!(
        client.package(&key()).unwrap().unwrap().latest_ids(),
        (11, 22)
    );
    assert_eq!(
        client.package(&"team/missing".parse().unwrap()).unwrap(),
        None
    );
    assert_eq!(client.short_name_hint("missing").unwrap(), None);
    assert_eq!(memory.0.borrow().calls.len(), 5);
}

#[test]
fn no_registry_provider_error_precedes_http_and_state() {
    let temp = tempfile::tempdir().unwrap();
    let scope = ScopeEnv {
        knacksack_config_dir: Some(temp.path().into()),
        ..ScopeEnv::default()
    };
    let path = temp.path().join("state");
    let memory = Memory::default();
    let client = RegistryClient::new(
        RegistryConfig::load_with(&scope, None, Some("")).unwrap(),
        memory.clone(),
        path.clone(),
        temp.path().join("cache"),
        || LOCAL.parse().unwrap(),
    );
    assert!(matches!(
        client.package(&key()),
        Err(RegistryProviderError::NoRegistry(_))
    ));
    assert!(!path.exists());
    assert!(memory.0.borrow().calls.is_empty());
}

#[test]
fn refuses_the_wrong_root_and_tampered_keys() {
    let temp = tempfile::tempdir().unwrap();
    let memory = Memory::default();
    Fixture::default().serve(&memory);
    let state = temp.path().join("state");
    assert_rejected(&create(&memory, &state, 9), "root signature");
    let mut server = memory.0.borrow_mut();
    let bytes = server.files.get_mut(KEYS).unwrap();
    let mut keys: Value = serde_json::from_slice(bytes).unwrap();
    keys["serial"] = json!(20);
    *bytes = keys.to_string().into_bytes();
    drop(server);
    assert_rejected(&create(&memory, &state, 1), "root signature");
    assert!(!state.join("state.json").exists());
}

#[test]
fn rejects_unknown_and_out_of_window_online_keys() {
    let temp = tempfile::tempdir().unwrap();
    let memory = Memory::default();
    let client = create(&memory, &temp.path().join("state"), 1);
    Fixture {
        online_id: "unknown",
        ..Fixture::default()
    }
    .serve(&memory);
    assert_rejected(&client, "does not list");
    Fixture {
        key_valid_from: LOCAL,
        ..Fixture::default()
    }
    .serve(&memory);
    assert_rejected(&client, "not valid at");
}

#[test]
fn rejects_expired_meta_and_requires_minimum_client_version() {
    let temp = tempfile::tempdir().unwrap();
    let memory = Memory::default();
    let client = create(&memory, &temp.path().join("state"), 1);
    Fixture {
        expires_at: GENERATED,
        ..Fixture::default()
    }
    .serve(&memory);
    assert_rejected(&client, "expired");
    Fixture {
        min_client: "999.0.0",
        ..Fixture::default()
    }
    .serve(&memory);
    assert_rejected(&client, "requires knacksack 999.0.0");
}

#[test]
fn refuses_each_serial_rollback_until_state_is_deleted() {
    let temp = tempfile::tempdir().unwrap();
    let memory = Memory::default();
    let state = temp.path().join("state");
    Fixture::default().serve(&memory);
    create(&memory, &state, 1).refresh().unwrap();
    Fixture {
        keys_serial: 2,
        ..Fixture::default()
    }
    .serve(&memory);
    assert_rejected(&create(&memory, &state, 1), "keys serial 2");
    Fixture {
        meta_serial: 4,
        ..Fixture::default()
    }
    .serve(&memory);
    assert_rejected(&create(&memory, &state, 1), "serial 4");
    std::fs::remove_file(state.join("state.json")).unwrap();
    assert_eq!(create(&memory, &state, 1).refresh().unwrap().meta.serial, 4);
}

#[test]
fn snapshot_digest_mismatch_retries_once_without_advancing_state() {
    let temp = tempfile::tempdir().unwrap();
    let memory = Memory::default();
    Fixture::default().serve(&memory);
    memory
        .0
        .borrow_mut()
        .files
        .get_mut(SNAPSHOT)
        .unwrap()
        .push(b' ');
    let path = temp.path().join("state");
    assert_rejected(&create(&memory, &path, 1), "snapshot digest");
    assert!(!path.join("state.json").exists());
    assert_eq!(
        memory
            .0
            .borrow()
            .calls
            .iter()
            .filter(|(path, _)| path == SNAPSHOT)
            .count(),
        2
    );
}

#[test]
fn package_file_cannot_be_flipped_or_truncated() {
    let temp = tempfile::tempdir().unwrap();
    let memory = Memory::default();
    let client = create(&memory, &temp.path().join("state"), 1);
    Fixture::default().serve(&memory);
    let mut server = memory.0.borrow_mut();
    server.files.get_mut(PACKAGE).unwrap()[6] ^= 1;
    drop(server);
    assert!(
        matches!(client.package(&key()), Err(RegistryProviderError::Unavailable(message)) if message.contains("does not match"))
    );
    Fixture::default().serve(&memory);
    memory.0.borrow_mut().files.get_mut(PACKAGE).unwrap().pop();
    assert!(
        client
            .package_file(&key())
            .unwrap_err()
            .to_string()
            .contains("does not match")
    );
}

#[test]
fn client_enforces_response_limit_even_for_injected_transports() {
    let temp = tempfile::tempdir().unwrap();
    let memory = Memory::default();
    Fixture::default().serve(&memory);
    memory
        .0
        .borrow_mut()
        .files
        .get_mut(KEYS)
        .unwrap()
        .resize(64 * 1024 + 1, b' ');
    assert_rejected(&create(&memory, &temp.path().join("state"), 1), "limit");
}

#[test]
fn stale_conditional_package_bytes_are_refetched_once() {
    let temp = tempfile::tempdir().unwrap();
    let memory = Memory::default();
    let state = temp.path().join("state");
    let mut fixture = Fixture::default();
    fixture.serve(&memory);
    create(&memory, &state, 1)
        .package_file(&key())
        .unwrap()
        .unwrap();
    fixture.sparse[0].1.extend_from_slice(br#"{"v":1,"type":"transfer","owner_id":11,"repo_id":22,"at":"2026-11-01T00:00:00Z","reason":"unchanged IDs"}"#);
    fixture.meta_serial = 6;
    fixture.serve(&memory);
    let client = create(&memory, &state, 1);
    client.refresh().unwrap();
    memory.0.borrow_mut().conditional = true;
    client.package_file(&key()).unwrap().unwrap();
    assert_eq!(
        memory
            .0
            .borrow()
            .calls
            .iter()
            .filter(|(path, _)| path == PACKAGE)
            .map(|(_, etag)| etag.as_deref())
            .collect::<Vec<_>>(),
        [None, Some(ETAG), None]
    );
}

#[test]
fn new_snapshot_cannot_change_a_package_identity_pin() {
    let temp = tempfile::tempdir().unwrap();
    let memory = Memory::default();
    let state = temp.path().join("state");
    let mut fixture = Fixture::default();
    fixture.serve(&memory);
    create(&memory, &state, 1)
        .package_file(&key())
        .unwrap()
        .unwrap();
    fixture.sparse[0].1.extend_from_slice(br#"{"v":1,"type":"transfer","owner_id":55,"repo_id":66,"at":"2026-11-01T00:00:00Z","reason":"changed IDs"}"#);
    fixture.meta_serial = 6;
    fixture.serve(&memory);
    let error = create(&memory, &state, 1)
        .package_file(&key())
        .unwrap_err()
        .to_string();
    for value in ["team/example", "11", "22", "55", "66"] {
        assert!(error.contains(value), "{error}");
    }
}

#[test]
fn missing_hint_listed_by_snapshot_is_an_error() {
    let temp = tempfile::tempdir().unwrap();
    let memory = Memory::default();
    Fixture::default().serve(&memory);
    memory.0.borrow_mut().files.remove(HINT);
    let client = create(&memory, &temp.path().join("state"), 1);
    let error = client.short_name_hint("example").unwrap_err().to_string();
    assert!(error.contains(HINT) && error.contains("404"), "{error}");
}
#[test]
fn changing_minimum_client_invalidates_the_metadata_signature() {
    let temp = tempfile::tempdir().unwrap();
    let memory = Memory::default();
    Fixture::default().serve(&memory);
    let mut server = memory.0.borrow_mut();
    let bytes = server.files.get_mut(META).unwrap();
    let mut meta: Value = serde_json::from_slice(bytes).unwrap();
    meta["min_client"] = json!("0.0.1");
    *bytes = meta.to_string().into_bytes();
    drop(server);
    let client = create(&memory, &temp.path().join("state"), 1);
    assert_rejected(&client, "invalid registry metadata signature");
}

#[test]
fn state_lives_apart_from_the_cache_and_survives_a_cache_wipe() {
    let temp = tempfile::tempdir().unwrap();
    let memory = Memory::default();
    let (state, cache) = (temp.path().join("state"), temp.path().join("cache"));
    Fixture::default().serve(&memory);
    create_with_cache(&memory, &state, &cache, 1)
        .refresh()
        .unwrap();
    let names = |dir: &Path| {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
    };
    assert!(names(&state).contains(&"state.json".to_owned()));
    assert!(names(&state).iter().all(|name| !name.starts_with("http-")));
    assert!(names(&cache).iter().any(|name| name.starts_with("http-")));
    assert!(!names(&cache).contains(&"state.json".to_owned()));

    std::fs::remove_dir_all(&cache).unwrap();
    Fixture {
        meta_serial: 4,
        ..Fixture::default()
    }
    .serve(&memory);
    assert_rejected(&create_with_cache(&memory, &state, &cache, 1), "serial 4");
}

#[test]
fn every_request_gets_its_own_deadline() {
    let temp = tempfile::tempdir().unwrap();
    let memory = Memory::default();
    Fixture::default().serve(&memory);
    let client = create(&memory, &temp.path().join("state"), 1);
    client.refresh().unwrap();
    let first = *memory.0.borrow().deadlines.last().unwrap();
    std::thread::sleep(Duration::from_millis(80));
    client.package(&key()).unwrap().unwrap();
    let last = *memory.0.borrow().deadlines.last().unwrap();
    assert!(
        last >= first + Duration::from_millis(60),
        "a later request must not share the run's first deadline"
    );
}

type Posts = Rc<RefCell<Vec<(String, Option<String>, Option<String>)>>>;

#[derive(Clone)]
struct Recorder {
    memory: Memory,
    posts: Posts,
}

impl Transport for Recorder {
    fn get(&self, req: GetRequest<'_>) -> Result<Response, TransportError> {
        self.memory.get(req)
    }

    fn post(&self, req: PostRequest<'_>) -> Result<Response, TransportError> {
        self.posts.borrow_mut().push((
            req.url.to_owned(),
            req.authorization.map(str::to_owned),
            req.github_token.map(str::to_owned),
        ));
        Ok(Response::Body {
            status: 200,
            bytes: br#"{"status":"ok"}"#.to_vec(),
            etag: None,
        })
    }
}

fn writer(
    memory: &Memory,
    config: RegistryConfig,
    temp: &Path,
) -> (RegistryClient<Recorder>, Posts) {
    let posts = Posts::default();
    let transport = Recorder {
        memory: memory.clone(),
        posts: posts.clone(),
    };
    let client = RegistryClient::new(
        config,
        transport,
        temp.join("state"),
        temp.join("cache"),
        || LOCAL.parse::<Timestamp>().unwrap(),
    );
    (client, posts)
}

fn write_config(
    temp: &Path,
    url: Option<&str>,
    url_override: Option<&str>,
    root: u8,
) -> RegistryConfig {
    let scope = ScopeEnv {
        knacksack_config_dir: Some(temp.into()),
        ..ScopeEnv::default()
    };
    if let Some(url) = url {
        std::fs::write(
            temp.join("registry.toml"),
            format!(
                "url = '{url}'\nroot_keys = [{{ key_id = 'root', public = '{}' }}]",
                public(root)
            ),
        )
        .unwrap();
        return RegistryConfig::load_with(&scope, url_override, None).unwrap();
    }
    RegistryConfig::load_with(
        &scope,
        url_override,
        Some(&format!("root:{}", public(root))),
    )
    .unwrap()
}

fn yank(
    client: &RegistryClient<Recorder>,
    called: &std::cell::Cell<bool>,
    memory: &Memory,
) -> Result<(), crate::output::diagnostic::Diagnostic> {
    use super::publish::{Action, send_with};
    let request = json!({"key":"team/example","version":"1.0.0"});
    send_with(client, Action::Yank, &request, |_| {
        // The token is only requested after the index chain has been fetched.
        let calls = &memory.0.borrow().calls;
        assert!(calls.iter().any(|(path, _)| path == KEYS), "{calls:?}");
        assert!(calls.iter().any(|(path, _)| path == META), "{calls:?}");
        called.set(true);
        Ok(super::auth::Proof::Device {
            token: "device-canary".into(),
            device_code: "code-canary".into(),
        })
    })
    .map(|_| ())
}

#[test]
fn a_write_command_verifies_the_registry_before_it_asks_for_a_token() {
    let temp = tempfile::tempdir().unwrap();
    let memory = Memory::default();
    Fixture::default().serve(&memory);
    let config = write_config(temp.path(), None, Some(BASE), 1);
    let (client, posts) = writer(&memory, config, temp.path());
    let called = std::cell::Cell::new(false);
    yank(&client, &called, &memory).unwrap();
    assert!(called.get());
    let posts = posts.borrow();
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0].0, format!("{BASE}/v1/yank"));
    assert_eq!(posts[0].1, None);
    assert_eq!(posts[0].2.as_deref(), Some("device-canary"));
}

#[test]
fn an_untrusted_registry_never_sees_a_token() {
    let temp = tempfile::tempdir().unwrap();
    let memory = Memory::default();
    Fixture::default().serve(&memory);
    // The pinned root is not the one that signed this registry's keys.
    let config = write_config(temp.path(), None, Some(BASE), 9);
    let (client, posts) = writer(&memory, config, temp.path());
    let called = std::cell::Cell::new(false);
    let error = yank(&client, &called, &memory).unwrap_err();
    assert!(!called.get(), "no token may be requested");
    assert!(posts.borrow().is_empty());
    assert!(format!("{error:?}").contains("root signature"), "{error:?}");
}

#[test]
fn a_url_override_without_matching_root_keys_refuses_before_any_request() {
    let temp = tempfile::tempdir().unwrap();
    let memory = Memory::default();
    Fixture::default().serve(&memory);
    let config = write_config(
        temp.path(),
        Some("https://configured.example"),
        Some(BASE),
        1,
    );
    let (client, posts) = writer(&memory, config, temp.path());
    let called = std::cell::Cell::new(false);
    let error = yank(&client, &called, &memory).unwrap_err();
    assert!(error.headline.contains("override"), "{}", error.headline);
    assert!(!called.get());
    assert!(posts.borrow().is_empty());
    assert!(memory.0.borrow().calls.is_empty(), "no request of any kind");
}

#[test]
fn an_unconfigured_registry_refuses_write_commands() {
    let temp = tempfile::tempdir().unwrap();
    let memory = Memory::default();
    let scope = ScopeEnv {
        knacksack_config_dir: Some(temp.path().into()),
        ..ScopeEnv::default()
    };
    let config = RegistryConfig::load_with(&scope, None, Some("")).unwrap();
    let (client, posts) = writer(&memory, config, temp.path());
    let called = std::cell::Cell::new(false);
    let error = yank(&client, &called, &memory).unwrap_err();
    assert_eq!(error.headline, "no registry is configured");
    assert!(!called.get());
    assert!(posts.borrow().is_empty());
    assert!(memory.0.borrow().calls.is_empty());
}

#[test]
fn data_that_fails_verification_names_a_next_step() {
    let diagnostic = crate::output::diagnostic::Diagnostic::from(
        super::client::ClientError::invalid("line 2: declared powers do not match"),
    );
    assert_eq!(diagnostic.headline, "could not read the registry");
    assert_eq!(diagnostic.causes, ["line 2: declared powers do not match"]);
    assert_eq!(diagnostic.help.len(), 1);
}

/// Signed index files for a registry that holds `sparse` package and hint files.
/// Used by the ignored transcript harness in `proof_tests`.
pub(super) fn signed_files(sparse: Vec<(String, Vec<u8>)>) -> BTreeMap<String, Vec<u8>> {
    let memory = Memory::default();
    Fixture {
        sparse,
        keys_expires_at: "2100-01-01T00:00:00Z",
        expires_at: "2100-01-01T00:00:00Z",
        ..Fixture::default()
    }
    .serve(&memory);
    memory.0.borrow().files.clone()
}

#[test]
fn installer_refreshes_the_signed_index_conditionally_with_a_ten_second_deadline() {
    let temp = tempfile::tempdir().unwrap();
    let memory = Memory::default();
    Fixture::default().serve(&memory);
    let client = create(&memory, &temp.path().join("state"), 1).with_install_timeout();
    let start = Instant::now();
    RegistryProvider::refresh(&client).unwrap();
    RegistryProvider::package(&client, &key()).unwrap().unwrap();
    memory.0.borrow_mut().conditional = true;
    let second = Instant::now();
    RegistryProvider::refresh(&client).unwrap();
    RegistryProvider::package(&client, &key()).unwrap().unwrap();
    let server = memory.0.borrow();
    assert_eq!(server.calls.len(), 8);
    assert!(
        server.calls[4..]
            .iter()
            .all(|(_, tag)| tag.as_deref() == Some(ETAG))
    );
    assert!(
        server.deadlines[..4]
            .iter()
            .all(|deadline| *deadline <= start + Duration::from_secs(11))
    );
    assert!(
        server.deadlines[4..]
            .iter()
            .all(|deadline| *deadline <= second + Duration::from_secs(11))
    );
    drop(server);

    memory.0.borrow_mut().failure = Some(503);
    assert!(
        matches!(RegistryProvider::refresh(&client), Err(RegistryProviderError::Unreachable(message)) if message.contains("503"))
    );
    memory.0.borrow_mut().failure = None;
    assert!(
        RegistryProvider::package(&client, &"team/missing".parse().unwrap())
            .unwrap()
            .is_none()
    );
}

#[test]
fn rate_limits_are_unreachable_but_forbidden_responses_remain_invalid() {
    let tmp = tempfile::tempdir().unwrap();
    let memory = Memory::default();
    let client = create(&memory, &tmp.path().join("state"), 1);
    memory.0.borrow_mut().failure = Some(429);
    assert!(
        matches!(RegistryProvider::refresh(&client), Err(RegistryProviderError::Unreachable(message)) if message.contains("429"))
    );
    memory.0.borrow_mut().failure = Some(403);
    assert!(
        matches!(client.refresh(), Err(crate::registry_client::ClientError::Invalid(message)) if message.contains("403"))
    );
}
