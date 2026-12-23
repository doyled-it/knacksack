use knacksack_index::registry::{KeysFile, Meta};
use registry_service::traits::Clock;
use worker::{
    Bucket, Cache, Context, Env, Headers, Method, Request, RequestInit, Response, Result,
    ScheduleContext, ScheduledEvent, Stub, console_log, event,
};

use crate::{
    clock::JsClock,
    http_response::{bounded_publish_body, error, method_not_allowed, not_found},
    index_http::{cache_control, content_type, etag_matches, page_cache_key},
    pages::{IndexStatus, StatusData, configured_contact_domain, render_at_origin, render_health},
    router::{CRONS, Page, Route, forward_method, route},
    writer::{INTERNAL_ORIGIN, WriterStatus},
};

#[event(fetch)]
async fn fetch(request: Request, env: Env, context: Context) -> Result<Response> {
    let method = request.inner().method();
    let path = request.path();
    let head = method == "HEAD";
    let result = match route(&method, &path) {
        Route::Static(key) => serve_static(&env, &request, key, head).await,
        Route::Page(Page::Status) => {
            serve_cached_page(
                &request,
                &context,
                "/status",
                serve_page(&env, &request, Page::Status),
            )
            .await
        }
        Route::Page(page) => serve_page(&env, &request, page).await,
        Route::Forward if path == "/v1/health" => {
            serve_cached_page(&request, &context, "/v1/health", serve_health(&env)).await
        }
        Route::Forward if method == "POST" => forward_post(&env, &request).await,
        Route::Forward => forward(&env, request).await,
        Route::NotFound => not_found(),
        Route::MethodNotAllowed => method_not_allowed(forward_method(&path).unwrap_or("GET, HEAD")),
    };
    let response = match result {
        Ok(response) => response,
        Err(_) => {
            console_log!("request failure_kind=registry_unavailable");
            let response = error(503, "registry_unavailable", "Registry is unavailable")?;
            response.headers().set("retry-after", "1")?;
            response
        }
    };
    let headers = Headers::new();
    for (name, value) in response.headers().entries() {
        if name != "server" {
            headers.set(&name, &value)?;
        }
    }
    headers.set("strict-transport-security", "max-age=31536000")?;
    headers.set("x-content-type-options", "nosniff")?;
    if !headers.has("cache-control")? {
        headers.set("cache-control", "no-store")?;
    }
    if head {
        Ok(Response::builder()
            .with_status(response.status_code())
            .with_headers(headers)
            .empty())
    } else {
        Ok(response.with_headers(headers))
    }
}

#[event(scheduled)]
async fn scheduled(event: ScheduledEvent, env: Env, context: ScheduleContext) {
    let cron = event.cron();
    let Some((_, job)) = CRONS.iter().find(|(known, _)| *known == cron) else {
        console_log!("cron ignored=1");
        return;
    };
    context.wait_until(async move {
        let result = send_cron(&env, job).await;
        if !matches!(result, Ok(ref response) if response.status_code() == 204) {
            console_log!("cron dispatch_failed=1");
        }
    });
}

async fn send_cron(env: &Env, job: &str) -> Result<Response> {
    let mut init = RequestInit::new();
    init.with_method(Method::Post);
    let request = Request::new_with_init(&format!("{INTERNAL_ORIGIN}/cron?job={job}"), &init)?;
    forward(env, request).await
}

fn writer(env: &Env) -> Result<Stub> {
    env.durable_object("WRITER")?.get_by_name("main")
}

async fn forward(env: &Env, request: Request) -> Result<Response> {
    writer(env)?.fetch_with_request(request).await
}

async fn forward_post(env: &Env, request: &Request) -> Result<Response> {
    // Buffer only within the shared limit before transferring a body to another isolate.
    let bytes = match bounded_publish_body(request).await {
        Ok(bytes) => bytes,
        Err(response) => return Ok(response),
    };
    let headers = Headers::new();
    for name in ["authorization", "x-github-token", "content-type"] {
        if let Some(value) = request.headers().get(name)? {
            headers.set(name, &value)?;
        }
    }
    let mut init = RequestInit::new();
    init.with_method(Method::Post)
        .with_headers(headers)
        .with_body(Some(
            worker::js_sys::Uint8Array::from(bytes.as_slice()).into(),
        ));
    let next = Request::new_with_init(request.url()?.as_str(), &init)?;
    forward(env, next).await
}

async fn serve_static(env: &Env, request: &Request, key: &str, head: bool) -> Result<Response> {
    let bucket = env.bucket("INDEX")?;
    let object = if head {
        bucket.head(key).await?
    } else {
        bucket.get(key).execute().await?
    };
    let Some(object) = object else {
        return error(404, "not_found", "Registry index file was not found");
    };
    let etag = object.http_etag();
    let builder = Response::builder()
        .with_header("etag", &etag)?
        .with_header("cache-control", cache_control(key))?
        .with_header("content-type", content_type(key))?
        .with_header("x-content-type-options", "nosniff")?;
    if request
        .headers()
        .get("if-none-match")?
        .as_deref()
        .is_some_and(|validators| etag_matches(validators, &etag))
    {
        return Ok(builder.with_status(304).empty());
    }
    if head {
        return Ok(builder
            .with_header("content-length", &object.size().to_string())?
            .empty());
    }
    let body = object.body().ok_or("Index object has no body")?;
    Ok(builder.body(body.response_body()?))
}

