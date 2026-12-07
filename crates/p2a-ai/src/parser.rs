//! Wire-contract parser enforcing `p2a_schema::parse_ai_wire_response` on every AI output.

use p2a_schema::{parse_ai_wire_response, TopologyPatch};
use p2a_security_core::Redactor;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{ai_error_codes, AiError};

/// Maximum accepted raw AI response size (1 MiB) before JSON parsing.
pub const MAX_AI_RESPONSE_BYTES: usize = 1024 * 1024;
const MAX_REDACTED_TAIL_CHARS: usize = 160;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TruncatedResponseDiagnostic {
    pub parser_offset: usize,
    pub unclosed_depth: usize,
    pub in_string: bool,
    pub response_sha256: String,
    pub redacted_tail: String,
}

enum JsonObjectScan<'a> {
    NoOpenBrace,
    Complete(&'a str),
    Truncated {
        parser_offset: usize,
        unclosed_depth: usize,
        in_string: bool,
    },
}

/// Inspects `raw_text` for an unclosed JSON object (`RESPONSE_TRUNCATED`) without leaking secrets.
pub fn inspect_wire_truncation(raw_text: &str) -> Option<TruncatedResponseDiagnostic> {
    let trimmed = raw_text.trim();
    let unwrapped = unwrap_markdown_fence(trimmed).trim();
    match scan_json_object(unwrapped) {
        JsonObjectScan::Truncated {
            parser_offset,
            unclosed_depth,
            in_string,
        } => {
            let response_sha256 = hex::encode(Sha256::digest(raw_text.as_bytes()));
            let (redacted, _) = Redactor::new().redact_text(raw_text);
            let mut tail_rev: Vec<char> = redacted
                .chars()
                .rev()
                .take(MAX_REDACTED_TAIL_CHARS)
                .collect();
            tail_rev.reverse();
            let redacted_tail: String = tail_rev.into_iter().collect();
            Some(TruncatedResponseDiagnostic {
                parser_offset,
                unclosed_depth,
                in_string,
                response_sha256,
                redacted_tail,
            })
        }
        _ => None,
    }
}

/// Strips optional markdown JSON fences, enforces byte limits, detects truncated JSON,
/// and runs `parse_ai_wire_response`.
pub fn extract_and_parse_wire_patch(raw_text: &str) -> Result<TopologyPatch, AiError> {
    if raw_text.len() > MAX_AI_RESPONSE_BYTES {
        return Err(AiError::WireContract {
            code: ai_error_codes::RESPONSE_TOO_LARGE,
            message: format!(
                "AI response size {} exceeds maximum {} bytes",
                raw_text.len(),
                MAX_AI_RESPONSE_BYTES
            ),
        });
    }

    if raw_text.contains("<mxCell")
        || raw_text.contains("<mxfile")
        || raw_text.contains("<mxGraphModel")
    {
        return parse_ai_wire_response(raw_text).map_err(|err| AiError::WireContract {
            code: ai_error_codes::WIRE_CONTRACT_VIOLATION,
            message: err.to_string(),
        });
    }

    let trimmed = raw_text.trim();
    let unwrapped = unwrap_markdown_fence(trimmed).trim();
    match scan_json_object(unwrapped) {
        JsonObjectScan::Truncated { .. } => {
            if let Some(diag) = inspect_wire_truncation(raw_text) {
                return Err(AiError::WireContract {
                    code: ai_error_codes::RESPONSE_TRUNCATED,
                    message: format!(
                        "AI response truncated before closing JSON object (parser_offset={}, unclosed_depth={}, in_string={}, response_sha256={}, tail={:?})",
                        diag.parser_offset,
                        diag.unclosed_depth,
                        diag.in_string,
                        diag.response_sha256,
                        diag.redacted_tail
                    ),
                });
            }
            parse_ai_wire_response(unwrapped).map_err(|err| AiError::WireContract {
                code: ai_error_codes::WIRE_CONTRACT_VIOLATION,
                message: err.to_string(),
            })
        }
        JsonObjectScan::Complete(cleaned) => {
            if let Ok(mut value) = serde_json::from_str::<serde_json::Value>(cleaned) {
                normalize_wire_patch_value(&mut value);
                if let Ok(normalized_json) = serde_json::to_string(&value) {
                    return parse_ai_wire_response(&normalized_json).map_err(|err| {
                        AiError::WireContract {
                            code: ai_error_codes::WIRE_CONTRACT_VIOLATION,
                            message: err.to_string(),
                        }
                    });
                }
            }
            parse_ai_wire_response(cleaned).map_err(|err| AiError::WireContract {
                code: ai_error_codes::WIRE_CONTRACT_VIOLATION,
                message: err.to_string(),
            })
        }
        JsonObjectScan::NoOpenBrace => {
            parse_ai_wire_response(unwrapped).map_err(|err| AiError::WireContract {
                code: ai_error_codes::WIRE_CONTRACT_VIOLATION,
                message: err.to_string(),
            })
        }
    }
}

