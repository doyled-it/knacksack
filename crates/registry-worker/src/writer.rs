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
    cron_status::{CronFailure, CronJob, RefreshOutcome, latest_failure},
    github::{FetchGitHub, WorkerHttp},
    http_response::{bounded_publish_body, error, method_not_allowed, not_found, service_response},
    maintenance::{BACKUP_PREFIX, CronGuard, CronRuns, old_backups, resign_due},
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
impl CronJob {
    fn failure_key(self) -> &'static str {
        match self {
            Self::Daily => "daily_cron_failure",
            Self::Hourly => "hourly_cron_failure",
        }
    }

    fn success_key(self) -> &'static str {
        match self {
            Self::Daily => "last_daily_ok_at",
            Self::Hourly => "last_hourly_ok_at",
        }
    }

    fn running_key(self) -> &'static str {
        match self {
            Self::Daily => "daily_running",
            Self::Hourly => "hourly_running",
        }
    }
}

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
    pub started_at: Timestamp,
    pub last_consistency: String,
    pub corrupt_records: Option<usize>,
    pub jwks_age_secs: Option<u64>,
    pub kill_switch: bool,
    pub invalid_kill_switch: bool,
    pub last_resign_ok_at: Option<Timestamp>,
    pub last_backup_ok_at: Option<Timestamp>,
    pub last_hourly_ok_at: Option<Timestamp>,
    pub last_daily_ok_at: Option<Timestamp>,
    pub last_cron_failure: Option<CronFailure>,
}

struct Runtime {
    service: Registry,
    started_at: Timestamp,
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
        let started_at = JsClock.now();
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

        for job in [CronJob::Hourly, CronJob::Daily] {
            let key = job.running_key();
            if cron_storage.get::<bool>(key).await.ok().flatten() == Some(true) {
                console_log!("cron job={} failure_kind=cron_interrupted", job);
                let failure = CronFailure {
                    job,
                    kind: "cron_interrupted".into(),
                    at: JsClock.now(),
                };
                if cron_storage.put(job.failure_key(), failure).await.is_ok() {
                    let _ = cron_storage.delete(key).await;
                }
            }
        }

