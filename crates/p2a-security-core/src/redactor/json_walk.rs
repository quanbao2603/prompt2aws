use serde_json::Value;

use super::patterns::{is_sensitive_key_name, REDACTED_MARKER};
use super::RedactionReport;

pub(super) fn redact_json_inner(
    value: &mut Value,
    report: &mut RedactionReport,
    redact_text: &mut dyn FnMut(&str) -> (String, RedactionReport),
) {
    match value {
        Value::String(s) => {
            let (clean, sub) = redact_text(s);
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
                redact_json_inner(item, report, redact_text);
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
                    redact_json_inner(v, report, &mut *redact_text);
                }
            }
        }
        _ => {}
    }
}
