//! Pure `ArchitectureBlueprint` schema, coordinate/XML/secret firewall, and normalizer (`B7-1`).

use std::collections::BTreeSet;

use p2a_security_core::{sanitize_untrusted_context, Redactor};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::error::{ai_error_codes, AiError};
use crate::parser::{inspect_wire_truncation, MAX_AI_RESPONSE_BYTES};

pub const MAX_BLUEPRINT_PAGES: usize = 4;
pub const MAX_BLUEPRINT_REQUIREMENTS: usize = 40;
pub const MAX_ESTIMATED_NODES_PER_PAGE: usize = 45;
pub const MAX_SHARED_BOUNDARY_REFS: usize = 24;
pub const MAX_CROSS_PAGE_LINKS: usize = 32;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequirementPriority {
    #[default]
    Hard,
    Soft,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecRequirement {
    pub id: String,
    pub title: String,
    #[serde(default, deserialize_with = "deserialize_priority")]
    pub priority: RequirementPriority,
    #[serde(default)]
    pub section_hint: Option<usize>,
    #[serde(default)]
    pub expected_services: Vec<String>,
    pub target_page_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedPage {
    pub page_id: String,
    pub page_name: String,
    #[serde(default)]
    pub tier_focus: String,
    #[serde(default)]
    pub section_indices: Vec<usize>,
    #[serde(default)]
    pub estimated_services: Vec<String>,
    #[serde(default)]
    pub shared_boundary_refs: Vec<String>,
}

/// Blueprint-only cross-page integration metadata (NEVER serialized into topology edges).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrossPageLink {
    pub from_page: String,
    pub from_service: String,
    pub to_page: String,
    pub to_service: String,
    pub protocol: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlueprintSourceSection {
    pub index: usize,
    pub heading: String,
    pub byte_start: usize,
    pub byte_end: usize,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchitectureBlueprint {
    pub project_summary: String,
    pub requirements: Vec<SpecRequirement>,
    pub pages: Vec<PlannedPage>,
    #[serde(default)]
    pub cross_page_links: Vec<CrossPageLink>,
    #[serde(default)]
    pub source_sections: Vec<BlueprintSourceSection>,
    #[serde(default)]
    pub assumptions: Vec<String>,
    #[serde(default)]
    pub ambiguities: Vec<String>,
    #[serde(default)]
    pub unknown_services: Vec<String>,
    #[serde(default)]
    pub blueprint_hash: String,
}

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

pub fn validate_and_normalize_blueprint(
    bp: &mut ArchitectureBlueprint,
    source_sections: &[BlueprintSourceSection],
    max_pages: usize,
    max_requirements: usize,
) -> Result<(), AiError> {
    let page_cap = max_pages.clamp(1, MAX_BLUEPRINT_PAGES);
    let req_cap = max_requirements.clamp(1, MAX_BLUEPRINT_REQUIREMENTS);
    if bp.pages.is_empty() || bp.pages.len() > page_cap {
        return Err(wire_err(format!(
            "blueprint pages count {} must be in 1..={page_cap}",
            bp.pages.len()
        )));
    }
    if bp.requirements.is_empty() || bp.requirements.len() > req_cap {
        return Err(wire_err(format!(
            "blueprint requirements count {} must be in 1..={req_cap}",
            bp.requirements.len()
        )));
    }
    if bp.cross_page_links.len() > MAX_CROSS_PAGE_LINKS {
        return Err(wire_err(format!(
            "blueprint cross_page_links {} exceeds maximum {MAX_CROSS_PAGE_LINKS}",
            bp.cross_page_links.len()
        )));
    }

    let redactor = Redactor::new();
    bp.project_summary = scrub(&redactor, &bp.project_summary, 400);

    let mut page_ids = BTreeSet::new();
    let sec_count = source_sections.len();
    for page in &mut bp.pages {
        page.page_id = normalize_snake_id(&page.page_id);
        if !is_snake_case_id(&page.page_id) {
            return Err(wire_err(format!(
                "invalid snake_case page_id '{}'",
                page.page_id
            )));
        }
        if !page_ids.insert(page.page_id.clone()) {
            return Err(wire_err(format!("duplicate page_id '{}'", page.page_id)));
        }
        if page.estimated_services.len() > MAX_ESTIMATED_NODES_PER_PAGE {
            return Err(wire_err(format!(
                "page '{}' estimated_services {} exceeds {MAX_ESTIMATED_NODES_PER_PAGE}",
                page.page_id,
                page.estimated_services.len()
            )));
        }
        if page.shared_boundary_refs.len() > MAX_SHARED_BOUNDARY_REFS {
            return Err(wire_err(format!(
                "page '{}' shared_boundary_refs {} exceeds {MAX_SHARED_BOUNDARY_REFS}",
                page.page_id,
                page.shared_boundary_refs.len()
            )));
        }
        for &si in &page.section_indices {
            if sec_count > 0 && si >= sec_count {
                return Err(wire_err(format!(
                    "page '{}' references missing section_index {si}",
                    page.page_id
                )));
            }
        }
        page.page_name = scrub(&redactor, &page.page_name, 80);
        page.tier_focus = scrub(&redactor, &page.tier_focus, 120);
        page.estimated_services = page
            .estimated_services
            .iter()
            .map(|s| scrub(&redactor, s, 64))
            .collect();
        page.shared_boundary_refs = page
            .shared_boundary_refs
            .iter()
            .map(|s| scrub(&redactor, s, 120))
            .collect();
    }

    let mut req_ids = BTreeSet::new();
    for req in &mut bp.requirements {
        req.id = normalize_req_id(&req.id);
        req.target_page_id = normalize_snake_id(&req.target_page_id);
        if !is_valid_req_id(&req.id) {
            return Err(wire_err(format!("invalid requirement id '{}'", req.id)));
        }
        if !req_ids.insert(req.id.clone()) {
            return Err(wire_err(format!("duplicate requirement id '{}'", req.id)));
        }
        if !page_ids.contains(&req.target_page_id) {
            return Err(wire_err(format!(
                "requirement '{}' targets unknown page '{}'",
                req.id, req.target_page_id
            )));
        }
        if let Some(sh) = req.section_hint {
            if sec_count > 0 && sh >= sec_count {
                return Err(wire_err(format!(
                    "requirement '{}' references missing section_hint {sh}",
                    req.id
                )));
            }
        }
        req.title = scrub(&redactor, &req.title, 160);
        req.expected_services = req
            .expected_services
            .iter()
            .map(|s| scrub(&redactor, s, 64))
            .collect();
    }

    for link in &mut bp.cross_page_links {
        link.from_page = normalize_snake_id(&link.from_page);
        link.to_page = normalize_snake_id(&link.to_page);
        if !page_ids.contains(&link.from_page) || !page_ids.contains(&link.to_page) {
            return Err(wire_err("cross_page_links references unknown page_id"));
        }
        if link.from_page == link.to_page {
            return Err(wire_err(format!(
                "cross_page_links entry '{}'->'{}' must connect distinct pages",
                link.from_page, link.to_page
            )));
        }
        link.from_service = scrub(&redactor, &link.from_service, 64);
        link.to_service = scrub(&redactor, &link.to_service, 64);
        link.protocol = scrub(&redactor, &link.protocol, 40);
    }

    if !source_sections.is_empty() {
        let valid_section_indices: Vec<usize> = source_sections
            .iter()
            .filter(|s| s.index < sec_count)
            .map(|s| s.index)
            .collect();
        for page in &mut bp.pages {
            if !page.section_indices.is_empty() {
                continue;
            }
            let hinted: BTreeSet<usize> = bp
                .requirements
                .iter()
                .filter(|r| r.target_page_id == page.page_id)
                .filter_map(|r| r.section_hint.filter(|&sh| sh < sec_count))
                .collect();
            page.section_indices = if !hinted.is_empty() {
                hinted.into_iter().collect()
            } else {
                valid_section_indices.clone()
            };
        }
    }

    bp.assumptions = bp
        .assumptions
        .iter()
        .take(20)
        .map(|s| scrub(&redactor, s, 160))
        .collect();
    bp.ambiguities = bp
        .ambiguities
        .iter()
        .take(20)
        .map(|s| scrub(&redactor, s, 160))
        .collect();
    bp.unknown_services = bp
        .unknown_services
        .iter()
        .take(24)
        .map(|s| scrub(&redactor, s, 64))
        .collect();
    bp.source_sections = source_sections.to_vec();
    bp.blueprint_hash = String::new();

    let canonical = serde_json::to_vec(bp)
        .map_err(|e| wire_err(format!("blueprint canonicalization failed: {e}")))?;
    bp.blueprint_hash = hex::encode(Sha256::digest(&canonical));
    Ok(())
}

fn wire_err(msg: impl Into<String>) -> AiError {
    AiError::WireContract {
        code: ai_error_codes::WIRE_CONTRACT_VIOLATION,
        message: msg.into(),
    }
}

fn scrub(redactor: &Redactor, s: &str, max_chars: usize) -> String {
    let (clean, _) = redactor.redact_text(s);
    sanitize_untrusted_context(&clean, max_chars)
}

fn deserialize_priority<'de, D: serde::Deserializer<'de>>(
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

fn normalize_snake_id(s: &str) -> String {
    let t = s.trim();
    if !t.is_empty()
        && t.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b' '))
    {
        t.bytes()
            .map(|b| match b {
                b'-' | b' ' => '_',
                c => c.to_ascii_lowercase() as char,
            })
            .collect()
    } else {
        t.to_string()
    }
}

fn normalize_req_id(s: &str) -> String {
    let t = s.trim();
    let rest = (t
        .as_bytes()
        .get(..3)
        .is_some_and(|b| b.eq_ignore_ascii_case(b"req"))
        && matches!(t.as_bytes().get(3), Some(b'-' | b'_')))
    .then(|| &t[4..]);
    if let Some(d) =
        rest.filter(|d| !d.is_empty() && d.len() <= 8 && d.bytes().all(|b| b.is_ascii_digit()))
    {
        return if d.len() == 1 {
            format!("REQ-0{d}")
        } else {
            format!("REQ-{d}")
        };
    }
    t.to_string()
}

fn is_snake_case_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.as_bytes()[0].is_ascii_lowercase()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn is_valid_req_id(s: &str) -> bool {
    if is_snake_case_id(s) {
        return true;
    }
    s.strip_prefix("REQ-").is_some_and(|rest| {
        !rest.is_empty() && rest.len() <= 8 && rest.bytes().all(|b| b.is_ascii_digit())
    })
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LongSpecProvenance {
    pub source_digest: String,
    pub section_manifest_digest: String,
    pub prompt_contract_version: String,
    pub budget: crate::healer::EffectiveLongSpecBudget,
    pub catalog_content_hash: String,
    pub ruleset_hash: String,
    pub used_fallback_single_page: bool,
    pub cumulative_tokens: u32,
}
