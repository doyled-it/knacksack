use std::{
    cell::{Cell, OnceCell},
    collections::BTreeMap,
    rc::Rc,
};

use knacksack_index::registry::Timestamp;
use registry_service::{
    handlers::{Request as ServiceRequest, Service},
    index::IndexWriter,
    traits::Clock,
};
use serde::{Deserialize, Serialize};
use worker::{
    Bucket, DurableObject, Env, Method, Request, Response, Result, State, console_log,
    durable::Storage,
    durable_object,
    js_sys::Reflect,
    wasm_bindgen::{self, JsValue},
};

use crate::{
    clock::JsClock,
    config::{BASE, ConfigError, load},
    github::{BodyError, FetchGitHub, WorkerHttp, bounded_request_body, valid_endpoint},
    http_response::{error, method_not_allowed, not_found, service_response},
    maintenance::{BACKUP_PREFIX, CronRuns, old_backups},
    pages::valid_contact_domain,
    router::{Route, forward_method, route},
    signer::SecretSigner,
    state::DoState,
    store::R2Store,
};

pub(crate) const INTERNAL_ORIGIN: &str = "https://writer.internal";
const MAX_BODY: usize = 64 * 1024;

type Registry = Service<
    R2Store<Bucket>,
    SecretSigner,
    JsClock,
    FetchGitHub<WorkerHttp>,
    DoState<Storage, JsClock>,
>;
type Initialization = std::result::Result<Rc<Runtime>, &'static str>;

#[durable_object]
pub struct Writer {
    state: State,
    env: Env,
    runtime: Rc<OnceCell<Initialization>>,
}

impl DurableObject for Writer {
    fn new(state: State, env: Env) -> Self {
        Self {
            state,
            env,
            runtime: Rc::new(OnceCell::new()),
        }
    }

    async fn fetch(&self, request: Request) -> Result<Response> {
        let runtime = match self.runtime().await {
            Ok(Ok(runtime)) => runtime,
            Ok(Err(name)) => {
                return error(503, "misconfigured", &format!("Invalid or missing {name}"));
            }
            Err(_) => return error(503, "writer_unavailable", "Registry writer is unavailable"),
        };
        let method = request.inner().method();
        let path = request.path();
        if matches!(path.as_str(), "/cron" | "/internal/status") {
            let url = request.url()?;
            if url.origin().ascii_serialization() != INTERNAL_ORIGIN {
                return not_found();
            }
            return match (method.as_str(), path.as_str()) {
                ("GET", "/internal/status") => runtime.status().await,
                ("POST", "/cron") => match url.query() {
                    Some("job=hourly") => runtime.hourly().await,
                    Some("job=daily") => runtime.daily().await,
                    _ => not_found(),
                },
                (_, "/internal/status") => method_not_allowed("GET"),
                _ => method_not_allowed("POST"),
            };
        }
        match route(&method, &path) {
            Route::Forward => serve(&runtime.service, request, method, path).await,
            Route::MethodNotAllowed => {
                method_not_allowed(forward_method(&path).unwrap_or("GET, HEAD"))
            }
            _ => not_found(),
        }
    }
}

impl Writer {
    async fn runtime(&self) -> Result<Initialization> {
        if let Some(ready) = self.runtime.get() {
            return Ok(ready.clone());
        }
        let env = self.env.clone();
        let storage = self.state.storage();
        let diagnostics = self.state.storage();
        let slot = self.runtime.clone();
        self.state
            .block_concurrency_while(async move {
                if let Some(ready) = slot.get() {
                    return Ok(ready.clone());
                }
                let ready = Runtime::open(&env, storage, diagnostics).await.map(Rc::new);
                let _ = slot.set(ready.clone());
                Ok(ready)
            })
            .await
    }
}

#[derive(Deserialize, Serialize)]
pub(crate) struct WriterStatus {
    pub frozen: bool,
    pub last_consistency: String,
    pub corrupt_records: Option<usize>,
    pub jwks_age_secs: Option<u64>,
}

struct Runtime {
    service: Registry,
    state: DoState<Storage, JsClock>,
    bucket: Bucket,
    hold_max_age_secs: u64,
    last_jwks: Cell<Option<Timestamp>>,
    cron: CronRuns,
}

