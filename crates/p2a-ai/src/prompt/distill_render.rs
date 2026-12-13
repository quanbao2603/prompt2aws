//! Deterministic 6-section Markdown Architecture Brief renderer for `prompt::distill`.

use std::collections::BTreeSet;

use p2a_catalog::CatalogRegistry;

use super::distill_extract::{
    bound_chars, contains_whole_phrase, matches_non_goal_heuristic, non_fence_trimmed_lines,
    parse_any_heading, strip_markdown_prefix,
};
use crate::long_spec::{fold_vietnamese_accents, normalize_for_matching, SpecAnalysis, SpecTier};

const FLOW_KEYWORDS: &[&str] = &[
    "->",
    "=>",
    "→",
    "send",
    "route",
    "invoke",
    "publish",
    "consume",
    "trigger",
    "read",
    "write",
    "query",
    "store",
    "gửi",
    "chuyển",
    "gọi",
    "đọc",
    "ghi",
    "lưu",
    "truy vấn",
];

const SECURITY_KEYWORDS: &[&str] = &[
    "iam",
    "least privilege",
    "tls",
    "https",
    "kms",
    "encrypt",
    "mã hóa",
    "waf",
    "auth",
    "xác thực",
    "secret",
    "ssm",
    "approval",
    "phê duyệt",
    "no auto-merge",
];

pub(super) fn render_deterministic_brief(
    clean_spec: &str,
    input_chars: usize,
    analysis: Option<&SpecAnalysis>,
    headings: &[String],
    detected: &[(String, Option<String>)],
    non_goals: &[String],
    registry: &CatalogRegistry,
) -> String {
    let tier = match analysis.map(|a| a.tier) {
        Some(SpecTier::Standard) => "standard",
        Some(SpecTier::UltraLong) => "ultra_long",
        _ => "long",
    };
    let sections = analysis
        .map(|a| a.sections.len())
        .unwrap_or_else(|| headings.len().max(1));
    let goal = extract_goal_excerpt(clean_spec);
    let boundaries = summarize_boundaries(clean_spec, headings);
    let flows = extract_candidate_lines(clean_spec, FLOW_KEYWORDS, 8);
    let guardrails = extract_candidate_lines(clean_spec, SECURITY_KEYWORDS, 5);

    let mut md = String::with_capacity(2048);
    md.push_str(&format!(
        "## System Goal & Scope\n- Source spec: {input_chars} chars ({tier} tier, {sections} section(s)).\n"
    ));
    if !goal.is_empty() {
        md.push_str(&format!("- Goal summary: {goal}\n"));
    }
    md.push_str(&format!(
        "\n## Trust Boundaries & Containers\n{boundaries}\n## AWS Services & Roles\n"
    ));
    if detected.is_empty() {
        md.push_str("- (none detected)\n");
    } else {
        for (name, maybe_id) in detected {
            if let Some(meta) = maybe_id
                .as_deref()
                .and_then(|id| registry.service_metadata(id))
            {
                let role = meta
                    .description
                    .as_deref()
                    .filter(|d| !d.trim().is_empty())
                    .unwrap_or("AWS service component");
                md.push_str(&format!("- {name} [{:?}] — {role}\n", meta.scope));
            } else {
                md.push_str(&format!("- {name}\n"));
            }
        }
    }
    md.push_str("\n## Directed Data & Control Flows\n");
    if flows.is_empty() {
        md.push_str("- Derive left-to-right directed flows from the source spec; keep repository and log read/write edges separate where specified.\n");
    } else {
        for line in &flows {
            md.push_str(&format!("- {line}\n"));
        }
    }
    md.push_str("\n## IAM & Security Guardrails\n- Enforce least-privilege IAM roles per compute workload (no direct IAM->target service edges), keep secrets in SSM Parameter Store / Secrets Manager, and require explicit human approval (no auto-merge).\n");
    for line in &guardrails {
        md.push_str(&format!("- {line}\n"));
    }
    md.push_str("\n## Explicit Non-Goals\n");
    if non_goals.is_empty() {
        md.push_str("- (none detected)\n");
    } else {
        for item in non_goals {
            md.push_str(&format!("- {item}\n"));
        }
    }
    md
}

fn summarize_boundaries(clean_spec: &str, headings: &[String]) -> String {
    let folded = normalize_for_matching(clean_spec);
    let evidenced: Vec<&str> = [
        ("vpc", "VPC"),
        ("public subnet", "Public Subnet"),
        ("private subnet", "Private Subnet"),
        ("availability zone", "Availability Zone"),
        ("multi az", "Multi-AZ"),
        ("aws account", "AWS Account"),
        ("region", "Region"),
        ("external", "External Actors/Systems"),
        ("github", "External GitHub"),
        ("users", "External Users"),
    ]
    .iter()
    .filter(|(n, _)| contains_whole_phrase(&folded, n))
    .map(|(_, l)| *l)
    .collect();
    let has_vpc = evidenced
        .iter()
        .any(|l| matches!(*l, "VPC" | "Public Subnet" | "Private Subnet"));
    let mut out = if has_vpc {
        format!("- Evidenced boundaries: {}.\n", evidenced.join(", "))
    } else if !evidenced.is_empty() {
        format!(
            "- Evidenced boundaries: {} (no VPC/Subnet evidence — do not invent VPC or NAT).\n",
            evidenced.join(", ")
        )
    } else {
        "- No explicit VPC/Subnet evidence; default to External Actors (outside AWS Cloud), AWS Account (Global), and Primary Region (Regional/Serverless) without inventing VPC/NAT.\n".to_string()
    };
    if !headings.is_empty() {
        let preview: Vec<&str> = headings.iter().take(8).map(String::as_str).collect();
        out.push_str(&format!("- Source sections: {}.\n", preview.join(" | ")));
    }
    out
}

fn extract_goal_excerpt(spec: &str) -> String {
    let (mut parts, mut total) = (Vec::new(), 0usize);
    for t in non_fence_trimmed_lines(spec) {
        if t.is_empty() || parse_any_heading(t).is_some() {
            continue;
        }
        let clean = strip_markdown_prefix(t);
        if clean.is_empty() || matches_non_goal_heuristic(clean) {
            continue;
        }
        let bounded = bound_chars(clean, 210);
        let len = bounded.chars().count();
        if total + len > 420 && !parts.is_empty() {
            break;
        }
        parts.push(bounded);
        total += len;
        if parts.len() >= 2 {
            break;
        }
    }
    parts.join(" ")
}

fn extract_candidate_lines(spec: &str, keywords: &[&str], limit: usize) -> Vec<String> {
    let (mut out, mut seen) = (Vec::new(), BTreeSet::new());
    for t in non_fence_trimmed_lines(spec) {
        if t.is_empty() || parse_any_heading(t).is_some() {
            continue;
        }
        let clean = strip_markdown_prefix(t);
        if clean.is_empty() || matches_non_goal_heuristic(clean) {
            continue;
        }
        let lower = clean.to_lowercase();
        let folded = fold_vietnamese_accents(&lower);
        if keywords
            .iter()
            .any(|kw| lower.contains(kw) || folded.contains(&fold_vietnamese_accents(kw)))
        {
            let bounded = bound_chars(clean, 200);
            if seen.insert(bounded.to_ascii_lowercase()) {
                out.push(bounded);
                if out.len() >= limit {
                    break;
                }
            }
        }
    }
    out
}
