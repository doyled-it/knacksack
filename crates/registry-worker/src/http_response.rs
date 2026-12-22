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
