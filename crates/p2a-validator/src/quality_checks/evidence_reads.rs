use p2a_schema::{Edge, EdgeDirection, Node, NodeKind, ValidationIssue, ValidationReport};

use crate::codes::validator_codes;
use crate::context::PageContext;

const ORCHESTRATOR_ROLE_KEYWORDS: &[&str] = &[
    "orchestrator",
    "collector",
    "remediation",
    "incident",
    "agent",
    "analyzer",
    "analyser",
    "investigator",
    "triage",
    "patch pipeline",
    "evidence",
];

const CW_READ_CONTAINS_KEYWORDS: &[&str] = &[
    "fetch",
    "filterlogevents",
    "query",
    "evidence",
    "getlogevents",
    "pull",
];

const REPO_WRITE_CONTAINS_KEYWORDS: &[&str] =
    &["branch", "commit", "pull request", "push", "patch", "merge"];

const REPO_READ_CONTAINS_KEYWORDS: &[&str] = &[
    "fetch",
    "allowlist",
    "clone",
    "inspect",
    "source",
    "pull files",
    "get file",
];

fn has_ascii_token(text: &str, targets: &[&str]) -> bool {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|tok| targets.contains(&tok))
}

fn node_lower_label_and_sub(node: &Node) -> (String, String) {
    (
        node.label.to_ascii_lowercase(),
        node.subtitle.as_deref().unwrap_or("").to_ascii_lowercase(),
    )
}

fn has_orchestrator_role_keyword(node: &Node) -> bool {
    let (label, sub) = node_lower_label_and_sub(node);
    ORCHESTRATOR_ROLE_KEYWORDS
        .iter()
        .any(|kw| label.contains(kw) || sub.contains(kw))
}

fn is_inference_node(node: &Node) -> bool {
    let (label, sub) = node_lower_label_and_sub(node);
    let catalog_match = node.catalog_ref.as_ref().is_some_and(|c| {
        let slug = c.slug.to_ascii_lowercase();
        let entry = c.entry_id.to_ascii_lowercase();
        slug == "amazon-bedrock" || entry.contains("amazon-bedrock")
    });
    catalog_match || label.contains("bedrock") || sub.contains("bedrock")
}

fn is_cw_logs_target(node: &Node) -> bool {
    let Some(cref) = node.catalog_ref.as_ref() else {
        return false;
    };
    let slug = cref.slug.to_ascii_lowercase();
    let entry_id = cref.entry_id.to_ascii_lowercase();
    if slug != "amazon-cloudwatch" && !entry_id.contains("amazon-cloudwatch") {
        return false;
    }
    let (label, sub) = node_lower_label_and_sub(node);
    let mentions_log = label.contains("log") || sub.contains("log");
    let mentions_alarm = label.contains("alarm") || sub.contains("alarm");
    mentions_log && !mentions_alarm
}

fn is_external_repo_target(node: &Node) -> bool {
    if node.kind != NodeKind::ExternalSystem {
        return false;
    }
    let (label, sub) = node_lower_label_and_sub(node);
    let matches = |s: &str| s.contains("github") || s.contains("repository") || s.contains("git");
    matches(&label) || matches(&sub)
}

fn is_connected_to_evidence_ecosystem(ctx: &PageContext<'_>, orch_id: &str) -> bool {
    ctx.page.topology.edges.iter().any(|edge| {
        if edge.from == edge.to {
            return false;
        }
        let peer_id = if edge.from == orch_id {
            edge.to.as_str()
        } else if edge.to == orch_id {
            edge.from.as_str()
        } else {
            return false;
        };
        ctx.nodes.get(peer_id).is_some_and(|peer| {
            is_inference_node(peer) || is_cw_logs_target(peer) || is_external_repo_target(peer)
        })
    })
}

fn edge_matches_text(edge: &Edge, predicate: impl Fn(&str) -> bool) -> bool {
    edge.label
        .as_deref()
        .is_some_and(|t| predicate(&t.to_ascii_lowercase()))
        || edge
            .description
            .as_deref()
            .is_some_and(|t| predicate(&t.to_ascii_lowercase()))
}

