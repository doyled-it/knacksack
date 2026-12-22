use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, VecDeque},
};

use registry_service::traits::{CompareStatus, GitHub};
use registry_worker::github::{
    BodyError, FetchGitHub, HttpBackend, HttpBody, HttpRequest, HttpResponse, TransportError,
};

mod support;
use support::run;
#[path = "support/kv.rs"]
mod kv;

const API: &str = "https://example.org/api";
const JWKS: &str = "https://example.org/.well-known/jwks";
const ARCHIVE: &str = "https://example.org/archive/signed";
const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const TAG_SHA: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

#[derive(Default)]
struct FakeHttp {
    requests: RefCell<Vec<HttpRequest>>,
    responses: RefCell<VecDeque<HttpResponse<FakeBody>>>,
}

struct FakeBody {
    chunks: VecDeque<Vec<u8>>,
    reads: std::rc::Rc<Cell<usize>>,
    ignores_remaining: bool,
}

impl HttpBody for FakeBody {
    async fn next_chunk(&mut self, remaining: usize) -> Result<Option<Vec<u8>>, BodyError> {
        self.reads.set(self.reads.get() + 1);
        match self.chunks.pop_front() {
            Some(chunk) if !self.ignores_remaining && chunk.len() > remaining => {
                Err(BodyError::LimitExceeded)
            }
            chunk => Ok(chunk),
        }
    }
}

impl HttpBackend for &FakeHttp {
    type Body = FakeBody;

    async fn request(
        &self,
        request: HttpRequest,
    ) -> Result<HttpResponse<FakeBody>, TransportError> {
        self.requests.borrow_mut().push(request);
        self.responses
            .borrow_mut()
            .pop_front()
            .ok_or(TransportError)
    }
}

impl FakeHttp {
    fn reply(
        &self,
        status: u16,
        headers: &[(&str, &str)],
        chunks: &[&[u8]],
    ) -> std::rc::Rc<Cell<usize>> {
        let reads = std::rc::Rc::new(Cell::new(0));
        self.responses.borrow_mut().push_back(HttpResponse {
            status,
            headers: headers
                .iter()
                .map(|&(name, value)| (name.into(), value.into()))
                .collect::<BTreeMap<_, _>>(),
            body: FakeBody {
                chunks: chunks.iter().map(|chunk| chunk.to_vec()).collect(),
                reads: reads.clone(),
                ignores_remaining: false,
            },
        });
        reads
    }

    fn json(&self, value: serde_json::Value) {
        self.reply(200, &[], &[&serde_json::to_vec(&value).unwrap()]);
    }
}

fn github(http: &FakeHttp) -> FetchGitHub<&FakeHttp> {
    FetchGitHub::new(http, API, JWKS, "https://example.org")
        .unwrap()
        .with_api_token("fixture-api-token")
        .with_oauth_app("test.client", "fixture-oauth-secret")
}

