use serde_json::{Map, Value, json};

use super::diagnostic::Diagnostic;

pub fn error_document(diagnostic: &Diagnostic) -> Value {
    json!({
        "status": "error",
        "error": {
            "headline": diagnostic.headline,
            "cause": diagnostic.causes,
            "help": diagnostic.help,
            "code": diagnostic.code as u8,
        }
    })
}

pub fn success_document(fields: Option<Map<String, Value>>) -> Value {
    let mut fields = fields.unwrap_or_default();
    fields.insert("status".into(), json!("ok"));
    Value::Object(fields)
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
                ]
                .into_iter()
                .collect()
            )),
            json!({"status": "ok", "count": 14})
        );
    }
}
