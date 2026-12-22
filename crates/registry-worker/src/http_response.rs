use registry_service::handlers;
use serde_json::json;
use worker::{Headers, Response, Result};

pub(crate) fn service_response(response: handlers::Response) -> Result<Response> {
    let headers = Headers::new();
    for (name, value) in response.headers {
        headers.set(&name, &value)?;
    }
    Ok(Response::builder()
        .with_status(response.status)
        .with_headers(headers)
        .fixed(response.body))
}

pub(crate) fn error(status: u16, kind: &str, message: &str) -> Result<Response> {
    Response::builder()
        .with_status(status)
        .from_json(&json!({"status": "error", "error": {"kind": kind, "message": message}}))
}

pub(crate) fn not_found() -> Result<Response> {
    error(404, "unknown_endpoint", "unknown registry endpoint")
}

pub(crate) fn method_not_allowed(allow: &str) -> Result<Response> {
    let response = error(
        405,
        "method_not_allowed",
        "wrong method for this registry endpoint",
    )?;
    response.headers().set("allow", allow)?;
    Ok(response)
}

const MAX_BODY: usize = 64 * 1024;

pub(crate) async fn bounded_publish_body(request: &worker::Request) -> Result<Vec<u8>, Response> {
    use crate::github::{BodyError, bounded_request_body};

    if request
        .headers()
        .get("content-length")
        .ok()
        .flatten()
        .and_then(|value| value.parse::<u64>().ok())
        .is_some_and(|length| length > MAX_BODY as u64)
    {
        if let Some(body) = request.inner().body() {
            let _ = worker::wasm_bindgen_futures::JsFuture::from(body.cancel()).await;
        }
        return Err(body_limit());
    }
    bounded_request_body(request, MAX_BODY)
        .await
        .map_err(|error_kind| match error_kind {
            BodyError::LimitExceeded => body_limit(),
            BodyError::Unavailable => error(
                400,
                "invalid_request_body",
                "Could not read registry request body",
            )
            .unwrap_or_else(|_| Response::builder().with_status(400).empty()),
        })
}

fn body_limit() -> Response {
    error(
        413,
        "request_body_limit",
        "Registry request body exceeds 64 KiB",
    )
    .unwrap_or_else(|_| Response::builder().with_status(413).empty())
}