#[test]
fn corrupt_hold_does_not_raise_a_new_owners_publish_quota() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use knacksack_index::registry::Timestamp;
    use registry_service::{
        config::ServiceConfig,
        handlers::{Request, Service},
        index::IndexWriter,
        state::State,
        store::MemoryStore,
        traits::Ed25519Signer,
    };
    use registry_worker::{clock::FixedClock, state::DoState};
    use serde_json::{Value, json};

    run(async {
        let backend = kv::MemoryKv::default();
        backend
            .records
            .borrow_mut()
            .insert("hold/broken".into(), "invalid JSON".into());
        let clock = FixedClock::new("2026-06-01T00:00:00Z".parse::<Timestamp>().unwrap());
        let state = DoState::new(&backend, clock);
        let cfg = ServiceConfig {
            publishes_per_new_owner_per_day: 1,
            publishes_per_owner_per_day: 2,
            ..ServiceConfig::default()
        };
        let writer = IndexWriter::open(
            MemoryStore::default(),
            Ed25519Signer::new("test", &[7; 32]),
            clock,
            &cfg,
        )
        .await;
        let http = FakeHttp::default();
        let repo = json!({"id":22,"owner":{"login":"team","id":11},"default_branch":"main","permissions":{"admin":true}});
        let owner = json!({"id":11,"login":"team","created_at":"2023-01-01T00:00:00Z"});
        // A gzip tarball containing the quota-demo manifest and one command hook.
        let archive = STANDARD.decode(concat!(
            "H4sIAAAAAAAC/+3TzWoCMRSG4VnPVZSzbseMTBUGvIcudCUugob+jJljk1haxHtvtGDBfafQvk8g5+NssghfUE2jLlZJ/bb4ISabNM15ZtfTmPvmO5/2",
            "tRk3dXFjigHsY7IhP1/8T8udXXf20a3K3no3k9e9Jnu3cV6lfHMhPms/k7oylZGywJ8TTv1/Uu3i1129RO0H7n9tplf9H5vJlP4P4SDnb5f2IA/BzVW3i",
            "+ikXV72OaWPXV7JWr23/UZuL6mVdzmu8jlSJAAAAAAAAAAAAAAAgF/yCdh/n0sAKAAA",
        )).unwrap();
        for _ in 0..2 {
            http.json(json!({"app":{"client_id":"test.client"}}));
            http.json(repo.clone());
            http.json(owner.clone());
            http.json(owner.clone());
            http.json(repo.clone());
            http.json(owner.clone());
            http.json(json!({"object":{"type":"commit","sha":SHA}}));
            http.json(json!({"status":"identical"}));
            http.reply(200, &[], &[&archive]);
        }
        let service = Service::new(github(&http), writer, state, cfg);
        let publish = || Request {
            method: "POST".into(),
            path: "/v1/publish".into(),
            headers: [("X-GitHub-Token".into(), "fixture-device-token".into())].into(),
            body: serde_json::to_vec(&json!({"repo":"team/repo","tag":"v1.0.0","commit":SHA}))
                .unwrap(),
        };
        let result = service.handle(publish()).await;
        assert_eq!(
            result.status,
            202,
            "{}",
            String::from_utf8_lossy(&result.body)
        );
        let held: Value = serde_json::from_slice(&result.body).unwrap();
        let state = DoState::new(&backend, clock);
        state
            .remove_hold(held["id"].as_str().unwrap())
            .await
            .unwrap();
        assert!(service.writer().package_keys().await.unwrap().is_empty());
        assert_eq!(state.counter("publish:owner:team", 86_400).await, 1);

        let result = service.handle(publish()).await;
        assert_eq!(
            result.status,
            429,
            "{}",
            String::from_utf8_lossy(&result.body)
        );
        let denial: Value = serde_json::from_slice(&result.body).unwrap();
        assert_eq!(denial["error"]["kind"], "owner_publish_limit");
        assert_eq!(state.counter("publish:owner:team", 86_400).await, 1);
        assert_eq!(http.requests.borrow().len(), 9);
    });
}

#[test]
fn repo_uses_separate_owner_lookup_and_preserves_the_callers_permissions() {
    run(async {
        let http = FakeHttp::default();
        http.json(serde_json::json!({
            "id": 22, "owner": {"login": "Team", "id": 11},
            "default_branch": "main", "permissions": {"admin": false, "push": true}
        }));
        http.json(
            serde_json::json!({"id": 11, "login": "Team", "created_at": "2023-01-01T00:00:00Z"}),
        );
        http.json(
            serde_json::json!({"id": 55, "login": "author", "created_at": "2024-01-01T00:00:00Z"}),
        );
        let github = github(&http);
        let repo = github
            .repo(Some("fixture-user-token"), "team/repo")
            .await
            .unwrap();
        assert_eq!(
            (repo.id, repo.owner_id, repo.owner_login.as_str()),
            (22, 11, "Team")
        );
        assert_eq!(repo.default_branch, "main");
        assert_eq!(repo.owner_created_at.to_string(), "2023-01-01T00:00:00Z");
        assert!(!repo.permissions.admin && repo.permissions.push);
        assert_eq!(github.user("fixture-user-token").await.unwrap().id, 55);
        let requests = http.requests.borrow();
        assert_eq!(
            requests.iter().map(|r| r.url.as_str()).collect::<Vec<_>>(),
            [
                "https://example.org/api/repos/team/repo",
                "https://example.org/api/users/Team",
                "https://example.org/api/user",
            ]
        );
        for request in requests.iter() {
            assert_eq!(request.timeout.as_secs(), 10);
            assert_eq!(request.method, "GET");
            assert_eq!(request.headers["User-Agent"], "knacksack-registry");
            assert_eq!(request.headers["Accept"], "application/vnd.github+json");
            assert_eq!(request.headers["X-GitHub-Api-Version"], "2022-11-28");
            assert_eq!(
                request.headers["Authorization"],
                "Bearer fixture-user-token"
            );
        }
    });
}

