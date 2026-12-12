use serde::Deserialize;

use super::{PackageKey, RegistryError, strict};
use crate::names::validate_package_name;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct ShortNameHint {
    pub v: u64,
    pub short: String,
    pub candidates: Vec<PackageKey>,
}

impl ShortNameHint {
    pub fn parse(text: &str) -> Result<Self, RegistryError> {
        let value = strict::json(text)?;
        strict::check_record_version(&value)?;
        let hint: Self = serde_json::from_value(value)?;
        if !validate_package_name(&hint.short) {
            return Err(RegistryError::invalid(format!(
                "invalid short name {:?}",
                hint.short
            )));
        }
        Ok(hint)
    }
}
