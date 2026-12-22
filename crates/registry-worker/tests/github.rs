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
}

impl HttpBody for FakeBody {
    async fn next_chunk(&mut self, remaining: usize) -> Result<Option<Vec<u8>>, BodyError> {
        self.reads.set(self.reads.get() + 1);
        match self.chunks.pop_front() {
            Some(chunk) if chunk.len() > remaining => Err(BodyError::LimitExceeded),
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
        .with_api_token("fixture-api-token")
        .with_oauth_app("test.client", "fixture-oauth-secret")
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
        assert!(
            requests[1]
                .url
                .ends_with("/git/ref/tags/release%2Fv1%23beta")
        );
        assert!(requests[2].url.ends_with(&format!("/git/tags/{TAG_SHA}")));
        assert!(
            requests[3]
                .url
                .ends_with(&format!("/git/tags/{}", "c".repeat(40)))
        );
        assert!(
            requests[4]
                .url
                .ends_with(&format!("/compare/release%2Fstable...{SHA}"))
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
        let mut github = github(&http);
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