async fn serve_cached_page(
    request: &Request,
    context: &Context,
    path: &str,
    render: impl std::future::Future<Output = Result<Response>>,
) -> Result<Response> {
    // Route-selected paths omit query strings. Cache lookups also omit request headers.
    let key = page_cache_key(&request.url()?.origin().ascii_serialization(), path);
    if let Ok(Some(response)) = Cache::default().get(&key, false).await {
        return Ok(response);
    }
    let mut response = render.await?;
    if let Ok(copy) = response.cloned() {
        context.wait_until(async move {
            let _ = Cache::default().put(&key, copy).await;
        });
    }
    Ok(response)
}

async fn serve_page(env: &Env, request: &Request, page: Page) -> Result<Response> {
    let environment = env.var("ENVIRONMENT").ok().map(|value| value.to_string());
    let domain = env
        .var("CONTACT_DOMAIN")
        .ok()
        .map(|value| value.to_string())
        .filter(|domain| configured_contact_domain(domain, environment.as_deref().unwrap_or("")));
    if domain.is_none() && matches!(page, Page::Home | Page::Security) {
        return error(503, "misconfigured", "Invalid or missing CONTACT_DOMAIN");
    }
    let mut url = request.url()?;
    let _ = url.set_scheme("https");
    let data = if page == Page::Status {
        status_data(env).await
    } else {
        StatusData::default()
    };
    let page = render_at_origin(
        page,
        domain.as_deref().unwrap_or(""),
        &url.origin().ascii_serialization(),
        JsClock.now(),
        &data,
    );
    let mut builder = Response::builder()
        .with_status(page.status)
        .with_header("content-type", page.content_type)?
        .with_header("content-length", &page.body.len().to_string())?;
    for (name, value) in page.headers {
        builder = builder.with_header(name, value)?;
    }
    Ok(builder.fixed(page.body.into_bytes()))
}

async fn serve_health(env: &Env) -> Result<Response> {
    let deployment_id = env
        .var("ENVIRONMENT")
        .ok()
        .map(|value| value.to_string())
        .filter(|id| matches!(id.as_str(), "staging" | "production"))
        .ok_or("Invalid or missing ENVIRONMENT")?;
    let data = status_data(env).await;
    let (status, body) = render_health(&deployment_id, &data, JsClock.now()).unwrap_or_else(|| {
        (503, serde_json::json!({
            "deployment_id": deployment_id,
            "status": "error",
            "error": {"kind": "writer_unavailable", "message": "Registry writer is unavailable"},
        }))
    });
    let mut response = Response::from_json(&body)?.with_status(status);
    response
        .headers_mut()
        .set("cache-control", cache_control("v1/health"))?;
    Ok(response)
}

async fn status_data(env: &Env) -> StatusData {
    let mut data = StatusData {
        index_status: IndexStatus::Unavailable,
        ..StatusData::default()
    };
    if let Ok(bucket) = env.bucket("INDEX") {
        match status_file(&bucket, "v1/meta.json").await {
            Ok(None) => data.index_status = IndexStatus::Empty,
            Ok(Some(text)) => {
                if let Ok(meta) = Meta::parse(&text) {
                    data.index_status = IndexStatus::Available;
                    data.serial = Some(meta.serial);
                    data.generated_at = Some(meta.generated_at);
                    data.expires_at = Some(meta.expires_at);
                }
            }
            Err(_) => {}
        }
        if let Ok(Some(keys)) = status_file(&bucket, "v1/keys.json")
            .await
            .map(|text| text.and_then(|text| KeysFile::parse(&text).ok()))
        {
            data.key_ids = Some(keys.key_ids().map(str::to_owned).collect());
            data.keys_expiry = Some(keys.expires_at);
        }
    }
    if let Some(writer) = writer_status(env).await {
        data.frozen = Some(writer.frozen);
        data.writer_started_at = Some(writer.started_at);
        data.last_consistency = Some(writer.last_consistency);
        data.corrupt_records = writer.corrupt_records;
        data.jwks_age_secs = writer.jwks_age_secs;
        data.kill_switch = Some(writer.kill_switch);
        data.invalid_kill_switch = writer.invalid_kill_switch;
        data.last_resign_ok_at = writer.last_resign_ok_at;
        data.last_backup_ok_at = writer.last_backup_ok_at;
        data.last_hourly_ok_at = writer.last_hourly_ok_at;
        data.last_daily_ok_at = writer.last_daily_ok_at;
        data.last_cron_failure = writer.last_cron_failure;
    }
    data
}

async fn writer_status(env: &Env) -> Option<WriterStatus> {
    let mut response = writer(env)
        .ok()?
        .fetch_with_str(&format!("{INTERNAL_ORIGIN}/internal/status"))
        .await
        .ok()?;
    if response.status_code() != 200 {
        return None;
    }
    response.json().await.ok()
}

pub(crate) async fn status_file(bucket: &Bucket, key: &str) -> Result<Option<String>> {
    let Some(object) = bucket.get(key).execute().await? else {
        return Ok(None);
    };
    if object.size() > 64 * 1024 {
        return Err("Status document exceeds its size limit".into());
    }
    let body = object.body().ok_or("Status document has no body")?;
    Ok(Some(body.text().await?))
}