fn unwrap_markdown_fence(trimmed: &str) -> &str {
    if let Some(after_open) = trimmed.strip_prefix("```") {
        let body = match after_open.find('\n') {
            Some(nl) => &after_open[nl + 1..],
            None => after_open,
        };
        if let Some(end_idx) = body.rfind("```") {
            return body[..end_idx].trim();
        }
        return body.trim();
    }

    if let Some(fence_idx) = trimmed.find("```") {
        let first_brace = trimmed.find('{').unwrap_or(usize::MAX);
        if !trimmed.starts_with('{') && fence_idx < first_brace {
            let after_open = &trimmed[fence_idx + 3..];
            let body = match after_open.find('\n') {
                Some(nl) => &after_open[nl + 1..],
                None => after_open,
            };
            if let Some(end_idx) = body.rfind("```") {
                return body[..end_idx].trim();
            }
            return body.trim();
        }
    }

    trimmed
}

fn scan_json_object(s: &str) -> JsonObjectScan<'_> {
    let Some(start) = s.find('{') else {
        return JsonObjectScan::NoOpenBrace;
    };
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    let mut last_offset = start;

    for (rel_idx, ch) in s[start..].char_indices() {
        last_offset = start + rel_idx + ch.len_utf8();
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return JsonObjectScan::Complete(&s[start..last_offset]);
                }
            }
            _ => {}
        }
    }

    JsonObjectScan::Truncated {
        parser_offset: last_offset,
        unclosed_depth: depth,
        in_string,
    }
}

