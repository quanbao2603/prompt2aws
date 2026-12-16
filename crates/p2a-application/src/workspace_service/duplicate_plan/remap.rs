use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::{is_valid_stable_id, Container};

use crate::workspace_service::duplicate::DuplicatePinRect;
use crate::ApplicationError;

pub(super) fn validate_pin_rect(id: &str, pin: &DuplicatePinRect) -> Result<(), ApplicationError> {
    let valid_opt = |v: Option<f64>| v.is_none_or(|n| n.is_finite() && n > 0.0);
    if !pin.x.is_finite() || !pin.y.is_finite() || !valid_opt(pin.w) || !valid_opt(pin.h) {
        return Err(ApplicationError::InvalidInput {
            code: "APP_INVALID_PIN_POSITION",
            message: format!("invalid pin geometry for element '{id}'"),
        });
    }
    Ok(())
}

pub(super) fn resolve_pin_rect(
    explicit: Option<&DuplicatePinRect>,
    fallback: Option<DuplicatePinRect>,
) -> Option<DuplicatePinRect> {
    explicit.cloned().or(fallback)
}

pub(super) struct ParentRemapContext<'a> {
    pub target_page_id: &'a str,
    pub id_map: &'a BTreeMap<String, String>,
    pub existing_target_containers: &'a BTreeSet<String>,
}

pub(super) fn remap_parent(
    orig_parent: Option<&str>,
    kind_label: &str,
    orig_id: &str,
    new_id: &str,
    ctx: &ParentRemapContext<'_>,
    fidelity_warnings: &mut Vec<String>,
) -> Option<String> {
    let parent_id = orig_parent?;
    if let Some(mapped) = ctx.id_map.get(parent_id) {
        return Some(mapped.clone());
    }
    if ctx.existing_target_containers.contains(parent_id) {
        return Some(parent_id.to_string());
    }
    fidelity_warnings.push(format!(
        "cleared missing parent '{parent_id}' on {kind_label} '{orig_id}' -> '{new_id}' for target page '{}'",
        ctx.target_page_id
    ));
    None
}

pub(super) fn sort_containers_parents_first(containers: &[Container]) -> Vec<Container> {
    let by_id: BTreeMap<&str, Option<&str>> = containers
        .iter()
        .map(|c| (c.id.as_str(), c.parent.as_deref()))
        .collect();
    let depth_of = |c: &Container| -> usize {
        let mut depth = 0usize;
        let mut cur = c.parent.as_deref();
        let mut seen = BTreeSet::from([c.id.as_str()]);
        while let Some(pid) = cur {
            if !by_id.contains_key(pid) || !seen.insert(pid) {
                break;
            }
            depth = depth.saturating_add(1);
            cur = by_id.get(pid).copied().flatten();
        }
        depth
    };
    let mut out = containers.to_vec();
    out.sort_by_key(depth_of);
    out
}

fn strip_copy_suffix(raw: &str) -> String {
    if let Some(prefix) = raw.strip_suffix("_copy") {
        if !prefix.is_empty() {
            return prefix.to_string();
        }
    }
    if let Some((prefix, tail)) = raw.rsplit_once("_copy_") {
        if !prefix.is_empty() && !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()) {
            return prefix.to_string();
        }
    }
    raw.to_string()
}

fn sanitize_stem(raw: &str) -> String {
    let stripped = strip_copy_suffix(raw);
    let mut out = String::with_capacity(stripped.len().min(48));
    for ch in stripped.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
        } else {
            out.push('_');
        }
        if out.len() >= 48 {
            break;
        }
    }
    if out.is_empty() || !out.as_bytes()[0].is_ascii_alphabetic() {
        format!("item_{out}").chars().take(48).collect()
    } else {
        out
    }
}

pub(super) fn allocate_copy_id(orig_id: &str, used_ids: &mut BTreeSet<String>) -> String {
    let stem = sanitize_stem(orig_id);
    let first = format!("{stem}_copy");
    if is_valid_stable_id(&first) && used_ids.insert(first.clone()) {
        return first;
    }
    let mut idx = 2usize;
    loop {
        let suffix = format!("_copy_{idx}");
        let max_stem = 64usize.saturating_sub(suffix.len());
        let trimmed: String = stem.chars().take(max_stem).collect();
        let candidate = format!("{trimmed}{suffix}");
        if is_valid_stable_id(&candidate) && used_ids.insert(candidate.clone()) {
            return candidate;
        }
        idx = idx.saturating_add(1);
    }
}
