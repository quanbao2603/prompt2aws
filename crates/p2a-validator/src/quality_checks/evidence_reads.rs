use p2a_schema::{
    is_aws_catalog_id, Edge, EdgeDirection, Node, NodeKind, ValidationIssue, ValidationReport,
};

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

fn is_secret_or_parameter_target(node: &Node) -> bool {
    let catalog_match = node.catalog_ref.as_ref().is_some_and(|c| {
        let slug = c.slug.to_ascii_lowercase();
        let entry = c.entry_id.to_ascii_lowercase();
        matches!(
            slug.as_str(),
            "parameter-store"
                | "secrets-manager"
                | "aws-secrets-manager"
                | "aws-systems-manager"
                | "systems-manager"
        ) || entry.contains("parameter-store")
            || entry.contains("secrets-manager")
            || entry.contains("aws-systems-manager")
    });
    if catalog_match {
        return true;
    }
    if matches!(node.kind, NodeKind::Actor | NodeKind::ExternalSystem) {
        return false;
    }
    let (label, sub) = node_lower_label_and_sub(node);
    let matches_text = |s: &str| {
        s.contains("parameter store")
            || s.contains("parameter-store")
            || s.contains("ssm parameter")
            || s.contains("secrets manager")
            || s.contains("secrets-manager")
            || s.contains("secret manager")
            || has_ascii_token(s, &["ssm"])
    };
    matches_text(&label) || matches_text(&sub)
}

fn is_repo_target(node: &Node) -> bool {
    let is_aws_managed = node.catalog_ref.as_ref().is_some_and(|c| {
        is_aws_catalog_id(&c.catalog_id)
            && c.category.as_deref() != Some("general-icons")
            && !c.entry_id.contains(":general-icons:")
    });
    if is_aws_managed {
        return false;
    }
    let (label, sub) = node_lower_label_and_sub(node);
    let matches_repo = |s: &str| {
        s.contains("github")
            || s.contains("gitlab")
            || s.contains("bitbucket")
            || s.contains("repository")
            || has_ascii_token(s, &["git", "repo"])
    };
    matches_repo(&label) || matches_repo(&sub)
}

fn edge_has_secret_read_terminology(edge: &Edge) -> bool {
    edge_matches_text(edge, |lower| {
        lower.contains("getparameter")
            || lower.contains("get_parameter")
            || lower.contains("getsecretvalue")
            || lower.contains("get_secret_value")
            || lower.contains("read token")
            || lower.contains("read secret")
            || lower.contains("securestring")
            || lower.contains("withdecryption")
    })
}

fn has_strong_repo_misattribution(lower: &str) -> bool {
    lower.contains("allowlist")
        || lower.contains("pull request")
        || lower.contains("handler.py")
        || has_ascii_token(lower, &["branch", "branches", "pr", "prs"])
        || lower
            .split(|c: char| {
                c.is_whitespace() || matches!(c, ',' | ';' | ')' | '(' | '"' | '\'' | '`')
            })
            .any(|part| part.ends_with(".tf"))
}

fn is_repo_write_or_pr_edge(ctx: &PageContext<'_>, edge: &Edge) -> bool {
    if !edge_has_repo_write_semantics(edge) {
        return false;
    }
    let caller_is_actor = ctx
        .nodes
        .get(edge.from.as_str())
        .is_some_and(|src| src.kind == NodeKind::Actor);
    if caller_is_actor {
        let is_review_approval =
            edge_matches_text(edge, |l| l.contains("review") || l.contains("approve"));
        let has_code_write_verb = edge_matches_text(edge, |l| {
            has_ascii_token(l, &["branch", "commit", "push", "patch", "merge"])
        });
        if is_review_approval && !has_code_write_verb {
            return false;
        }
    }
    true
}

/// Warns when edges targeting SSM Parameter Store / Secrets Manager carry repo/allowlist/PR
/// terminology instead of secret/parameter reading, or when GitHub/repo targets lack source-read
/// wording alongside write/PR edges.
pub(super) fn check_misattributed_secret_edges(
    ctx: &PageContext<'_>,
    page_path: &str,
    report: &mut ValidationReport,
) {
    for (edge_idx, edge) in ctx.page.topology.edges.iter().enumerate() {
        if edge.from == edge.to {
            continue;
        }
        let target = ctx.nodes.get(edge.to.as_str()).copied().or_else(|| {
            (edge.direction == EdgeDirection::Bidirectional)
                .then(|| ctx.nodes.get(edge.from.as_str()).copied())
                .flatten()
        });
        let Some(target) = target.filter(|n| is_secret_or_parameter_target(n)) else {
            continue;
        };
        let has_secret_read = edge_has_secret_read_terminology(edge);
        let has_strong_repo = edge_matches_text(edge, has_strong_repo_misattribution);
        let has_github_without_secret =
            edge_matches_text(edge, |lower| lower.contains("github")) && !has_secret_read;
        if has_strong_repo || has_github_without_secret {
            report.push(ValidationIssue::warning(
                validator_codes::BP_MISATTRIBUTED_SECRET_EDGE,
                format!("{page_path}.topology.edges[{edge_idx}]"),
                format!(
                    "edge '{}' targeting secret/parameter node '{}' ('{}') carries repo/allowlist/PR terminology instead of secret/parameter reading (GetParameter, GetSecretValue, Read token, SecureString)",
                    edge.id, target.id, target.label
                ),
            ));
        }
    }

    for (target_idx, target) in ctx.page.topology.nodes.iter().enumerate() {
        if !is_repo_target(target) {
            continue;
        }
        let touching: Vec<&Edge> = ctx
            .page
            .topology
            .edges
            .iter()
            .filter(|e| e.from != e.to && (e.from == target.id || e.to == target.id))
            .collect();
        if touching.is_empty() {
            continue;
        }
        let has_write_or_pr = touching.iter().any(|e| is_repo_write_or_pr_edge(ctx, e));
        let has_source_read = touching.iter().any(|e| edge_has_repo_read_semantics(e));
        if has_write_or_pr && !has_source_read {
            report.push(ValidationIssue::warning(
                validator_codes::BP_MISATTRIBUTED_SECRET_EDGE,
                format!("{page_path}.topology.nodes[{target_idx}]"),
                format!(
                    "GitHub/repository node '{}' ('{}') has write/PR edge(s) without source-read wording (e.g. Read allowlist, Read Repo, fetch, clone); place source-read edges on the repository rather than secret/parameter stores",
                    target.id, target.label
                ),
            ));
        }
    }
}
