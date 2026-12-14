use serde_json::Value;

use super::patterns::{is_sensitive_key_name, REDACTED_MARKER};
use super::{RedactionReport, Redactor};

pub(super) fn redact_json_inner(
    redactor: &Redactor,
    value: &mut Value,
    report: &mut RedactionReport,
) {
    match value {
        Value::String(s) => {
            let (clean, sub) = redactor.redact_text(s);
            if sub.redacted_count > 0 {
                *s = clean;
                report.redacted_count += sub.redacted_count;
                for c in sub.categories {
                    if !report.categories.contains(&c) {
                        report.categories.push(c);
                    }
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                redact_json_inner(redactor, item, report);
            }
        }
        Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                if is_sensitive_key_name(k)
                    && !(k.eq_ignore_ascii_case("manage_master_user_password") && v.is_boolean())
                {
                    *v = Value::String(REDACTED_MARKER.to_string());
                    report.record("sensitive_field");
                } else {
                    redact_json_inner(redactor, v, report);
                }
            }
        }
        _ => {}
    }
}
