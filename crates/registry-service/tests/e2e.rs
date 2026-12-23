use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::{Compression, write::GzEncoder};
use knacksack_index::registry::{
    KeysFile, Meta, PackageFile, ShortNameHint, Snapshot, Timestamp, YankKind,
};
use registry_service::{
    auth,
    config::ServiceConfig,
    handlers::{Request, Response, Service},
    index::IndexWriter,
    operator::{OperatorRequest, OperatorSignature},
    state::MemoryState,
    store::{Expect, MemoryStore, Store},
    traits,
    traits::{
        Clock, CompareStatus, Ed25519Signer, GhRepo, GhUser, GitHub, Jwks, ServiceError, Signer,
    },
    verify,
};
use serde_json::{Value, json};

#[allow(dead_code)]
#[path = "../src/test_support.rs"]
mod test_support;

use test_support::{
    COMMIT, FakeGitHub, TestClock, block_on, claims, keys_fixture, now, token_with,
};

#[derive(Clone)]
struct Github {
    oidc_keys: Rc<Jwks>,
    repo: Rc<RefCell<GhRepo>>,
    archive: Rc<RefCell<Vec<u8>>>,
    calls: Rc<Cell<u64>>,
    comparison: Rc<Cell<CompareStatus>>,
    repo_error: Rc<Cell<bool>>,
    missing_tag: Rc<Cell<bool>>,
    yield_repo: Rc<Cell<bool>>,
}

impl Github {
    fn count(&self) {
        self.calls.set(self.calls.get() + 1);
    }
}

impl GitHub for Github {
    fn jwks(&self) -> Result<std::borrow::Cow<'_, Jwks>, ServiceError> {
        Ok(std::borrow::Cow::Borrowed(&self.oidc_keys))
    }
    async fn token_app_matches(&self, token: &str) -> bool {
        self.count();
        token == "device-token"
    }
    async fn repo(&self, token: Option<&str>, repo: &str) -> Result<GhRepo, ServiceError> {
        self.count();
        if self.yield_repo.replace(false) {
            let mut yielded = false;
            std::future::poll_fn(|cx| {
                if std::mem::replace(&mut yielded, true) {
                    std::task::Poll::Ready(())
                } else {
                    cx.waker().wake_by_ref();
                    std::task::Poll::Pending
                }
            })
            .await;
        }
        assert_eq!(repo, "team/repo");
        assert!(token.is_none_or(|value| value == "device-token"));
        if self.repo_error.get() {
            return Err(ServiceError::new(
                "adapter_error",
                traits::Status::Unavailable,
                format!("upstream detail about {}", token.unwrap_or_default()),
            ));
        }
        Ok(self.repo.borrow().clone())
    }
    async fn user(&self, token: &str) -> Result<GhUser, ServiceError> {
        self.count();
        assert_eq!(token, "device-token");
        Ok(GhUser {
            id: 33,
            login: "member".into(),
            created_at: now(),
        })
    }
    async fn resolve_tag(&self, _: &str, _: &str) -> Result<String, ServiceError> {
        self.count();
        if self.missing_tag.get() {
            return Err(ServiceError::new(
                "tag_not_found",
                traits::Status::NotFound,
                "tag not found",
            ));
        }
        Ok(COMMIT.into())
    }
    async fn compare(&self, _: &str, _: &str, _: &str) -> Result<CompareStatus, ServiceError> {
        self.count();
        Ok(self.comparison.get())
    }
    async fn tarball(&self, _: &str, _: &str, _: usize) -> Result<Vec<u8>, ServiceError> {
        self.count();
        Ok(self.archive.borrow().clone())
    }
}

const PACKAGE: &str = "team/demo";
const PATH: &str = "v1/p/team/demo.jsonl";
type TestService = Service<MemoryStore, Ed25519Signer, TestClock, Github, MemoryState<TestClock>>;

struct Fixture {
    service: TestService,
    github: Github,
    clock: TestClock,
    root: ed25519_dalek::VerifyingKey,
    operators: [Ed25519Signer; 2],
}

const STOP_HOOK: &str = r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"x"}]}]}}"#;

impl Fixture {
    async fn new(mut cfg: ServiceConfig) -> Self {
        let clock = TestClock::default();
        let github = Github {
            oidc_keys: Rc::new(test_support::jwks()),
            repo: Rc::new(RefCell::new(FakeGitHub::default().repo)),
            archive: Rc::new(RefCell::new(Vec::new())),
            calls: Rc::new(Cell::new(0)),
            comparison: Rc::new(Cell::new(CompareStatus::Behind)),
            repo_error: Rc::new(Cell::new(false)),
            missing_tag: Rc::new(Cell::new(false)),
            yield_repo: Rc::new(Cell::new(false)),
        };
        let store = MemoryStore::default();
        let (keys, signer, root) = keys_fixture();
        store
            .put("v1/keys.json", &keys, Expect::Absent)
            .await
            .unwrap();
        let operators = [
            Ed25519Signer::new("one", &[3; 32]),
            Ed25519Signer::new("two", &[4; 32]),
        ];
        cfg.operator_keys.extend(
            operators
                .iter()
                .map(|key| (key.key_id().into(), STANDARD.encode(key.public_key()))),
        );
        let writer = IndexWriter::new(store, signer, clock.clone(), cfg.meta_ttl_hours);
        let service = Service::new(github.clone(), writer, MemoryState::new(clock.clone()), cfg);
        let fixture = Self {
            service,
            github,
            clock,
            root,
            operators,
        };
        fixture.manifest("1.0.0", false);
        fixture
    }