        let clock = JsClock;
        let writer = IndexWriter::open(R2Store::new(bucket.clone()), signer, clock, &config).await;
        let paused = config.kill_switch;
        Ok(Self {
            service: Service::new(github, writer, DoState::new(storage, clock), config),
            started_at,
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
        let Some(_guard) = CronGuard::enter(&self.refreshing) else {
            return Err("jwks_refresh_busy");
        };
        self.service
            .github()
            .refresh_jwks()
            .await
            .map_err(|error| error.kind)
    }

    async fn status(&self) -> Result<Response> {
        let writer = self.service.writer();
        let last_hourly_ok_at = self.job_success(CronJob::Hourly).await;
        let last_daily_ok_at = self.job_success(CronJob::Daily).await;
        let last_cron_failure = latest_failure([
            (
                CronJob::Daily,
                self.job_failure(CronJob::Daily).await,
                last_daily_ok_at,
            ),
            (
                CronJob::Hourly,
                self.job_failure(CronJob::Hourly).await,
                last_hourly_ok_at,
            ),
        ]);
        Response::from_json(&WriterStatus {
            frozen: writer.is_frozen(),
            started_at: self.started_at,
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
            last_hourly_ok_at,
            last_daily_ok_at,
            last_cron_failure,
        })
    }

    async fn job_failure(&self, job: CronJob) -> Option<CronFailure> {
        self.cron_storage
            .get(job.failure_key())
            .await
            .ok()
            .flatten()
    }

    async fn job_success(&self, job: CronJob) -> Option<Timestamp> {
        self.cron_storage
            .get(job.success_key())
            .await
            .ok()
            .flatten()
    }

    async fn record_failure(&self, job: CronJob, kind: &'static str) {
        console_log!("cron job={} failure_kind={}", job, kind);
        self.store_failure(job, kind).await;
    }

    async fn store_failure(&self, job: CronJob, kind: &'static str) {
        let failure = CronFailure {
            job,
            kind: kind.into(),
            at: JsClock.now(),
        };
        if self
            .cron_storage
            .put(job.failure_key(), failure)
            .await
            .is_err()
        {
            console_log!("cron job={} failure_kind=status_write_failed", job);
        }
    }

    async fn record_success(&self, job: CronJob, key: &'static str) -> bool {
        if self.cron_storage.put(key, JsClock.now()).await.is_err() {
            self.record_failure(job, "status_write_failed").await;
            return false;
        }
        true
    }

    async fn finish_cron(&self, job: CronJob) {
        let at = JsClock.now();
        let result: Result<()> = async {
            self.cron_storage.put(job.success_key(), at).await?;
            if self
                .cron_storage
                .get::<CronFailure>(job.failure_key())
                .await?
                .is_some_and(|failure| failure.cleared_by(job, at))
            {
                self.cron_storage.delete(job.failure_key()).await?;
            }
            Ok(())
        }
        .await;
        if result.is_err() {
            console_log!("cron job={} failure_kind=status_write_failed", job);
        }
    }

    async fn mark_cron(&self, job: CronJob, running: bool) -> bool {
        let key = job.running_key();
        let result = if running {
            self.cron_storage.put(key, true).await
        } else {
            self.cron_storage.delete(key).await.map(|_| ())
        };
        if result.is_err() {
            self.record_failure(job, "status_write_failed").await;
            return false;
        }
        true
    }

    async fn resign(&self, job: CronJob) -> bool {
        if let Err(error) = self.service.writer().resign().await {
            console_log!("cron job={} failure_kind={}", job, error.kind);
            let kind = if error.kind == "keys_unavailable" {
                error.kind
            } else {
                "resign_failed"
            };
            self.store_failure(job, kind).await;
            return false;
        }
        let at = JsClock.now();
        let result: Result<()> = async {
            self.cron_storage.put("last_resign_ok_at", at).await?;
            let key = CronJob::Daily.failure_key();
            if self
                .cron_storage
                .get::<CronFailure>(key)
                .await?
                .is_some_and(|failure| failure.cleared_by_resign(at))
            {
                self.cron_storage.delete(key).await?;
            }
            Ok(())
        }
        .await;
        if result.is_err() {
            self.record_failure(job, "status_write_failed").await;
            return false;
        }
        true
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
        let job = CronJob::Hourly;
        let Some(_guard) = self.cron.hourly() else {
            self.record_failure(job, "cron_busy").await;
            return error(503, "cron_busy", "Registry maintenance is already running");
        };
        let mut failed = usize::from(!self.mark_cron(job, true).await);
        let mut released = 0;
        match self.service.release_due_holds().await {
            Ok(outcomes) => {
                for (_, result) in outcomes {
                    match result {
                        Ok(()) => released += 1,
                        Err(error) => {
                            self.record_failure(job, error.kind).await;
                            failed += 1;
                        }
                    }
                }
            }
            Err(error) if error.kind == "publish_disabled" => {
                console_log!("hourly release_paused=1");
            }
            Err(error) => {
                self.record_failure(job, error.kind).await;
                failed += 1;
            }
        }
        let mut refreshed = false;
        if !self.paused {
            self.initial_refresh_started.set(true);
            match RefreshOutcome::from_result(self.refresh_jwks().await) {
                RefreshOutcome::Refreshed => refreshed = true,
                RefreshOutcome::Skipped => {}
                RefreshOutcome::Failed(kind) => {
                    self.record_failure(job, kind).await;
                    failed += 1;
                }
            }
        }
        self.state
            .sweep_expired_with_hold_max_age(JsClock.now(), self.hold_max_age_secs)
            .await;
        match self.needs_resign().await {
            Ok(true) => failed += usize::from(!self.resign(job).await),
            Ok(false) => {}
            Err(_) => {
                self.record_failure(job, "meta_read_failed").await;
                failed += 1;
            }
        }
        failed += usize::from(!self.mark_cron(job, false).await);
        if failed == 0 {
            self.finish_cron(job).await;
        }
        console_log!(
            "hourly released={} failures={} jwks_refreshed={}",
            released,
            failed,
            usize::from(refreshed)
        );
        Ok(Response::builder().with_status(204).empty())
    }

    async fn daily(&self) -> Result<Response> {
        let job = CronJob::Daily;
        let Some(_guard) = self.cron.daily() else {
            self.record_failure(job, "cron_busy").await;
            return error(503, "cron_busy", "Registry maintenance is already running");
        };
        let marked = self.mark_cron(job, true).await;
        let resigned = self.resign(job).await;
        let consistent = match self.service.writer().check_consistency().await {
            Ok(()) => true,
            Err(error) => {
                self.record_failure(job, error.kind).await;
                false
            }
        };
        let result = self.backup(job, JsClock.now()).await;
        let completed = result.is_ok();
        let (deleted, skipped_pins, skipped_holds) = match result {
            Ok(counts) => counts,
            Err(_) => {
                self.record_failure(job, "backup_failed").await;
                (0, 0, 0)
            }
        };
        let unmarked = self.mark_cron(job, false).await;
        if marked && resigned && consistent && completed && unmarked {
            self.finish_cron(job).await;
        }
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

    async fn backup(&self, job: CronJob, now: Timestamp) -> Result<(usize, usize, usize)> {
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

        if !self.record_success(job, "last_backup_ok_at").await {
            return Err("Backup status write failed".into());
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
        Ok((old.len(), bytes.skipped_pins, bytes.skipped_holds))
    }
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