fn edge_has_cw_read_semantics(edge: &Edge) -> bool {
    edge_matches_text(edge, |lower| {
        has_ascii_token(lower, &["read", "reads", "reading"])
            || CW_READ_CONTAINS_KEYWORDS
                .iter()
                .any(|kw| lower.contains(kw))
    })
}

fn edge_has_repo_write_semantics(edge: &Edge) -> bool {
    edge_matches_text(edge, |lower| {
        has_ascii_token(lower, &["pr", "prs"])
            || REPO_WRITE_CONTAINS_KEYWORDS
                .iter()
                .any(|kw| lower.contains(kw))
    })
}

fn edge_has_repo_read_semantics(edge: &Edge) -> bool {
    edge_matches_text(edge, |lower| {
        has_ascii_token(lower, &["read", "reads", "reading"])
            || REPO_READ_CONTAINS_KEYWORDS
                .iter()
                .any(|kw| lower.contains(kw))
    })
}

fn evaluate_target_edges(
    ctx: &PageContext<'_>,
    orch_idx: usize,
    orch: &Node,
    target: &Node,
    page_path: &str,
    report: &mut ValidationReport,
) {
    let connecting: Vec<&Edge> = ctx
        .page
        .topology
        .edges
        .iter()
        .filter(|e| {
            (e.from == orch.id && e.to == target.id) || (e.from == target.id && e.to == orch.id)
        })
        .collect();
    if connecting.is_empty() {
        return;
    }

    let has_reverse = connecting
        .iter()
        .any(|e| e.from == target.id && e.to == orch.id);
    let has_bidirectional = connecting
        .iter()
        .any(|e| e.direction == EdgeDirection::Bidirectional);
    if has_reverse || has_bidirectional {
        return;
    }

    if is_cw_logs_target(target) {
        let has_one_way_out = connecting.iter().any(|e| {
            e.from == orch.id && e.to == target.id && e.direction == EdgeDirection::OneWay
        });
        let has_read = connecting.iter().any(|e| edge_has_cw_read_semantics(e));
        if has_one_way_out && !has_read {
            report.push(ValidationIssue::warning(
                validator_codes::BP_ORCHESTRATOR_MISSING_EVIDENCE_READ,
                format!("{page_path}.topology.nodes[{orch_idx}]"),
                format!(
                    "orchestrator/collector node '{}' ('{}') has write-only edge(s) to CloudWatch Logs '{}' ('{}') without incident-log read flow; add an evidence-read edge (bidirectional or paired read+write) or split Log Groups",
                    orch.id, orch.label, target.id, target.label
                ),
            ));
        }
    } else if is_external_repo_target(target) {
        let has_one_way_write = connecting.iter().any(|e| {
            e.from == orch.id
                && e.to == target.id
                && e.direction == EdgeDirection::OneWay
                && edge_has_repo_write_semantics(e)
        });
        let has_read = connecting.iter().any(|e| edge_has_repo_read_semantics(e));
        if has_one_way_write && !has_read {
            report.push(ValidationIssue::warning(
                validator_codes::BP_ORCHESTRATOR_MISSING_EVIDENCE_READ,
                format!("{page_path}.topology.nodes[{orch_idx}]"),
                format!(
                    "orchestrator/collector node '{}' ('{}') has write-only edge(s) to external repository '{}' ('{}') without allowlist/source read flow; add an evidence-read edge or use bidirectional direction",
                    orch.id, orch.label, target.id, target.label
                ),
            ));
        }
    }
}

/// Checks whether Orchestrator/Collector/Agent nodes preserve evidence-read edges alongside write outputs.
pub(super) fn check_orchestrator_evidence_reads(
    ctx: &PageContext<'_>,
    page_path: &str,
    report: &mut ValidationReport,
) {
    for (orch_idx, orch) in ctx.page.topology.nodes.iter().enumerate() {
        if orch.kind != NodeKind::Service
            || !has_orchestrator_role_keyword(orch)
            || !is_connected_to_evidence_ecosystem(ctx, orch.id.as_str())
        {
            continue;
        }
        for target in &ctx.page.topology.nodes {
            if target.id == orch.id {
                continue;
            }
            evaluate_target_edges(ctx, orch_idx, orch, target, page_path, report);
        }
    }
}
