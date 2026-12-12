use std::{collections::BTreeMap, sync::atomic::AtomicBool};

use knacksack_index::registry::{PackageFile, PackageKey, Publisher, YankKind};
use semver::Version;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::{
    auth::{Proof, authorize_device, canonical_repo, verify_oidc, workflow_path},
    config::ServiceConfig,
    index::{Gate, IndexWriter, authorize_package, index_expiry, unavailable},
    limits::{check_kill_switch, check_publish_limits, reserve_publish},
    names::check_new_name,
    operator::{OperatorRequest, authorize_operator},
    state::{Hold, State},
    store::Store,
    traits::{Clock, GitHub, ServiceError, Signer, Status},
    verify::{PublishRequest, PublishState, Verified, finish_publish, load_publish},
};

const MAX_BODY: usize = 1024 * 1024;

#[derive(Default)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

pub struct Response {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

impl Response {
    fn json(status: u16, value: Value) -> Self {
        Self::json_bytes(status, value.to_string().into_bytes())
    }

    fn json_bytes(status: u16, body: Vec<u8>) -> Self {
        Self {
            status,
            headers: BTreeMap::from([("content-type".into(), "application/json".into())]),
            body,
        }
    }
}

pub type HoldRelease = (String, Result<(), ServiceError>);

pub struct Service<S, G, C, H, P> {
    github: H,
    writer: IndexWriter<S, G, C>,
    state: P,
    cfg: ServiceConfig,
    busy: AtomicBool,
}

impl<S: Store, G: Signer, C: Clock, H: GitHub, P: State> Service<S, G, C, H, P> {
    pub fn new(github: H, writer: IndexWriter<S, G, C>, state: P, cfg: ServiceConfig) -> Self {
        Self {
            github,
            writer,
            state,
            cfg,
            busy: AtomicBool::new(false),
        }
    }

    pub fn writer(&self) -> &IndexWriter<S, G, C> {
        &self.writer
    }

    pub async fn handle(&self, req: Request) -> Response {
        match self.dispatch(&req).await {
            Ok(response) => response,
            Err(error) => {
                let status = error.http_status();
                let mut message = error.message;
                for (name, value) in &req.headers {
                    let credential = if name.eq_ignore_ascii_case("authorization") {
                        value.split_once(' ').map(|(_, token)| token.trim())
                    } else if name.eq_ignore_ascii_case("x-github-token") {
                        Some(value.trim())
                    } else {
                        None
                    };
                    if let Some(secret) = credential.filter(|secret| !secret.is_empty()) {
                        message = message.replace(secret, "[redacted]");
                    }
                }
                Response::json(
                    status,
                    json!({"status":"error","error":{"kind":error.kind,"message":message}}),
                )
            }
        }
    }

