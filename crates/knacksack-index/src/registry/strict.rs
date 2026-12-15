use serde_json::Value;

use crate::strict_json::Strict;

use super::{MAX_PACKAGE_LINE_BYTES, RegistryError, check_version};

pub(super) fn line(text: &str) -> Result<Value, RegistryError> {
    if text.len() > MAX_PACKAGE_LINE_BYTES {
        return Err(RegistryError::invalid("package line exceeds 65536 bytes"));
    }
    if text.contains('\r') {
        return Err(RegistryError::invalid(
            "package lines must use LF line endings",
        ));
    }
    if text.trim().is_empty() {
        return Err(RegistryError::invalid("blank package line"));
    }
    json(text)
}

pub(super) fn json(text: &str) -> Result<Value, RegistryError> {
    if text.starts_with('\u{feff}') {
        return Err(RegistryError::invalid("JSON must omit the byte order mark"));
    }
    Ok(serde_json::from_str::<Strict>(text)?.0)
}

pub(super) fn field<'a>(value: &'a Value, name: &str) -> Result<&'a Value, RegistryError> {
    value
        .as_object()
        .ok_or_else(|| RegistryError::invalid("expected a JSON object"))?
        .get(name)
        .ok_or_else(|| RegistryError::invalid(format!("missing field `{name}`")))
}

pub(super) fn check_version_field(value: &Value, name: &str) -> Result<(), RegistryError> {
    let version = field(value, name)?.as_u64().ok_or_else(|| {
        RegistryError::invalid(format!("field `{name}` must be a nonnegative integer"))
    })?;
    check_version(version)
}