impl Runtime {
    async fn open(
        env: &Env,
        storage: Storage,
        diagnostics: Storage,
    ) -> std::result::Result<Self, &'static str> {
        let bucket = env.bucket("INDEX").map_err(|_| "INDEX")?;
        let environment = required_var(env, "ENVIRONMENT")?;
        if !matches!(environment.as_str(), "staging" | "production") {
            return Err("ENVIRONMENT");
        }
        let domain = required_var(env, "CONTACT_DOMAIN")?;
        if !valid_contact_domain(&domain) {
            return Err("CONTACT_DOMAIN");
        }

        let overlay = required_var(env, "SERVICE_CONFIG_OVERLAY")?;
        let kill_switch = variable(env, "KILL_SWITCH")?;
        let config =
            load(BASE, Some(&overlay), kill_switch.as_deref()).map_err(|error| match error {
                ConfigError::Base | ConfigError::Overlay => "SERVICE_CONFIG_OVERLAY",
                ConfigError::KillSwitch => "KILL_SWITCH",
            })?;
        if config.deployment_id.trim().is_empty() || config.oidc_audience.trim().is_empty() {
            return Err("SERVICE_CONFIG_OVERLAY");
        }
        let hold_max_age_secs = config.hold_max_age_days.saturating_mul(86_400);

        let online_key_id = identifier(env, "ONLINE_KEY_ID")?;
        let seed = secret(env, "ONLINE_KEY_SEED")?;
        let signer =
            SecretSigner::from_base64(online_key_id, &seed).map_err(|_| "ONLINE_KEY_SEED")?;
        let api_token = secret(env, "GITHUB_API_TOKEN")?;
        let oauth_id = identifier(env, "OAUTH_CLIENT_ID")?;
        let oauth_secret = secret(env, "OAUTH_CLIENT_SECRET")?;
        let api = endpoint(env, "GITHUB_API_BASE", false)?;
        let jwks = endpoint(env, "GITHUB_JWKS_URL", false)?;
        let archives = endpoint(env, "GITHUB_ARCHIVE_ORIGIN", true)?;
        let github = FetchGitHub::new(WorkerHttp, &api, &jwks, &archives)
            .map_err(|_| "GITHUB_API_BASE")?
            .with_api_token(api_token)
            .with_oauth_app(oauth_id, oauth_secret);

        let clock = JsClock;
        let writer = IndexWriter::open(R2Store::new(bucket.clone()), signer, clock, &config).await;
        let paused = config.kill_switch;
        let runtime = Self {
            service: Service::new(github, writer, DoState::new(storage, clock), config),
            state: DoState::new(diagnostics, clock),
            bucket,
            hold_max_age_secs,
            last_jwks: Cell::new(None),
            cron: CronRuns::default(),
        };
        if !paused {
            runtime.refresh_jwks().await;
        }
        Ok(runtime)
    }

    async fn refresh_jwks(&self) -> bool {
        let valid = self.service.github().refresh_jwks().await.is_ok();
        if valid {
            self.last_jwks.set(Some(JsClock.now()));
        }
        valid
    }

    async fn status(&self) -> Result<Response> {
        let writer = self.service.writer();
        let jwks_age_secs = self.last_jwks.get().map(|last| {
            JsClock
                .now()
                .unix_seconds()
                .saturating_sub(last.unix_seconds())
                .max(0) as u64
        });
        Response::from_json(&WriterStatus {
            frozen: writer.is_frozen(),
            last_consistency: writer.last_consistency().into(),
            corrupt_records: self.state.corrupt_records().await.ok(),
            jwks_age_secs,
        })
    }

    async fn hourly(&self) -> Result<Response> {
        let Some(_guard) = self.cron.hourly() else {
            return error(503, "cron_busy", "Registry maintenance is already running");
        };
        let outcomes = self.service.release_due_holds().await;
        let (released, failed) = match outcomes {
            Ok(outcomes) => {
                let released = outcomes.iter().filter(|(_, result)| result.is_ok()).count();
                (released, outcomes.len() - released)
            }
            Err(_) => (0, 1),
        };
        let refreshed = usize::from(self.refresh_jwks().await);
        self.state
            .sweep_expired_with_hold_max_age(JsClock.now(), self.hold_max_age_secs)
            .await;
        console_log!(
            "hourly released={} release_failures={} jwks_refreshed={}",
            released,
            failed,
            refreshed
        );
        Ok(Response::builder().with_status(204).empty())
    }

    async fn daily(&self) -> Result<Response> {
        let Some(_guard) = self.cron.daily() else {
            return error(503, "cron_busy", "Registry maintenance is already running");
        };
        let writer = self.service.writer();
        let resigned = usize::from(writer.resign().await.is_ok());
        let consistent = usize::from(writer.check_consistency().await.is_ok());
        let backup = self.backup(JsClock.now()).await;
        let deleted = backup.as_ref().copied().unwrap_or(0);
        console_log!(
            "daily resigned={} consistent={} backup_completed={} backups_deleted={}",
            resigned,
            consistent,
            usize::from(backup.is_ok()),
            deleted
        );
        Ok(Response::builder().with_status(204).empty())
    }

    async fn backup(&self, now: Timestamp) -> Result<usize> {
        let date = now.to_string();
        let key = format!("{BACKUP_PREFIX}{}.json", &date[..10]);
        let bytes = self
            .state
            .export_backup()
            .await
            .map_err(|_| "State backup read failed")?;
        if self.bucket.put(key, bytes).execute().await?.is_none() {
            return Err("State backup was not written".into());
        }

        let mut keys = Vec::new();
        let mut cursor = None;
        loop {
            let mut request = self.bucket.list().prefix(BACKUP_PREFIX);
            if let Some(current) = &cursor {
                request = request.cursor(current);
            }
            let page = request.execute().await?;
            keys.extend(page.objects().iter().map(|object| object.key()));
            if !page.truncated() {
                break;
            }
            let next = page.cursor().filter(|next| Some(next) != cursor.as_ref());
            cursor = Some(next.ok_or("State backup listing did not advance")?);
        }
        let old = old_backups(keys);
        for batch in old.chunks(1000) {
            self.bucket.delete_multiple(batch.to_vec()).await?;
        }
        Ok(old.len())
    }
}