/// Normalizes CamelCase, PascalCase, hyphenated, and space-separated enum keys into `snake_case`.
pub fn normalize_enum_key(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    let mut out = String::with_capacity(trimmed.len() + 4);
    for (idx, &ch) in chars.iter().enumerate() {
        if matches!(ch, '-' | ' ' | '_') {
            if !out.is_empty() && !out.ends_with('_') {
                out.push('_');
            }
            continue;
        }
        if ch.is_ascii_uppercase() {
            let prev = idx.checked_sub(1).and_then(|i| chars.get(i)).copied();
            let next = chars.get(idx + 1).copied();
            let boundary = match (prev, next) {
                (Some(p), _) if p.is_ascii_lowercase() || p.is_ascii_digit() => true,
                (Some(p), Some(n)) if p.is_ascii_uppercase() && n.is_ascii_lowercase() => true,
                _ => false,
            };
            if boundary && !out.is_empty() && !out.ends_with('_') {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    out
}

fn normalize_wire_patch_value(root: &mut serde_json::Value) {
    let Some(obj) = root.as_object_mut() else {
        return;
    };
    normalize_patch_header(obj);
    let Some(ops) = obj
        .get_mut("operations")
        .and_then(serde_json::Value::as_array_mut)
    else {
        return;
    };
    for op_val in ops {
        let Some(op_map) = op_val.as_object_mut() else {
            continue;
        };
        normalize_string_field(op_map, "op", map_operation_alias);
        let op_tag = op_map
            .get("op")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string();
        let target_key = if op_tag.starts_with("update_") {
            Some("changes")
        } else {
            match op_tag.as_str() {
                "add_edge" => Some("edge"),
                "add_container" => Some("container"),
                "add_node" => Some("node"),
                "add_annotation" => Some("annotation"),
                _ => None,
            }
        };
        let Some(sub) = target_key
            .and_then(|k| op_map.get_mut(k))
            .and_then(serde_json::Value::as_object_mut)
        else {
            continue;
        };
        let is_add = op_tag.starts_with("add_");
        if op_tag.ends_with("_edge") {
            normalize_edge_fields(sub, is_add);
        } else if op_tag.ends_with("_container") {
            normalize_container_fields(sub, is_add);
        } else if op_tag.ends_with("_node") {
            normalize_node_fields(sub, is_add);
        } else if op_tag.ends_with("_annotation") {
            normalize_annotation_fields(sub, is_add);
        }
    }
}

fn normalize_patch_header(obj: &mut serde_json::Map<String, serde_json::Value>) {
    ensure_str_default(obj, "summary", "AI topology patch");
    match obj.get_mut("source") {
        None | Some(serde_json::Value::Null) => {
            obj.insert(
                "source".to_string(),
                serde_json::json!({"actor": "ai", "request_id": "ai-wire-1"}),
            );
        }
        Some(serde_json::Value::String(s)) => {
            let actor = map_actor_alias(&normalize_enum_key(s)).unwrap_or("ai");
            obj.insert(
                "source".to_string(),
                serde_json::json!({"actor": actor, "request_id": "ai-wire-1"}),
            );
        }
        Some(serde_json::Value::Object(source)) => {
            ensure_str_default(source, "actor", "ai");
            ensure_str_default(source, "request_id", "ai-wire-1");
            normalize_string_field(source, "actor", map_actor_alias);
        }
        _ => {}
    }
}

fn ensure_str_default(
    map: &mut serde_json::Map<String, serde_json::Value>,
    key: &str,
    default_val: &str,
) {
    if map
        .get(key)
        .is_none_or(|v| v.is_null() || v.as_str().is_some_and(|s| s.trim().is_empty()))
    {
        map.insert(
            key.to_string(),
            serde_json::Value::String(default_val.to_string()),
        );
    }
}

fn normalize_string_field(
    map: &mut serde_json::Map<String, serde_json::Value>,
    key: &str,
    mapper: fn(&str) -> Option<&'static str>,
) {
    let Some(val) = map.get_mut(key) else {
        return;
    };
    let Some(raw) = val.as_str() else {
        return;
    };
    let normalized = normalize_enum_key(raw);
    if let Some(canonical) = mapper(&normalized) {
        if raw != canonical {
            *val = serde_json::Value::String(canonical.to_string());
        }
    }
}

fn normalize_edge_fields(
    map: &mut serde_json::Map<String, serde_json::Value>,
    infer_missing: bool,
) {
    if infer_missing && map.get("direction").is_some_and(serde_json::Value::is_null) {
        ensure_str_default(map, "direction", "one_way");
    }
    normalize_string_field(map, "direction", map_edge_direction_alias);
    normalize_string_field(map, "relation", map_edge_relation_alias);
    if let Some(style) = map
        .get_mut("style")
        .and_then(serde_json::Value::as_object_mut)
    {
        normalize_string_field(style, "emphasis", map_edge_emphasis_alias);
    }
    if let Some(sim_action) = map
        .get_mut("simulation_action")
        .and_then(serde_json::Value::as_object_mut)
    {
        normalize_string_field(sim_action, "action_type", map_sim_action_type_alias);
    }
}

fn normalize_container_fields(
    map: &mut serde_json::Map<String, serde_json::Value>,
    infer_missing_kind: bool,
) {
    if infer_missing_kind {
        let inferred = infer_container_kind(map);
        ensure_str_default(map, "kind", inferred);
    }
    normalize_string_field(map, "kind", map_container_kind_alias);
    normalize_string_field(map, "border_style", map_border_style_alias);
}

fn normalize_node_fields(
    map: &mut serde_json::Map<String, serde_json::Value>,
    infer_missing: bool,
) {
    if infer_missing && map.get("kind").is_some_and(serde_json::Value::is_null) {
        ensure_str_default(map, "kind", "service");
    }
    normalize_string_field(map, "kind", map_node_kind_alias);
    if let Some(cref) = map
        .get_mut("catalog_ref")
        .and_then(serde_json::Value::as_object_mut)
    {
        ensure_str_default(cref, "catalog_id", "aws-icons");
        let inferred = infer_catalog_entry_kind(cref);
        ensure_str_default(cref, "kind", inferred);
        if cref
            .get("slug")
            .is_none_or(|v| v.is_null() || v.as_str().is_some_and(|s| s.trim().is_empty()))
        {
            if let Some(slug) = cref
                .get("entry_id")
                .and_then(serde_json::Value::as_str)
                .and_then(|eid| eid.rsplit(':').next())
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string)
            {
                cref.insert("slug".to_string(), serde_json::Value::String(slug));
            }
        }
        normalize_string_field(cref, "kind", map_catalog_entry_kind_alias);
    }
}

fn normalize_annotation_fields(
    map: &mut serde_json::Map<String, serde_json::Value>,
    infer_missing_kind: bool,
) {
    if infer_missing_kind {
        ensure_str_default(map, "kind", "note");
    }
    normalize_string_field(map, "kind", map_annotation_kind_alias);
}

fn infer_catalog_entry_kind(cref: &serde_json::Map<String, serde_json::Value>) -> &'static str {
    let eid = cref
        .get("entry_id")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .trim();
    if eid.len() >= 9 && eid.as_bytes()[..9].eq_ignore_ascii_case(b"resource:") {
        "resource"
    } else if eid.len() >= 6 && eid.as_bytes()[..6].eq_ignore_ascii_case(b"group:") {
        "group"
    } else if eid.len() >= 9 && eid.as_bytes()[..9].eq_ignore_ascii_case(b"category:") {
        "category"
    } else {
        "service"
    }
}

fn infer_container_kind(map: &serde_json::Map<String, serde_json::Value>) -> &'static str {
    let get_s = |k| {
        map.get(k)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_ascii_lowercase()
    };
    let combined = format!("{} {}", get_s("id"), get_s("label"));
    const RULES: &[(&[&str], &str)] = &[
        (&["aws_cloud", "aws cloud"], "aws_cloud"),
        (&["aws_account", "account"], "aws_account"),
        (&["public_subnet", "public subnet"], "public_subnet"),
        (&["private_subnet", "private subnet"], "private_subnet"),
        (
            &["availability_zone", "availability zone"],
            "availability_zone",
        ),
        (&["security_group", "security group"], "security_group"),
        (&["auto_scaling", "auto scaling"], "auto_scaling_group"),
        (&["on_prem", "on-prem"], "on_premises"),
        (&["external"], "external_zone"),
        (&["region"], "region"),
        (&["vpc"], "vpc"),
    ];
    RULES
        .iter()
        .find(|(keys, _)| keys.iter().any(|k| combined.contains(k)))
        .map_or("component_group", |(_, kind)| *kind)
}

