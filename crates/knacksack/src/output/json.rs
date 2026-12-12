use serde_json::{Map, Value, json};

use super::diagnostic::Diagnostic;

pub fn error_document(diagnostic: &Diagnostic) -> Value {
    json!({
        "status": "error",
        "error": diagnostic_fields(diagnostic),
    })
}

pub(crate) fn diagnostic_fields(diagnostic: &Diagnostic) -> Value {
    json!({
        "headline": diagnostic.headline,
        "cause": diagnostic.causes,
        "help": diagnostic.help,
        "code": diagnostic.code as u8,
    })
}

pub fn success_document(fields: Option<Map<String, Value>>) -> Value {
    let mut document = Map::new();
    document.insert("status".into(), json!("ok"));
    document.extend(
        fields
            .into_iter()
            .flatten()
            .filter(|(key, _)| key != "status"),
    );
    Value::Object(document)
}

#[cfg(test)]
mod tests {
    use super::{error_document, success_document};
    use crate::{ExitCode, output::diagnostic::Diagnostic};
    use serde_json::json;

    #[test]
    fn json_error_captures_all_fields_without_rendering() {
        let diagnostic = Diagnostic::new("cannot finish", ExitCode::LockedWouldChange)
            .cause("first cause")
            .cause("second cause")
            .help("first suggestion")
            .help("second suggestion");

        assert_eq!(
            error_document(&diagnostic),
            json!({
                "status": "error",
                "error": {
                    "headline": "cannot finish",
                    "cause": ["first cause", "second cause"],
                    "help": ["first suggestion", "second suggestion"],
                    "code": 4
                }
            })
        );
        assert_eq!(
            error_document(&Diagnostic::new("failed", ExitCode::Failure)),
            json!({"status": "error", "error": {"headline": "failed", "cause": [], "help": [], "code": 1}})
        );
    }

    #[test]
    fn json_success_uses_ok_status_with_optional_fields() {
        assert_eq!(success_document(None), json!({"status": "ok"}));
        assert_eq!(
            success_document(Some(
                [
                    ("count".into(), json!(14)),
                    ("status".into(), json!("ignored")),
                    ("added".into(), json!(2)),
                ]
                .into_iter()
                .collect()
            ))
            .to_string(),
            r#"{"status":"ok","count":14,"added":2}"#
        );
    }
}
