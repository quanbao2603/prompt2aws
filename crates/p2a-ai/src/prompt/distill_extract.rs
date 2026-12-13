//! Deterministic service detection and non-goal extraction helpers
//! for `prompt::distill` (`Wave U8 / P1-5`).

use std::collections::BTreeSet;

use p2a_catalog::CatalogRegistry;
use p2a_schema::catalog::CatalogIconEntry;
use p2a_schema::model::CatalogEntryKind;

use super::distill::MAX_DISTILL_DETECTED_SERVICES;
use crate::long_spec::{
    match_bilingual_aws_services, normalize_for_matching, tokenize_unicode_words, SpecAnalysis,
};

const GENERIC_SINGLE_TOKENS: &[&str] = &[
    "users",
    "user",
    "alert",
    "sdk",
    "config",
    "quick",
    "backup",
    "email",
    "chat",
    "chats",
    "chatbot",
    "organizations",
    "transfer",
    "image",
    "endpoint",
    "endpoints",
    "gateway",
    "client",
    "clients",
    "core",
    "stack",
];

const EXPLICIT_RESOURCE_SINGLE: &[&str] = &["alb", "nlb", "nat", "igw", "vpce"];
const EXPLICIT_RESOURCE_MULTI: &[&str] = &[
    "nat-gateway",
    "internet-gateway",
    "vpc-endpoint",
    "application-load-balancer",
    "network-load-balancer",
];

pub(super) fn detect_services_with_catalog(
    spec: &str,
    registry: &CatalogRegistry,
) -> Vec<(String, Option<String>)> {
    let mut seen_ids = BTreeSet::new();
    let mut seen_names = BTreeSet::new();
    let mut out = Vec::new();

    for query in match_bilingual_aws_services(spec) {
        if out.len() >= MAX_DISTILL_DETECTED_SERVICES {
            break;
        }
        let lookup = if query == "apigateway" {
            "api-gateway"
        } else {
            query.as_str()
        };
        if let Some(e) = resolve_catalog_service(registry, lookup, true)
            .or_else(|| registry.resolve_smart(None, Some(lookup), lookup))
        {
            push_detected_entry(e, &mut seen_ids, &mut seen_names, &mut out);
        } else if seen_names.insert(query.to_ascii_lowercase()) {
            out.push((query, None));
        }
    }

    let tokens = tokenize_unicode_words(spec);
    for idx in 0..tokens.len() {
        for width in [4usize, 3, 2, 1] {
            if out.len() >= MAX_DISTILL_DETECTED_SERVICES {
                return out;
            }
            if idx + width > tokens.len() {
                continue;
            }
            let phrase = tokens[idx..idx + width].join("-");
            if width == 1 && GENERIC_SINGLE_TOKENS.contains(&phrase.as_str()) {
                continue;
            }
            let allow_res = (width == 1 && EXPLICIT_RESOURCE_SINGLE.contains(&phrase.as_str()))
                || (width > 1 && EXPLICIT_RESOURCE_MULTI.contains(&phrase.as_str()));
            if let Some(entry) = resolve_catalog_service(registry, &phrase, allow_res) {
                push_detected_entry(entry, &mut seen_ids, &mut seen_names, &mut out);
            }
        }
    }
    out
}

fn push_detected_entry(
    entry: &CatalogIconEntry,
    seen_ids: &mut BTreeSet<String>,
    seen_names: &mut BTreeSet<String>,
    out: &mut Vec<(String, Option<String>)>,
) {
    if out.len() >= MAX_DISTILL_DETECTED_SERVICES {
        return;
    }
    let aka = entry
        .aka
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let display = match aka {
        Some(a)
            if !entry
                .name
                .to_ascii_lowercase()
                .contains(&a.to_ascii_lowercase()) =>
        {
            format!("{} ({a})", entry.name)
        }
        _ => entry.name.clone(),
    };
    if seen_ids.insert(entry.id.clone()) && seen_names.insert(display.to_ascii_lowercase()) {
        out.push((display, Some(entry.id.clone())));
    }
}

fn resolve_catalog_service<'a>(
    registry: &'a CatalogRegistry,
    slug: &str,
    allow_res: bool,
) -> Option<&'a CatalogIconEntry> {
    for candidate in [
        slug.to_string(),
        format!("aws-{slug}"),
        format!("amazon-{slug}"),
    ] {
        if let Some(entry) = registry.resolve_alias(&candidate) {
            if entry.kind == CatalogEntryKind::Service
                || (allow_res && entry.kind == CatalogEntryKind::Resource)
            {
                return Some(entry);
            }
        }
    }
    None
}

pub(super) fn extract_heading_titles(spec: &str, analysis: Option<&SpecAnalysis>) -> Vec<String> {
    if let Some(a) = analysis {
        return a
            .sections
            .iter()
            .filter(|s| s.level > 0 && !s.heading.trim().is_empty())
            .map(|s| s.heading.clone())
            .take(12)
            .collect();
    }
    let mut out = Vec::new();
    for line in non_fence_trimmed_lines(spec) {
        if let Some(title) = parse_any_heading(line) {
            if !title.is_empty() {
                out.push(title.chars().take(80).collect());
            }
            if out.len() >= 12 {
                break;
            }
        }
    }
    out
}