fn find_canonical(allowed: &[&'static str], key: &str) -> Option<&'static str> {
    allowed.iter().copied().find(|&c| c == key)
}

fn map_actor_alias(key: &str) -> Option<&'static str> {
    match key {
        "ai" | "assistant" | "llm" | "model" => Some("ai"),
        "user" | "human" => Some("user"),
        "cli" => Some("cli"),
        "canvas" => Some("canvas"),
        _ => None,
    }
}

fn map_operation_alias(key: &str) -> Option<&'static str> {
    match key {
        "add_container" => Some("add_container"),
        "update_container" => Some("update_container"),
        "delete_container" => Some("delete_container"),
        "add_node" => Some("add_node"),
        "update_node" => Some("update_node"),
        "delete_node" => Some("delete_node"),
        "move_node_parent" => Some("move_node_parent"),
        "add_edge" => Some("add_edge"),
        "update_edge" => Some("update_edge"),
        "delete_edge" => Some("delete_edge"),
        "add_annotation" => Some("add_annotation"),
        "update_annotation" => Some("update_annotation"),
        "delete_annotation" => Some("delete_annotation"),
        _ => None,
    }
}

fn map_edge_direction_alias(key: &str) -> Option<&'static str> {
    match key {
        "one_way" | "oneway" | "unidirectional" | "uni_directional" | "single" | "directed"
        | "forward" => Some("one_way"),
        "bidirectional" | "two_way" | "twoway" | "bi_directional" | "both" | "duplex"
        | "double" | "mutual" => Some("bidirectional"),
        "none" | "undirected" | "no_direction" | "neutral" => Some("none"),
        _ => None,
    }
}

fn map_edge_relation_alias(key: &str) -> Option<&'static str> {
    match key {
        "traffic" | "network" | "http" | "https" => Some("traffic"),
        "data_read" | "read" => Some("data_read"),
        "data_write" | "write" => Some("data_write"),
        "event_trigger" | "trigger" | "event" | "async" => Some("event_trigger"),
        "deploy" | "deployment" => Some("deploy"),
        "monitoring" | "monitor" | "observability" => Some("monitoring"),
        "auth" | "authentication" | "authorization" => Some("auth"),
        _ => None,
    }
}

fn map_edge_emphasis_alias(key: &str) -> Option<&'static str> {
    find_canonical(&["normal", "primary", "muted"], key)
}

fn map_sim_action_type_alias(key: &str) -> Option<&'static str> {
    find_canonical(&["read", "write", "trigger"], key)
}

fn map_container_kind_alias(key: &str) -> Option<&'static str> {
    find_canonical(
        &[
            "aws_cloud",
            "aws_account",
            "region",
            "vpc",
            "availability_zone",
            "public_subnet",
            "private_subnet",
            "security_group",
            "auto_scaling_group",
            "component_group",
            "on_premises",
            "external_zone",
        ],
        key,
    )
}

fn map_border_style_alias(key: &str) -> Option<&'static str> {
    find_canonical(&["solid", "dashed"], key)
}

fn map_node_kind_alias(key: &str) -> Option<&'static str> {
    find_canonical(
        &[
            "service",
            "resource",
            "actor",
            "traffic_source",
            "system",
            "database",
            "queue",
            "external_system",
        ],
        key,
    )
}

fn map_catalog_entry_kind_alias(key: &str) -> Option<&'static str> {
    match key {
        "service" | "aws_service" => Some("service"),
        other => find_canonical(
            &["category", "resource", "actor", "generic", "group"],
            other,
        ),
    }
}

fn map_annotation_kind_alias(key: &str) -> Option<&'static str> {
    find_canonical(&["note", "callout", "legend"], key)
}
