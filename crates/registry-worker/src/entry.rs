use knacksack_index::registry::{KeysFile, Meta};
use registry_service::traits::Clock;
use worker::{
    Bucket, Context, Env, Headers, Method, Request, RequestInit, Response, Result, ScheduleContext,
    ScheduledEvent, Stub, console_log, event,
};

use crate::{
    clock::JsClock,
    http_response::{error, method_not_allowed, not_found},
    index_http::{cache_control, content_type, etag_matches},
    pages::{StatusData, render, valid_contact_domain},
    router::{CRONS, Page, Route, forward_method, route},
    writer::{INTERNAL_ORIGIN, WriterStatus},
};

#[event(fetch)]
async fn fetch(request: Request, env: Env, _context: Context) -> Result<Response> {
    let method = request.inner().method();
    let path = request.path();
    let head = method == "HEAD";
    let result = match route(&method, &path) {
        Route::Static(key) => serve_static(&env, &request, key, head).await,
        Route::Page(page) => serve_page(&env, page, head).await,
        Route::Forward => forward(&env, request).await,
        Route::NotFound => not_found(),
        Route::MethodNotAllowed => method_not_allowed(forward_method(&path).unwrap_or("GET, HEAD")),
    };
    let response = match result {
        Ok(response) => response,
        Err(_) => error(503, "registry_unavailable", "Registry is unavailable")?,
    };
    let headers = Headers::new();
    for (name, value) in response.headers().entries() {
        if name != "server" {
            headers.set(&name, &value)?;
        }
    }
    headers.set("strict-transport-security", "max-age=31536000")?;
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

async fn serve_page(env: &Env, page: Page, head: bool) -> Result<Response> {
    let domain = env
        .var("CONTACT_DOMAIN")
        .ok()
        .map(|value| value.to_string())
        .filter(|domain| valid_contact_domain(domain))
        .unwrap_or_else(|| "example.org".into());
    let data = if page == Page::Status {
        status_data(env).await
    } else {
        StatusData::default()
    };
    let page = render(page, &domain, JsClock.now(), &data);
    let mut builder = Response::builder()
        .with_status(page.status)
        .with_header("content-type", page.content_type)?;
    for (name, value) in page.headers {
        builder = builder.with_header(name, value)?;
    }
    if head {
        Ok(builder
            .with_header("content-length", &page.body.len().to_string())?
            .empty())
    } else {
        Ok(builder.fixed(page.body.into_bytes()))
    }
}

async fn status_data(env: &Env) -> StatusData {
    let mut data = StatusData::default();
    if let Ok(bucket) = env.bucket("INDEX") {
        if let Some(meta) = status_file(&bucket, "v1/meta.json")
            .await
            .and_then(|text| Meta::parse(&text).ok())
        {
            data.serial = Some(meta.serial);
            data.generated_at = Some(meta.generated_at);
            data.expires_at = Some(meta.expires_at);
        }
        if let Some(keys) = status_file(&bucket, "v1/keys.json")
            .await
            .and_then(|text| KeysFile::parse(&text).ok())
        {
            data.key_ids = Some(keys.key_ids().map(str::to_owned).collect());
            data.keys_expiry = Some(keys.expires_at);
        }
    }
    if let Some(writer) = writer_status(env).await {
        data.frozen = Some(writer.frozen);
        data.last_consistency = Some(writer.last_consistency);
        data.corrupt_records = writer.corrupt_records;
        data.jwks_age_secs = writer.jwks_age_secs;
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

async fn status_file(bucket: &Bucket, key: &str) -> Option<String> {
    let object = bucket.get(key).execute().await.ok()??;
    if object.size() > 64 * 1024 {
        return None;
    }
    object.body()?.text().await.ok()
}
