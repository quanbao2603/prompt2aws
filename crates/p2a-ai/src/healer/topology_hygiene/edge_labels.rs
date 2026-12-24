//! Rules 4 & 5 of conservative AI topology hygiene:
//! 4. Short Edge Labels (AI-owned AddEdge > 42 Unicode scalars; word-safe + negation/API-safe;
//!    idempotently preserves redacted original label in edge.description within 16 KiB / 256 KiB caps)
//! 5. Actors / Direction / Numbering (diagnostic-only; NEVER mutates roles, endpoints, or prefixes)

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::model::{ArchitectureDocument, ArchitecturePage, EdgeDirection, Node, NodeKind};
use p2a_schema::patch::{PatchActor, TopologyOperation};
use p2a_schema::{
    TopologyPatch, MAX_AI_PAGE_DESCRIPTION_BYTES, MAX_DOCUMENT_DESCRIPTION_BYTES,
    MAX_EDGE_DESCRIPTION_BYTES,
};
use p2a_security_core::Redactor;

use super::types::{HygieneContext, HygieneRule, NormalizationReport, MAX_EDGE_LABEL_SCALARS};

pub(super) fn apply_short_edge_label_rule(
    base_doc: &ArchitectureDocument,
    base_page: &ArchitecturePage,
    patch: &mut TopologyPatch,
    ctx: &HygieneContext,
    redactor: &Redactor,
    report: &mut NormalizationReport,
) {
    if patch.source.actor != PatchActor::Ai {
        return;
    }

    let mut page_desc_bytes = compute_page_description_bytes(base_page, patch);
    let doc_other_pages_bytes: usize = base_doc
        .pages
        .iter()
        .filter(|p| p.id != base_page.id)
        .flat_map(|p| p.topology.edges.iter())
        .filter_map(|e| e.description.as_ref())
        .map(String::len)
        .sum();

    for op in &mut patch.operations {
        let TopologyOperation::AddEdge { edge } = op else {
            continue;
        };
        let Some(orig_label) = edge.label.as_deref() else {
            continue;
        };
        if orig_label.chars().count() <= MAX_EDGE_LABEL_SCALARS {
            continue;
        }

        if !ctx.peer_supports_edge_description {
            report.push_diagnostic(
                redactor,
                "HYGIENE_EDGE_LABEL_PRESERVED_NO_PEER_DESC",
                HygieneRule::ShortEdgeLabel,
                Some(&edge.id),
                &format!(
                    "Kept edge '{}' label intact (>42 chars): peer lacks edge_description support",
                    edge.id
                ),
            );
            continue;
        }

        let (redacted_orig, orig_red) = redactor.redact_text(orig_label.trim());
        report.record_redactions(orig_red.redacted_count);
        let Some(short_label) = try_shorten_edge_label(&redacted_orig) else {
            report.push_diagnostic(
                redactor,
                "HYGIENE_EDGE_LABEL_UNSAFE_TO_SHORTEN",
                HygieneRule::ShortEdgeLabel,
                Some(&edge.id),
                &format!(
                    "Kept edge '{}' label intact for display-ellipsis: truncation would drop negation or critical API/flag token",
                    edge.id
                ),
            );
            continue;
        };

        let current_desc_bytes = edge.description.as_ref().map_or(0, String::len);
        let next_desc = match edge.description.as_deref().map(str::trim) {
            None | Some("") => redacted_orig,
            Some(existing) => {
                let (clean_existing, existing_red) = redactor.redact_text(existing);
                report.record_redactions(existing_red.redacted_count);
                if clean_existing == redacted_orig || clean_existing.contains(&redacted_orig) {
                    clean_existing
                } else {
                    format!("{clean_existing} | {redacted_orig}")
                }
            }
        };

        let next_len = next_desc.len();
        let next_page_bytes = page_desc_bytes
            .saturating_sub(current_desc_bytes)
            .saturating_add(next_len);
        let next_doc_bytes = doc_other_pages_bytes.saturating_add(next_page_bytes);

        if next_len > MAX_EDGE_DESCRIPTION_BYTES
            || next_page_bytes > MAX_AI_PAGE_DESCRIPTION_BYTES
            || next_doc_bytes > MAX_DOCUMENT_DESCRIPTION_BYTES
        {
            report.push_diagnostic(
                redactor,
                p2a_validator::validator_codes::DESCRIPTION_PRESERVATION_LIMIT,
                HygieneRule::ShortEdgeLabel,
                Some(&edge.id),
                &format!(
                    "Kept edge '{}' label intact: preserving full text in edge.description exceeds byte budget",
                    edge.id
                ),
            );
            continue;
        }

        page_desc_bytes = next_page_bytes;
        edge.description = Some(next_desc);
        edge.label = Some(short_label.clone());
        report.push_change(
            redactor,
            HygieneRule::ShortEdgeLabel,
            &edge.id,
            "AI-owned AddEdge label exceeded 42 scalars; redacted full text preserved in edge.description",
            &format!("Shortened edge '{}' label to '{}'", edge.id, short_label),
        );
    }
}

