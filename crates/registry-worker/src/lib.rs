pub mod clock;
pub mod config;
pub mod github;
pub mod pages;
pub mod router;
pub mod signer;
pub mod state;
pub mod store;

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
mod entry {
    use registry_service::config::ServiceConfig;
    use worker::{Context, Env, Error, Request, Response, Result, event};

    #[event(fetch)]
    async fn fetch(_request: Request, _env: Env, _context: Context) -> Result<Response> {
        ServiceConfig::parse("").map_err(|error| Error::RustError(error.to_string()))?;
        Response::ok("ok")
    }
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
mod http_response;

#[cfg(any(test, all(target_arch = "wasm32", target_os = "unknown")))]
mod maintenance;

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
mod writer;

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub use writer::Writer;
