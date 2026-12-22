#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Page {
    Home,
    Status,
    Security,
    Robots,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Route<'a> {
    Static(&'a str),
    Page(Page),
    Forward,
    NotFound,
    MethodNotAllowed,
}

const MAX_PATH_BYTES: usize = 512;

pub fn route<'a>(method: &str, path: &'a str) -> Route<'a> {
    let read = matches!(method, "GET" | "HEAD");
    if let Some(page) = match path {
        "/" => Some(Page::Home),
        "/status" => Some(Page::Status),
        "/.well-known/security.txt" => Some(Page::Security),
        "/robots.txt" => Some(Page::Robots),
        _ => None,
    } {
        return if read {
            Route::Page(page)
        } else {
            Route::MethodNotAllowed
        };
    }

    let Some(suffix) = path.strip_prefix("/v1/") else {
        return Route::NotFound;
    };
    if path.len() > MAX_PATH_BYTES || !suffix.split('/').all(valid_segment) {
        return Route::NotFound;
    }
    if suffix
        .strip_prefix("operator/")
        .is_some_and(|action| !registry_service::operator::supported_action(action))
    {
        return Route::NotFound;
    }
    // The public signing key list is served from R2 alongside meta and snapshot.
    match forward_method(path) {
        Some(allowed) if allowed == method => Route::Forward,
        Some(_) => Route::MethodNotAllowed,
        None if read => Route::Static(&path[1..]),
        None => Route::MethodNotAllowed,
    }
}

pub(crate) fn forward_method(path: &str) -> Option<&'static str> {
    match path {
        "/v1/health" => Some("GET"),
        "/v1/publish" | "/v1/yank" | "/v1/unyank" => Some("POST"),
        _ if path.starts_with("/v1/operator/") => Some("POST"),
        _ => None,
    }
}

fn valid_segment(segment: &str) -> bool {
    !matches!(segment, "" | "." | "..")
        && segment
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

pub const CRONS: [(&str, &str); 2] = [("0 4 * * *", "daily"), ("17 * * * *", "hourly")];