    fn manifest(&self, version: &str, hook: bool) {
        if hook {
            self.package_files(
                version,
                "\n[hooks.\"hooks/hooks.json:stop:0:0\"]\n",
                &[("hooks/hooks.json", STOP_HOOK)],
            );
        } else {
            self.package_files(version, "", &[]);
        }
    }

    /// Publishes a package with a hooks file and no `[hooks.*]` table.
    fn undeclared_hooks(&self, version: &str) {
        self.package_files(version, "", &[("hooks/hooks.json", STOP_HOOK)]);
    }

    fn package_files(&self, version: &str, extra: &str, files: &[(&str, &str)]) {
        let text = format!("[package]\nname='demo'\nversion='{version}'\n{extra}");
        let mut archive = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::default()));
        let manifest = [("ks.toml", text.as_str())];
        for (path, body) in manifest.iter().chain(files) {
            let mut header = tar::Header::new_gnu();
            header.set_size(body.len() as u64);
            header.set_mode(0o644);
            archive
                .append_data(&mut header, format!("root/{path}"), body.as_bytes())
                .unwrap();
        }
        *self.github.archive.borrow_mut() = archive.into_inner().unwrap().finish().unwrap();
    }

    fn token(&self, jti: &str, tag: &str, workflow: Option<&str>) -> String {
        let at = self.clock.now().unix_seconds();
        let mut data = claims();
        data["jti"] = json!(jti);
        data["ref"] = json!(format!("refs/tags/{tag}"));
        data["exp"] = json!(at + 60);
        data["nbf"] = json!(at);
        data["iat"] = json!(at);
        if let Some(workflow) = workflow {
            data["job_workflow_ref"] = json!(workflow);
        }
        token_with("test-key", &data)
    }

    async fn package(&self) -> PackageFile {
        self.service
            .writer()
            .package(&PACKAGE.parse().unwrap())
            .await
            .unwrap()
            .unwrap()
    }

    async fn publish(&self, tag: &str, token: Option<&str>) -> Response {
        self.service
            .handle(request(
                "/v1/publish",
                json!({"repo":"team/repo","tag":tag,"commit":COMMIT}),
                token,
            ))
            .await
    }

    async fn operator(
        &self,
        action: &str,
        nonce: &str,
        body: Value,
        signers: &[usize],
    ) -> Response {
        let mut signed = OperatorRequest {
            action: action.into(),
            issued_at: self.clock.now(),
            nonce: nonce.into(),
            body: body.to_string(),
            signatures: Vec::new(),
        };
        let message = signed.signed_message("production");
        signed.signatures = signers
            .iter()
            .map(|&index| {
                let key = &self.operators[index];
                OperatorSignature {
                    key_id: key.key_id().into(),
                    value: STANDARD.encode(key.sign(message.as_bytes())),
                }
            })
            .collect();
        let signatures = signed
            .signatures
            .iter()
            .map(|sig| json!({"key_id":sig.key_id,"value":sig.value}))
            .collect::<Vec<_>>();
        self.service.handle(Request {
            method: "POST".into(), path: format!("/v1/operator/{action}"), headers: BTreeMap::new(),
            body: json!({"action":signed.action,"issued_at":signed.issued_at.to_string(),"nonce":signed.nonce,"body":signed.body,"signatures":signatures}).to_string().into_bytes(),
        }).await
    }
}

fn request(path: &str, body: Value, token: Option<&str>) -> Request {
    let (name, value) = token.map_or(("X-GitHub-Token", "device-token".into()), |token| {
        ("Authorization", format!("Bearer {token}"))
    });
    Request {
        method: "POST".into(),
        path: path.into(),
        headers: BTreeMap::from([(name.into(), value)]),
        body: body.to_string().into_bytes(),
    }
}

fn json_body(response: &Response) -> Value {
    serde_json::from_slice(&response.body).unwrap()
}

