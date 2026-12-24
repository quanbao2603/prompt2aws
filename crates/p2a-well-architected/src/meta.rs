//! Pure JSON metadata, policy-map, and identifier helpers shared across classifiers, predicates, and rules.

use std::collections::BTreeMap;

use p2a_schema::{ArchitectureDocument, Container, ContainerKind};
use serde_json::Value;
/// Returns `true` when `raw` is a non-empty identifier that is not a placeholder or disabled sentinel.
pub(crate) fn is_real_identifier(raw: &str) -> bool {
    let t = raw.trim();
    if t.is_empty() {
        return false;
    }
    let lower = t.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "none"
            | "null"
            | "false"
            | "true"
            | "disabled"
            | "placeholder"
            | "tbd"
            | "todo"
            | "changeme"
    ) {
        return false;
    }
    if (t.starts_with('<') && t.ends_with('>')) || lower.contains("placeholder") {
        return false;
    }
    true
}

pub(crate) fn meta_bool(map: &BTreeMap<String, Value>, keys: &[&str]) -> Option<bool> {
    for k in keys {
        if let Some(v) = map.get(*k) {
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

pub(crate) fn meta_u64(map: &BTreeMap<String, Value>, keys: &[&str]) -> Option<u64> {
    for k in keys {
        if let Some(v) = map.get(*k) {
            if let Some(n) = v.as_u64() {
                return Some(n);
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

pub(crate) fn meta_f64(map: &BTreeMap<String, Value>, keys: &[&str]) -> Option<f64> {
    for k in keys {
        if let Some(v) = map.get(*k) {
            if let Some(n) = v.as_f64().filter(|n| n.is_finite()) {
                return Some(n);
            }
            if let Some(s) = v.as_str() {
                if let Ok(n) = s.trim().parse::<f64>() {
                    if n.is_finite() {
                        return Some(n);
                    }
                }
            }
        }
    }
    None
}

pub(crate) fn meta_str<'a>(map: &'a BTreeMap<String, Value>, keys: &[&str]) -> Option<&'a str> {
    for k in keys {
        if let Some(v) = map.get(*k).and_then(Value::as_str) {
            return Some(v);
        }
    }
    None
}

pub(crate) fn doc_policy_map(
    doc: &ArchitectureDocument,
) -> Option<&serde_json::Map<String, Value>> {
    doc.extensions
        .get("x-p2a-policy")
        .or_else(|| doc.extensions.get("x-well-architected-policy"))
        .and_then(Value::as_object)
}

pub(crate) fn doc_policy_u64(doc: &ArchitectureDocument, keys: &[&str]) -> Option<u64> {
    let map = doc_policy_map(doc)?;
    for k in keys {
        if let Some(v) = map.get(*k) {
            if let Some(n) = v.as_u64() {
                return Some(n);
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

pub(crate) fn doc_policy_f64(doc: &ArchitectureDocument, keys: &[&str]) -> Option<f64> {
    let map = doc_policy_map(doc)?;
    for k in keys {
        if let Some(v) = map.get(*k) {
            if let Some(n) = v.as_f64().filter(|n| n.is_finite()) {
                return Some(n);
            }
            if let Some(s) = v.as_str() {
                if let Ok(n) = s.trim().parse::<f64>() {
                    if n.is_finite() {
                        return Some(n);
                    }
                }
            }
        }
    }
    None
}

pub(crate) fn doc_policy_bool(doc: &ArchitectureDocument, keys: &[&str]) -> Option<bool> {
    let map = doc_policy_map(doc)?;
    for k in keys {
        if let Some(v) = map.get(*k) {
            if let Some(b) = v.as_bool() {
                return Some(b);
            }
        }
    }
    None
}

pub(crate) fn doc_policy_str<'a>(doc: &'a ArchitectureDocument, keys: &[&str]) -> Option<&'a str> {
    let map = doc_policy_map(doc)?;
    for k in keys {
        if let Some(s) = map.get(*k).and_then(Value::as_str) {
            return Some(s);
        }
    }
    None
}

pub(crate) fn container_ancestors_public(
    parent_id: Option<&str>,
    containers: &BTreeMap<&str, &Container>,
) -> bool {
    let mut cur = parent_id;
    let mut depth = 0usize;
    while let Some(pid) = cur {
        if depth > 32 {
            break;
        }
        depth += 1;
        if let Some(c) = containers.get(pid) {
            if matches!(
                c.kind,
                ContainerKind::PublicSubnet | ContainerKind::ExternalZone
            ) {
                return true;
            }
            cur = c.parent.as_deref();
        } else {
            break;
        }
    }
    false
}