pub(super) fn extract_non_goals(spec: &str) -> Vec<String> {
    let (mut out, mut seen, mut in_section) = (Vec::new(), BTreeSet::new(), false);
    for trimmed in non_fence_trimmed_lines(spec) {
        if trimmed.is_empty() {
            continue;
        }
        if let Some(h) = parse_any_heading(trimmed) {
            let folded = normalize_for_matching(h);
            in_section = [
                "non-goal",
                "non-goals",
                "non goal",
                "non goals",
                "not in scope",
                "out of scope",
                "ngoai pham vi",
                "loai tru",
            ]
            .iter()
            .any(|k| contains_whole_phrase(&folded, k));
            continue;
        }
        let clean_line = strip_markdown_prefix(trimmed);
        if clean_line.is_empty() || is_none_placeholder(clean_line) {
            continue;
        }
        for sent in split_sentences(clean_line) {
            if !is_none_placeholder(sent) && (in_section || matches_non_goal_heuristic(sent)) {
                let bounded = bound_chars(sent, 220);
                if seen.insert(bounded.to_ascii_lowercase()) {
                    out.push(bounded);
                    if out.len() >= 12 {
                        return out;
                    }
                }
            }
        }
    }
    out
}

pub(super) fn non_fence_trimmed_lines(spec: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut in_fence = false;
    for raw in spec.lines() {
        let trimmed = raw.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if !in_fence {
            out.push(trimmed);
        }
    }
    out
}

pub(super) fn parse_any_heading(trimmed: &str) -> Option<&str> {
    ["#### ", "### ", "## ", "# "]
        .iter()
        .find_map(|p| trimmed.strip_prefix(p))
        .map(str::trim)
}

pub(super) fn matches_non_goal_heuristic(sentence: &str) -> bool {
    let lower = sentence.to_ascii_lowercase();
    let folded = normalize_for_matching(sentence);
    let vi_lower = sentence.to_lowercase();
    vi_lower.contains("loại trừ")
        || vi_lower.contains("ngoài phạm vi")
        || contains_whole_phrase(&vi_lower, "không")
        || (!vi_lower.contains("khống") && contains_whole_phrase(&folded, "khong"))
        || [
            "loai tru",
            "ngoai pham vi",
            "excluded",
            "exclude",
            "do not",
            "must not",
        ]
        .iter()
        .any(|k| contains_whole_phrase(&folded, k))
        || [
            "not in scope",
            "out of scope",
            "non-goal",
            "non goal",
            "don't",
        ]
        .iter()
        .any(|k| lower.contains(k))
}

pub(super) fn strip_markdown_prefix(line: &str) -> &str {
    let mut s = ["- ", "* ", "+ ", "> ", "• "]
        .iter()
        .find_map(|p| line.trim().strip_prefix(p))
        .map(str::trim_start)
        .unwrap_or(line.trim());
    if let Some(dot) = s.find(". ") {
        if dot > 0 && dot <= 3 && s[..dot].bytes().all(|b| b.is_ascii_digit()) {
            s = s[dot + 2..].trim_start();
        }
    }
    s
}

fn split_sentences(line: &str) -> Vec<&str> {
    let (mut out, mut start, bytes) = (Vec::new(), 0usize, line.as_bytes());
    for (idx, ch) in line.char_indices() {
        if matches!(ch, '.' | '!' | '?' | ';') {
            let next = idx + ch.len_utf8();
            if next >= bytes.len() || bytes.get(next).is_some_and(|b| b.is_ascii_whitespace()) {
                let seg = line[start..next].trim();
                if !seg.is_empty() {
                    out.push(seg);
                }
                start = next;
            }
        }
    }
    if start < line.len() && !line[start..].trim().is_empty() {
        out.push(line[start..].trim());
    }
    if out.is_empty() && !line.trim().is_empty() {
        out.push(line.trim());
    }
    out
}

fn is_none_placeholder(text: &str) -> bool {
    matches!(
        text.trim().to_ascii_lowercase().as_str(),
        "none" | "(none)" | "(none detected)" | "n/a"
    )
}

pub(super) fn contains_whole_phrase(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }
    let mut start = 0usize;
    while let Some(pos) = haystack[start..].find(needle) {
        let abs = start + pos;
        let left_ok = haystack[..abs]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric());
        let right_ok = haystack[abs + needle.len()..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_alphanumeric());
        if left_ok && right_ok {
            return true;
        }
        start = abs + 1;
    }
    false
}

pub(super) fn bound_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    format!(
        "{}...",
        text.chars()
            .take(max_chars.saturating_sub(3))
            .collect::<String>()
    )
}