fn status(response: Response, code: u16) -> Value {
    assert_eq!(
        response.status,
        code,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    json_body(&response)
}

#[test]
fn oidc_publish_signs_index_and_rejects_replay_and_changed_workflow() {
    block_on(async {
        let f = Fixture::new(ServiceConfig::default()).await;
        let workflow = "Team/Repo/.github/workflows/publish.yml";
        let token = f.token(
            "first",
            "v1.0.0",
            Some(&format!("{workflow}@refs/tags/v1.0.0")),
        );
        status(f.publish("v1.0.0", Some(&token)).await, 201);
        let store = f.service.writer().store();
        let get =
            |path| async move { String::from_utf8(store.get(path).await.unwrap().0).unwrap() };
        let package = get(PATH).await;
        let hint = get("v1/s/demo.json").await;
        let snapshot = get("v1/snapshot.json").await;
        let meta = Meta::parse(&get("v1/meta.json").await).unwrap();
        let keys = KeysFile::parse(&get("v1/keys.json").await).unwrap();
        let parsed = Snapshot::parse(&snapshot).unwrap();
        let sig = |value: &str| {
            ed25519_dalek::Signature::from_slice(&STANDARD.decode(value).unwrap()).unwrap()
        };
        f.root
            .verify_strict(
                keys.signed_message().as_bytes(),
                &sig(&keys.signature.value),
            )
            .unwrap();
        let online = STANDARD
            .decode(&keys.key(&meta.signature.key_id).unwrap().public)
            .unwrap();
        let online = ed25519_dalek::VerifyingKey::from_bytes(&online.try_into().unwrap()).unwrap();
        online
            .verify_strict(
                meta.signed_message().as_bytes(),
                &sig(&meta.signature.value),
            )
            .unwrap();
        PackageFile::parse(&PACKAGE.parse().unwrap(), &package).unwrap();
        ShortNameHint::parse(&hint).unwrap();
        parsed.check_file(PATH, package.as_bytes()).unwrap();
        parsed
            .check_file("v1/s/demo.json", hint.as_bytes())
            .unwrap();
        f.service.writer().check_consistency().await.unwrap();
        let yank = request(
            "/v1/yank",
            json!({"key":PACKAGE,"repo":"team/repo","version":"1.0.0"}),
            Some(&token),
        );
        assert_eq!(
            status(f.service.handle(yank).await, 409)["error"]["kind"],
            "replayed_jti"
        );
        f.manifest("1.0.1", false);
        let same = f.token(
            "same",
            "v1.0.1",
            Some(&format!("{workflow}@refs/tags/v1.0.1")),
        );
        status(f.publish("v1.0.1", Some(&same)).await, 201);
        f.manifest("1.0.2", false);
        let changed = f.token(
            "changed",
            "v1.0.2",
            Some("Team/Repo/.github/workflows/other.yml@refs/tags/v1.0.2"),
        );
        assert_eq!(
            status(f.publish("v1.0.2", Some(&changed)).await, 403)["error"]["kind"],
            "workflow_mismatch"
        );
    });
}

#[test]
fn holds_release_at_cron_time_and_operator_can_reject_a_hold() {
    block_on(async {
        let f = Fixture::new(ServiceConfig::default()).await;
        f.manifest("1.0.0", true);
        let held = status(f.publish("v1.0.0", None).await, 202);
        assert!(f.service.writer().store().get(PATH).await.is_none());
        assert!(f.service.release_due_holds().await.unwrap().is_empty());
        let time: Timestamp = held["release_at"].as_str().unwrap().parse().unwrap();
        f.clock.set(time);
        assert!(f.service.release_due_holds().await.unwrap()[0].1.is_ok());
        assert_eq!(
            f.package()
                .await
                .versions
                .values()
                .next()
                .unwrap()
                .record
                .published_at,
            time
        );

        f.manifest("1.0.1", false);
        let held = status(f.publish("v1.0.1", None).await, 202);
        assert_eq!(
            status(
                f.operator(
                    "reject-hold",
                    "unsafe-reason",
                    json!({"id":held["id"], "reason":"unsafe\u{202e}reason"}),
                    &[0]
                )
                .await,
                422
            )["error"]["kind"],
            "invalid_text"
        );
        let reject = json!({"id":held["id"], "reason":"retired before release"});
        status(
            f.operator("reject-hold", "reject", reject.clone(), &[0])
                .await,
            200,
        );
        assert_eq!(
            status(f.operator("reject-hold", "reject", reject, &[0]).await, 409)["error"]["kind"],
            "replayed_nonce"
        );
        f.clock.set(time.checked_add_seconds(24 * 3600).unwrap());
        assert!(f.service.release_due_holds().await.unwrap().is_empty());
        assert_eq!(f.package().await.versions.len(), 1);
    });
}

#[test]
fn undeclared_hook_files_are_held_and_released_like_declared_ones() {
    block_on(async {
        let f = Fixture::new(ServiceConfig::default()).await;
        f.undeclared_hooks("1.0.0");
        let held = status(f.publish("v1.0.0", None).await, 202);
        assert!(f.service.writer().store().get(PATH).await.is_none());
        let time: Timestamp = held["release_at"].as_str().unwrap().parse().unwrap();
        f.clock.set(time);
        assert!(f.service.release_due_holds().await.unwrap()[0].1.is_ok());
        let package = f.package().await;
        let record = &package.versions.values().next().unwrap().record;
        assert_eq!(record.published_at, time);
        assert!(
            record
                .checks
                .flagged
                .contains(&"undeclared hooks: hooks/hooks.json:stop:0:0".to_owned())
        );

        // The same undeclared set on the next version publishes at once.
        f.undeclared_hooks("1.0.1");
        status(f.publish("v1.0.1", None).await, 201);
        // A version that ships none of it is a change and is held.
        f.manifest("1.0.2", false);
        status(f.publish("v1.0.2", None).await, 202);
    });
}

#[test]
fn a_package_with_a_language_server_and_module_is_held_then_indexed() {
    block_on(async {
        let f = Fixture::new(ServiceConfig::default()).await;
        f.package_files(
            "1.0.0",
            "[lsp.pyright]\nexec = ['pyright']\n",
            &[
                (".lsp.json", r#"{"pyright":{"command":"pyright"}}"#),
                ("hooks/hooks.json", r#"{"modules":["../code/mod.js"]}"#),
                ("code/mod.js", "export {};"),
            ],
        );
        let held = status(f.publish("v1.0.0", None).await, 202);
        let release = f.clock.now().checked_add_seconds(24 * 3600).unwrap();
        assert_eq!(held["release_at"], release.to_string());
        assert!(f.service.writer().store().get(PATH).await.is_none());

        f.clock.set(release);
        assert!(f.service.release_due_holds().await.unwrap()[0].1.is_ok());
        let package = f.package().await;
        let record = &package.versions.values().next().unwrap().record;
        assert_eq!(record.executables.len(), 1);
        let server = &record.executables[0];
        assert_eq!(server.kind.as_str(), "lsp");
        assert_eq!(server.id, "pyright");
        assert_eq!(server.declared.exec, ["pyright"]);
        assert!(
            record
                .checks
                .flagged
                .contains(&"undeclared modules: code/mod.js".into())
        );
        assert!(
            record
                .checks
                .flagged
                .iter()
                .any(|flag| flag.starts_with("undeclared content: sha256:"))
        );
    });
}

#[test]
fn owner_and_operator_actions_and_transfer_use_immutable_ids() {
    block_on(async {
        let f = Fixture::new(ServiceConfig::default()).await;
        status(f.publish("v1.0.0", None).await, 201);
        let action = json!({"key":PACKAGE,"version":"1.0.0","reason":"test"});
        status(
            f.service
                .handle(request("/v1/yank", action.clone(), None))
                .await,
            200,
        );
        assert_eq!(
            f.package().await.versions.values().next().unwrap().yank,
            Some(YankKind::Yank)
        );
        status(
            f.service
                .handle(request("/v1/unyank", action.clone(), None))
                .await,
            200,
        );
        status(
            f.operator("malware-yank", "malware", action.clone(), &[0])
                .await,
            200,
        );
        assert_eq!(
            status(
                f.service.handle(request("/v1/unyank", action, None)).await,
                403
            )["error"]["kind"],
            "malware_yank"
        );
        status(
            f.operator(
                "delist",
                "delist",
                json!({"key":PACKAGE,"reason":"retain explicit install"}),
                &[0],
            )
            .await,
            200,
        );
        assert!(f.package().await.is_delisted());

        f.manifest("1.0.1", false);
        f.github.repo.borrow_mut().owner_id = 44;
        assert_eq!(
            status(f.publish("v1.0.1", None).await, 403)["error"]["kind"],
            "package_identity_mismatch"
        );
        let transfer =
            json!({"key":PACKAGE,"owner_id":44,"repo_id":22,"reason":"verified transfer"});
        status(
            f.operator("transfer", "transfer-1", transfer.clone(), &[0])
                .await,
            403,
        );
        status(
            f.operator("transfer", "transfer-2", transfer.clone(), &[0, 0])
                .await,
            403,
        );
        status(
            f.operator("transfer", "transfer-3", transfer, &[0, 1])
                .await,
            200,
        );
        status(f.publish("v1.0.1", None).await, 201);
        assert_eq!(f.package().await.latest_ids(), (44, 22));
    });
}

#[test]
fn cheap_limits_run_before_github_and_wrong_owner_fails() {
    block_on(async {
        let f = Fixture::new(ServiceConfig {
            kill_switch: true,
            ..Default::default()
        })
        .await;
        status(f.publish("v1.0.0", None).await, 503);
        assert_eq!(f.github.calls.get(), 0);

        let f = Fixture::new(ServiceConfig {
            global_daily_publishes: 1,
            ..Default::default()
        })
        .await;
        status(f.publish("v1.0.0", None).await, 201);
        let before = f.github.calls.get();
        status(f.publish("v1.0.1", None).await, 429);
        assert_eq!(f.github.calls.get(), before);

        let f = Fixture::new(ServiceConfig::default()).await;
        let token = f.token("wrong-owner", "v1.0.0", None);
        let request = request(
            "/v1/publish",
            json!({"repo":"other/repo","tag":"v1.0.0","commit":COMMIT}),
            Some(&token),
        );
        status(f.service.handle(request).await, 403);
        assert!(f.service.writer().store().get(PATH).await.is_none());
    });
}

#[test]
fn rejects_release_after_the_repository_owner_changes() {
    block_on(async {
        let f = Fixture::new(ServiceConfig::default()).await;
        f.manifest("1.0.0", true);
        let held = status(f.publish("v1.0.0", None).await, 202);
        f.clock
            .set(held["release_at"].as_str().unwrap().parse().unwrap());
        f.github.repo.borrow_mut().owner_id = 44;
        let outcomes = f.service.release_due_holds().await.unwrap();
        assert_eq!(
            outcomes[0].1.as_ref().unwrap_err().kind,
            "repo_identity_mismatch"
        );
        assert!(f.service.writer().store().get(PATH).await.is_none());
    });
}

#[test]
fn redaction_can_edit_text_but_cannot_change_identity() {
    block_on(async {
        let f = Fixture::new(ServiceConfig::default()).await;
        status(f.publish("v1.0.0", None).await, 201);
        let store = f.service.writer().store();
        let original = String::from_utf8(store.get(PATH).await.unwrap().0).unwrap();
        let changed_owner = original.replace("\"owner_id\":11", "\"owner_id\":44");
        let reply = f
            .operator(
                "redact",
                "bad",
                json!({"path":PATH,"replacement":changed_owner}),
                &[0, 1],
            )
            .await;
        assert_eq!(status(reply, 403)["error"]["kind"], "invalid_redaction");
        let cleaned = original.replace("\"description\":null", "\"description\":\"redacted\"");
        status(
            f.operator(
                "redact",
                "good",
                json!({"path":PATH,"replacement":cleaned}),
                &[0, 1],
            )
            .await,
            200,
        );
        assert_eq!(store.get(PATH).await.unwrap().0, cleaned.as_bytes());
        f.service.writer().check_consistency().await.unwrap();
    });
}

#[test]
fn applies_the_lower_per_owner_limit_before_github_calls() {
    block_on(async {
        let f = Fixture::new(ServiceConfig {
            publishes_per_new_owner_per_day: 1,
            ..Default::default()
        })
        .await;
        f.manifest("1.0.0", true);
        status(f.publish("v1.0.0", None).await, 202);
        f.manifest("1.0.1", true);
        status(f.publish("v1.0.1", None).await, 202);
    });
}

#[test]
fn rejects_replay_before_github_without_spending_publish_quota() {
    block_on(async {
        let f = Fixture::new(ServiceConfig {
            global_daily_publishes: 2,
            ..Default::default()
        })
        .await;
        let used = f.token("already-used", "v1.0.0", None);
        status(f.publish("v1.0.0", Some(&used)).await, 201);
        let before = f.github.calls.get();
        assert_eq!(
            status(f.publish("v1.0.0", Some(&used)).await, 409)["error"]["kind"],
            "replayed_jti"
        );
        assert_eq!(f.github.calls.get(), before);
        f.manifest("1.0.1", false);
        status(f.publish("v1.0.1", None).await, 201);
        let before = f.github.calls.get();
        assert_eq!(
            status(f.publish("v1.0.0", Some(&used)).await, 409)["error"]["kind"],
            "replayed_jti"
        );
        assert_eq!(f.github.calls.get(), before);
    });
}

#[test]
fn concurrent_uses_of_one_oidc_token_make_only_one_set_of_github_calls() {
    block_on(async {
        use std::{
            future::Future,
            task::{Context, Waker},
        };

        let f = Fixture::new(ServiceConfig::default()).await;
        let token = f.token("in-flight", "v1.0.0", None);
        f.github.yield_repo.set(true);
        let mut first = std::pin::pin!(f.publish("v1.0.0", Some(&token)));
        assert!(
            first
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_pending()
        );
        let calls = f.github.calls.get();
        let second = f.publish("v1.0.0", Some(&token)).await;
        assert_eq!(status(second, 409)["error"]["kind"], "replayed_jti");
        assert_eq!(f.github.calls.get(), calls);
        status(first.await, 201);
        assert_eq!(f.github.calls.get(), 4);
    });
}

#[test]
fn a_token_used_for_a_missing_tag_cannot_be_retried() {
    block_on(async {
        let f = Fixture::new(ServiceConfig::default()).await;
        let token = f.token("missing", "v1.0.0", None);
        f.github.missing_tag.set(true);
        assert_eq!(
            status(f.publish("v1.0.0", Some(&token)).await, 404)["error"]["kind"],
            "tag_not_found"
        );
        let before = f.github.calls.get();
        f.github.missing_tag.set(false);
        assert_eq!(
            status(f.publish("v1.0.0", Some(&token)).await, 409)["error"]["kind"],
            "replayed_jti"
        );
        assert_eq!(f.github.calls.get(), before);
    });
}

#[test]
fn replayed_yank_does_not_call_github() {
    block_on(async {
        let f = Fixture::new(ServiceConfig::default()).await;
        status(f.publish("v1.0.0", None).await, 201);
        let token = f.token("yank", "v1.0.0", None);
        let yank = || {
            request(
                "/v1/yank",
                json!({"key":PACKAGE,"version":"1.0.0"}),
                Some(&token),
            )
        };
        status(f.service.handle(yank()).await, 200);
        let before = f.github.calls.get();
        assert_eq!(
            status(f.service.handle(yank()).await, 409)["error"]["kind"],
            "replayed_jti"
        );
        assert_eq!(f.github.calls.get(), before);
    });
}

#[test]
fn rejecting_the_last_hold_clears_the_pin_created_for_that_package() {
    block_on(async {
        let f = Fixture::new(ServiceConfig::default()).await;
        f.manifest("1.0.0", true);
        let token = f.token("first-hold", "v1.0.0", None);
        let first = status(f.publish("v1.0.0", Some(&token)).await, 202);
        f.manifest("1.0.1", true);
        let token = f.token("second-hold", "v1.0.1", None);
        let second = status(f.publish("v1.0.1", Some(&token)).await, 202);
        status(
            f.operator(
                "reject-hold",
                "reject-first",
                json!({"id":first["id"]}),
                &[0],
            )
            .await,
            200,
        );
        f.manifest("1.0.2", false);
        let other = "Team/Repo/.github/workflows/other.yml@refs/heads/main";
        let token = f.token("pin-still-set", "v1.0.2", Some(other));
        assert_eq!(
            status(f.publish("v1.0.2", Some(&token)).await, 403)["error"]["kind"],
            "workflow_mismatch"
        );
        status(
            f.operator(
                "reject-hold",
                "reject-last",
                json!({"id":second["id"]}),
                &[0],
            )
            .await,
            200,
        );
        let token = f.token("pin-cleared", "v1.0.2", Some(other));
        status(f.publish("v1.0.2", Some(&token)).await, 201);
    });
}

#[test]
fn expired_hold_clears_its_pin_when_no_package_exists() {
    block_on(async {
        let f = Fixture::new(ServiceConfig {
            hold_max_age_days: 0,
            ..Default::default()
        })
        .await;
        f.manifest("1.0.0", true);
        let token = f.token("expired-hold", "v1.0.0", None);
        let held = status(f.publish("v1.0.0", Some(&token)).await, 202);
        f.clock
            .set(held["release_at"].as_str().unwrap().parse().unwrap());
        f.github.comparison.set(CompareStatus::Ahead);
        assert!(f.service.release_due_holds().await.unwrap()[0].1.is_err());
        f.github.comparison.set(CompareStatus::Behind);
        f.manifest("1.0.1", false);
        let token = f.token(
            "after-expiry",
            "v1.0.1",
            Some("Team/Repo/.github/workflows/other.yml@refs/heads/main"),
        );
        status(f.publish("v1.0.1", Some(&token)).await, 201);
    });
}

#[test]
fn hold_release_refuses_a_different_workflow_pinned_while_pending() {
    block_on(async {
        let f = Fixture::new(ServiceConfig::default()).await;
        f.manifest("1.0.0", true);
        let token = f.token("held", "v1.0.0", None);
        let held = status(f.publish("v1.0.0", Some(&token)).await, 202);
        status(
            f.operator("clear-pin", "clear-held", json!({"key":PACKAGE}), &[0])
                .await,
            200,
        );
        f.manifest("1.0.1", false);
        let token = f.token(
            "changed-pin",
            "v1.0.1",
            Some("Team/Repo/.github/workflows/other.yml@refs/heads/main"),
        );
        status(f.publish("v1.0.1", Some(&token)).await, 201);
        f.clock
            .set(held["release_at"].as_str().unwrap().parse().unwrap());
        let outcomes = f.service.release_due_holds().await.unwrap();
        assert_eq!(
            outcomes[0].1.as_ref().unwrap_err().kind,
            "workflow_mismatch"
        );
        assert_eq!(f.package().await.versions.len(), 1);
    });
}

#[test]
fn a_duplicate_hold_does_not_create_a_pin() {
    block_on(async {
        let f = Fixture::new(ServiceConfig::default()).await;
        f.manifest("1.0.0", true);
        status(f.publish("v1.0.0", None).await, 202);
        let rejected = f.token("duplicate-hold", "v1.0.0", None);
        assert_eq!(
            status(f.publish("v1.0.0", Some(&rejected)).await, 409)["error"]["kind"],
            "hold_already_exists"
        );
        f.manifest("1.0.1", false);
        let other = f.token(
            "other-workflow",
            "v1.0.1",
            Some("Team/Repo/.github/workflows/other.yml@refs/heads/main"),
        );
        status(f.publish("v1.0.1", Some(&other)).await, 201);
    });
}

#[test]
fn rejected_publish_refunds_both_daily_counters() {
    block_on(async {
        let f = Fixture::new(ServiceConfig {
            global_daily_publishes: 1,
            publishes_per_new_owner_per_day: 1,
            ..Default::default()
        })
        .await;
        status(f.publish("v2.0.0", None).await, 422);
        status(f.publish("v1.0.0", None).await, 201);
    });
}

#[test]
fn refuses_to_create_a_hold_that_cannot_fit_the_publish_allowance() {
    block_on(async {
        let f = Fixture::new(ServiceConfig {
            max_package_file_bytes: 8 * 1024 + 256,
            ..ServiceConfig::default()
        })
        .await;
        f.manifest("1.0.0", true);
        let reply = f.publish("v1.0.0", None).await;
        assert_eq!(
            status(reply, 422)["error"]["kind"],
            "package_file_too_large"
        );
    });
}

#[test]
fn clear_pin_permits_another_oidc_workflow_and_device_does_not_create_a_pin() {
    block_on(async {
        let f = Fixture::new(ServiceConfig::default()).await;
        status(f.publish("v1.0.0", None).await, 201);
        f.manifest("1.0.1", false);
        let first = f.token("first", "v1.0.1", None);
        status(f.publish("v1.0.1", Some(&first)).await, 201);
        f.manifest("1.0.2", false);
        let different = f.token(
            "different",
            "v1.0.2",
            Some("Team/Repo/.github/workflows/other.yml@refs/heads/main"),
        );
        assert_eq!(
            status(f.publish("v1.0.2", Some(&different)).await, 403)["error"]["kind"],
            "workflow_mismatch"
        );
        status(
            f.operator("clear-pin", "clear", json!({"key":PACKAGE}), &[0])
                .await,
            200,
        );
        assert_eq!(
            status(f.publish("v1.0.2", Some(&different)).await, 409)["error"]["kind"],
            "replayed_jti"
        );
        let after_clear = f.token(
            "after-clear",
            "v1.0.2",
            Some("Team/Repo/.github/workflows/other.yml@refs/heads/main"),
        );
        status(f.publish("v1.0.2", Some(&after_clear)).await, 201);
    });
}

#[test]
fn transfer_clears_the_old_workflow_pin_and_blocks_a_pending_old_owner() {
    block_on(async {
        let f = Fixture::new(ServiceConfig::default()).await;
        let token = f.token("original", "v1.0.0", None);
        status(f.publish("v1.0.0", Some(&token)).await, 201);
        f.manifest("1.0.1", true);
        let held = status(f.publish("v1.0.1", None).await, 202);
        status(
            f.operator(
                "transfer",
                "transfer",
                json!({"key":PACKAGE,"owner_id":44,"repo_id":22,"reason":"owner changed"}),
                &[0, 1],
            )
            .await,
            200,
        );
        f.clock
            .set(held["release_at"].as_str().unwrap().parse().unwrap());
        let released = f.service.release_due_holds().await.unwrap();
        assert_eq!(
            released[0].1.as_ref().unwrap_err().kind,
            "package_identity_mismatch"
        );

        f.github.repo.borrow_mut().owner_id = 44;
        f.manifest("1.0.2", false);
        let mut data = claims();
        let at = f.clock.now().unix_seconds();
        data["iat"] = json!(at);
        data["nbf"] = json!(at);
        data["exp"] = json!(at + 60);
        data["repository_owner_id"] = json!("44");
        data["jti"] = json!("new-owner");
        data["ref"] = json!("refs/tags/v1.0.2");
        data["job_workflow_ref"] = json!("Team/Repo/.github/workflows/owner.yml@refs/heads/main");
        status(
            f.publish("v1.0.2", Some(&token_with("test-key", &data)))
                .await,
            201,
        );
    });
}

#[test]
fn failed_hold_rechecks_ancestry_and_is_dropped_after_seven_days() {
    block_on(async {
        let f = Fixture::new(ServiceConfig::default()).await;
        f.manifest("1.0.0", true);
        let held = status(f.publish("v1.0.0", None).await, 202);
        let release: Timestamp = held["release_at"].as_str().unwrap().parse().unwrap();
        f.clock.set(release);
        f.github.comparison.set(CompareStatus::Ahead);
        let failed = f.service.release_due_holds().await.unwrap();
        assert_eq!(failed[0].1.as_ref().unwrap_err().kind, "commit_unreachable");
        f.clock
            .set(release.checked_add_seconds(7 * 86_400).unwrap());
        let failed = f.service.release_due_holds().await.unwrap();
        assert_eq!(failed[0].1.as_ref().unwrap_err().kind, "commit_unreachable");
        assert!(f.service.release_due_holds().await.unwrap().is_empty());
        assert_eq!(
            f.service
                .hold_failure(held["id"].as_str().unwrap())
                .await
                .as_deref(),
            Some("commit_unreachable")
        );
    });
}

#[test]
fn owner_action_limits_and_kill_switch_precede_github() {
    block_on(async {
        let f = Fixture::new(ServiceConfig {
            kill_switch: true,
            ..Default::default()
        })
        .await;
        assert_eq!(
            f.service.release_due_holds().await.unwrap_err().kind,
            "publish_disabled"
        );
        status(
            f.service
                .handle(request(
                    "/v1/yank",
                    json!({"key":PACKAGE,"version":"1.0.0"}),
                    None,
                ))
                .await,
            503,
        );
        assert_eq!(f.github.calls.get(), 0);

        let f = Fixture::new(ServiceConfig::parse("owner_actions_per_day = 1").unwrap()).await;
        status(f.publish("v1.0.0", None).await, 201);
        let action = json!({"key":PACKAGE,"version":"1.0.0"});
        status(
            f.service
                .handle(request("/v1/yank", action.clone(), None))
                .await,
            200,
        );
        let before = f.github.calls.get();
        status(
            f.service.handle(request("/v1/unyank", action, None)).await,
            429,
        );
        assert_eq!(f.github.calls.get(), before);
    });
}

#[test]
fn routes_distinguish_unknown_paths_and_wrong_methods_and_bound_request_bodies() {
    block_on(async {
        let f = Fixture::new(ServiceConfig::default()).await;
        for (method, path, code, kind) in [
            ("GET", "/unknown", 404, "unknown_endpoint"),
            (
                "POST",
                "/v1/operator/no-such-action",
                404,
                "unknown_endpoint",
            ),
            ("POST", "/v1/health", 405, "method_not_allowed"),
            ("GET", "/v1/operator/unfreeze", 405, "method_not_allowed"),
        ] {
            let reply = f
                .service
                .handle(Request {
                    method: method.into(),
                    path: path.into(),
                    ..Request::default()
                })
                .await;
            assert_eq!(status(reply, code)["error"]["kind"], kind);
        }
        let reply = f
            .service
            .handle(Request {
                method: "POST".into(),
                path: "/v1/publish".into(),
                body: vec![b'x'; 1024 * 1024 + 1],
                ..Request::default()
            })
            .await;
        assert_eq!(status(reply, 400)["error"]["kind"], "request_body_limit");
        assert_eq!(f.github.calls.get(), 0);
    });
}

#[test]
fn refuses_duplicate_auth_headers_and_scrubs_adapter_credentials() {
    block_on(async {
        let f = Fixture::new(ServiceConfig::default()).await;
        let body = json!({"repo":"team/repo","tag":"v1.0.0","commit":COMMIT});
        let mut duplicate = request("/v1/publish", body.clone(), None);
        duplicate
            .headers
            .insert("x-github-token".into(), "second".into());
        status(f.service.handle(duplicate).await, 401);
        assert_eq!(f.github.calls.get(), 0);
        f.github.repo_error.set(true);
        let reply = f.service.handle(request("/v1/publish", body, None)).await;
        assert!(!String::from_utf8_lossy(&reply.body).contains("device-token"));
        assert_eq!(
            status(reply, 503)["error"]["message"],
            "upstream detail about [redacted]"
        );
    });
}

#[test]
fn operator_unfreeze_requires_a_consistent_repaired_store() {
    block_on(async {
        let f = Fixture::new(ServiceConfig::default()).await;
        status(f.publish("v1.0.0", None).await, 201);
        let store = f.service.writer().store();
        let original = store.get(PATH).await.unwrap().0;
        store.put(PATH, b"damaged", Expect::Any).await.unwrap();
        // The daily job calls resign even when publishing is paused.
        assert_eq!(
            f.service.writer().resign().await.unwrap_err().kind,
            "index_inconsistent"
        );
        let health = || Request {
            method: "GET".into(),
            path: "/v1/health".into(),
            ..Request::default()
        };
        let frozen = status(f.service.handle(health()).await, 503);
        assert_eq!(frozen["frozen"], true);
        assert_eq!(frozen["last_consistency"], "inconsistent");
        assert_eq!(
            f.service.release_due_holds().await.unwrap_err().kind,
            "index_frozen"
        );
        status(
            f.operator("unfreeze", "still-damaged", json!({}), &[0])
                .await,
            503,
        );
        store.put(PATH, &original, Expect::Any).await.unwrap();
        assert_eq!(
            status(f.service.handle(health()).await, 503)["frozen"],
            true
        );
        status(
            f.operator("unfreeze", "repaired", json!({}), &[0]).await,
            200,
        );
        let healthy = status(f.service.handle(health()).await, 200);
        assert_eq!(healthy["frozen"], false);
        assert_eq!(healthy["last_consistency"], "consistent");
        let keys = f
            .service
            .handle(Request {
                method: "GET".into(),
                path: "/v1/keys.json".into(),
                ..Request::default()
            })
            .await;
        assert_eq!(keys.status, 200);
        assert_eq!(keys.body, store.get("v1/keys.json").await.unwrap().0);
    });
}
