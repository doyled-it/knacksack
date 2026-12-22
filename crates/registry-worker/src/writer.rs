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
    config::{ConfigError, load_hosted},
    github::{FetchGitHub, WorkerHttp},
    http_response::{bounded_publish_body, error, method_not_allowed, not_found, service_response},
    maintenance::{BACKUP_PREFIX, CronFailure, CronRuns, old_backups, resign_due, writer_health},
    pages::configured_contact_domain,
    router::{Route, forward_method, route},
    signer::SecretSigner,
    state::DoState,
    store::R2Store,
};

pub(crate) const INTERNAL_ORIGIN: &str = "https://writer.internal";

type Registry = Service<
    R2Store<Bucket>,
    SecretSigner,
    JsClock,
    FetchGitHub<WorkerHttp>,
    DoState<Storage, JsClock>,
>;
const LAST_CRON_FAILURE: &str = "last_cron_failure";
const HOURLY_RUNNING: &str = "hourly_running";
const DAILY_RUNNING: &str = "daily_running";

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
        if !runtime.paused && !runtime.initial_refresh_started.replace(true) {
            let runtime = runtime.clone();
            self.state.wait_until(async move {
                let _ = runtime.refresh_jwks().await;
            });
        }
        match route(&method, &path) {
            Route::Forward if path == "/v1/health" => runtime.health().await,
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
        let cron_storage = self.state.storage();
        let slot = self.runtime.clone();
        self.state
            .block_concurrency_while(async move {
                if let Some(ready) = slot.get() {
                    return Ok(ready.clone());
                }
                let ready = Runtime::open(&env, storage, diagnostics, cron_storage)
                    .await
                    .map(Rc::new);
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
    pub kill_switch: bool,
    pub invalid_kill_switch: bool,
    pub last_resign_ok_at: Option<Timestamp>,
    pub last_backup_ok_at: Option<Timestamp>,
    pub last_hourly_ok_at: Option<Timestamp>,
    pub last_cron_failure: Option<String>,
}

struct Runtime {
    service: Registry,
    state: DoState<Storage, JsClock>,
    bucket: Bucket,
    hold_max_age_secs: u64,
    paused: bool,
    invalid_kill_switch: bool,
    initial_refresh_started: Cell<bool>,
    refreshing: Cell<bool>,
    cron_storage: Storage,
    cron: CronRuns,
}

impl Runtime {
    async fn open(
        env: &Env,
        storage: Storage,
        diagnostics: Storage,
        cron_storage: Storage,
    ) -> std::result::Result<Self, &'static str> {
        let bucket = env.bucket("INDEX").map_err(|_| "INDEX")?;
        let environment = required_var(env, "ENVIRONMENT")?;
        if !matches!(environment.as_str(), "staging" | "production") {
            return Err("ENVIRONMENT");
        }
        let domain = required_var(env, "CONTACT_DOMAIN")?;
        if !configured_contact_domain(&domain, &environment) {
            return Err("CONTACT_DOMAIN");
        }

        let overlay = required_var(env, "SERVICE_CONFIG_OVERLAY")?;
        let kill_switch = variable(env, "KILL_SWITCH").unwrap_or_else(|_| Some("invalid".into()));
        let hosted = load_hosted(&environment, &overlay, kill_switch.as_deref()).map_err(
            |error| match error {
                ConfigError::Base => "embedded service configuration",
                ConfigError::Overlay => "SERVICE_CONFIG_OVERLAY",
            },
        )?;
        let config = hosted.service;
        let hold_max_age_secs = config.hold_max_age_days.saturating_mul(86_400);

        let online_key_id = identifier(env, "ONLINE_KEY_ID")?;
        let seed = secret(env, "ONLINE_KEY_SEED")?;
        let signer =
            SecretSigner::from_base64(online_key_id, &seed).map_err(|_| "ONLINE_KEY_SEED")?;
        let api_token = secret(env, "GITHUB_API_TOKEN")?;
        let oauth_id = identifier(env, "OAUTH_CLIENT_ID")?;
        let oauth_secret = secret(env, "OAUTH_CLIENT_SECRET")?;
        let api = required_var(env, "GITHUB_API_BASE")?;
        let jwks = required_var(env, "GITHUB_JWKS_URL")?;
        let archives = required_var(env, "GITHUB_ARCHIVE_ORIGIN")?;
        let github = FetchGitHub::new(WorkerHttp, &api, &jwks, &archives)
            .map_err(|error| error.0)?
            .with_api_token(api_token)
            .with_oauth_app(oauth_id, oauth_secret);

        if let Ok(Some(kind)) = cron_storage.get::<String>(LAST_CRON_FAILURE).await {
            // Older deployments stored a kind without a time. Treat it as recent once.
            let _ = store_cron_failure(&cron_storage, &kind).await;
        }
        for key in [HOURLY_RUNNING, DAILY_RUNNING] {
            if cron_storage.get::<bool>(key).await.ok().flatten() == Some(true) {
                console_log!("cron failure_kind=cron_interrupted");
                if store_cron_failure(&cron_storage, "cron_interrupted")
                    .await
                    .is_ok()
                {
                    let _ = cron_storage.delete(key).await;
                }
            }
        }

        let clock = JsClock;
        let writer = IndexWriter::open(R2Store::new(bucket.clone()), signer, clock, &config).await;
        let paused = config.kill_switch;
        Ok(Self {
            service: Service::new(github, writer, DoState::new(storage, clock), config),
            state: DoState::new(diagnostics, clock),
            bucket,
            hold_max_age_secs,
            paused,
            invalid_kill_switch: hosted.invalid_kill_switch,
            initial_refresh_started: Cell::new(false),
            refreshing: Cell::new(false),
            cron_storage,
            cron: CronRuns::default(),
        })
    }

    async fn refresh_jwks(&self) -> std::result::Result<(), &'static str> {
        if self.refreshing.replace(true) {
            return Err("jwks_refresh_busy");
        }
        let result = self.service.github().refresh_jwks().await;
        self.refreshing.set(false);
        result.map_err(|error| error.kind)
    }

    async fn health(&self) -> Result<Response> {
        let failure = self.cron_storage.get(LAST_CRON_FAILURE).await?;
        let writer = self.service.writer();
        let (status, body) = writer_health(
            writer.is_frozen(),
            writer.last_consistency(),
            self.paused,
            failure.as_ref(),
        );
        Ok(Response::from_json(&body)?.with_status(status))
    }

    async fn status(&self) -> Result<Response> {
        let writer = self.service.writer();
        Response::from_json(&WriterStatus {
            frozen: writer.is_frozen(),
            last_consistency: writer.last_consistency().into(),
            corrupt_records: self.state.corrupt_records().await.ok(),
            jwks_age_secs: self.service.github().jwks_age_secs(),
            kill_switch: self.paused,
            invalid_kill_switch: self.invalid_kill_switch,
            last_resign_ok_at: self
                .cron_storage
                .get("last_resign_ok_at")
                .await
                .ok()
                .flatten(),
            last_backup_ok_at: self
                .cron_storage
                .get("last_backup_ok_at")
                .await
                .ok()
                .flatten(),
            last_hourly_ok_at: self
                .cron_storage
                .get("last_hourly_ok_at")
                .await
                .ok()
                .flatten(),
            last_cron_failure: self
                .cron_storage
                .get::<CronFailure>(LAST_CRON_FAILURE)
                .await
                .ok()
                .flatten()
                .map(|failure| failure.kind),
        })
    }

    async fn record_failure(&self, kind: &'static str) {
        console_log!("cron failure_kind={}", kind);
        if store_cron_failure(&self.cron_storage, kind).await.is_err() {
            console_log!("cron failure_kind=status_write_failed");
        }
    }

    async fn record_success(&self, key: &'static str) {
        if self.cron_storage.put(key, JsClock.now()).await.is_err() {
            self.record_failure("status_write_failed").await;
        }
    }

    async fn mark_cron(&self, key: &'static str, running: bool) {
        let result = if running {
            self.cron_storage.put(key, true).await
        } else {
            self.cron_storage.delete(key).await.map(|_| ())
        };
        if result.is_err() {
            self.record_failure("status_write_failed").await;
        }
    }

    async fn resign(&self) -> bool {
        match self.service.writer().resign().await {
            Ok(()) => {
                self.record_success("last_resign_ok_at").await;
                true
            }
            Err(error) => {
                self.record_failure(error.kind).await;
                false
            }
        }
    }

    async fn needs_resign(&self) -> Result<bool> {
        use knacksack_index::registry::Meta;
        let generated = crate::entry::status_file(&self.bucket, "v1/meta.json")
            .await?
            .map(|text| Meta::parse(&text).map(|meta| meta.generated_at))
            .transpose()
            .map_err(|_| "Invalid meta")?;
        Ok(resign_due(JsClock.now(), generated))
    }

    async fn hourly(&self) -> Result<Response> {
        let Some(_guard) = self.cron.hourly() else {
            self.record_failure("cron_busy").await;
            return error(503, "cron_busy", "Registry maintenance is already running");
        };
        self.mark_cron(HOURLY_RUNNING, true).await;
        let mut released = 0;
        let mut failed = 0;
        match self.service.release_due_holds().await {
            Ok(outcomes) => {
                for (_, result) in outcomes {
                    match result {
                        Ok(()) => released += 1,
                        Err(error) => {
                            self.record_failure(error.kind).await;
                            failed += 1;
                        }
                    }
                }
            }
            Err(error) if error.kind == "publish_disabled" => {
                console_log!("hourly release_paused=1");
            }
            Err(error) => {
                self.record_failure(error.kind).await;
                failed += 1;
            }
        }
        let mut refreshed = false;
        if !self.paused {
            self.initial_refresh_started.set(true);
            match self.refresh_jwks().await {
                Ok(()) => refreshed = true,
                Err(kind) => {
                    self.record_failure(kind).await;
                    failed += 1;
                }
            }
        }
        self.state
            .sweep_expired_with_hold_max_age(JsClock.now(), self.hold_max_age_secs)
            .await;
        match self.needs_resign().await {
            Ok(true) => failed += usize::from(!self.resign().await),
            Ok(false) => {}
            Err(_) => {
                self.record_failure("meta_read_failed").await;
                failed += 1;
            }
        }
        if failed == 0 {
            self.record_success("last_hourly_ok_at").await;
        }
        self.mark_cron(HOURLY_RUNNING, false).await;
        console_log!(
            "hourly released={} failures={} jwks_refreshed={}",
            released,
            failed,
            usize::from(refreshed)
        );
        Ok(Response::builder().with_status(204).empty())
    }

    async fn daily(&self) -> Result<Response> {
        let Some(_guard) = self.cron.daily() else {
            self.record_failure("cron_busy").await;
            return error(503, "cron_busy", "Registry maintenance is already running");
        };
        self.mark_cron(DAILY_RUNNING, true).await;
        let resigned = self.resign().await;
        let consistent = match self.service.writer().check_consistency().await {
            Ok(()) => true,
            Err(error) => {
                self.record_failure(error.kind).await;
                false
            }
        };
        let result = self.backup(JsClock.now()).await;
        let completed = result.is_ok();
        let (deleted, skipped_pins, skipped_holds) = match result {
            Ok(counts) => counts,
            Err(_) => {
                self.record_failure("backup_failed").await;
                (0, 0, 0)
            }
        };
        self.mark_cron(DAILY_RUNNING, false).await;
        console_log!(
            "daily resigned={} consistent={} backup_completed={} backups_deleted={} skipped_pins={} skipped_holds={}",
            usize::from(resigned),
            usize::from(consistent),
            usize::from(completed),
            deleted,
            skipped_pins,
            skipped_holds
        );
        Ok(Response::builder().with_status(204).empty())
    }

    async fn backup(&self, now: Timestamp) -> Result<(usize, usize, usize)> {
        let date = now.to_string();
        let key = format!("{BACKUP_PREFIX}{}.json", &date[..10]);
        let bytes = self
            .state
            .export_backup()
            .await
            .map_err(|_| "State backup read failed")?;
        if self.bucket.put(key, bytes.bytes).execute().await?.is_none() {
            return Err("State backup was not written".into());
        }

        self.record_success("last_backup_ok_at").await;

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
        Ok((old.len(), bytes.skipped_pins, bytes.skipped_holds))
    }
}

async fn store_cron_failure(storage: &Storage, kind: &str) -> Result<()> {
    storage
        .put(
            LAST_CRON_FAILURE,
            CronFailure {
                kind: kind.into(),
                at: JsClock.now(),
            },
        )
        .await
}

async fn serve(
    service: &Registry,
    request: Request,
    method: String,
    path: String,
) -> Result<Response> {
    let body = if method == Method::Post.as_ref() {
        match bounded_publish_body(&request).await {
            Ok(bytes) => bytes,
            Err(response) => return Ok(response),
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
