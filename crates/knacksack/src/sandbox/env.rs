use std::ffi::OsString;

// Confirm agent-set names from a real hook and server run before wiring enforcement.
const BASE_ENV: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "LANG",
    "TERM",
    "TZ",
    "TMPDIR",
    "PWD",
    "PLUGIN_ROOT",
];
const BASE_PREFIXES: &[&str] = &["LC_", "CLAUDE_", "CODEX_"];

/// Variables to remove when the proxy is in use.
pub const REMOVE_WITH_PROXY: [&str; 2] = ["NO_PROXY", "no_proxy"];

/// Retain base and declared variables while preserving their original values.
pub fn filter_env(
    vars: impl IntoIterator<Item = (OsString, OsString)>,
    declared: &[String],
) -> Vec<(OsString, OsString)> {
    vars.into_iter()
        .filter(|(name, _)| {
            name.to_str().is_some_and(|name| {
                BASE_ENV.contains(&name)
                    || BASE_PREFIXES.iter().any(|prefix| name.starts_with(prefix))
                    || declared.iter().any(|allowed| allowed == name)
            })
        })
        .collect()
}

/// Build the environment overrides needed to use the local HTTP proxy.
pub fn proxy_env(port: u16) -> Vec<(String, String)> {
    let address = format!("http://127.0.0.1:{port}");
    [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
    ]
    .into_iter()
    .map(|name| (name.to_owned(), address.clone()))
    .chain([("NODE_USE_ENV_PROXY".to_owned(), "1".to_owned())])
    .collect()
}
