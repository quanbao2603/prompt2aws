//! Pure typed metadata & custom_args extraction helpers shared by all IaC emitters.

use p2a_schema::Node;
use serde_json::Value;

pub(crate) fn node_val_arg(node: &Node, keys: &[&str]) -> Option<Value> {
    for k in keys {
        if let Some(v) = node.iac.as_ref().and_then(|s| s.custom_args.get(*k)) {
            return Some(v.clone());
        }
        if let Some(v) = node.metadata.get(*k) {
            return Some(v.clone());
        }
    }
    None
}

pub(crate) fn node_str_arg(node: &Node, keys: &[&str]) -> Option<String> {
    node_val_arg(node, keys)
        .and_then(|v| v.as_str().map(str::trim).map(str::to_string))
        .filter(|s| !s.is_empty())
}

pub(crate) fn node_str_arg_raw(node: &Node, keys: &[&str]) -> Option<String> {
    node_val_arg(node, keys)
        .and_then(|v| v.as_str().map(str::to_string))
        .filter(|s| !s.trim().is_empty())
}

pub(crate) fn node_bool_arg(node: &Node, keys: &[&str]) -> Option<bool> {
    for k in keys {
        if let Some(v) = node_val_arg(node, &[*k]) {
            if let Some(b) = v.as_bool() {
                return Some(b);
            }
            if let Some(s) = v.as_str() {
                if s.eq_ignore_ascii_case("true") {
                    return Some(true);
                }
                if s.eq_ignore_ascii_case("false") {
                    return Some(false);
                }
            }
        }
    }
    None
}

pub(crate) fn node_u64_arg(node: &Node, keys: &[&str]) -> Option<u64> {
    for k in keys {
        if let Some(v) = node_val_arg(node, &[*k]) {
            if let Some(n) = v.as_u64() {
                return Some(n);
            }
            if let Some(f) = v.as_f64() {
                if f.is_finite() && f >= 0.0 && f.fract() == 0.0 {
                    return Some(f as u64);
                }
            }
            if let Some(s) = v.as_str() {
                if let Ok(n) = s.trim().parse::<u64>() {
                    return Some(n);
                }
            }
        }
    }
    None
}

pub(crate) fn node_f64_arg(node: &Node, keys: &[&str]) -> Option<f64> {
    for k in keys {
        if let Some(v) = node_val_arg(node, &[*k]) {
            if let Some(f) = v.as_f64() {
                if f.is_finite() && f > 0.0 {
                    return Some(f);
                }
            }
            if let Some(s) = v.as_str() {
                if let Ok(f) = s.trim().parse::<f64>() {
                    if f.is_finite() && f > 0.0 {
                        return Some(f);
                    }
                }
            }
        }
    }
    None
}

pub(crate) fn node_str_list_arg(node: &Node, keys: &[&str]) -> Vec<String> {
    for k in keys {
        if let Some(v) = node_val_arg(node, &[*k]) {
            match v {
                Value::Array(arr) => {
                    let list: Vec<String> = arr
                        .into_iter()
                        .filter_map(|x| x.as_str().map(str::trim).map(str::to_string))
                        .filter(|s| !s.is_empty())
                        .collect();
                    if !list.is_empty() {
                        return list;
                    }
                }
                Value::String(s) => {
                    let list: Vec<String> = s
                        .split(',')
                        .map(str::trim)
                        .filter(|p| !p.is_empty())
                        .map(str::to_string)
                        .collect();
                    if !list.is_empty() {
                        return list;
                    }
                }
                _ => {}
            }
        }
    }
    Vec::new()
}

pub(crate) fn is_placeholder_value(raw: &str) -> bool {
    let s = raw.trim();
    if s.is_empty() {
        return true;
    }
    let lower = s.to_ascii_lowercase();
    s.starts_with('<')
        || s.ends_with('>')
        || lower == "placeholder"
        || lower == "guardrail_placeholder"
        || lower == "tbd"
        || lower == "todo"
        || lower == "none"
        || lower == "null"
        || lower == "changeme"
        || lower.starts_with("placeholder_")
        || lower.contains("example_placeholder")
}