#[test]
fn resolves_lightweight_and_nested_annotated_tags_and_compares_the_commit() {
    run(async {
        let http = FakeHttp::default();
        http.json(serde_json::json!({"object": {"type": "commit", "sha": SHA}}));
        http.json(serde_json::json!({"object": {"type": "tag", "sha": TAG_SHA}}));
        http.json(serde_json::json!({"object": {"type": "tag", "sha": "c".repeat(40)}}));
        http.json(serde_json::json!({"object": {"type": "commit", "sha": SHA}}));
        http.json(serde_json::json!({"status": "behind"}));
        let github = github(&http);
        assert_eq!(github.resolve_tag("team/repo", "v1").await.unwrap(), SHA);
        assert_eq!(
            github
                .resolve_tag("team/repo", "release/v1#beta")
                .await
                .unwrap(),
            SHA
        );
        assert_eq!(
            github
                .compare("team/repo", "release/stable", SHA)
                .await
                .unwrap(),
            CompareStatus::Behind
        );
        let requests = http.requests.borrow();
        assert!(requests[1].url.ends_with("/git/ref/tags/release/v1%23beta"));
        assert!(requests[2].url.ends_with(&format!("/git/tags/{TAG_SHA}")));
        assert!(
            requests[3]
                .url
                .ends_with(&format!("/git/tags/{}", "c".repeat(40)))
        );
        assert!(
            requests[4]
                .url
                .ends_with(&format!("/compare/release/stable...{SHA}"))
        );
        assert_eq!(
            requests[0].headers["Authorization"],
            "Bearer fixture-api-token"
        );
    });
}

#[test]
fn invalid_paths_fail_before_http_and_upstream_shas_are_validated() {
    run(async {
        let http = FakeHttp::default();
        let github = github(&http);
        for repo in ["a/b/../../c", "a/..", "a/b?secret", "a/b%2fc"] {
            assert_eq!(
                github.repo(None, repo).await.unwrap_err().http_status(),
                400
            );
        }
        for tag in ["a/../b", "a//b", r"a\b", "bad tag", "/a", "a/", "tag.lock"] {
            assert_eq!(
                github
                    .resolve_tag("a/b", tag)
                    .await
                    .unwrap_err()
                    .http_status(),
                400
            );
        }
        assert_eq!(
            github
                .tarball("a/b", "abc?query", 10)
                .await
                .unwrap_err()
                .http_status(),
            400
        );
        assert!(http.requests.borrow().is_empty());
        http.json(serde_json::json!({"object": {"type": "tag", "sha": "../invalid"}}));
        assert_eq!(
            github
                .resolve_tag("a/b", "v1")
                .await
                .unwrap_err()
                .http_status(),
            503
        );
        assert_eq!(http.requests.borrow().len(), 1);
    });
}

#[test]
fn archive_redirect_strips_credentials_and_streaming_stops_at_the_cap() {
    run(async {
        let http = FakeHttp::default();
        http.reply(302, &[("location", ARCHIVE)], &[]);
        let oversized = http.reply(200, &[], &[b"12", b"34", b"unread"]);
        let github = github(&http);
        let error = github.tarball("team/repo", SHA, 3).await.unwrap_err();
        assert_eq!((error.kind, error.http_status()), ("tarball_size", 422));
        assert_eq!(oversized.get(), 2);
        {
            let requests = http.requests.borrow();
            assert!(requests[0].headers.contains_key("Authorization"));
            assert!(
                requests
                    .iter()
                    .all(|request| request.timeout.as_secs() == 60)
            );
            assert_eq!(requests[1].url, ARCHIVE);
            assert!(!requests[1].headers.contains_key("Authorization"));
        }
        http.reply(200, &[], &[b"12", b"3"]);
        assert_eq!(github.tarball("team/repo", SHA, 3).await.unwrap(), b"123");
        http.reply(302, &[("location", "http://example.org/archive")], &[]);
        assert_eq!(
            github
                .tarball("team/repo", SHA, 3)
                .await
                .unwrap_err()
                .http_status(),
            503
        );
        http.reply(
            302,
            &[("location", "https://example.org:9999/archive")],
            &[],
        );
        assert_eq!(
            github
                .tarball("team/repo", SHA, 3)
                .await
                .unwrap_err()
                .http_status(),
            503
        );
    });
}

#[test]
fn endpoints_require_https_and_a_valid_archive_origin() {
    let http = FakeHttp::default();
    for (api, jwks, archive) in [
        ("http://example.org", JWKS, "https://example.org"),
        (API, "http://example.org/jwks", "https://example.org"),
        ("https:///api", JWKS, "https://example.org"),
        (
            "https://example.org/api?query=1",
            JWKS,
            "https://example.org",
        ),
        (
            "https://example.org@other.example.org",
            JWKS,
            "https://example.org",
        ),
        (API, JWKS, "https://example.org/archive"),
    ] {
        assert!(FetchGitHub::new(&http, api, jwks, archive).is_err());
    }
}

