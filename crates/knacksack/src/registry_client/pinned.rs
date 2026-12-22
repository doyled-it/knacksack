//! Registry defaults embedded in the client.

// Before release, paste the production URL and public keys from the key ceremony
// between these markers and run scripts/check-pinned-roots.sh.
// BEGIN PINNED
pub const URL: &str = "https://registry.invalid/not-configured";
pub const ROOT_KEYS: &[(&str, &str)] = &[];
pub const OIDC_AUDIENCE: &str = "knacksack-registry";
pub const OAUTH_CLIENT_ID: Option<&str> = None;
// END PINNED

pub const fn is_placeholder() -> bool {
    matches!(URL.as_bytes(), b"https://registry.invalid/not-configured") && ROOT_KEYS.is_empty()
}