    async fn dispatch(&self, req: &Request) -> Result<Response, ServiceError> {
        if req.body.len() > MAX_BODY {
            return Err(ServiceError::new(
                "request_body_limit",
                Status::BadRequest,
                "registry request body exceeds one MiB",
            ));
        }
        match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/v1/health") => {
                if self.writer.is_frozen() {
                    return Err(unavailable(
                        "index_frozen",
                        "registry index is frozen for repair",
                    ));
                }
                Ok(Response::json(200, json!({"status":"ok"})))
            }
            ("GET", "/v1/keys.json") => {
                let (bytes, _) =
                    self.writer
                        .store()
                        .get("v1/keys.json")
                        .await
                        .ok_or_else(|| {
                            unavailable(
                                "keys_unavailable",
                                "registry signing key list is unavailable",
                            )
                        })?;
                Ok(Response::json_bytes(200, bytes))
            }
            ("POST", "/v1/publish") => self.publish(req).await,
            ("POST", "/v1/yank") => self.owner_action(req, false).await,
            ("POST", "/v1/unyank") => self.owner_action(req, true).await,
            ("POST", path) if path.starts_with("/v1/operator/") => {
                self.operator(&path["/v1/operator/".len()..], json_request(&req.body)?)
                    .await
            }
            _ => Err(ServiceError::new(
                "unknown_endpoint",
                Status::BadRequest,
                "unknown registry endpoint",
            )),
        }
    }

    async fn publish(&self, request: &Request) -> Result<Response, ServiceError> {
        check_kill_switch(&self.cfg)?;
        if self.writer.is_frozen() {
            return Err(unavailable(
                "index_frozen",
                "registry index is frozen for repair",
            ));
        }
        let req: PublishRequest = json_request(&request.body)?;
        let (owner, repo) = canonical_repo(&req.repo).ok_or_else(invalid_repo)?;
        let established = self
            .writer
            .package_keys()
            .await?
            .iter()
            .any(|key| key.owner == owner);
        check_publish_limits(&self.cfg, &self.state, &owner, established).await?;
        let proof = self.authenticate(request, &repo).await?;
        if proof.owner != owner || proof.repo != repo {
            return Err(ServiceError::new(
                "publisher_repo_mismatch",
                Status::Forbidden,
                "publisher proof belongs to a different GitHub repository",
            ));
        }
        {
            let _guard = self.lock()?;
            reserve_publish(&self.cfg, &self.state, &owner, established).await?;
        }
        // Fetch once, then use the manifest-derived key to load the exact
        // package history and pin while holding the service mutation gate.
        let loaded = load_publish(
            &req,
            &proof,
            &self.github,
            &self.cfg,
            PublishState::default(),
        )
        .await?;
        let _guard = self.lock()?;
        self.writer.ensure_writable()?;
        let existing = self.writer.package(&loaded.key).await?;
        let keys = self.writer.package_keys().await?;
        let pinned = self.state.pinned_workflow(&loaded.key).await;
        let verified = finish_publish(
            &req,
            &proof,
            &self.cfg,
            PublishState {
                existing: existing.as_ref(),
                all_keys: &keys,
                pinned_workflow: pinned.as_deref(),
            },
            self.writer.now(),
            loaded,
        )?;
        self.record_replay(&proof).await?;
        if verified.hold {
            let release_at = index_expiry(self.writer.now(), self.cfg.hold_hours)?;
            let id = format!("{}@{}", verified.key, verified.record.version);
            if !self
                .state
                .put_hold(Hold {
                    id: id.clone(),
                    release_at,
                    verified,
                    proof,
                })
                .await
            {
                return Err(conflict(
                    "hold_already_exists",
                    "this version is already pending",
                ));
            }
            return Ok(Response::json(
                202,
                json!({"status":"held","id":id,"release_at":release_at.to_string()}),
            ));
        }
        self.append(&verified, &proof).await?;
        Ok(Response::json(
            201,
            json!({"status":"published","key":verified.key.to_string(),"version":verified.record.version,"flags":verified.flags}),
        ))
    }

    async fn owner_action(
        &self,
        request: &Request,
        unyank: bool,
    ) -> Result<Response, ServiceError> {
        let body: VersionAction = json_request(&request.body)?;
        let key = package_key(&body.key)?;
        let file = self
            .writer
            .package(&key)
            .await?
            .ok_or_else(unknown_package)?;
        let repo = match &body.repo {
            Some(repo) => canonical_repo(repo).ok_or_else(invalid_repo)?.1,
            None => repo_from_file(&file).ok_or_else(invalid_repo)?,
        };
        let proof = self.authenticate(request, &repo).await?;
        if proof.repo != repo {
            return Err(ServiceError::new(
                "publisher_repo_mismatch",
                Status::Forbidden,
                "publisher proof belongs to a different GitHub repository",
            ));
        }
        authorize_package(&file, &proof)?;
        if proof.method == Publisher::Oidc {
            self.check_repo_identity(&proof).await?;
        }
        let _guard = self.lock()?;
        let current = self
            .writer
            .package(&key)
            .await?
            .ok_or_else(unknown_package)?;
        authorize_package(&current, &proof)?;
        self.check_workflow(&key, &proof).await?;
        let version = current.version(&body.version).ok_or_else(|| {
            ServiceError::new(
                "unknown_version",
                Status::Unprocessable,
                "package version is absent from the registry",
            )
        })?;
        if unyank && version.yank == Some(YankKind::Malware) {
            return Err(ServiceError::new(
                "malware_yank",
                Status::Forbidden,
                "a malware yank cannot be reversed",
            ));
        }
        self.record_replay(&proof).await?;
        if unyank {
            self.writer.unyank(&key, &body.version, &proof).await?;
        } else {
            self.writer
                .yank(
                    &key,
                    &body.version,
                    body.reason.as_deref().unwrap_or_default(),
                    &proof,
                )
                .await?;
        }
        Ok(ok())
    }

    async fn operator(&self, action: &str, req: OperatorRequest) -> Result<Response, ServiceError> {
        let _guard = self.lock()?;
        authorize_operator(&req, action, &self.cfg, &self.state, self.writer.now()).await?;
        match action {
            "malware-yank" => {
                let body: VersionAction = json_request(req.body.as_bytes())?;
                self.writer
                    .malware_yank(
                        &package_key(&body.key)?,
                        &body.version,
                        body.reason.as_deref().unwrap_or_default(),
                    )
                    .await?;
            }
            "delist" => {
                let body: Delist = json_request(req.body.as_bytes())?;
                self.writer
                    .delist(&package_key(&body.key)?, &body.reason)
                    .await?;
            }
            "redact" => {
                let body: Redact = json_request(req.body.as_bytes())?;
                self.writer
                    .redact(&body.path, body.replacement.as_bytes())
                    .await?;
            }
            "transfer" => {
                let body: Transfer = json_request(req.body.as_bytes())?;
                let key = package_key(&body.key)?;
                self.writer
                    .transfer(&key, body.owner_id, body.repo_id, &body.reason)
                    .await?;
                self.state.set_pinned_workflow(&key, None).await;
            }
            "reject-hold" => {
                let body: RejectHold = json_request(req.body.as_bytes())?;
                if !self.state.remove_hold(&body.id).await {
                    return Err(ServiceError::new(
                        "unknown_hold",
                        Status::Unprocessable,
                        "hold is absent from the registry",
                    ));
                }
            }
            "unfreeze" => {
                let _: Empty = json_request(req.body.as_bytes())?;
                self.writer.unfreeze().await?;
            }
            _ => unreachable!("operator action validated"),
        }
        Ok(ok())
    }

    pub async fn release_due_holds(&self) -> Result<Vec<HoldRelease>, ServiceError> {
        check_kill_switch(&self.cfg)?;
        let _guard = self.lock()?;
        self.writer.ensure_writable()?;
        let mut released = Vec::new();
        for hold in self.state.list_due(self.writer.now()).await {
            let result = self.release(&hold).await;
            if result.is_ok() {
                self.state.remove_hold(&hold.id).await;
            }
            released.push((hold.id, result));
        }
        Ok(released)
    }

    async fn release(&self, hold: &Hold) -> Result<(), ServiceError> {
        self.check_repo_identity(&hold.proof).await?;
        let key = &hold.verified.key;
        if let Some(file) = self.writer.package(key).await? {
            authorize_package(&file, &hold.proof)?;
        } else {
            let keys = self.writer.package_keys().await?;
            check_new_name(key, &keys, &self.cfg).map_err(|error| {
                ServiceError::new("name_unavailable", Status::Conflict, error.to_string())
            })?;
        }
        self.append(&hold.verified, &hold.proof).await
    }

    async fn append(&self, verified: &Verified, proof: &Proof) -> Result<(), ServiceError> {
        let key = &verified.key;
        let pinned = self.check_workflow(key, proof).await?;
        let workflow = proof
            .workflow_path()
            .filter(|_| proof.method == Publisher::Oidc && pinned.is_none());
        if let Some(workflow) = workflow {
            self.state.set_pinned_workflow(key, Some(workflow)).await;
        }
        let result = self.writer.publish(verified, proof).await;
        if result.is_err() && workflow.is_some() && !self.writer.is_frozen() {
            self.state.set_pinned_workflow(key, None).await;
        }
        result
    }

    async fn check_workflow(
        &self,
        key: &PackageKey,
        proof: &Proof,
    ) -> Result<Option<String>, ServiceError> {
        let pinned = self.state.pinned_workflow(key).await;
        if proof.method == Publisher::Oidc
            && pinned
                .as_deref()
                .is_some_and(|workflow| Some(workflow_path(workflow)) != proof.workflow_path())
        {
            return Err(ServiceError::new(
                "workflow_mismatch",
                Status::Forbidden,
                "OIDC workflow does not match the package's pinned workflow",
            ));
        }
        Ok(pinned)
    }

    async fn check_repo_identity(&self, proof: &Proof) -> Result<(), ServiceError> {
        let repo = self.github.repo(None, &proof.repo).await?;
        if !repo.owner_login.eq_ignore_ascii_case(&proof.owner)
            || (repo.owner_id, repo.id) != (proof.owner_id, proof.repo_id)
        {
            return Err(ServiceError::new(
                "repo_identity_mismatch",
                Status::Forbidden,
                "current GitHub repository identity differs from the publisher proof",
            ));
        }
        Ok(())
    }

    async fn authenticate(&self, request: &Request, repo: &str) -> Result<Proof, ServiceError> {
        let bearer = header(request, "authorization")?;
        let device = header(request, "x-github-token")?;
        match (bearer, device) {
            (Some(value), None) => {
                let token = value
                    .split_once(' ')
                    .and_then(|(scheme, token)| {
                        scheme
                            .eq_ignore_ascii_case("bearer")
                            .then_some(token.trim())
                    })
                    .filter(|token| !token.is_empty() && token.len() <= 16 * 1024)
                    .ok_or_else(missing_credentials)?;
                let keys = self.github.jwks().await?;
                verify_oidc(token, &keys, &self.cfg, self.writer.now())
            }
            (None, Some(token)) if !token.is_empty() && token.len() <= 16 * 1024 => {
                authorize_device(&self.github, token, repo).await
            }
            _ => Err(missing_credentials()),
        }
    }

    async fn record_replay(&self, proof: &Proof) -> Result<(), ServiceError> {
        if proof.method == Publisher::Oidc {
            let (jti, expiry) = proof
                .jti
                .as_deref()
                .zip(proof.expires_at)
                .ok_or_else(missing_credentials)?;
            if !self.state.record_jti(jti, expiry).await {
                return Err(conflict(
                    "replayed_jti",
                    "GitHub OIDC token was already used or expired",
                ));
            }
        }
        Ok(())
    }

    fn lock(&self) -> Result<Gate<'_>, ServiceError> {
        Gate::acquire(&self.busy, "service_busy")
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionAction {
    key: String,
    version: Version,
    repo: Option<String>,
    reason: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Delist {
    key: String,
    reason: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Transfer {
    key: String,
    owner_id: u64,
    repo_id: u64,
    reason: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Redact {
    path: String,
    replacement: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RejectHold {
    id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Empty {}

fn header<'a>(request: &'a Request, name: &str) -> Result<Option<&'a str>, ServiceError> {
    let mut values = request
        .headers
        .iter()
        .filter(|(key, _)| key.eq_ignore_ascii_case(name));
    let value = values.next().map(|(_, value)| value.trim());
    if values.next().is_some() {
        return Err(missing_credentials());
    }
    Ok(value)
}

fn json_request<T: DeserializeOwned>(body: &[u8]) -> Result<T, ServiceError> {
    serde_json::from_slice(body).map_err(|_| {
        ServiceError::new(
            "invalid_request",
            Status::BadRequest,
            "invalid JSON request body",
        )
    })
}

fn repo_from_file(file: &PackageFile) -> Option<String> {
    let source = file.versions.values().next_back()?.record.source.as_str();
    let repo = source
        .strip_prefix("git+https://github.com/")?
        .split('?')
        .next()?;
    canonical_repo(repo).map(|(_, repo)| repo)
}

fn package_key(key: &str) -> Result<PackageKey, ServiceError> {
    key.parse().map_err(|_| {
        ServiceError::new(
            "invalid_package_key",
            Status::BadRequest,
            "expected a registry owner/package key",
        )
    })
}

fn unknown_package() -> ServiceError {
    ServiceError::new(
        "unknown_package",
        Status::Unprocessable,
        "package is absent from the registry",
    )
}

fn invalid_repo() -> ServiceError {
    ServiceError::new(
        "invalid_repo",
        Status::BadRequest,
        "expected a GitHub owner/repository name",
    )
}

fn missing_credentials() -> ServiceError {
    ServiceError::new(
        "invalid_credentials",
        Status::Unauthorized,
        "provide exactly one GitHub publisher credential",
    )
}

fn conflict(kind: &'static str, message: &'static str) -> ServiceError {
    ServiceError::new(kind, Status::Conflict, message)
}

fn ok() -> Response {
    Response::json(200, json!({"status":"ok"}))
}