#[test]
fn slash_refs_and_the_local_encoded_length_limit() {
    run(async {
        let http = FakeHttp::default();
        let github = github(&http);
        for tag in ["a/../b", "a//b", "release/v1/", "bad\nref"] {
            assert_eq!(
                github
                    .resolve_tag("a/b", tag)
                    .await
                    .unwrap_err()
                    .http_status(),
                400
            );
        }
        assert_eq!(
            github
                .resolve_tag("a/b", &"#".repeat(171))
                .await
                .unwrap_err()
                .http_status(),
            400
        );
        assert!(http.requests.borrow().is_empty());
        http.json(serde_json::json!({"object": {"type": "commit", "sha": SHA}}));
        assert_eq!(github.resolve_tag("a/b", "release/v1").await.unwrap(), SHA);
        assert!(
            http.requests.borrow()[0]
                .url
                .ends_with("/git/ref/tags/release/v1")
        );
        http.json(serde_json::json!({"object": {"type": "commit", "sha": SHA}}));
        let exact = format!("aa{}", "#".repeat(170));
        assert_eq!(github.resolve_tag("a/b", &exact).await.unwrap(), SHA);
    });
}

#[test]
fn annotated_tag_peeling_stops_after_eight_lookups() {
    run(async {
        let http = FakeHttp::default();
        for _ in 0..10 {
            http.json(serde_json::json!({"object": {"type": "tag", "sha": TAG_SHA}}));
        }
        assert_eq!(
            github(&http)
                .resolve_tag("team/repo", "v1")
                .await
                .unwrap_err()
                .http_status(),
            503
        );
        assert_eq!(http.requests.borrow().len(), 9);
        assert_eq!(http.responses.borrow().len(), 1);
    });
}

#[test]
fn jwks_redirect_and_invalid_oauth_client_id_make_no_followup_request() {
    run(async {
        let http = FakeHttp::default();
        let github = github(&http).with_oauth_app("a/../b", "fixture-secret");
        assert!(!github.token_app_matches("fixture-token").await);
        assert!(http.requests.borrow().is_empty());
        let reads = http.reply(
            302,
            &[("location", "https://example.org/keys")],
            &[b"unused"],
        );
        assert_eq!(github.refresh_jwks().await.unwrap_err().http_status(), 503);
        assert!(github.jwks().is_err());
        assert_eq!(http.requests.borrow().len(), 1);
        assert_eq!(reads.get(), 0);
    });
}

#[test]
fn direct_archive_responses_enforce_the_cap_even_if_the_body_reader_ignores_it() {
    run(async {
        let http = FakeHttp::default();
        let github = github(&http);
        http.reply(200, &[], &[b"123"]);
        assert_eq!(github.tarball("team/repo", SHA, 3).await.unwrap(), b"123");
        assert_eq!(http.requests.borrow().len(), 1);
        let reads = http.reply(200, &[], &[b"12", b"34", b"unread"]);
        http.responses
            .borrow_mut()
            .back_mut()
            .unwrap()
            .body
            .ignores_remaining = true;
        let err = github.tarball("team/repo", SHA, 3).await.unwrap_err();
        assert_eq!((err.kind, err.http_status()), ("tarball_size", 422));
        assert_eq!(reads.get(), 2);
        assert_eq!(http.requests.borrow().len(), 2);
    });
}

#[test]
fn request_timeout_is_retryable_and_uses_the_archive_budget_only_for_archives() {
    run(async {
        let http = FakeHttp::default();
        let github = github(&http);
        for error in [
            github.user("fixture-token").await.unwrap_err(),
            github.tarball("team/repo", SHA, 10).await.unwrap_err(),
        ] {
            assert_eq!(
                (error.kind, error.http_status()),
                ("github_unavailable", 503)
            );
        }
        let requests = http.requests.borrow();
        assert_eq!(requests[0].timeout.as_secs(), 10);
        assert_eq!(requests[1].timeout.as_secs(), 60);
    });
}

