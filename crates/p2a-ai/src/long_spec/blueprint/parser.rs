use serde::Deserialize;
use serde_json::Value;

use crate::error::{ai_error_codes, AiError};
use crate::parser::{inspect_wire_truncation, MAX_AI_RESPONSE_BYTES};

use super::validator::validate_and_normalize_blueprint;
use super::{ArchitectureBlueprint, BlueprintSourceSection, RequirementPriority};

pub fn parse_and_validate_blueprint(
    raw_text: &str,
    source_sections: &[BlueprintSourceSection],
    max_pages: usize,
    max_requirements: usize,
) -> Result<ArchitectureBlueprint, AiError> {
    if raw_text.len() > MAX_AI_RESPONSE_BYTES {
        return Err(AiError::WireContract {
            code: ai_error_codes::RESPONSE_TOO_LARGE,
            message: format!(
                "blueprint response {} bytes exceeds {MAX_AI_RESPONSE_BYTES}",
                raw_text.len()
            ),
        });
    }
    if raw_text.contains("<mxCell")
        || raw_text.contains("<mxfile")
        || raw_text.contains("<mxGraphModel")
    {
        return Err(wire_err("blueprint must not contain Draw.io/XML markup"));
    }
    if let Some(diag) = inspect_wire_truncation(raw_text) {
        return Err(AiError::WireContract {
            code: ai_error_codes::RESPONSE_TRUNCATED,
            message: format!(
                "blueprint JSON truncated (offset={}, depth={}, in_string={}, sha256={}, tail={:?})",
                diag.parser_offset, diag.unclosed_depth, diag.in_string, diag.response_sha256, diag.redacted_tail
            ),
        });
    }

    let cleaned = extract_json_slice(raw_text);
    let val: Value = serde_json::from_str(cleaned)
        .map_err(|e| wire_err(format!("blueprint JSON parse failed: {e}")))?;
    reject_forbidden_geometry_or_xml(&val)?;

    let mut bp: ArchitectureBlueprint = serde_json::from_value(val)
        .map_err(|e| wire_err(format!("blueprint schema mismatch: {e}")))?;
    validate_and_normalize_blueprint(&mut bp, source_sections, max_pages, max_requirements)?;
    Ok(bp)
}

pub(super) fn wire_err(msg: impl Into<String>) -> AiError {
    AiError::WireContract {
        code: ai_error_codes::WIRE_CONTRACT_VIOLATION,
        message: msg.into(),
    }
}

pub(super) fn deserialize_priority<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<RequirementPriority, D::Error> {
    let s = String::deserialize(deserializer)?;
    match s.trim().to_ascii_lowercase().as_str() {
        "hard" | "high" | "must" => Ok(RequirementPriority::Hard),
        "soft" | "medium" | "low" | "should" => Ok(RequirementPriority::Soft),
        other => Err(serde::de::Error::custom(format!(
            "invalid requirement priority '{other}'"
        ))),
    }
}

fn reject_forbidden_geometry_or_xml(val: &Value) -> Result<(), AiError> {
    const FORBIDDEN_KEYS: &[&str] = &[
        "x",
        "y",
        "w",
        "h",
        "width",
        "height",
        "waypoints",
        "layout_overrides",
        "raw_xml",
        "source_port",
        "target_port",
        "points",
    ];
    match val {
        Value::Object(map) => {
            for (k, v) in map {
                let low = k.to_ascii_lowercase();
                if FORBIDDEN_KEYS.contains(&low.as_str()) {
                    return Err(wire_err(format!(
                        "blueprint contains forbidden geometry field '{k}'"
                    )));
                }
                reject_forbidden_geometry_or_xml(v)?;
            }
        }
        Value::Array(arr) => {
            for item in arr {
                reject_forbidden_geometry_or_xml(item)?;
            }
        }
        Value::String(s)
            if s.contains("<mxCell") || s.contains("<mxfile") || s.contains("<mxGraphModel") =>
        {
            return Err(wire_err("blueprint string contains forbidden XML markup"));
        }
        _ => {}
    }
    Ok(())
}

fn extract_json_slice(raw: &str) -> &str {
    let t = raw.trim();
    let body = if let Some(rest) = t.strip_prefix("```") {
        let after_nl = rest.find('\n').map_or(rest, |i| &rest[i + 1..]);
        after_nl
            .rfind("```")
            .map_or(after_nl, |i| &after_nl[..i])
            .trim()
    } else {
        t
    };
    match (body.find('{'), body.rfind('}')) {
        (Some(s), Some(e)) if e >= s => &body[s..=e],
        _ => body,
    }
}
