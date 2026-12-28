use std::ffi::OsString;
use std::path::Path;

const BASE_ENV: &[&str] = &[
    "PATH",
    #[cfg(target_os = "macos")]
    "DEVELOPER_DIR",
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "LANG",
    "TERM",
    "TZ",
    "PWD",
    "__CF_USER_TEXT_ENCODING",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "NODE_EXTRA_CA_CERTS",
    "REQUESTS_CA_BUNDLE",
    "CURL_CA_BUNDLE",
    "CLAUDECODE",
    "AI_AGENT",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_MCP_SERVER_NAME",
    "CLAUDE_CODE_MCP_SERVER_URL",
    "CLAUDE_PLUGIN_ROOT",
    "CLAUDE_PLUGIN_DATA",
    "CLAUDE_PROJECT_DIR",
    "CLAUDE_ENV_FILE",
    "CLAUDE_PID",
    "PLUGIN_ROOT",
    "PLUGIN_DATA",
];

/// Variables to remove when the proxy is in use.
#[cfg(any(target_os = "macos", test))]
pub const REMOVE_WITH_PROXY: [&str; 2] = ["NO_PROXY", "no_proxy"];

/// Retain base and declared variables, reserving TMPDIR and TMPPREFIX for the launcher.
pub fn filter_env(
    vars: impl IntoIterator<Item = (OsString, OsString)>,
    declared: &[String],
) -> Vec<(OsString, OsString)> {
    vars.into_iter()
        .filter(|(name, _)| {
            let name = name.as_encoded_bytes();
            !matches!(name, b"TMPDIR" | b"TMPPREFIX")
                && (name.starts_with(b"LC_")
                    || BASE_ENV
                        .iter()
                        .copied()
                        .chain(declared.iter().map(String::as_str))
                        .any(|allowed| allowed.as_bytes() == name))
        })
        .collect()
}

/// Point temporary files, including zsh here-documents, into the part's private directory.
pub fn temp_overrides(state_tmp: &Path) -> [(OsString, OsString); 2] {
    [
        ("TMPDIR".into(), state_tmp.as_os_str().to_owned()),
        ("TMPPREFIX".into(), state_tmp.join("zsh").into_os_string()),
    ]
}

/// Build the environment overrides needed to use the local HTTP proxy.
#[cfg(any(target_os = "macos", test))]
pub fn proxy_env(port: u16, token: &str) -> Vec<(String, String)> {
    let address = format!("http://ks:{token}@127.0.0.1:{port}");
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