#[test]
fn oauth_check_uses_basic_auth_and_keeps_credentials_out_of_debug_and_errors() {
    run(async {
        use base64::{Engine, engine::general_purpose::STANDARD};

        let http = FakeHttp::default();
        http.json(serde_json::json!({"app": {"client_id": "test.client"}, "token": "fixture-device-token"}));
        let github = github(&http);
        assert!(github.token_app_matches("fixture-device-token").await);
        http.reply(404, &[], &[b"fixture-device-token"]);
        assert!(!github.token_app_matches("fixture-device-token").await);
        http.reply(500, &[], &[b"fixture-device-token"]);
        let error = github.user("fixture-device-token").await.unwrap_err();
        let requests = http.requests.borrow();
        let request = &requests[0];
        assert_eq!(request.method, "POST");
        assert_eq!(
            request.url,
            "https://example.org/api/applications/test.client/token"
        );
        assert_eq!(request.headers["Content-Type"], "application/json");
        let basic = request.headers["Authorization"]
            .strip_prefix("Basic ")
            .unwrap();
        assert_eq!(
            STANDARD.decode(basic).unwrap(),
            b"test.client:fixture-oauth-secret"
        );
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(request.body.as_ref().unwrap()).unwrap(),
            serde_json::json!({"access_token": "fixture-device-token"})
        );
        let diagnostic = format!("{github:?} {requests:?} {error:?} {error}");
        for secret in [
            basic,
            "fixture-api-token",
            "fixture-oauth-secret",
            "fixture-device-token",
        ] {
            assert!(!diagnostic.contains(secret));
        }
    });
}

#[test]
fn status_mapping_and_jwks_cache_preserve_retryability_and_the_last_good_keys() {
    run(async {
        let http = FakeHttp::default();
        let github = github(&http);
        assert_eq!(github.jwks().unwrap_err().http_status(), 503);
        http.json(serde_json::json!({"keys": [{"kid": "known", "kty": "RSA"}]}));
        github.refresh_jwks().await.unwrap();
        assert_eq!(github.jwks().unwrap().keys[0].kid.as_deref(), Some("known"));
        http.reply(500, &[], &[]);
        assert_eq!(github.refresh_jwks().await.unwrap_err().http_status(), 503);
        assert_eq!(github.jwks().unwrap().keys[0].kid.as_deref(), Some("known"));
        for (upstream, headers, downstream) in [
            (404, vec![], 404),
            (403, vec![("X-RateLimit-Remaining", "0")], 429),
            (403, vec![], 403),
            (429, vec![("Retry-After", "30")], 429),
            (502, vec![], 503),
        ] {
            let reads = http.reply(upstream, &headers, &[b"token reflected by upstream"]);
            assert_eq!(
                github
                    .user("token reflected by upstream")
                    .await
                    .unwrap_err()
                    .http_status(),
                downstream
            );
            assert_eq!(reads.get(), 0);
        }
        let requests = http.requests.borrow();
        assert_eq!(requests[0].url, JWKS);
        assert!(!requests[0].headers.contains_key("Authorization"));
    });
}

#[test]
fn cached_jwks_expire_and_a_later_success_restores_them() {
    use knacksack_index::registry::Timestamp;
    use std::cell::Cell;

    run(async {
        let http = FakeHttp::default();
        let start: Timestamp = "2026-12-21T00:00:00Z".parse().unwrap();
        let now = std::rc::Rc::new(Cell::new(start));
        let clock = now.clone();
        let github = github(&http).with_time_source(move || clock.get());
        http.json(serde_json::json!({"keys": [{"kid": "first", "kty": "RSA"}]}));
        github.refresh_jwks().await.unwrap();
        now.set(start.checked_add_seconds(86_400).unwrap());
        assert!(github.jwks().is_ok());
        now.set(start.checked_add_seconds(86_401).unwrap());
        http.reply(500, &[], &[]);
        assert!(github.refresh_jwks().await.is_err());
        assert!(github.jwks().is_err());
        http.json(serde_json::json!({"keys": [{"kid": "next", "kty": "RSA"}]}));
        github.refresh_jwks().await.unwrap();
        assert_eq!(github.jwks().unwrap().keys[0].kid.as_deref(), Some("next"));
        assert_eq!(github.jwks_age_secs(), Some(0));
    });
}

#[test]
fn invalid_hosted_kill_switch_refuses_hold_release_without_contacting_github() {
    use registry_service::{
        handlers::Service, index::IndexWriter, state::MemoryState, store::MemoryStore,
        traits::Ed25519Signer,
    };
    use registry_worker::{clock::FixedClock, config::load_hosted};

    run(async {
        let config = load_hosted("production", "", Some("invalid")).unwrap();
        let clock = FixedClock::new("2026-12-21T00:00:00Z".parse().unwrap());
        let writer = IndexWriter::open(
            MemoryStore::default(),
            Ed25519Signer::new("test", &[7; 32]),
            clock,
            &config.service,
        )
        .await;
        let http = FakeHttp::default();
        let service = Service::new(
            github(&http),
            writer,
            MemoryState::new(clock),
            config.service,
        );
        let error = service.release_due_holds().await.unwrap_err();
        assert_eq!(error.kind, "publish_disabled");
        assert!(http.requests.borrow().is_empty());
    });
}
