//! Package name validation shared by the manifest and lockfile formats.

/// Check that a name has 1 to 64 bytes and matches `[a-z0-9][a-z0-9._-]*`.
pub fn validate_package_name(name: &str) -> bool {
    let alphanumeric = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    let mut bytes = name.bytes();
    name.len() <= 64
        && bytes.next().is_some_and(alphanumeric)
        && bytes.all(|byte| alphanumeric(byte) || matches!(byte, b'.' | b'_' | b'-'))
}