pub(super) fn apply_diagnostic_only_rules(
    base_page: &ArchitecturePage,
    patch: &TopologyPatch,
    redactor: &Redactor,
    report: &mut NormalizationReport,
) {
    check_duplicate_actor_labels(base_page, patch, redactor, report);
    check_edge_direction_and_sequence_hints(base_page, patch, redactor, report);
}

fn check_duplicate_actor_labels(
    base_page: &ArchitecturePage,
    patch: &TopologyPatch,
    redactor: &Redactor,
    report: &mut NormalizationReport,
) {
    let mut actors_by_id: BTreeMap<String, (NodeKind, String)> = base_page
        .topology
        .nodes
        .iter()
        .map(|n| (n.id.clone(), (n.kind.clone(), n.label.clone())))
        .collect();
    for op in &patch.operations {
        match op {
            TopologyOperation::AddNode { node } => {
                actors_by_id.insert(node.id.clone(), (node.kind.clone(), node.label.clone()));
            }
            TopologyOperation::UpdateNode { id, changes } => {
                if let Some(entry) = actors_by_id.get_mut(id) {
                    if let Some(k) = &changes.kind {
                        entry.0 = k.clone();
                    }
                    if let Some(l) = &changes.label {
                        entry.1 = l.clone();
                    }
                }
            }
            TopologyOperation::DeleteNode { id, .. } => {
                actors_by_id.remove(id);
            }
            _ => {}
        }
    }

    let mut by_norm_label: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (id, (kind, label)) in &actors_by_id {
        if matches!(kind, NodeKind::Actor | NodeKind::ExternalSystem) {
            let key = label.trim().to_ascii_lowercase();
            if !key.is_empty() {
                by_norm_label.entry(key).or_default().push(id.clone());
            }
        }
    }
    for (norm, ids) in by_norm_label {
        if ids.len() > 1 {
            report.push_diagnostic(
                redactor,
                p2a_validator::validator_codes::BP_DUPLICATE_ACTOR_LABEL,
                HygieneRule::DiagnosticOnly,
                ids.first().map(String::as_str),
                &format!(
                    "Duplicate actor/external label '{}' across [{}] (diagnostic only; never auto-merged or renamed)",
                    norm,
                    ids.join(", ")
                ),
            );
        }
    }
}

fn check_edge_direction_and_sequence_hints(
    base_page: &ArchitecturePage,
    patch: &TopologyPatch,
    redactor: &Redactor,
    report: &mut NormalizationReport,
) {
    let mut nodes_by_id: BTreeMap<String, Node> = base_page
        .topology
        .nodes
        .iter()
        .map(|n| (n.id.clone(), n.clone()))
        .collect();
    for op in &patch.operations {
        if let TopologyOperation::AddNode { node } = op {
            nodes_by_id.insert(node.id.clone(), node.clone());
        } else if let TopologyOperation::DeleteNode { id, .. } = op {
            nodes_by_id.remove(id);
        }
    }

    let mut numbered_edges = 0usize;
    let mut unnumbered_edges = 0usize;
    for op in &patch.operations {
        let TopologyOperation::AddEdge { edge } = op else {
            continue;
        };
        if let Some(lbl) = edge.label.as_deref() {
            if split_step_prefix(lbl.trim()).is_some() {
                numbered_edges += 1;
            } else if !lbl.trim().is_empty() {
                unnumbered_edges += 1;
            }
        }
        if edge.direction == EdgeDirection::OneWay {
            if let (Some(src), Some(dst)) = (nodes_by_id.get(&edge.from), nodes_by_id.get(&edge.to))
            {
                if src.kind == NodeKind::Database && dst.kind == NodeKind::Service {
                    report.push_diagnostic(
                        redactor,
                        "HYGIENE_EDGE_DIRECTION_DIAGNOSTIC",
                        HygieneRule::DiagnosticOnly,
                        Some(&edge.id),
                        &format!(
                            "Edge '{}' originates from database '{}' toward service '{}' (diagnostic only; never flipped)",
                            edge.id, src.id, dst.id
                        ),
                    );
                }
            }
        }
    }

    if numbered_edges > 0 && unnumbered_edges > 0 {
        report.push_diagnostic(
            redactor,
            "HYGIENE_SEQUENCE_NUMBERING_DIAGNOSTIC",
            HygieneRule::DiagnosticOnly,
            None,
            "Mixed numbered and unnumbered edge labels detected (diagnostic only; never forced 1..N)",
        );
    }
}

