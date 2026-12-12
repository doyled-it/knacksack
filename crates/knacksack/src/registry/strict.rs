use std::fmt;

use serde::{
    Deserialize, Deserializer,
    de::{self, MapAccess, SeqAccess, Visitor},
};
use serde_json::{Map, Value};

use super::{RegistryError, check_version};

const MAX_LINE_BYTES: usize = 65_536;

pub(super) fn line(text: &str) -> Result<Value, RegistryError> {
    if text.len() > MAX_LINE_BYTES {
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

struct Strict(Value);

impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(StrictVisitor).map(Self)
    }
}

struct StrictVisitor;

impl<'de> Visitor<'de> for StrictVisitor {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value without duplicate keys")
    }

    fn visit_bool<E: de::Error>(self, value: bool) -> Result<Value, E> {
        Ok(Value::from(value))
    }

    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Value, E> {
        Ok(Value::from(value))
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Value, E> {
        Ok(Value::from(value))
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> Result<Value, E> {
        Ok(Value::from(value))
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<Value, E> {
        Ok(Value::from(value))
    }

    fn visit_unit<E: de::Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut items = Vec::new();
        while let Some(Strict(value)) = seq.next_element()? {
            items.push(value);
        }
        Ok(Value::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut fields = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if fields.contains_key(&key) {
                return Err(de::Error::custom(format!("duplicate JSON key {key:?}")));
            }
            let Strict(value) = map.next_value()?;
            fields.insert(key, value);
        }
        Ok(Value::Object(fields))
    }
}
