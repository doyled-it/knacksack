use std::io::Write;

use serde_json::Value;

use super::ExecutableError;
use crate::strict_json::Strict;

/// Parse a loader without discarding duplicate keys or accepting noninteger numbers.
pub fn read_json_strict(bytes: &[u8]) -> Result<Value, ExecutableError> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    serde_json::from_slice::<Strict<true>>(bytes)
        .map(|value| value.0)
        .map_err(|error| ExecutableError::Json(error.to_string()))
}

/// Parse a loader and defer integer validation to fields used in a digest.
pub fn read_loader_json(bytes: &[u8]) -> Result<Value, ExecutableError> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    serde_json::from_slice::<Strict>(bytes)
        .map(|value| value.0)
        .map_err(|error| ExecutableError::Json(error.to_string()))
}

/// Encode a JSON value with UTF-8 byte-ordered keys and minimal escapes.
pub fn canonical_json(value: &Value) -> Result<Vec<u8>, ExecutableError> {
    let mut output = Vec::new();
    encode(value, &mut output)?;
    Ok(output)
}

fn encode(value: &Value, output: &mut Vec<u8>) -> Result<(), ExecutableError> {
    match value {
        Value::Null => output.extend(b"null"),
        Value::Bool(true) => output.extend(b"true"),
        Value::Bool(false) => output.extend(b"false"),
        Value::Number(number) => {
            let integer = number.as_i64().ok_or_else(|| {
                ExecutableError::Json("expected a signed 64-bit JSON integer".into())
            })?;
            write!(output, "{integer}").expect("writing to a Vec cannot fail");
        }
        Value::String(value) => encode_string(value, output),
        Value::Array(items) => {
            output.push(b'[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    output.push(b',');
                }
                encode(item, output)?;
            }
            output.push(b']');
        }
        Value::Object(fields) => {
            let mut fields: Vec<_> = fields.iter().collect();
            fields.sort_unstable_by_key(|(key, _)| key.as_bytes());
            output.push(b'{');
            for (index, (key, item)) in fields.into_iter().enumerate() {
                if index > 0 {
                    output.push(b',');
                }
                encode_string(key, output);
                output.push(b':');
                encode(item, output)?;
            }
            output.push(b'}');
        }
    }
    Ok(())
}

fn encode_string(value: &str, output: &mut Vec<u8>) {
    output.push(b'"');
    for byte in value.bytes() {
        match byte {
            b'"' | b'\\' => output.extend([b'\\', byte]),
            0..=31 => write!(output, "\\u{byte:04x}").expect("writing to a Vec cannot fail"),
            _ => output.push(byte),
        }
    }
    output.push(b'"');
}
