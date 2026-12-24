use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::Value;

use crate::error::{error_codes, ValidationIssue, ValidationReport};
use crate::layout::PortAnchor;

const FORBIDDEN_SECRET_KEYS: &[&str] = &[
    "api_key",
    "apikey",
    "secret_access_key",
    "aws_secret_access_key",
    "aws_access_key_id",
    "session_token",
    "aws_session_token",
    "access_token",
    "refresh_token",
    "password",
    "passwd",
    "private_key",
    "client_secret",
    "cookie",
    "session_cookie",
    "authorization",
    "bearer_token",
];

const FORBIDDEN_RUNTIME_METRIC_KEYS: &[&str] = &[
    "request_count",
    "error_count",
    "latencies",
    "queue_depth",
    "cache_hits",
    "cache_misses",
    "throttle_count",
    "active_concurrency",
    "cumulative_cost_usd",
];

/// Checks whether a string satisfies stable ID syntax: `^[a-zA-Z][a-zA-Z0-9_-]{0,63}$`.
pub fn is_valid_stable_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 {
        return false;
    }
    if !bytes[0].is_ascii_alphabetic() {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
}

pub(crate) fn check_port(port: &PortAnchor, path: &str, report: &mut ValidationReport) {
    let offset_path = format!("{path}.offset");
    if !port.offset.is_finite() {
        report.push(ValidationIssue::error(
            error_codes::LAYOUT_NON_FINITE_NUMBER,
            offset_path,
            "port offset must be a finite number",
        ));
    } else if !(0.0..=1.0).contains(&port.offset) {
        report.push(ValidationIssue::error(
            error_codes::LAYOUT_PORT_OFFSET_OUT_OF_RANGE,
            offset_path,
            format!("port offset {} must be within [0.0, 1.0]", port.offset),
        ));
    }
}

pub(crate) fn check_optional_box(
    x: Option<f64>,
    y: Option<f64>,
    w: Option<f64>,
    h: Option<f64>,
    path: &str,
    report: &mut ValidationReport,
) {
    if let Some(v) = x {
        check_finite_number(v, &format!("{path}.x"), report);
    }
    if let Some(v) = y {
        check_finite_number(v, &format!("{path}.y"), report);
    }
    if let Some(v) = w {
        if !v.is_finite() {
            report.push(ValidationIssue::error(
                error_codes::LAYOUT_NON_FINITE_NUMBER,
                format!("{path}.w"),
                "width must be a finite number",
            ));
        } else if v <= 0.0 {
            report.push(ValidationIssue::error(
                error_codes::LAYOUT_INVALID_DIMENSIONS,
                format!("{path}.w"),
                format!("width {v} must be > 0"),
            ));
        }
    }
    if let Some(v) = h {
        if !v.is_finite() {
            report.push(ValidationIssue::error(
                error_codes::LAYOUT_NON_FINITE_NUMBER,
                format!("{path}.h"),
                "height must be a finite number",
            ));
        } else if v <= 0.0 {
            report.push(ValidationIssue::error(
                error_codes::LAYOUT_INVALID_DIMENSIONS,
                format!("{path}.h"),
                format!("height {v} must be > 0"),
            ));
        }
    }
}

pub(crate) fn check_finite_number(value: f64, path: &str, report: &mut ValidationReport) {
    if !value.is_finite() {
        report.push(ValidationIssue::error(
            error_codes::LAYOUT_NON_FINITE_NUMBER,
            path,
            "numeric value must be finite (NaN/Infinity is forbidden)",
        ));
    }
}

pub(crate) fn has_container_cycle<'a>(
    start: &'a str,
    parents: &HashMap<&'a str, Option<&'a str>>,
) -> bool {
    let mut visited = HashSet::new();
    let mut current = Some(start);
    while let Some(id) = current {
        if !visited.insert(id) {
            return true;
        }
        current = parents.get(id).copied().flatten();
    }
    false
}

pub(crate) fn check_hygiene_map(
    map: &BTreeMap<String, Value>,
    base_path: &str,
    report: &mut ValidationReport,
) {
    for (k, v) in map {
        let path = format!("{base_path}.{k}");
        check_hygiene_key_and_value(k, v, &path, report);
    }
}

pub(crate) fn check_hygiene_key_and_value(
    key: &str,
    value: &Value,
    path: &str,
    report: &mut ValidationReport,
) {
    let normalized = key.to_ascii_lowercase().replace('-', "_");
    if FORBIDDEN_SECRET_KEYS.contains(&normalized.as_str()) {
        report.push(ValidationIssue::error(
            error_codes::FORBIDDEN_SECRET_FIELD,
            path,
            format!("secret/credential field '{key}' must not be stored in architecture document"),
        ));
    } else if FORBIDDEN_RUNTIME_METRIC_KEYS.contains(&normalized.as_str()) {
        report.push(ValidationIssue::error(
            error_codes::FORBIDDEN_RUNTIME_METRIC_FIELD,
            path,
            format!("runtime metric field '{key}' belongs in SimulationRun artifact, not in canonical document"),
        ));
    }

    match value {
        Value::Object(obj) => {
            for (child_k, child_v) in obj {
                let child_path = format!("{path}.{child_k}");
                check_hygiene_key_and_value(child_k, child_v, &child_path, report);
            }
        }
        Value::Array(arr) => {
            for (idx, item) in arr.iter().enumerate() {
                if let Value::Object(obj) = item {
                    for (child_k, child_v) in obj {
                        let child_path = format!("{path}[{idx}].{child_k}");
                        check_hygiene_key_and_value(child_k, child_v, &child_path, report);
                    }
                }
            }
        }
        _ => {}
    }
}
