use knacksack::output::sanitize::{is_unsafe, is_unsafe_entry};
use knacksack_index::registry::PublishRecord;

use crate::traits::{ServiceError, Status};

const MAX_DESCRIPTION_CHARS: usize = 500;

pub(crate) fn check_text(value: &str, field: &str) -> Result<(), ServiceError> {
    if value.chars().any(is_unsafe) {
        return Err(ServiceError::new(
            "invalid_text",
            Status::Unprocessable,
            format!("{field} contains a control or directional character"),
        ));
    }
    Ok(())
}

/// Identifiers and declared power entries get the wider list.
pub(crate) fn check_entry_text(value: &str, field: &str) -> Result<(), ServiceError> {
    if value.chars().any(is_unsafe_entry) {
        return Err(ServiceError::new(
            "invalid_text",
            Status::Unprocessable,
            format!("{field} contains a control, directional or invisible character"),
        ));
    }
    Ok(())
}

pub(crate) fn check_description(value: Option<&str>) -> Result<(), ServiceError> {
    if let Some(description) = value {
        check_text(description, "package description")?;
        if description.chars().count() > MAX_DESCRIPTION_CHARS {
            return Err(ServiceError::new(
                "invalid_description",
                Status::Unprocessable,
                "package description must be at most 500 characters",
            ));
        }
    }
    Ok(())
}

pub(crate) fn check_record(record: &PublishRecord) -> Result<(), ServiceError> {
    check_description(record.description.as_deref())?;
    for dependency in &record.dependencies {
        check_text(&dependency.name, "dependency name")?;
    }
    for executable in &record.executables {
        check_entry_text(&executable.id, "executable ID")?;
        for (_, list) in executable.declared.lists() {
            for entry in list {
                check_entry_text(entry, "declared powers entry")?;
            }
        }
    }
    for flag in &record.checks.flagged {
        check_text(flag, "registry flag")?;
    }
    Ok(())
}