async fn serve(
    service: &Registry,
    request: Request,
    method: String,
    path: String,
) -> Result<Response> {
    if request
        .headers()
        .get("content-length")?
        .and_then(|value| value.parse::<u64>().ok())
        .is_some_and(|length| length > MAX_BODY as u64)
    {
        return body_limit();
    }
    let body = if method == Method::Post.as_ref() {
        match bounded_request_body(&request, MAX_BODY).await {
            Ok(bytes) => bytes,
            Err(BodyError::LimitExceeded) => return body_limit(),
            Err(BodyError::Unavailable) => {
                return error(
                    400,
                    "invalid_request_body",
                    "Could not read registry request body",
                );
            }
        }
    } else {
        Vec::new()
    };
    let mut headers = BTreeMap::new();
    for name in ["authorization", "x-github-token", "content-type"] {
        if let Some(value) = request.headers().get(name)? {
            headers.insert(name.into(), value);
        }
    }
    service_response(
        service
            .handle(ServiceRequest {
                method,
                path,
                headers,
                body,
            })
            .await,
    )
}

fn body_limit() -> Result<Response> {
    error(
        413,
        "request_body_limit",
        "Registry request body exceeds 64 KiB",
    )
}

fn variable(env: &Env, name: &'static str) -> std::result::Result<Option<String>, &'static str> {
    let value = Reflect::get(env, &JsValue::from_str(name)).map_err(|_| name)?;
    if value.is_undefined() {
        Ok(None)
    } else {
        value.as_string().map(Some).ok_or(name)
    }
}

fn required_var(env: &Env, name: &'static str) -> std::result::Result<String, &'static str> {
    variable(env, name)?
        .filter(|value| !value.trim().is_empty())
        .ok_or(name)
}

fn identifier(env: &Env, name: &'static str) -> std::result::Result<String, &'static str> {
    let value = required_var(env, name)?;
    if value == "UNSET"
        || value.len() > 100
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
        || matches!(value.as_str(), "." | "..")
    {
        return Err(name);
    }
    Ok(value)
}

fn secret(env: &Env, name: &'static str) -> std::result::Result<String, &'static str> {
    let value = env.secret(name).map_err(|_| name)?.to_string();
    let value = value.trim();
    if value.is_empty() || value == "UNSET" || !value.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(name);
    }
    Ok(value.to_owned())
}

fn endpoint(
    env: &Env,
    name: &'static str,
    origin_only: bool,
) -> std::result::Result<String, &'static str> {
    let value = required_var(env, name)?;
    if valid_endpoint(value.trim_end_matches('/'), "https://", origin_only) {
        Ok(value)
    } else {
        Err(name)
    }
}
