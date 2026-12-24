//! Wire-patch pre-normalization and strict `p2a_schema::parse_ai_wire_response` dispatch.

use p2a_schema::{
    parse_ai_wire_response, TopologyOperation, TopologyPatch, MAX_AI_PAGE_DESCRIPTION_BYTES,
    MAX_EDGE_DESCRIPTION_BYTES,
};
use p2a_security_core::Redactor;

use crate::error::{ai_error_codes, AiError};

/// Typed wire-contract error code emitted when `edge.description` exceeds `16 KiB`/edge
/// or `256 KiB`/page AI generation budgets (`DQA-1` §1.3).
pub const AI_DESCRIPTION_BUDGET_EXCEEDED: &str = "AI_DESCRIPTION_BUDGET_EXCEEDED";

use super::aliases::{
    map_actor_alias, map_annotation_kind_alias, map_border_style_alias,
    map_catalog_entry_kind_alias, map_container_kind_alias, map_edge_direction_alias,
    map_edge_emphasis_alias, map_edge_relation_alias, map_node_kind_alias, map_operation_alias,
    map_sim_action_type_alias, normalize_enum_key,
};
use super::extract::{
    inspect_wire_truncation, scan_json_object, unwrap_markdown_fence, JsonObjectScan,
    MAX_AI_RESPONSE_BYTES,
};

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
            let mut patch =
                if let Ok(mut value) = serde_json::from_str::<serde_json::Value>(cleaned) {
                    normalize_wire_patch_value(&mut value);
                    if let Ok(normalized_json) = serde_json::to_string(&value) {
                        parse_ai_wire_response(&normalized_json).map_err(|err| {
                            AiError::WireContract {
                                code: ai_error_codes::WIRE_CONTRACT_VIOLATION,
                                message: err.to_string(),
                            }
                        })?
                    } else {
                        parse_ai_wire_response(cleaned).map_err(|err| AiError::WireContract {
                            code: ai_error_codes::WIRE_CONTRACT_VIOLATION,
                            message: err.to_string(),
                        })?
                    }
                } else {
                    parse_ai_wire_response(cleaned).map_err(|err| AiError::WireContract {
                        code: ai_error_codes::WIRE_CONTRACT_VIOLATION,
                        message: err.to_string(),
                    })?
                };
            sanitize_and_enforce_description_budgets(&mut patch)?;
            Ok(patch)
        }
        JsonObjectScan::NoOpenBrace => {
            parse_ai_wire_response(unwrapped).map_err(|err| AiError::WireContract {
                code: ai_error_codes::WIRE_CONTRACT_VIOLATION,
                message: err.to_string(),
            })
        }
    }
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

fn sanitize_and_enforce_description_budgets(patch: &mut TopologyPatch) -> Result<(), AiError> {
    let redactor = Redactor::new();
    let mut page_description_bytes: usize = 0;

    for op in &mut patch.operations {
        match op {
            TopologyOperation::AddEdge { edge } => {
                if let Some(desc) = edge.description.as_mut() {
                    check_edge_description_budget(&edge.id, desc.len())?;
                    let (clean, _) = redactor.redact_text(desc);
                    *desc = clean;
                    check_edge_description_budget(&edge.id, desc.len())?;
                    page_description_bytes = page_description_bytes.saturating_add(desc.len());
                }
            }
            TopologyOperation::UpdateEdge { id, changes } => {
                if let Some(Some(desc)) = changes.description.as_mut() {
                    check_edge_description_budget(id, desc.len())?;
                    let (clean, _) = redactor.redact_text(desc);
                    *desc = clean;
                    check_edge_description_budget(id, desc.len())?;
                    page_description_bytes = page_description_bytes.saturating_add(desc.len());
                }
            }
            _ => {}
        }
    }

    if page_description_bytes > MAX_AI_PAGE_DESCRIPTION_BYTES {
        return Err(AiError::WireContract {
            code: AI_DESCRIPTION_BUDGET_EXCEEDED,
            message: format!(
                "AI page edge description total ({page_description_bytes} bytes) exceeds maximum budget {MAX_AI_PAGE_DESCRIPTION_BYTES} bytes"
            ),
        });
    }

    Ok(())
}

fn check_edge_description_budget(edge_id: &str, bytes: usize) -> Result<(), AiError> {
    if bytes > MAX_EDGE_DESCRIPTION_BYTES {
        return Err(AiError::WireContract {
            code: AI_DESCRIPTION_BUDGET_EXCEEDED,
            message: format!(
                "edge '{edge_id}' description ({bytes} bytes) exceeds maximum {MAX_EDGE_DESCRIPTION_BYTES} bytes"
            ),
        });
    }
    Ok(())
}
