use std::collections::BTreeSet;

use p2a_security_core::{sanitize_untrusted_context, Redactor};
use sha2::{Digest, Sha256};

use crate::error::AiError;

use super::parser::wire_err;
use super::{
    ArchitectureBlueprint, BlueprintSourceSection, MAX_BLUEPRINT_PAGES, MAX_BLUEPRINT_REQUIREMENTS,
    MAX_CROSS_PAGE_LINKS, MAX_ESTIMATED_NODES_PER_PAGE, MAX_SHARED_BOUNDARY_REFS,
};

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

fn scrub(redactor: &Redactor, s: &str, max_chars: usize) -> String {
    let (clean, _) = redactor.redact_text(s);
    sanitize_untrusted_context(&clean, max_chars)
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