fn compute_page_description_bytes(base_page: &ArchitecturePage, patch: &TopologyPatch) -> usize {
    let mut desc_bytes: BTreeMap<String, usize> = base_page
        .topology
        .edges
        .iter()
        .map(|e| (e.id.clone(), e.description.as_ref().map_or(0, String::len)))
        .collect();
    for op in &patch.operations {
        match op {
            TopologyOperation::AddEdge { edge } => {
                desc_bytes.insert(
                    edge.id.clone(),
                    edge.description.as_ref().map_or(0, String::len),
                );
            }
            TopologyOperation::UpdateEdge { id, changes } => {
                if let Some(opt) = &changes.description {
                    desc_bytes.insert(id.clone(), opt.as_ref().map_or(0, String::len));
                }
            }
            TopologyOperation::DeleteEdge { id } => {
                desc_bytes.remove(id);
            }
            _ => {}
        }
    }
    desc_bytes.values().sum()
}

fn try_shorten_edge_label(raw: &str) -> Option<String> {
    let normalized = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let (prefix, body) = match split_step_prefix(&normalized) {
        Some((p, rest)) => (p, rest),
        None => ("", normalized.as_str()),
    };
    let prefix_len = prefix.chars().count();
    let max_body_scalars = MAX_EDGE_LABEL_SCALARS
        .saturating_sub(1)
        .saturating_sub(prefix_len);
    if max_body_scalars < 6 {
        return None;
    }

    let words: Vec<&str> = body.split_whitespace().collect();
    if words.len() <= 1 {
        return None;
    }

    let mut kept_words = Vec::new();
    let mut used_scalars = 0usize;
    for &w in &words {
        let w_len = w.chars().count();
        let next_len = if kept_words.is_empty() {
            w_len
        } else {
            used_scalars + 1 + w_len
        };
        if next_len > max_body_scalars {
            break;
        }
        kept_words.push(w);
        used_scalars = next_len;
    }

    if kept_words.is_empty() || kept_words.len() == words.len() {
        return None;
    }

    let dropped_tail = &words[kept_words.len()..];
    if contains_negation_token(dropped_tail) || contains_critical_api_param_token(dropped_tail) {
        return None;
    }

    let candidate = format!("{prefix}{}…", kept_words.join(" "));
    (candidate.chars().count() <= MAX_EDGE_LABEL_SCALARS).then_some(candidate)
}

fn split_step_prefix(s: &str) -> Option<(&str, &str)> {
    if let Some(rest) = s.strip_prefix('[') {
        if let Some(close) = rest.find(']') {
            let digits = &rest[..close];
            if !digits.is_empty() && digits.len() <= 3 && digits.bytes().all(|b| b.is_ascii_digit())
            {
                let after = &rest[close + 1..];
                if let Some(trimmed) = after.strip_prefix(' ') {
                    let prefix_len = 1 + close + 2;
                    return Some((&s[..prefix_len], trimmed.trim_start()));
                }
            }
        }
    }

    let digit_len = s.bytes().take_while(|b| b.is_ascii_digit()).count();
    if (1..=3).contains(&digit_len) {
        let after_digits = &s[digit_len..];
        for sep in [". ", ") ", ": "] {
            if let Some(rest) = after_digits.strip_prefix(sep) {
                let prefix_len = digit_len + sep.len();
                return Some((&s[..prefix_len], rest.trim_start()));
            }
        }
    }
    None
}

fn contains_negation_token(words: &[&str]) -> bool {
    const NEGATIONS: &[&str] = &[
        "not", "no", "never", "without", "deny", "denied", "block", "blocked", "reject",
        "rejected", "disable", "disabled", "fail", "fails", "failed", "missing", "cannot", "can't",
        "don't", "doesn't", "won't", "mustn't", "unless", "except",
    ];
    let mut joined = String::new();
    for w in words {
        let clean = w
            .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '\'')
            .to_ascii_lowercase();
        if NEGATIONS.contains(&clean.as_str()) {
            return true;
        }
        if !joined.is_empty() {
            joined.push(' ');
        }
        joined.push_str(&clean);
    }
    let _ = joined;
    false
}

fn contains_critical_api_param_token(words: &[&str]) -> bool {
    let seen_tokens: BTreeSet<&str> = words.iter().copied().collect();
    for tok in seen_tokens {
        if tok.contains('=') {
            return true;
        }
        let has_upper = tok.chars().any(|c| c.is_ascii_uppercase());
        let has_lower = tok.chars().any(|c| c.is_ascii_lowercase());
        if has_upper && has_lower && tok.chars().skip(1).any(|c| c.is_ascii_uppercase()) {
            // CamelCase API token like GetParameter / FilterLogEvents / InvokeModel
            return true;
        }
    }
    false
}
