use registry_worker::router::{Page as PageKind, Route, route};

#[test]
fn public_routes_keep_private_and_malformed_paths_out_of_r2() {
    use Route::*;
    for (method, path, expected) in [
        ("GET", "/v1/meta.json", Static("v1/meta.json")),
        ("HEAD", "/v1/keys.json", Static("v1/keys.json")),
        ("GET", "/v1/A-z_2.0/x", Static("v1/A-z_2.0/x")),
        ("POST", "/v1/meta.json", MethodNotAllowed),
        ("GET", "/v1/health", Forward),
        ("HEAD", "/v1/health", MethodNotAllowed),
        ("POST", "/v1/publish", Forward),
        ("POST", "/v1/yank", Forward),
        ("POST", "/v1/unyank", Forward),
        ("GET", "/v1/yank", MethodNotAllowed),
        ("POST", "/v1/operator/redact", Forward),
        ("GET", "/v1/operator/anything", NotFound),
        ("POST", "/v1/operator/redact/extra", NotFound),
        ("GET", "/v1/operator", Static("v1/operator")),
        ("GET", "/v1/operator/", NotFound),
        ("get", "/v1/meta.json", MethodNotAllowed),
        ("GeT", "/", MethodNotAllowed),
        ("GET", "/v1/../_state/x", NotFound),
        ("GET", "/v1/./x", NotFound),
        ("GET", "/v1/%2e%2e/x", NotFound),
        ("GET", "/v1/%2E/x", NotFound),
        ("GET", "/v1//x", NotFound),
        ("GET", "/v1/a%00b", NotFound),
        ("GET", "/v1/a/", NotFound),
        ("GET", "/v1/", NotFound),
        ("GET", "/V1/a", NotFound),
        ("GET", "/v1/a\\b", NotFound),
        ("GET", "/_state/x", NotFound),
        ("GET", "/internal/status", NotFound),
        ("POST", "/cron", NotFound),
        ("GET", "/", Page(PageKind::Home)),
        ("HEAD", "/status", Page(PageKind::Status)),
        ("GET", "/.well-known/security.txt", Page(PageKind::Security)),
        ("HEAD", "/robots.txt", Page(PageKind::Robots)),
        ("POST", "/robots.txt", MethodNotAllowed),
    ] {
        assert_eq!(route(method, path), expected, "{method} {path}");
    }
    let boundary = format!("/v1/{}", "a".repeat(508));
    assert_eq!(route("GET", &boundary), Static(&boundary[1..]));
    assert_eq!(route("GET", &(boundary + "a")), NotFound);
}
